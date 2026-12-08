//! ElectronPatch 策略的 macOS 专属实现：Mach-O 数据目录名补丁、
//! 更新器封堵、逐层 ad-hoc 重签。
//!
//! 与微信 clone 管线完全隔离（微信路径零改动）：本模块只被
//! `macos::generate_one` 的 ElectronPatch 分支调用，不触碰微信副本路径。
//!
//! 内存策略：Electron 应用的 framework 单文件可达 272MB（飞书 Electron
//! Framework 即如此），因此遍历时只读前 4 字节判 Mach-O 魔数，仅对魔数
//! 命中的文件才整读进内存做扫描替换，其余文件零成本跳过。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::PlatformResult;

/// Mach-O 魔数集合：按落盘字节形态覆盖 feedfacf / feedface / cafebabe /
/// cafebabf 四种真实形态（MH_MAGIC_64 / MH_MAGIC / fat-32 / fat-64）。
/// 头部魔数按目标端序落盘，LE/BE 各解释一次匹配即可；0xbebafeca 与
/// 0xcafebabe 的 LE 解释完全重复，不再单列。Java .class 碰撞 cafebabe
/// 属无害误判——字节替换仍需精确命中 from 模式才发生。
const MACHO_MAGICS: [u32; 4] = [0xfeedfacf, 0xfeedface, 0xcafebabe, 0xcafebabf];

/// 文件前 4 字节是否命中 Mach-O 魔数（小文件只读 4 字节，不整读）
fn is_macho(path: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    let mut magic = [0u8; 4];
    let mut read = 0usize;
    while read < 4 {
        match file.read(&mut magic[read..])? {
            0 => return Ok(false), // 文件不足 4 字节
            n => read += n,
        }
    }
    Ok(MACHO_MAGICS
        .iter()
        .any(|&m| u32::from_le_bytes(magic) == m || u32::from_be_bytes(magic) == m))
}

/// 递归收集 root 下所有 Mach-O 文件（魔数判定）。
/// 符号链接一律不跟随（避免环路与逃出副本目录）。
fn collect_macho_files(root: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let path = entry.path();
        if file_type.is_dir() {
            collect_macho_files(&path, out)?;
        } else if file_type.is_file() && is_macho(&path)? {
            out.push(path);
        }
    }
    Ok(())
}

/// 在单个文件中做等长字节替换，返回命中次数；无命中的文件不写回
fn patch_bytes(path: &Path, from: &[u8], to: &[u8]) -> std::io::Result<usize> {
    debug_assert_eq!(from.len(), to.len(), "数据目录补丁必须等长");
    if from.is_empty() {
        return Ok(0);
    }
    let mut data = fs::read(path)?;
    let mut hits = 0usize;
    let mut i = 0usize;
    // 朴素扫描：替换前后等长，原地覆写后跳过整段替换长度
    while i + from.len() <= data.len() {
        if &data[i..i + from.len()] == from {
            data[i..i + from.len()].copy_from_slice(to);
            i += from.len();
            hits += 1;
        } else {
            i += 1;
        }
    }
    if hits > 0 {
        // File::create 语义（truncate 不改 mode），可执行位保持不变
        fs::write(path, &data)?;
    }
    Ok(hits)
}

/// 对副本执行数据目录名补丁，返回（被修改的文件数, 命中总数）
pub fn patch_data_dir(app: &Path, from: &str, to: &str) -> PlatformResult<(usize, usize)> {
    // validate 在 registry 加载期统一保证等长，这里只是防御性兜底
    assert_eq!(from.len(), to.len(), "数据目录补丁必须等长");
    let contents = app.join("Contents");
    if !contents.is_dir() {
        return Err(format!("副本缺少 Contents 目录：{}", app.display()));
    }
    let mut machos = Vec::new();
    collect_macho_files(&contents, &mut machos).map_err(|e| format!("遍历副本文件失败：{e}"))?;
    let (from_b, to_b) = (from.as_bytes(), to.as_bytes());
    let mut files = 0usize;
    let mut hits = 0usize;
    for path in machos {
        let n = patch_bytes(&path, from_b, to_b)
            .map_err(|e| format!("补丁写入失败（{}）：{e}", path.display()))?;
        if n > 0 {
            files += 1;
        }
        hits += n;
    }
    Ok((files, hits))
}

/// 封堵更新器：对 profile 声明的相对路径去可执行位（chmod 0644）。
/// 路径不存在（某些版本不带此文件）→ 跳过，不算失败。返回封堵数。
pub fn block_updaters(app: &Path, updater_paths: &[String]) -> PlatformResult<usize> {
    use std::os::unix::fs::PermissionsExt;
    let mut blocked = 0usize;
    for rel in updater_paths {
        let target = app.join(rel);
        if !target.is_file() {
            continue;
        }
        let mut perms = fs::metadata(&target)
            .map_err(|e| format!("读取更新器权限失败（{rel}）：{e}"))?
            .permissions();
        perms.set_mode(0o644);
        fs::set_permissions(&target, perms).map_err(|e| format!("封堵更新器失败（{rel}）：{e}"))?;
        blocked += 1;
    }
    Ok(blocked)
}

/// 递归收集 dir 子树下的 bundle 目录（.app / .framework）
fn collect_bundles_dir(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let path = entry.path();
        let is_bundle = matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("app") | Some("framework")
        );
        if is_bundle {
            out.push(path.clone());
        }
        // bundle 内部还可能嵌套更深的 bundle（如 framework 里的 helper .app），继续递归
        collect_bundles_dir(&path, out);
    }
}

/// 收集嵌套 bundle（Contents/Frameworks 与 Contents/PlugIns 下的
/// .framework/.app，深度降序，同级按路径字典序保证确定性）
fn collect_nested_bundles(app: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for base in ["Contents/Frameworks", "Contents/PlugIns"] {
        let root = app.join(base);
        if root.is_dir() {
            collect_bundles_dir(&root, &mut out);
        }
    }
    // 深度降序 = 先签最深的 helper；同级按路径字典序
    out.sort_by(|a, b| {
        b.components()
            .count()
            .cmp(&a.components().count())
            .then_with(|| a.cmp(b))
    });
    out
}

/// 逐层 ad-hoc 重签：先签嵌套 bundle（深度降序），最后签外层。
/// 不用 --deep：--deep 的嵌套签名顺序不可控且会覆盖嵌套 bundle 的
/// 权限/entitlements，逐层显式签名是 Electron 应用重签的正确姿势。
pub fn sign_layered(app: &Path) -> PlatformResult<()> {
    // 走查注入：与 macos.rs sign_app 的 VXMO_WALKTHROUGH_FAIL_SIGN 同款语义
    //（环境变量存在时返回错误模拟签名失败），供走查测试覆盖 ElectronPatch 管线
    if std::env::var("VXMO_WALKTHROUGH_FAIL_SIGN").is_ok() {
        return Err("模拟签名失败（走查注入）".into());
    }
    for bundle in collect_nested_bundles(app) {
        codesign_no_deep(&bundle)?;
    }
    codesign_no_deep(app)
}

/// 逐层重签的 codesign 调用（--force + ad-hoc，无 --deep），错误风格与
/// macos.rs 的 codesign_adhoc 一致
fn codesign_no_deep(target: &Path) -> PlatformResult<()> {
    let out = Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", "-"])
        .arg(target)
        .output()
        .map_err(|e| format!("执行 codesign 失败：{e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "重签名失败（{}）：{}",
            target.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用临时目录（与 macos.rs tests 同款实现）
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .subsec_nanos();
            let path = std::env::temp_dir().join(format!(
                "vxmo-macospatch-{label}-{}-{nonce}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// 写文件（自动建父目录）
    fn write_file(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    /// 64 位 Mach-O 魔数的落盘字节（小端）
    fn macho_magic_bytes() -> [u8; 4] {
        0xfeedfacf_u32.to_le_bytes()
    }

    #[test]
    fn is_macho_accepts_fat32_be_bytes() {
        // fat-32 落盘原始字节 CA FE BA BE（大端），经 from_be_bytes 命中 0xcafebabe
        let temp = TempDir::new("macho-fat32");
        let bin = temp.path().join("bin");
        write_file(&bin, &[0xCA, 0xFE, 0xBA, 0xBE, 0x00, 0x01]);
        assert!(is_macho(&bin).unwrap());
    }

    #[test]
    fn is_macho_rejects_short_and_empty_files() {
        let temp = TempDir::new("macho-short");
        let two = temp.path().join("two");
        write_file(&two, &[0xCE, 0xFA]);
        let empty = temp.path().join("empty");
        write_file(&empty, b"");
        assert!(!is_macho(&two).unwrap());
        assert!(!is_macho(&empty).unwrap());
    }

    #[test]
    fn patch_replaces_all_hits_in_macho() {
        let temp = TempDir::new("patch-hits");
        let app = temp.path().join("Lark.app");
        // framework 内 Mach-O：3 处 LarkShell
        let fw_bin = app.join("Contents/Frameworks/X.framework/Versions/A/X");
        let fw_bytes = {
            let mut v = macho_magic_bytes().to_vec();
            v.extend_from_slice(b"LarkShellabcLarkShelldefLarkShell");
            v
        };
        write_file(&fw_bin, &fw_bytes);
        // 主可执行：1 处
        let main_bin = app.join("Contents/MacOS/Feishu");
        let main_bytes = {
            let mut v = macho_magic_bytes().to_vec();
            v.extend_from_slice(b"LarkShell");
            v
        };
        write_file(&main_bin, &main_bytes);
        // 纯文本（无魔数）：含 LarkShell 但必须不动
        let notes = app.join("Contents/Resources/notes.txt");
        let notes_bytes = b"see LarkShell docs".as_slice();
        write_file(&notes, notes_bytes);

        let (files, hits) = patch_data_dir(&app, "LarkShell", "LarkShe1l").expect("补丁应成功");
        assert_eq!((files, hits), (2, 4));

        let fw_after = fs::read(&fw_bin).unwrap();
        assert_eq!(fw_after, {
            let mut v = macho_magic_bytes().to_vec();
            v.extend_from_slice(b"LarkShe1labcLarkShe1ldefLarkShe1l");
            v
        });
        let main_after = fs::read(&main_bin).unwrap();
        assert_eq!(main_after, {
            let mut v = macho_magic_bytes().to_vec();
            v.extend_from_slice(b"LarkShe1l");
            v
        });
        assert_eq!(
            fs::read(&notes).unwrap(),
            notes_bytes,
            "非 Mach-O 文件必须字节级不变"
        );
    }

    #[test]
    fn patch_preserves_file_length() {
        let temp = TempDir::new("patch-len");
        let app = temp.path().join("Lark.app");
        let bin = app.join("Contents/MacOS/Feishu");
        let bytes = {
            let mut v = macho_magic_bytes().to_vec();
            v.extend_from_slice(b"LarkShell-LarkShell");
            v
        };
        write_file(&bin, &bytes);
        let len_before = fs::metadata(&bin).unwrap().len();

        patch_data_dir(&app, "LarkShell", "LarkShe1l").expect("补丁应成功");

        let len_after = fs::metadata(&bin).unwrap().len();
        assert_eq!(len_before, len_after);
    }

    #[test]
    fn block_updaters_removes_exec_bit() {
        use std::os::unix::fs::PermissionsExt;
        let temp = TempDir::new("block-updater");
        let app = temp.path().join("Lark.app");
        let updater = app.join("Contents/Frameworks/darwin_updater");
        write_file(&updater, b"#!/bin/sh\n");
        fs::set_permissions(&updater, fs::Permissions::from_mode(0o755)).unwrap();

        let blocked = block_updaters(&app, &["Contents/Frameworks/darwin_updater".to_string()])
            .expect("封堵应成功");
        assert_eq!(blocked, 1);
        let mode = fs::metadata(&updater).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644);

        // 不存在的路径：跳过不算失败
        let blocked = block_updaters(
            &app,
            &[
                "Contents/Frameworks/missing_updater".to_string(),
                "Contents/Frameworks/darwin_updater".to_string(),
            ],
        )
        .expect("缺失路径应跳过而非报错");
        assert_eq!(blocked, 1);
    }

    #[test]
    fn nested_bundles_sorted_deepest_first() {
        let temp = TempDir::new("nested-bundles");
        let app = temp.path().join("Lark.app");
        let fw_a = app.join("Contents/Frameworks/A.framework");
        let b_app = fw_a.join("Versions/A/Resources/B.app");
        let c_app = app.join("Contents/PlugIns/C.app");
        // 只建目录（collect_nested_bundles 只看目录结构）
        fs::create_dir_all(&b_app).unwrap();
        fs::create_dir_all(&c_app).unwrap();

        let bundles = collect_nested_bundles(&app);
        let names: Vec<String> = bundles
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        // 深度降序（B.app 最深）；A.framework 与 C.app 同层（4 层），
        // 按路径字典序 Frameworks < PlugIns → A.framework 在前。
        // 关键不变量：嵌套 helper 先于父 bundle 重签，外层最后签。
        assert_eq!(names, vec!["B.app", "A.framework", "C.app"]);
    }

    /// 走查注入：VXMO_WALKTHROUGH_FAIL_SIGN 存在时 sign_layered 直接报错，
    /// 与 macos.rs sign_app 的注入点同语义（供走查覆盖 ElectronPatch 签名失败路径）
    #[test]
    fn sign_layered_walkthrough_fail_sign() {
        use crate::platform::macos::tests::ENV_LOCK;
        // 与 macos.rs 的同名注入用例共享互斥锁：环境变量是进程级全局，禁止并发竞态
        let _env = ENV_LOCK.lock().unwrap();
        std::env::set_var("VXMO_WALKTHROUGH_FAIL_SIGN", "1");
        let temp = TempDir::new("walkthrough-fail-sign");
        let result = sign_layered(temp.path());
        std::env::remove_var("VXMO_WALKTHROUGH_FAIL_SIGN");
        assert_eq!(result.unwrap_err(), "模拟签名失败（走查注入）");
    }
}
