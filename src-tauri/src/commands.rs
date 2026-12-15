//! Tauri IPC 命令层：只做参数转发，业务逻辑在 platform 内实现。
//!
//! 注意：Tauri v2 的同步 command 在主线程执行，耗时操作（克隆/签名/进程
//! 扫描等）必须用 `async fn` + `spawn_blocking`，否则会冻结整个窗口 UI。

use crate::config;
use crate::platform::{provider, LaunchTarget, WeChatInfo};
use crate::profiles;
use crate::remote::{self, GateAction, RemoteStatusSnapshot};
use serde::Serialize;
use tauri::async_runtime::spawn_blocking;
use tauri::{AppHandle, Emitter};

async fn run_blocking<T>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String>
where
    T: Send + 'static,
{
    match spawn_blocking(f).await {
        Ok(res) => res,
        Err(e) => Err(format!("任务执行失败：{e}")),
    }
}

/// Profile id 白名单校验：未知 id 直接拒绝（所有含 profile 语义命令的公共入口）；
/// 返回注册表中的 profile 引用，调用方需要元信息时无需二次查表
fn ensure_profile(profile_id: &str) -> Result<&'static profiles::AppProfile, String> {
    profiles::registry::get(profile_id).ok_or_else(|| format!("未知应用（{profile_id}）"))
}

#[tauri::command]
pub async fn detect_profile(profile_id: String) -> Result<WeChatInfo, String> {
    ensure_profile(&profile_id)?;
    run_blocking(move || provider::detect(&profile_id)).await
}

#[tauri::command]
pub async fn check_remote_status(app: AppHandle) -> Result<RemoteStatusSnapshot, String> {
    use tauri::Manager;
    let version = app.package_info().version.to_string();
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("获取配置目录失败：{e}"))?;
    let cache_file = dir.join("status-cache.json");
    Ok(remote::refresh_status(&version, &cache_file).await)
}

/// 单个 Profile 的启动目标列表（附 Profile 元信息，前端按 capabilities 渲染按钮）
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ProfileTargets {
    pub profile_id: String,
    pub profile_name_zh: String,
    pub profile_name_en: String,
    pub capabilities: crate::profiles::schema::Capabilities,
    pub targets: Vec<LaunchTarget>,
}

#[tauri::command]
pub async fn list_launch_targets(
    app: AppHandle,
    profile_id: String,
) -> Result<ProfileTargets, String> {
    let profile = ensure_profile(&profile_id)?;
    let alias = config::main_alias(&app, &profile_id).ok().flatten();
    let slots = config::slot_snapshot(&app, &profile_id)?;
    run_blocking(move || {
        let targets = provider::launch_targets(&profile_id, alias.as_deref(), &slots)?;
        Ok(ProfileTargets {
            profile_id: profile.id.clone(),
            profile_name_zh: profile.name.zh.clone(),
            profile_name_en: profile.name.en.clone(),
            capabilities: profile.capabilities,
            targets,
        })
    })
    .await
}

/// 应用切换器数据源：内置 profile 元信息 + 当前平台可用性。
/// ⚠️ Task 2 审查红线：profile 未声明当前平台时 available_on_current_platform=false，
/// 调用方（UI）显示不支持态；后端绝不回退 wechat。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSummary {
    pub profile_id: String,
    pub name_zh: String,
    pub name_en: String,
    pub capabilities: crate::profiles::schema::Capabilities,
    pub available_on_current_platform: bool,
}

/// 全部内置 profile 概要（顺序 = registry::all 的确定性顺序，wechat 恒首）。
/// 不做 sample 特判：release 构建无 sample 是 cfg 门控的编译期事实；
/// dev 构建下 sample 是否出现在列表由 UI 层决定。
#[tauri::command]
pub async fn list_profiles() -> Result<Vec<ProfileSummary>, String> {
    run_blocking(move || {
        let summaries = crate::profiles::registry::all()
            .into_iter()
            .map(|p| ProfileSummary {
                profile_id: p.id.clone(),
                name_zh: p.name.zh.clone(),
                name_en: p.name.en.clone(),
                capabilities: p.capabilities,
                // 可用性唯一口径 = 引擎 require 的同构判定
                available_on_current_platform: provider::supports_current_platform(p),
            })
            .collect::<Vec<_>>();
        Ok(summaries)
    })
    .await
}

#[tauri::command]
pub async fn launch_instance(
    app: AppHandle,
    profile_id: String,
    path: String,
    slot_id: Option<String>,
    name: Option<String>,
) -> Result<(), String> {
    ensure_profile(&profile_id)?;
    // 启动新窗口属新建类操作：broken/disabled 后端强制拒绝
    remote::gate(&profile_id, GateAction::Create)?;
    let config_profile_id = profile_id.clone();
    let identity = run_blocking(move || provider::launch(&profile_id, &path)).await?;
    let Some(identity) = identity else {
        return Ok(());
    };
    // 槽位写入按 profile 分区（存量数据已归属 wechat，见 config 模块注释）
    match slot_id {
        Some(slot_id) => config::bind_slot(
            &app,
            &config_profile_id,
            &slot_id,
            identity.pid,
            identity.started_at,
            name.as_deref(),
        )
        .map_err(|e| format!("实例已启动，但保存实例记录失败：{e}")),
        None => config::create_slot_with_binding(
            &app,
            &config_profile_id,
            name.as_deref().unwrap_or(""),
            identity.pid,
            identity.started_at,
        )
        .map(|_| ())
        .map_err(|e| format!("实例已启动，但保存实例记录失败：{e}")),
    }
}

#[tauri::command]
pub async fn activate_instance(
    profile_id: String,
    path: String,
    pid: Option<u32>,
    started_at: Option<u64>,
) -> Result<(), String> {
    ensure_profile(&profile_id)?;
    remote::gate(&profile_id, GateAction::Manage)?;
    run_blocking(move || provider::activate(&profile_id, &path, pid, started_at)).await
}

#[tauri::command]
pub async fn terminate_instance(
    profile_id: String,
    pid: u32,
    started_at: u64,
) -> Result<(), String> {
    ensure_profile(&profile_id)?;
    remote::gate(&profile_id, GateAction::Manage)?;
    run_blocking(move || provider::terminate(&profile_id, pid, started_at)).await
}

/// 副本数是否已达清单下发的实例上限。`max_instances` = 主程序 + 副本总数，
/// 副本数 ≥ max - 1 即达限；None = 未下发（不限）。纯函数便于单测。
fn copies_at_cap(existing_copies: usize, max_instances: Option<u32>) -> bool {
    match max_instances {
        None => false,
        Some(max) => existing_copies >= (max as usize).saturating_sub(1),
    }
}

#[tauri::command]
pub async fn generate_copy(app: AppHandle, profile_id: String, name: String) -> Result<(), String> {
    let profile = ensure_profile(&profile_id)?;
    remote::gate(&profile_id, GateAction::Create)?;
    let name_zh = profile.name.zh.clone();
    // 分步进度：克隆/改 Bundle ID/重签名 各完成一步即 emit，
    // 前端监听 copy-progress 事件逐步点亮步骤与推进进度条
    run_blocking(move || {
        // 实例数上限（manifest maxInstances 下发）：仅 ElectronPatch（飞书类副本模型）强制。
        // 微信 Clone 策略 / 未下发字段 → None 不限，行为零变化；判定放阻塞段内做
        // （launch_targets 是磁盘扫描），且 alias/slots 仅在需要检查时才读取
        let is_patch = profile.macos.as_ref().map(|m| m.multi_instance.strategy)
            == Some(profiles::strategy::MultiInstanceStrategy::ElectronPatch);
        if is_patch {
            if let Some(max) = remote::max_instances_for(&profile_id) {
                let alias = config::main_alias(&app, &profile_id).ok().flatten();
                let slots = config::slot_snapshot(&app, &profile_id)?;
                let existing = provider::launch_targets(&profile_id, alias.as_deref(), &slots)?
                    .iter()
                    .filter(|t| !t.is_main)
                    .count();
                if copies_at_cap(existing, Some(max)) {
                    return Err(format!(
                        "{} 最多支持 {} 个实例同时在线（主程序 + 副本），暂不支持更多",
                        name_zh, max
                    ));
                }
            }
        }
        provider::generate_with_progress(&profile_id, &name, &|step| {
            let _ = app.emit(
                "copy-progress",
                serde_json::json!({ "step": step, "name": name }),
            );
        })
    })
    .await
}

/// 顺序重建所有版本落后的副本，逐个 emit rebuild-all-progress
/// （payload: { done, total, label }），单个失败不中断整体。
#[tauri::command]
pub async fn rebuild_all(app: AppHandle, profile_id: String) -> Result<u32, String> {
    ensure_profile(&profile_id)?;
    remote::gate(&profile_id, GateAction::Manage)?;
    let alias = config::main_alias(&app, &profile_id).ok().flatten();
    let slots = config::slot_snapshot(&app, &profile_id)?;
    run_blocking(move || {
        let targets: Vec<LaunchTarget> =
            provider::launch_targets(&profile_id, alias.as_deref(), &slots)?;
        let outdated: Vec<LaunchTarget> = targets
            .into_iter()
            .filter(|t| !t.is_main && t.outdated && !t.running)
            .collect();
        let total = outdated.len() as u32;
        if total == 0 {
            return Ok(0);
        }
        let mut failures: Vec<String> = Vec::new();
        for (i, t) in outdated.iter().enumerate() {
            if let Err(e) = provider::rebuild(&profile_id, &t.path) {
                failures.push(format!("「{}」：{e}", t.label));
            }
            let _ = app.emit(
                "rebuild-all-progress",
                serde_json::json!({
                    "done": i + 1,
                    "total": total,
                    "label": t.label,
                }),
            );
        }
        if failures.is_empty() {
            Ok(total)
        } else {
            Err(format!(
                "{}/{} 个副本重建失败 —— {}",
                failures.len(),
                total,
                failures.join("；")
            ))
        }
    })
    .await
}

/// 外部链接白名单（精确匹配主机名）：官网、项目主页与赞助页
const ALLOWED_URL_HOSTS: &[&str] = &["github.com", "vxmo.cting.vip", "afdian.com"];

/// 严格解析并校验外部链接，返回规范化后的 URL 字符串
fn validate_external_url(raw: &str) -> Result<String, String> {
    let parsed = url::Url::parse(raw).map_err(|_| "URL 格式无效".to_string())?;
    if parsed.scheme() != "https" {
        return Err("仅允许打开 https 链接".into());
    }
    if parsed.username() != "" || parsed.password().is_some() {
        return Err("URL 不允许包含用户信息".into());
    }
    let host = parsed.host_str().ok_or("URL 缺少主机名")?;
    if !ALLOWED_URL_HOSTS.contains(&host) {
        return Err(format!("不允许打开该主机：{host}"));
    }
    Ok(parsed.to_string())
}

#[cfg(target_os = "macos")]
fn open_external_url(url: &str) -> Result<(), String> {
    let status = std::process::Command::new("/usr/bin/open")
        .arg(url)
        .status()
        .map_err(|e| format!("打开链接失败：{e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("打开链接失败".into())
    }
}

#[cfg(target_os = "windows")]
fn open_external_url(url: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    // ShellExecuteW 不经过 shell 解析，URL 中的元字符不会被当作命令执行
    let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let file: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    let ret = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if ret as isize > 32 {
        Ok(())
    } else {
        Err("打开链接失败".into())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn open_external_url(url: &str) -> Result<(), String> {
    let status = std::process::Command::new("xdg-open")
        .arg(url)
        .status()
        .map_err(|e| format!("打开链接失败：{e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("打开链接失败".into())
    }
}

/// 用系统默认浏览器打开外部链接（关于页 GitHub 地址 / 更新下载页）
#[tauri::command]
pub async fn open_url(url: String) -> Result<(), String> {
    run_blocking(move || {
        let target = validate_external_url(&url)?;
        open_external_url(&target)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::{copies_at_cap, validate_external_url};

    #[test]
    fn copies_at_cap_matrix() {
        // 未下发上限：永不拦截（微信 Clone 策略 / 无字段路径零行为变化）
        assert!(!copies_at_cap(0, None));
        assert!(!copies_at_cap(9, None));

        // max=2（飞书首发口径）：0 个副本未达限，1 个副本即达限
        assert!(!copies_at_cap(0, Some(2)));
        assert!(copies_at_cap(1, Some(2)));
        assert!(copies_at_cap(3, Some(2)));

        // max=1：仅主程序，任何副本创建都拒绝；max=0（清单侧已滤）saturating 兜底
        assert!(copies_at_cap(0, Some(1)));
        assert!(copies_at_cap(0, Some(0)));
    }

    #[test]
    fn accepts_whitelisted_https_urls() {
        assert!(validate_external_url("https://github.com/xiaoRui278/vx-m-open").is_ok());
        assert!(validate_external_url("https://vxmo.cting.vip/").is_ok());
        assert!(validate_external_url("https://afdian.com/a/vxm-open").is_ok());
    }

    #[test]
    fn rejects_non_https_and_untrusted_hosts() {
        assert!(validate_external_url("http://github.com/xiaoRui278/vx-m-open").is_err());
        assert!(validate_external_url("https://example.com/").is_err());
        assert!(validate_external_url("https://github.com.evil.com/").is_err());
        assert!(validate_external_url("javascript:alert(1)").is_err());
        assert!(validate_external_url("file:///etc/passwd").is_err());
    }

    #[test]
    fn rejects_userinfo_and_malformed_urls() {
        assert!(validate_external_url("https://user@github.com/xiaoRui278/vx-m-open").is_err());
        assert!(validate_external_url("not a url").is_err());
    }
}

#[tauri::command]
pub async fn rename_copy(profile_id: String, path: String, new_name: String) -> Result<(), String> {
    ensure_profile(&profile_id)?;
    remote::gate(&profile_id, GateAction::Manage)?;
    run_blocking(move || provider::rename(&profile_id, &path, &new_name)).await
}

#[tauri::command]
pub async fn delete_copy(profile_id: String, path: String) -> Result<(), String> {
    ensure_profile(&profile_id)?;
    remote::gate(&profile_id, GateAction::Manage)?;
    run_blocking(move || provider::delete(&profile_id, &path)).await
}

#[tauri::command]
pub async fn rebuild_copy(profile_id: String, path: String) -> Result<(), String> {
    ensure_profile(&profile_id)?;
    remote::gate(&profile_id, GateAction::Manage)?;
    run_blocking(move || provider::rebuild(&profile_id, &path)).await
}

#[tauri::command]
pub async fn set_main_alias(
    app: AppHandle,
    profile_id: String,
    name: String,
) -> Result<(), String> {
    ensure_profile(&profile_id)?;
    // 备注写入按 profile 分区（存量数据已归属 wechat，见 config 模块注释）
    run_blocking(move || config::set_main_alias(&app, &profile_id, &name)).await
}

#[tauri::command]
pub async fn rename_instance_slot(
    app: AppHandle,
    profile_id: String,
    slot_id: String,
    name: String,
) -> Result<(), String> {
    ensure_profile(&profile_id)?;
    // 槽位改名按 profile 分区：rename_slot_at 只在该 profile 的分区内查找，
    // 跨应用槽位报「实例槽位不存在」（归属校验见 config.rs delete/rename 注释）
    // 配置操作是短临界区，直接在当前 async 上下文执行，不进 spawn_blocking
    config::rename_slot(&app, &profile_id, &slot_id, &name)
}

#[tauri::command]
pub async fn delete_instance_slot(
    app: AppHandle,
    profile_id: String,
    slot_id: String,
) -> Result<(), String> {
    ensure_profile(&profile_id)?;
    let snapshot = config::slot_snapshot(&app, &profile_id)?;
    let config_profile_id = profile_id.clone();
    if let Some(binding) = snapshot.bindings.iter().find(|b| b.slot_id == slot_id) {
        let (pid, started_at) = (binding.pid, binding.started_at);
        let alive = run_blocking(move || {
            Ok::<bool, String>(provider::process_identity_alive(
                &profile_id,
                pid,
                started_at,
            ))
        })
        .await?;
        if alive {
            return Err("请先关闭该实例，再删除槽位".into());
        }
    }
    // 槽位删除按 profile 分区：delete_slot_at 校验槽位归属，
    // 跨应用槽位报「实例槽位不存在」（存量数据已归属 wechat，见 config 模块注释）
    config::delete_slot(&app, &config_profile_id, &slot_id)
}

#[tauri::command]
pub async fn adopt_instance(
    app: AppHandle,
    profile_id: String,
    pid: u32,
    started_at: u64,
) -> Result<(), String> {
    let profile = ensure_profile(&profile_id)?;
    let config_profile_id = profile_id.clone();
    let alive = run_blocking(move || {
        Ok::<bool, String>(provider::process_identity_alive(
            &profile_id,
            pid,
            started_at,
        ))
    })
    .await?;
    if !alive {
        // 本命令是多应用入口：报错按目标 profile 名走，不写死「微信」
        return Err(format!("进程已退出或不属于受管理的{}实例", profile.name.zh));
    }
    // 槽位写入按 profile 分区（存量数据已归属 wechat，见 config 模块注释）
    config::create_slot_with_binding(&app, &config_profile_id, "", pid, started_at).map(|_| ())
}
