//! Windows 策略实现（mutex 模型）。
//!
//! 多开原理：以挂起状态启动微信进程，恢复执行后立即轮询其句柄表，
//! 找到单实例互斥体（按 profile 声明的互斥体名片段宽松匹配，兼容 3.x/4.x
//! 的不同命名）并关闭，微信随后检查单实例锁时将认为自己第一个启动，
//! 从而多开。不修改微信本体，不产生副本文件。
//!
//! 应用专属参数（exe 名、注册表键、默认目录、互斥体片段）全部来自
//! `crate::profiles` 的 Windows 声明；本文件只含策略机制，无应用专属常量。

use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use windows_sys::Win32::Foundation::{
    CloseHandle, DuplicateHandle, GetLastError, FILETIME, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, Thread32First, Thread32Next,
    PROCESSENTRY32W, TH32CS_SNAPPROCESS, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, GetCurrentProcess, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW,
    ResumeThread, TerminateProcess, WaitForSingleObject, CREATE_SUSPENDED, PROCESS_DUP_HANDLE,
    PROCESS_INFORMATION, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, STARTUPINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostThreadMessageW,
    SetForegroundWindow, ShowWindow, SW_RESTORE, WM_QUIT,
};
// windows-sys 0.61：NtQueryObject 在 Wdk::Foundation，NtQuerySystemInformation 在 Wdk::System::SystemInformation
use windows_sys::Wdk::Foundation::NtQueryObject;
use windows_sys::Wdk::System::SystemInformation::NtQuerySystemInformation;

use super::engine::EnginePlatform;
use super::{LaunchTarget, PlatformResult, WeChatInfo};
use crate::profiles::schema::{WindowsDetect, WindowsPlatform};
use crate::profiles::strategy::LaunchStrategy;

// version.dll 的文件版本查询 API（windows-sys 本 crate 未启用对应 feature，手动链接）
#[link(name = "version")]
extern "system" {
    fn GetFileVersionInfoSizeW(lptstr_filename: *const u16, lpdw_handle: *mut u32) -> u32;
    fn GetFileVersionInfoW(
        lptstr_filename: *const u16,
        dw_handle: u32,
        dw_len: u32,
        lp_data: *mut c_void,
    ) -> i32;
    fn VerQueryValueW(
        p_block: *const c_void,
        lp_sub_block: *const u16,
        lp_buffer: *mut *mut c_void,
        pu_len: *mut u32,
    ) -> i32;
}

// ---- NT 常量（windows-sys 未导出的句柄表结构与常量，自定义） ----
const SYSTEM_EXTENDED_HANDLE_INFORMATION: i32 = 0x40;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;
const OBJECT_TYPE_INFORMATION: i32 = 2;
const OBJECT_NAME_INFORMATION: i32 = 1;
const DUPLICATE_CLOSE_SOURCE: u32 = 0x0000_0001;
const DUPLICATE_SAME_ACCESS: u32 = 0x0000_0002;
const WAIT_OBJECT_0: u32 = 0;

const NO_COPY: &str = "Windows 端直接多开微信本体，无需副本，此操作不可用";

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// 启动时注册表 / 默认路径都找不到 exe 时的提示
const NOT_INSTALLED: WeChatInfo = WeChatInfo {
    installed: false,
    path: None,
    version: None,
    bundle_id: None,
};

// ---------- 检测 ----------

fn parse_version(s: &str) -> Option<[u64; 4]> {
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut v = [0u64; 4];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        v[i] = p.parse().ok()?;
    }
    Some(v)
}

/// 读注册表安装目录值（值名来自 profile，微信为 InstallPath）
fn registry_install_dir(subkey: &str, value_name: &str) -> Option<String> {
    let subkey_w = to_wide(subkey);
    let value_w = to_wide(value_name);
    let mut buf = [0u16; 512];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey_w.as_ptr(),
            value_w.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut c_void,
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..len]);
    let s = s.trim_end_matches(['\\', '/']);
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

/// 安装目录下找版本子目录（形如 4.0.3.22）内的 exe，取版本最高的
fn find_exe(dir: &str, exe_names: &[String]) -> Option<(PathBuf, String)> {
    let base = PathBuf::from(dir);
    let mut best: Option<([u64; 4], PathBuf, String)> = None;
    if let Ok(rd) = std::fs::read_dir(&base) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(ver) = parse_version(&name) else {
                continue;
            };
            for exe in exe_names {
                let p = base.join(&name).join(exe);
                if p.is_file() {
                    if best.as_ref().is_none_or(|(v, _, _)| ver > *v) {
                        best = Some((ver, p, name.clone()));
                    }
                    break;
                }
            }
        }
    }
    if let Some((_, p, ver)) = best {
        return Some((p, ver));
    }
    // 兜底：exe 直接放在安装目录（无版本子目录的旧结构）
    for exe in exe_names {
        let p = base.join(exe);
        if p.is_file() {
            return Some((p, String::new()));
        }
    }
    None
}

/// 读取 exe 的文件版本元数据（VS_FIXEDFILEINFO 的 ProductVersion），失败返回 None
fn exe_file_version(path: &Path) -> Option<String> {
    let wide = to_wide(&path.to_string_lossy());
    unsafe {
        let mut handle: u32 = 0;
        let size = GetFileVersionInfoSizeW(wide.as_ptr(), &mut handle);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(wide.as_ptr(), 0, size, data.as_mut_ptr() as *mut c_void) == 0 {
            return None;
        }
        let mut info: *mut c_void = std::ptr::null_mut();
        let mut len: u32 = 0;
        if VerQueryValueW(
            data.as_mut_ptr() as *const c_void,
            to_wide("\\").as_ptr(),
            &mut info,
            &mut len,
        ) == 0
            || info.is_null()
        {
            return None;
        }
        #[repr(C)]
        struct FixedFileInfo {
            signature: u32,
            struc_version: u32,
            file_version_ms: u32,
            file_version_ls: u32,
            product_version_ms: u32,
            product_version_ls: u32,
        }
        let ffi = &*(info as *const FixedFileInfo);
        // 0xFEEF04BD 是 VS_FIXEDFILEINFO 的固定签名
        if ffi.signature != 0xFEEF_04BD {
            return None;
        }
        let v = ffi.product_version_ms;
        let l = ffi.product_version_ls;
        Some(format!(
            "{}.{}.{}.{}",
            v >> 16,
            v & 0xFFFF,
            l >> 16,
            l & 0xFFFF
        ))
    }
}

/// exe 版本读取有 IO 开销，detect 每 3 秒被轮询调用，按 exe 路径缓存结果
static EXE_VERSION_CACHE: std::sync::Mutex<Option<(String, Option<String>)>> =
    std::sync::Mutex::new(None);

fn exe_version_cached(exe: &str) -> Option<String> {
    let mut cache = EXE_VERSION_CACHE.lock().unwrap();
    match &*cache {
        Some((p, v)) if p == exe => v.clone(),
        _ => {
            let v = exe_file_version(Path::new(exe));
            *cache = Some((exe.to_string(), v.clone()));
            v
        }
    }
}

fn build_info(exe: PathBuf, version: String) -> WeChatInfo {
    // 统一为规范路径：注册表值可能含重复分隔符，直接展示会导致前端路径
    // 与进程 exe 路径不一致。canonicalize 失败时保留原路径。
    let exe = std::fs::canonicalize(&exe)
        .map(|p| PathBuf::from(p.to_string_lossy().trim_start_matches(r"\\?\").to_string()))
        .unwrap_or(exe);
    // 目录名版本缺失时兜底读 exe 文件元数据（微信 exe 一定带 ProductVersion）
    let version = match version {
        v if !v.is_empty() => Some(v),
        _ => exe_version_cached(exe.to_string_lossy().as_ref()),
    };
    WeChatInfo {
        installed: true,
        path: Some(exe.to_string_lossy().into_owned()),
        version,
        bundle_id: None,
    }
}

/// 展开路径中的 `%VAR%` 环境变量；未定义变量保留原样（便于错误提示定位）
fn expand_env_vars_with(raw: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push('%');
            rest = after;
            continue;
        };
        let name = &after[..end];
        if name.is_empty() {
            out.push_str("%%");
        } else if let Some(value) = lookup(name) {
            out.push_str(&value);
        } else {
            out.push('%');
            out.push_str(name);
            out.push('%');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn expand_env_vars(raw: &str) -> String {
    expand_env_vars_with(raw, |name| std::env::var(name).ok())
}

/// 从 `DisplayIcon` 解析 exe 路径：兼容 `"C:\x\App.exe",0` 与裸路径
fn parse_display_icon(raw: &str) -> Option<PathBuf> {
    let s = raw.trim();
    let path = if let Some(rest) = s.strip_prefix('"') {
        rest.split('"').next().unwrap_or("")
    } else {
        s.split(',').next().unwrap_or("")
    }
    .trim();
    if path.is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    }
}

fn read_reg_string(root: HKEY, subkey: &str, value_name: &str) -> Option<String> {
    let subkey_w = to_wide(subkey);
    let value_w = to_wide(value_name);
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            root,
            subkey_w.as_ptr(),
            value_w.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut c_void,
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..len]);
    let s = s.trim();
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}

/// 扫描卸载注册表项（HKLM/HKCU + WOW6432Node）定位安装路径与 exe。
/// 自定义安装目录通常会登记 `InstallLocation` 或 `DisplayIcon`，据此反查。
fn uninstall_entry_exe(exe_names: &[String]) -> Option<(PathBuf, String)> {
    const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    const UNINSTALL_WOW: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    let roots: [(HKEY, &str); 3] = [
        (HKEY_CURRENT_USER, UNINSTALL),
        (HKEY_LOCAL_MACHINE, UNINSTALL),
        (HKEY_LOCAL_MACHINE, UNINSTALL_WOW),
    ];
    for (root, base) in roots {
        let base_w = to_wide(base);
        let mut hkey: HKEY = std::ptr::null_mut();
        let opened = unsafe { RegOpenKeyExW(root, base_w.as_ptr(), 0, KEY_READ, &mut hkey) };
        if opened != 0 {
            continue;
        }
        let mut idx = 0u32;
        loop {
            let mut name_buf = [0u16; 256];
            let mut name_len = name_buf.len() as u32;
            let rc = unsafe {
                RegEnumKeyExW(
                    hkey,
                    idx,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if rc != 0 {
                break;
            }
            idx += 1;
            let sub = String::from_utf16_lossy(&name_buf[..name_len as usize]);

            if let Some(icon) = read_reg_string(hkey, &sub, "DisplayIcon") {
                if let Some(path) = parse_display_icon(&icon) {
                    let matches = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| exe_names.iter().any(|e| e.eq_ignore_ascii_case(n)));
                    if matches && path.is_file() {
                        unsafe { RegCloseKey(hkey) };
                        return Some((path, String::new()));
                    }
                }
            }
            if let Some(loc) = read_reg_string(hkey, &sub, "InstallLocation") {
                let loc = loc.trim_end_matches(['\\', '/']);
                if !loc.is_empty() {
                    if let Some(found) = find_exe(loc, exe_names) {
                        unsafe { RegCloseKey(hkey) };
                        return Some(found);
                    }
                }
            }
        }
        unsafe { RegCloseKey(hkey) };
    }
    None
}

pub fn detect(w: &WindowsDetect) -> PlatformResult<WeChatInfo> {
    for subkey in &w.registry_keys {
        if let Some(dir) = registry_install_dir(subkey, &w.install_path_value) {
            if let Some((exe, version)) = find_exe(&dir, &w.exe_names) {
                return Ok(build_info(exe, version));
            }
        }
    }
    for dir in &w.fallback_dirs {
        if let Some((exe, version)) = find_exe(&expand_env_vars(dir), &w.exe_names) {
            return Ok(build_info(exe, version));
        }
    }
    if let Some((exe, version)) = uninstall_entry_exe(&w.exe_names) {
        return Ok(build_info(exe, version));
    }
    Ok(NOT_INSTALLED)
}

/// 纯合并逻辑：槽位为主表，实时进程为辅；不依赖 sysinfo，可单测。
#[allow(clippy::too_many_arguments)]
fn merge_targets(
    exe: &str,
    version: Option<String>,
    main_alias: Option<&str>,
    default_label: &str,
    slots: &[super::InstanceSlot],
    bindings: &[super::SlotBinding],
    live: &[(u32, u64)],
) -> Vec<LaunchTarget> {
    let app_name = Path::new(exe)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut targets = vec![LaunchTarget {
        path: exe.to_string(),
        app_name: app_name.clone(),
        label: main_alias
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(default_label)
            .to_string(),
        version: version.clone(),
        is_main: true,
        running: !live.is_empty(),
        pid: None,
        started_at: live.iter().min_by_key(|(_, t)| *t).map(|(_, t)| *t),
        outdated: false,
        instance_count: live.len() as u32,
        profile_id: String::new(),
        slot_id: None,
        slot_number: None,
    }];

    let mut bound: Vec<(u32, u64)> = Vec::new();
    let mut ordered_slots: Vec<&super::InstanceSlot> = slots.iter().collect();
    ordered_slots.sort_by_key(|s| s.number);
    for slot in ordered_slots {
        let hit = bindings.iter().find_map(|b| {
            if b.slot_id != slot.id {
                return None;
            }
            live.iter()
                .find(|&&(pid, started)| pid == b.pid && started == b.started_at)
                .copied()
        });
        if let Some(identity) = hit {
            bound.push(identity);
        }
        targets.push(LaunchTarget {
            path: exe.to_string(),
            app_name: app_name.clone(),
            label: slot.name.clone(),
            version: version.clone(),
            is_main: false,
            running: hit.is_some(),
            pid: hit.map(|(pid, _)| pid),
            started_at: hit.map(|(_, started)| started),
            outdated: false,
            instance_count: u32::from(hit.is_some()),
            profile_id: String::new(),
            slot_id: Some(slot.id.clone()),
            slot_number: Some(slot.number),
        });
    }

    let mut unbound: Vec<(u32, u64)> = live
        .iter()
        .copied()
        .filter(|identity| !bound.contains(identity))
        .collect();
    unbound.sort_by_key(|&(_, started)| started);
    for (pid, started) in unbound {
        targets.push(LaunchTarget {
            path: exe.to_string(),
            app_name: String::new(),
            label: String::new(),
            version: version.clone(),
            is_main: false,
            running: true,
            pid: Some(pid),
            started_at: Some(started),
            outdated: false,
            instance_count: 1,
            profile_id: String::new(),
            slot_id: None,
            slot_number: None,
        });
    }
    targets
}

/// 扫描当前存活的受管微信主进程（完整 exe 路径匹配 + 排除子进程），按启动时间排序
fn scan_live_wechat(w: &WindowsDetect) -> Vec<(u32, u64)> {
    let Ok(info) = detect(w) else {
        return Vec::new();
    };
    let Some(exe) = info.path else {
        return Vec::new();
    };
    // 只按检测到的完整路径匹配，避免同名进程被误认为微信实例。
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet),
    );
    let mut live: Vec<(u32, u64)> = sys
        .processes()
        .values()
        .filter(|p| {
            p.exe()
                .is_some_and(|e: &Path| normalized_path(e) == normalized_path(Path::new(&exe)))
                // 排除 Chromium 风格子进程（--type=renderer 等）
                && !p
                    .cmd()
                    .iter()
                    .any(|a| a.to_string_lossy().starts_with("--type="))
        })
        .map(|p| (p.pid().as_u32(), p.start_time()))
        .collect();
    live.sort_by_key(|&(_, t)| t);
    live
}

/// 列出主程序（含运行实例数）、持久化槽位与未关联的运行实例
pub fn launch_targets(
    w: &WindowsDetect,
    main_alias: Option<&str>,
    default_label: &str,
    slots: &super::SlotSnapshot,
) -> PlatformResult<Vec<LaunchTarget>> {
    let info = detect(w)?;
    let Some(exe) = info.path.clone() else {
        return Ok(Vec::new());
    };
    let live = scan_live_wechat(w);

    Ok(merge_targets(
        &exe,
        info.version,
        main_alias,
        default_label,
        &slots.slots,
        &slots.bindings,
        &live,
    ))
}

// ---------- 互斥体处理 ----------

#[repr(C)]
struct SystemHandleInfoEx {
    number_of_handles: usize,
    reserved: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HandleTableEntryEx {
    object: *mut c_void,
    unique_process_id: usize,
    handle_value: usize,
    granted_access: u32,
    creator_back_trace_index: u16,
    object_type_index: u16,
    handle_attributes: u32,
    reserved: u32,
}

/// NtQueryObject 返回的 OBJECT_TYPE_INFORMATION / OBJECT_NAME_INFORMATION
/// 首字段均为 UNICODE_STRING
#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *mut u16,
}

/// 读取 UNICODE_STRING（原始指针指向缓冲区首部）
unsafe fn read_unicode_string(raw: *const u8) -> Option<String> {
    let us = &*(raw as *const UnicodeString);
    if us.length == 0 || us.buffer.is_null() {
        return None;
    }
    let slice = std::slice::from_raw_parts(us.buffer, us.length as usize / 2);
    Some(String::from_utf16_lossy(slice))
}

/// 查询句柄的类型名 / 对象名（仅对复制到本进程的句柄调用，降低卡死风险）
fn query_object_string(handle: HANDLE, class: i32) -> Option<String> {
    let mut size = 1024usize;
    loop {
        let mut buf = vec![0u8; size];
        let mut ret = 0u32;
        let status = unsafe {
            NtQueryObject(
                handle,
                class,
                buf.as_mut_ptr() as *mut c_void,
                size as u32,
                &mut ret,
            )
        };
        if status == 0 {
            return unsafe { read_unicode_string(buf.as_ptr()) };
        }
        if status == STATUS_INFO_LENGTH_MISMATCH {
            size *= 2;
            if size > 64 * 1024 {
                return None;
            }
            continue;
        }
        return None;
    }
}

/// 返回 (是否关闭了至少一个目标互斥体, 进程持有的 Mutant 名称样本)
/// 互斥体名按 profile 声明的片段宽松匹配
fn close_wechat_mutex(pid: u32, mutex_marks: &[String]) -> Result<(bool, Vec<String>), String> {
    let target = unsafe { OpenProcess(PROCESS_DUP_HANDLE, 0, pid) };
    if target.is_null() {
        return Err(format!("无法打开微信进程（PID {pid}）"));
    }
    let result = close_wechat_mutex_inner(target, pid, mutex_marks);
    unsafe { CloseHandle(target) };
    result
}

/// 返回 (是否关闭了至少一个目标互斥体, 进程持有的全部 Mutant 名称样本)
fn close_wechat_mutex_inner(
    target: HANDLE,
    pid: u32,
    mutex_marks: &[String],
) -> Result<(bool, Vec<String>), String> {
    let me = unsafe { GetCurrentProcess() };
    let mut mutant_names: Vec<String> = Vec::new();

    // 枚举全系统句柄表（缓冲区不足时翻倍重试）
    let mut size = 1usize << 20;
    let entries: Vec<HandleTableEntryEx> = loop {
        let mut buf = vec![0u8; size];
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_EXTENDED_HANDLE_INFORMATION,
                buf.as_mut_ptr() as *mut c_void,
                size as u32,
                std::ptr::null_mut(),
            )
        };
        if status == 0 {
            let (count, base) = unsafe {
                let header = &*(buf.as_ptr() as *const SystemHandleInfoEx);
                let count = header.number_of_handles.min(1 << 22);
                let base = buf.as_ptr().add(std::mem::size_of::<SystemHandleInfoEx>())
                    as *const HandleTableEntryEx;
                (count, base)
            };
            let items: Vec<HandleTableEntryEx> =
                (0..count).map(|i| unsafe { *base.add(i) }).collect();
            break items;
        }
        if status == STATUS_INFO_LENGTH_MISMATCH {
            size *= 2;
            if size > 1usize << 26 {
                return Err("枚举系统句柄失败：缓冲区不足".into());
            }
            continue;
        }
        return Err(format!("枚举系统句柄失败（NTSTATUS 0x{status:08X}）"));
    };

    let mut closed_any = false;
    for e in &entries {
        if e.unique_process_id != pid as usize {
            continue;
        }
        // 先复制到本进程再查询，避免直接操作远程句柄
        let mut dup: HANDLE = std::ptr::null_mut();
        if unsafe {
            DuplicateHandle(
                target,
                e.handle_value as HANDLE,
                me,
                &mut dup,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            )
        } == 0
        {
            continue;
        }
        let type_name = query_object_string(dup, OBJECT_TYPE_INFORMATION);
        // 仅对安全类型做名称查询（部分对象类型的 NtQueryObject 可能卡死）
        let type_str = type_name.unwrap_or_default();
        let interesting = matches!(
            type_str.as_str(),
            "Mutant" | "Event" | "Section" | "Semaphore"
        );
        if interesting {
            let obj_name = query_object_string(dup, OBJECT_NAME_INFORMATION);
            if let Some(n) = &obj_name {
                if !n.is_empty() && mutant_names.len() < 400 {
                    mutant_names.push(format!("{}:{}", type_str, n));
                }
            }
            if type_str == "Mutant"
                && obj_name.is_some_and(|n| mutex_marks.iter().any(|mark| n.contains(mark)))
            {
                // 在源进程内关闭原句柄
                let closed = unsafe {
                    DuplicateHandle(
                        target,
                        e.handle_value as HANDLE,
                        target,
                        std::ptr::null_mut(),
                        0,
                        0,
                        DUPLICATE_CLOSE_SOURCE,
                    )
                };
                if closed != 0 {
                    closed_any = true;
                }
            }
        }
        unsafe { CloseHandle(dup) };
    }
    Ok((closed_any, mutant_names))
}

// ---------- 启动 / 激活 / 关闭 ----------

/// 规范化 Windows 路径，消除盘符大小写、斜杠与 `\\?\` 前缀差异。
fn normalized_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let raw = raw.trim_start_matches(r"\\?\");
    // 注册表安装路径可能带重复分隔符（D:\\Weixin\\Weixin.exe），
    // 进程 exe 路径通常只有单分隔符；比较前统一折叠，避免同名进程被漏判。
    let mut collapsed = String::with_capacity(raw.len());
    let mut prev_sep = false;
    for ch in raw.chars() {
        let ch = if ch == '/' { '\\' } else { ch };
        if ch == '\\' {
            if !prev_sep {
                collapsed.push(ch);
            }
            prev_sep = true;
        } else {
            collapsed.push(ch);
            prev_sep = false;
        }
    }
    collapsed.to_ascii_lowercase()
}

fn managed_executable(path: &str, w: &WindowsDetect) -> PlatformResult<()> {
    let detected = std::fs::canonicalize(
        detect(w)?
            .path
            .ok_or_else(|| "未检测到微信主程序".to_string())?,
    )
    .map_err(|e| format!("无法解析微信主程序路径：{e}"))?;
    let requested = std::fs::canonicalize(path).map_err(|e| format!("无法解析应用路径：{e}"))?;
    if normalized_path(&requested) != normalized_path(&detected) {
        return Err("应用路径不是当前检测到的微信主程序".into());
    }
    Ok(())
}

fn ensure_managed_process(pid: u32, started_at: u64, w: &WindowsDetect) -> PlatformResult<()> {
    let exe = std::fs::canonicalize(
        detect(w)?
            .path
            .ok_or_else(|| "未检测到微信主程序".to_string())?,
    )
    .map_err(|e| format!("无法解析微信主程序路径：{e}"))?;
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet),
    );
    let target = sys
        .process(sysinfo::Pid::from_u32(pid))
        .ok_or_else(|| "进程身份校验失败：进程已退出".to_string())?;
    if target.start_time() != started_at
        || target
            .exe()
            .is_none_or(|p| normalized_path(p) != normalized_path(&exe))
        || target
            .cmd()
            .iter()
            .any(|a| a.to_string_lossy().starts_with("--type="))
    {
        return Err("进程身份校验失败：PID 已被其他进程复用或不是受管理的微信实例".into());
    }
    Ok(())
}

/// 按检测到的完整 exe 路径快照当前存活的微信进程 pid 集合。
fn snapshot_wechat_pids(exe: &str) -> std::collections::HashSet<u32> {
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet),
    );
    sys.processes()
        .values()
        .filter(|p| {
            p.exe()
                .is_some_and(|path| normalized_path(path) == normalized_path(Path::new(exe)))
                && !p
                    .cmd()
                    .iter()
                    .any(|a| a.to_string_lossy().starts_with("--type="))
        })
        .map(|p| p.pid().as_u32())
        .collect()
}

/// CreateProcessW 公共封装：命令行引号包裹、错误码、句柄关闭全部收口，
/// 返回新进程 pid。挂起启动（SuspendedThenCloseMutex）在本函数内完成
/// 恢复执行（恢复失败即终止进程并报错）；Direct 直接运行无需恢复。
fn spawn_process(path: &str, creation_flags: u32, err_prefix: &str) -> Result<u32, String> {
    let exe_wide = to_wide(path);
    let mut cmdline = to_wide(&format!("\"{path}\""));
    let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };

    let ok = unsafe {
        CreateProcessW(
            exe_wide.as_ptr(),
            cmdline.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            creation_flags,
            std::ptr::null(),
            std::ptr::null(),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        return Err(format!("{err_prefix}（Win32 错误码 {}）", unsafe {
            GetLastError()
        }));
    }
    let pid = pi.dwProcessId;
    if creation_flags == CREATE_SUSPENDED && unsafe { ResumeThread(pi.hThread) } == u32::MAX {
        let error = unsafe { GetLastError() };
        unsafe {
            TerminateProcess(pi.hProcess, 1);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
        }
        return Err(format!("恢复微信进程失败（Win32 错误码 {error}）"));
    }
    unsafe {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    Ok(pid)
}

/// 本次启动的候选 pid：新出现的受管进程 + 启动 pid 本身（若存活）
fn new_launch_pids(
    before: &std::collections::HashSet<u32>,
    current: std::collections::HashSet<u32>,
    launched_pid: u32,
) -> Vec<u32> {
    current
        .into_iter()
        .filter(|p| !before.contains(p) || *p == launched_pid)
        .collect()
}

/// 以挂起方式启动微信，恢复执行后轮询关闭单实例互斥体
/// （exe 名与互斥体片段均来自 profile 声明）
pub fn launch(
    path: &str,
    w: &WindowsDetect,
    mutex_marks: &[String],
) -> PlatformResult<Option<super::ProcessIdentity>> {
    managed_executable(path, w)?;
    let before = snapshot_wechat_pids(path);
    let pid = spawn_process(path, CREATE_SUSPENDED, "启动微信失败")?;

    // 微信可能在启动器模式下由首进程拉起真正的主进程后自行退出，
    // 因此按「完整 exe 路径 + 新出现 pid」监测全部微信进程，而不是只盯启动 pid。
    let started = Instant::now();
    let deadline = started + Duration::from_secs(15);
    let mut last_names: Vec<String> = Vec::new();
    let mut last_err: Option<String> = None;
    while Instant::now() < deadline {
        // 当前存活的候选目标：新出现的微信进程 + 启动 pid（若仍存活且是微信同名进程）
        let snap = snapshot_wechat_pids(path);
        let launched_alive = snap.contains(&pid);
        let current = new_launch_pids(&before, snap, pid);
        if current.is_empty() && !launched_alive {
            std::thread::sleep(Duration::from_millis(300));
            continue;
        }
        // 优先处理新出现的 pid（可能是真正的主进程）
        let ordered: Vec<u32> = {
            let mut new_pids: Vec<u32> = current
                .iter()
                .copied()
                .filter(|p| !before.contains(p))
                .collect();
            new_pids.sort_unstable();
            if launched_alive && !new_pids.contains(&pid) {
                new_pids.push(pid);
            }
            new_pids
        };
        for tpid in &ordered {
            match close_wechat_mutex(*tpid, mutex_marks) {
                Ok((true, _)) => return Ok(identity_of(*tpid)),
                Ok((false, names)) => {
                    if !names.is_empty() {
                        last_names = names;
                    }
                }
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }
        // 超过 4 秒仍无任何目标互斥体被关闭：若目标进程已出现可见窗口，
        // 说明该版本微信不使用命名互斥体做单实例限制，可判定启动成功；
        // 仅凭「进程存活」不再算成功。互斥体查询错误始终上报，不被窗口掩盖。
        if started.elapsed() > Duration::from_secs(4)
            && !ordered.is_empty()
            && last_err.is_none()
            && ordered.iter().any(|p| has_visible_window(*p))
        {
            let pid = ordered.iter().copied().find(|p| has_visible_window(*p));
            return Ok(pid.and_then(identity_of));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    // 超时判定：只认「互斥体已解除」或「目标进程出现可见窗口」。
    // 进程仍存活但两种就绪信号都没有 → 不能返回成功。
    let alive_now = snapshot_wechat_pids(path);
    let candidates = new_launch_pids(&before, alive_now, pid);
    if last_err.is_none() && candidates.iter().any(|p| has_visible_window(*p)) {
        let pid = candidates.iter().copied().find(|p| has_visible_window(*p));
        return Ok(pid.and_then(identity_of));
    }
    let any_alive = !candidates.is_empty();
    if !any_alive {
        return match last_err {
            Some(e) => Err(format!("启动失败：进程已退出（{e}）")),
            None => Err("启动失败：微信进程已退出".into()),
        };
    }
    let dump_path = std::env::temp_dir().join("vxmo-launch-diagnostic.txt");
    {
        let mut text = String::new();
        text.push_str(&format!("launched_pid={pid}\n"));
        for p in &candidates {
            text.push_str(&format!(
                "candidate_pid={p} visible_window={}\n",
                has_visible_window(*p)
            ));
        }
        text.push_str(&format!("objects={}\n", last_names.len()));
        for n in &last_names {
            text.push_str(n);
            text.push('\n');
        }
        let _ = std::fs::write(&dump_path, text);
    }
    let sample: Vec<&str> = last_names.iter().take(4).map(String::as_str).collect();
    let found = if last_names.is_empty() {
        "未在进程中发现任何互斥体/同步对象".to_string()
    } else {
        format!(
            "共 {} 个对象（样本：{}；完整列表见 {}）",
            last_names.len(),
            sample.join(" | "),
            dump_path.display()
        )
    };
    match last_err {
        Some(e) => Err(format!("启动失败：未确认启动就绪（{e}；{found}）")),
        None => Err(format!(
            "启动超时：15 秒内未检测到可见窗口或单实例互斥体解除（{found}）"
        )),
    }
}

/// 直接启动（Direct 策略）：不挂起、不关互斥体，正常启动后以
/// 「新出现的受管进程出现可见窗口」为就绪信号返回进程身份
/// （成功口径与挂起流程一致；不做任何单实例处理）
pub fn launch_direct(
    path: &str,
    w: &WindowsDetect,
) -> PlatformResult<Option<super::ProcessIdentity>> {
    managed_executable(path, w)?;
    let before = snapshot_wechat_pids(path);
    let pid = spawn_process(path, 0, "启动应用失败")?; // 不带 CREATE_SUSPENDED：直接运行

    // 启动器型应用的首进程可能拉起真正主进程后退出，与挂起流程同口径：
    // 按「完整 exe 路径 + 新出现 pid」监测全部受管进程，可见窗口即就绪
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        let current = new_launch_pids(&before, snapshot_wechat_pids(path), pid);
        if let Some(ready) = current.iter().copied().find(|&p| has_visible_window(p)) {
            return Ok(identity_of(ready));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    // 超时判定：与挂起流程一致，进程仍存活但无可见窗口不能算成功
    let alive_now = snapshot_wechat_pids(path);
    let candidates = new_launch_pids(&before, alive_now, pid);
    if candidates.is_empty() {
        return Err("启动失败：应用进程已退出".into());
    }
    Err("启动超时：15 秒内未检测到应用窗口".into())
}

/// 目标进程是否存在可见顶层窗口
fn has_visible_window(pid: u32) -> bool {
    let mut wins: Vec<HANDLE> = Vec::new();
    unsafe { EnumWindows(Some(enum_proc), &mut wins as *mut _ as isize) };
    wins.into_iter().any(|hwnd| {
        let mut wpid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut wpid) };
        wpid == pid && unsafe { IsWindowVisible(hwnd) } != 0
    })
}

unsafe extern "system" fn enum_proc(hwnd: HANDLE, lparam: isize) -> i32 {
    let list = &mut *(lparam as *mut Vec<HANDLE>);
    list.push(hwnd);
    1
}

/// 按 PID 激活窗口（多实例共用同一 exe 路径，只能按进程区分）
pub fn activate(
    path: &str,
    pid: Option<u32>,
    started_at: Option<u64>,
    w: &WindowsDetect,
) -> PlatformResult<()> {
    managed_executable(path, w)?;
    let Some(pid) = pid else {
        return Err("缺少进程 ID，无法激活窗口".into());
    };
    ensure_managed_process(pid, started_at.unwrap_or(0), w)?;
    let mut wins: Vec<HANDLE> = Vec::new();
    unsafe { EnumWindows(Some(enum_proc), &mut wins as *mut _ as isize) };
    for hwnd in wins {
        let mut wpid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut wpid) };
        if wpid == pid && unsafe { IsWindowVisible(hwnd) } != 0 {
            unsafe {
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                SetForegroundWindow(hwnd);
            }
            return Ok(());
        }
    }
    Err(format!("未找到进程 {pid} 的可激活窗口"))
}

/// 找到进程主线程（第一个线程），用于投递 WM_QUIT 优雅退出
fn main_thread_id(pid: u32) -> Option<u32> {
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
    let mut result = None;
    unsafe {
        if Thread32First(snap, &mut entry) != 0 {
            loop {
                if entry.th32OwnerProcessID == pid {
                    result = Some(entry.th32ThreadID);
                    break;
                }
                if Thread32Next(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    result
}

/// 快照 pid 的全部后代进程（BFS 遍历父→子映射），返回 (pid, exe 文件名)。
/// 必须在主进程退出前调用：主进程死后子进程被系统收养，父指针失效无法再定位。
fn descendant_pids(pid: u32) -> Vec<(u32, u64, String)> {
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let mut procs: Vec<(u32, u32, String)> = Vec::new(); // (pid, parent_pid, exe 名)
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    unsafe {
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                procs.push((entry.th32ProcessID, entry.th32ParentProcessID, name));
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    let mut result: Vec<(u32, u64, String)> = Vec::new();
    let mut queue = vec![pid];
    let mut i = 0;
    while i < queue.len() {
        let cur = queue[i];
        i += 1;
        for &(p, parent, ref name) in &procs {
            if parent == cur && p != 0 && !queue.contains(&p) {
                queue.push(p);
                if let Some(started_at) = current_process_start_time(p) {
                    result.push((p, started_at, name.clone()));
                }
            }
        }
    }
    result
}

fn identity_of(pid: u32) -> Option<super::ProcessIdentity> {
    current_process_start_time(pid).map(|started_at| super::ProcessIdentity { pid, started_at })
}

/// 进程身份是否仍存活：pid + 启动时间 + 受管 exe 路径三重校验
pub fn process_identity_alive(pid: u32, started_at: u64, w: &WindowsDetect) -> bool {
    scan_live_wechat(w)
        .iter()
        .any(|&(p, s)| p == pid && s == started_at)
}

/// 当前存活的受管微信进程身份（升级迁移用）
pub fn live_identities(w: &WindowsDetect) -> Vec<super::ProcessIdentity> {
    scan_live_wechat(w)
        .into_iter()
        .map(|(pid, started_at)| super::ProcessIdentity { pid, started_at })
        .collect()
}

fn current_process_start_time(pid: u32) -> Option<u64> {
    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[sysinfo::Pid::from_u32(pid)]),
        true,
        ProcessRefreshKind::nothing(),
    );
    sys.process(sysinfo::Pid::from_u32(pid))
        .map(|process| process.start_time())
}

fn handle_start_time(handle: HANDLE) -> Option<u64> {
    let mut created = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut exit = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut kernel = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut user = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    if unsafe { GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let ticks = ((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64;
    Some(ticks / 10_000_000 - 11_644_473_600)
}

/// 查询进程可执行文件名（不含路径，小写），失败返回 None
fn process_image_name_from_handle(handle: HANDLE) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut size)
    };
    if ok == 0 {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..size as usize]);
    Path::new(&full)
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
}

/// 按 pid 查询进程映像文件名（不含路径，小写含 .exe）；
/// 进程已退出或查询失败返回 None（调用方按保守 false 处理）
pub(crate) fn process_image_name(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let result = process_image_name_from_handle(handle);
    unsafe { CloseHandle(handle) };
    result
}

/// 终止单个帮手进程。收割前校验 exe 名与快照一致，防止收割窗口内 pid 复用
/// 或快照孤儿误配时误杀无关进程；进程已消失则静默跳过
fn kill_process_hard(pid: u32, started_at: u64, exe_name: &str) {
    if current_process_start_time(pid) != Some(started_at) {
        return;
    }
    let handle = unsafe {
        OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        )
    };
    if handle.is_null() {
        return; // 已不存在
    }
    let matches = handle_start_time(handle) == Some(started_at)
        && process_image_name_from_handle(handle)
            .is_some_and(|name| name == exe_name.to_ascii_lowercase());
    if matches {
        // 给 200ms 余量让其在微信正常关闭流程中自行退出，未退再强杀
        if unsafe { WaitForSingleObject(handle, 200) } != WAIT_OBJECT_0 {
            unsafe {
                TerminateProcess(handle, 1);
                let _ = WaitForSingleObject(handle, 2000);
            }
        }
    }
    unsafe { CloseHandle(handle) };
}

/// 先 WM_QUIT 优雅退出主进程，2 秒未退出再强制结束；随后收割残留的帮手子进程
pub fn terminate(pid: u32, started_at: u64, w: &WindowsDetect) -> PlatformResult<()> {
    ensure_managed_process(pid, started_at, w)?;
    // 必须在主进程退出前快照子进程树，死后父指针失效
    let children = descendant_pids(pid);
    let handle = unsafe {
        OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        )
    };
    if handle.is_null() {
        return Err(format!("无法打开微信进程（PID {pid}）"));
    }
    if handle_start_time(handle) != Some(started_at) {
        unsafe { CloseHandle(handle) };
        return Err("进程身份校验失败：PID 已被其他进程复用".into());
    }
    if let Some(tid) = main_thread_id(pid) {
        unsafe { PostThreadMessageW(tid, WM_QUIT, 0, 0) };
    }
    if unsafe { WaitForSingleObject(handle, 2000) } != WAIT_OBJECT_0 {
        unsafe {
            TerminateProcess(handle, 1);
            let _ = WaitForSingleObject(handle, 3000);
        }
    }
    unsafe { CloseHandle(handle) };
    // 正常退出时微信会自己带走帮手，此处只兜底收割残留者
    for (child, started, name) in children {
        kill_process_hard(child, started, &name);
    }
    Ok(())
}

// ---------- 副本操作（Windows mutex 模型不适用，走 EnginePlatform 实现的 NO_COPY） ----------

impl EnginePlatform for WindowsPlatform {
    fn detect_app(&self) -> PlatformResult<WeChatInfo> {
        detect(&self.detect)
    }

    fn launch_targets(
        &self,
        main_alias: Option<&str>,
        default_label: &str,
        slots: &super::SlotSnapshot,
    ) -> PlatformResult<Vec<LaunchTarget>> {
        launch_targets(&self.detect, main_alias, default_label, slots)
    }

    fn launch(&self, path: &str) -> PlatformResult<Option<super::ProcessIdentity>> {
        match self.launch {
            LaunchStrategy::SuspendedThenCloseMutex => {
                launch(path, &self.detect, &self.multi_instance.mutex_marks)
            }
            LaunchStrategy::Direct => launch_direct(path, &self.detect),
            LaunchStrategy::OpenApp => Err("Windows 平台不支持 openApp 启动策略".into()),
        }
    }

    /// pid 是否属于本 profile 管辖：映像名 ∈ profile 声明的 exeNames 小写集
    /// （mutex 模型不产生副本，映像名口径即可覆盖全部受管实例）。
    /// 进程已退出 / 查询失败时 process_image_name 返回 None → 保守 false
    fn owns_process(&self, pid: u32) -> bool {
        process_image_name(pid).is_some_and(|image| {
            self.detect
                .exe_names
                .iter()
                .any(|n| n.to_ascii_lowercase() == image)
        })
    }

    /// 存在性判定：能查到映像名即进程仍在（不校验归属）
    fn process_exists(&self, pid: u32) -> bool {
        process_image_name(pid).is_some()
    }

    fn process_identity_alive(&self, pid: u32, started_at: u64) -> bool {
        process_identity_alive(pid, started_at, &self.detect)
    }

    fn live_identities(&self) -> Vec<super::ProcessIdentity> {
        live_identities(&self.detect)
    }

    fn activate(
        &self,
        path: &str,
        pid: Option<u32>,
        started_at: Option<u64>,
    ) -> PlatformResult<()> {
        activate(path, pid, started_at, &self.detect)
    }

    fn terminate(&self, pid: u32, started_at: u64) -> PlatformResult<()> {
        terminate(pid, started_at, &self.detect)
    }

    fn generate_with_progress(&self, _name: &str, _on_step: &dyn Fn(u32)) -> PlatformResult<()> {
        Err(NO_COPY.into())
    }

    fn rename(&self, _path: &str, _new_name: &str) -> PlatformResult<()> {
        Err(NO_COPY.into())
    }

    fn delete(&self, _path: &str) -> PlatformResult<()> {
        Err(NO_COPY.into())
    }

    fn rebuild(&self, _path: &str) -> PlatformResult<()> {
        Err(NO_COPY.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_env_vars_replaces_known_and_keeps_unknown() {
        let expanded = expand_env_vars_with(r"%LOCALAPPDATA%\Feishu\%UNKNOWN%\x", |name| {
            (name == "LOCALAPPDATA").then(|| r"C:\Users\EDY\AppData\Local".to_string())
        });
        assert_eq!(expanded, r"C:\Users\EDY\AppData\Local\Feishu\%UNKNOWN%\x");
    }

    #[test]
    fn expand_env_vars_handles_unmatched_and_empty_percent() {
        assert_eq!(expand_env_vars_with(r"a%b", |_| None), r"a%b");
        assert_eq!(expand_env_vars_with(r"a%%b", |_| None), r"a%%b");
    }

    #[test]
    fn parse_display_icon_handles_quotes_and_index_suffix() {
        assert_eq!(
            parse_display_icon(r#""C:\Apps\Feishu\Feishu.exe",0"#),
            Some(PathBuf::from(r"C:\Apps\Feishu\Feishu.exe"))
        );
        assert_eq!(
            parse_display_icon(r"C:\Apps\Feishu\Feishu.exe,0"),
            Some(PathBuf::from(r"C:\Apps\Feishu\Feishu.exe"))
        );
        assert_eq!(parse_display_icon("  "), None);
    }

    #[test]
    fn normalized_path_ignores_case_prefix_and_slashes() {
        assert_eq!(
            normalized_path(Path::new(r"\\?\C:\Program Files\WeChat\WeChat.exe")),
            normalized_path(Path::new("c:/program files/wechat/wechat.exe"))
        );
    }

    #[test]
    fn normalized_path_distinguishes_different_directories() {
        assert_ne!(
            normalized_path(Path::new(r"C:\Program Files\WeChat\WeChat.exe")),
            normalized_path(Path::new(r"C:\Temp\WeChat.exe"))
        );
    }

    #[test]
    fn normalized_path_collapses_duplicate_separators() {
        assert_eq!(
            normalized_path(Path::new(r"D:\\Weixin\\Weixin.exe")),
            normalized_path(Path::new(r"D:\Weixin\Weixin.exe"))
        );
    }

    fn slot(id: &str, number: u32, name: &str) -> super::super::InstanceSlot {
        super::super::InstanceSlot {
            id: id.into(),
            number,
            name: name.into(),
            created_at: number as u64,
        }
    }

    fn binding(slot_id: &str, pid: u32, started_at: u64) -> super::super::SlotBinding {
        super::super::SlotBinding {
            slot_id: slot_id.into(),
            pid,
            started_at,
        }
    }

    #[test]
    fn merge_targets_binds_running_and_marks_stopped() {
        let slots = vec![slot("a", 1, "工作号"), slot("b", 2, "")];
        let bindings = vec![binding("a", 100, 10), binding("b", 200, 20)];
        let live = vec![(100, 10)];
        let targets = merge_targets(
            r"C:\WeChat\WeChat.exe",
            Some("4.1.5".into()),
            None,
            "WeChat",
            &slots,
            &bindings,
            &live,
        );
        assert_eq!(targets.len(), 3); // 主程序 + 2 槽位
        assert!(targets[0].is_main);
        assert_eq!(targets[0].instance_count, 1);
        let a = &targets[1];
        assert!(a.running);
        assert_eq!(a.pid, Some(100));
        assert_eq!(a.label, "工作号");
        let b = &targets[2];
        assert!(!b.running);
        assert_eq!(b.pid, None);
        assert_eq!(b.slot_number, Some(2));
    }

    #[test]
    fn merge_targets_appends_unbound_processes_last() {
        let slots = vec![slot("a", 1, "")];
        let bindings = vec![binding("a", 100, 10)];
        let live = vec![(100, 10), (300, 30)];
        let targets = merge_targets(
            r"C:\WeChat\WeChat.exe",
            None,
            None,
            "WeChat",
            &slots,
            &bindings,
            &live,
        );
        assert_eq!(targets.len(), 3);
        let unbound = targets.last().unwrap();
        assert_eq!(unbound.slot_id, None);
        assert!(unbound.running);
        assert_eq!(unbound.pid, Some(300));
    }

    #[test]
    fn merge_targets_stale_binding_shows_stopped_without_duplicate() {
        let slots = vec![slot("a", 1, "客服A")];
        let bindings = vec![binding("a", 100, 10)];
        let live: Vec<(u32, u64)> = vec![];
        let targets = merge_targets(
            r"C:\WeChat\WeChat.exe",
            None,
            None,
            "WeChat",
            &slots,
            &bindings,
            &live,
        );
        assert_eq!(targets.len(), 2);
        assert!(!targets[1].running);
        assert_eq!(targets[1].label, "客服A");
    }
}
