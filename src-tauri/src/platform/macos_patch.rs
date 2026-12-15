//! ElectronPatch 策略的 macOS 专属实现：Mach-O 数据目录名补丁、
//! 更新器封堵、逐层 ad-hoc 重签。
//!
//! 与微信 clone 管线完全隔离（微信路径零改动）：本模块只被
//! `macos::generate_one` 的 ElectronPatch 分支调用，不触碰微信副本路径。
//!
//! 内存策略：Electron 应用的 framework 单文件可达 272MB（飞书 Electron
//! Framework 即如此），因此遍历时只读前 4 字节判 Mach-O 魔数，仅对魔数
//! 命中的文件才整读进内存做扫描替换，其余文件零成本跳过。
//!
//! 签名策略：统一「签名对象」模型——嵌套 bundle 与 bundle 外的松散
//! Mach-O（如飞书 Lark Framework/Versions/*/Libraries/*.dylib，不在任何
//! 嵌套 bundle 内，漏签则运行时加载即 SIGKILL Code Signature Invalid）
//! 合并按路径深度降序逐个 ad-hoc 签名，最后签外层 app。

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

/// 递归收集 root 下所有普通文件（不跟随符号链接，避免环路与逃出副本目录）。
fn collect_regular_files(root: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let path = entry.path();
        if file_type.is_dir() {
            collect_regular_files(&path, out)?;
        } else if file_type.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

/// 递归收集 root 下所有 Mach-O 文件（魔数判定）。
fn collect_macho_files(root: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let mut files = Vec::new();
    collect_regular_files(root, &mut files)?;
    for path in files {
        if is_macho(&path)? {
            out.push(path);
        }
    }
    Ok(())
}

/// 更新器声明的组件级后缀匹配：相对路径以任一声明项结尾即命中。
///
/// 必须按整组件比较而非裸字符串 ends_with（"Libraries/darwin_updater"
/// 不应误命中 darwin_updater2）。取证事实（v1.7.0 飞书真机）：真实路径
/// 带版本号目录 `Versions/<版本>/Libraries/darwin_updater`，随飞书版本
/// 变化——精确相对路径声明必然落空（首发版因此静默漏封堵），后缀匹配
/// 使版本号无关。Path::ends_with 即组件级语义，直接复用标准库保证正确性。
fn is_blocked_updater(rel: &Path, updater_paths: &[String]) -> bool {
    updater_paths.iter().any(|decl| rel.ends_with(decl))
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

/// 封堵更新器：递归走 Contents 全树，对相对路径命中任一声明项
/// （`is_blocked_updater` 组件级后缀匹配）的文件去可执行位（chmod 0644）。
/// 版本号目录无关（真实路径 `Versions/<版本>/Libraries/darwin_updater`）。
/// 无命中（某些版本/应用不带此文件）→ 返回 0，不算失败。返回封堵数。
pub fn block_updaters(app: &Path, updater_paths: &[String]) -> PlatformResult<usize> {
    use std::os::unix::fs::PermissionsExt;
    let mut all_files = Vec::new();
    collect_regular_files(&app.join("Contents"), &mut all_files)
        .map_err(|e| format!("遍历副本文件失败：{e}"))?;
    let mut matched: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    for path in all_files {
        // 非副本内文件（不可能，防御性）：跳过不匹配
        if let Ok(rel) = path.strip_prefix(app) {
            if is_blocked_updater(rel, updater_paths) {
                matched.insert(path);
            }
        }
    }
    let mut blocked = 0usize;
    for target in &matched {
        let mut perms = fs::metadata(target)
            .map_err(|e| format!("读取更新器权限失败（{}）：{e}", target.display()))?
            .permissions();
        perms.set_mode(0o644);
        fs::set_permissions(target, perms)
            .map_err(|e| format!("封堵更新器失败（{}）：{e}", target.display()))?;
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

/// 主可执行路径捷径推导（避免引入 plist 解析依赖）：
/// - `.app`：`<bundle>/Contents/MacOS/<bundle 名去 .app>`（Electron 及主流
///   应用约定，主可执行名 = bundle 名）
/// - `.framework`：`<bundle>/Versions/<真实版本目录>/<framework 名去
///   .framework>`，跳过 Current 符号链接用真实版本目录；多版本目录命中
///   则全部返回（旧版本目录的可执行不再被加载，排除无害）
///
/// 推导出的路径不存在（命名不符合约定）→ 返回空，保守起见不排除该
/// bundle 的任何 Mach-O：多签一次无害，漏签 = 运行时 Invalid Page。
fn bundle_main_execs(bundle: &Path) -> Vec<PathBuf> {
    let Some(ext) = bundle.extension().and_then(|e| e.to_str()) else {
        return Vec::new();
    };
    let Some(stem) = bundle.file_stem().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    match ext {
        "app" => {
            let exec = bundle.join("Contents/MacOS").join(stem);
            if exec.is_file() {
                vec![exec]
            } else {
                Vec::new()
            }
        }
        "framework" => {
            let mut found = Vec::new();
            let Ok(entries) = fs::read_dir(bundle.join("Versions")) else {
                return found;
            };
            for entry in entries.flatten() {
                // DirEntry::file_type 不跟随符号链接：Current 被正确跳过
                let Ok(ft) = entry.file_type() else { continue };
                if ft.is_symlink() || !ft.is_dir() {
                    continue;
                }
                let candidate = entry.path().join(stem);
                if candidate.is_file() {
                    found.push(candidate);
                }
            }
            found
        }
        _ => Vec::new(),
    }
}

/// 统一「签名对象」收集：嵌套 bundle + 松散 Mach-O 混合，按路径组件
/// 深度降序（同级字典序）排列。松散 Mach-O = Contents 全树魔数命中的
/// 文件（不在任何嵌套 bundle 的签名覆盖内，如飞书 Lark Framework 的
/// Libraries/*.dylib），排除两类：
/// ① 各 bundle 的主可执行文件（含外层 app）——bundle 签名时覆盖；
/// ② 已被 block_updaters 封堵的更新器——不再运行，无需签名。
/// 关键不变量：bundle 内的松散 dylib 必须先于该 bundle 签名——深度
/// 降序天然满足（dylib 比其所在 bundle 深）；外层 app 由 sign_layered
/// 最后单独签，不进清单。
fn collect_sign_targets(app: &Path, updater_paths: &[String]) -> std::io::Result<Vec<PathBuf>> {
    let bundles = collect_nested_bundles(app);

    // 排除集：主可执行捷径命中（嵌套 bundle + 外层 app）；已封堵 updater
    // 与 block_updaters 同口径（is_blocked_updater 组件级后缀匹配，版本号
    // 目录无关——排除掉才不会被重签恢复可执行性）
    let mut excluded: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    let mut exec_sources: Vec<&Path> = bundles.iter().map(|p| p.as_path()).collect();
    exec_sources.push(app);
    for bundle in &exec_sources {
        for exec in bundle_main_execs(bundle) {
            excluded.insert(exec);
        }
    }

    let mut targets: Vec<PathBuf> = Vec::new();
    collect_macho_files(&app.join("Contents"), &mut targets)?;
    targets.retain(|p| {
        if excluded.contains(p) {
            return false;
        }
        // strip_prefix 失败（防御性，不可能）：保守保留进签名清单
        p.strip_prefix(app)
            .map_or(true, |rel| !is_blocked_updater(rel, updater_paths))
    });
    targets.extend(bundles);
    // 深度降序 = 先签最深的对象；同级按路径字典序保证确定性
    targets.sort_by(|a, b| {
        b.components()
            .count()
            .cmp(&a.components().count())
            .then_with(|| a.cmp(b))
    });
    Ok(targets)
}

/// 逐层 ad-hoc 重签：先签所有松散 Mach-O 与嵌套 bundle（统一签名对象，
/// 深度降序），最后签外层。不用 --deep：--deep 的嵌套签名顺序不可控且
/// 会覆盖嵌套 bundle 的权限/entitlements，逐层显式签名是 Electron 应用
/// 重签的正确姿势。
pub fn sign_layered(app: &Path, updater_paths: &[String]) -> PlatformResult<()> {
    // 走查注入：与 macos.rs sign_app 的 VXMO_WALKTHROUGH_FAIL_SIGN 同款语义
    //（环境变量存在时返回错误模拟签名失败），供走查测试覆盖 ElectronPatch 管线
    if std::env::var("VXMO_WALKTHROUGH_FAIL_SIGN").is_ok() {
        return Err("模拟签名失败（走查注入）".into());
    }
    for target in
        collect_sign_targets(app, updater_paths).map_err(|e| format!("遍历副本文件失败：{e}"))?
    {
        codesign_no_deep(&target)?;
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

        // 声明项为路径后缀口径（含分隔符），组件级匹配命中
        let blocked =
            block_updaters(&app, &["Frameworks/darwin_updater".to_string()]).expect("封堵应成功");
        assert_eq!(blocked, 1);
        let mode = fs::metadata(&updater).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644);

        // 不存在（无任何文件命中声明项）：跳过不算失败
        let blocked = block_updaters(
            &app,
            &[
                "Contents/Frameworks/missing_updater".to_string(),
                "Frameworks/darwin_updater".to_string(),
            ],
        )
        .expect("缺失路径应跳过而非报错");
        assert_eq!(blocked, 1);
    }

    /// v1.7.0 飞书真机取证：真实更新器路径带版本号目录
    /// Versions/<版本>/Libraries/darwin_updater（随飞书版本变化），
    /// 精确相对路径声明必然落空 → 静默漏封堵。后缀匹配使版本号无关。
    #[test]
    fn block_updaters_suffix_matches_versioned_path() {
        use std::os::unix::fs::PermissionsExt;
        let temp = TempDir::new("block-updater-versioned");
        let app = temp.path().join("Lark.app");
        let updater = app.join(
            "Contents/Frameworks/F.framework/Versions/131.0.6778.268/Libraries/darwin_updater",
        );
        write_file(&updater, b"#!/bin/sh\n");
        fs::set_permissions(&updater, fs::Permissions::from_mode(0o755)).unwrap();

        let blocked =
            block_updaters(&app, &["Libraries/darwin_updater".to_string()]).expect("封堵应成功");
        assert_eq!(blocked, 1, "版本号目录下的 updater 必须被后缀匹配命中");
        let mode = fs::metadata(&updater).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644);
    }

    /// 组件级匹配：裸字符串 ends_with 会误命中 darwin_updater2 这类同名
    /// 前缀文件，必须按整组件比较。
    #[test]
    fn block_updaters_does_not_match_same_prefix_different_name() {
        use std::os::unix::fs::PermissionsExt;
        let temp = TempDir::new("block-updater-prefix");
        let app = temp.path().join("Lark.app");
        let updater =
            app.join("Contents/Frameworks/F.framework/Versions/1/Libraries/darwin_updater2");
        write_file(&updater, b"#!/bin/sh\n");
        fs::set_permissions(&updater, fs::Permissions::from_mode(0o755)).unwrap();

        let blocked =
            block_updaters(&app, &["Libraries/darwin_updater".to_string()]).expect("遍历应成功");
        assert_eq!(blocked, 0, "组件不整等（darwin_updater2）不得命中");
        let mode = fs::metadata(&updater).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755, "未命中文件的权限必须原样保留");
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

    /// 统一签名对象：bundle 内松散 dylib（如飞书 Lark Framework 的
    /// Libraries/*.dylib）必须进签名清单且先于其所在 bundle——否则补丁后
    /// 无签名，运行时加载即 Invalid Page 崩溃（v1.7.0 飞书真机实测）。
    #[test]
    fn sign_targets_include_loose_dylibs_deepest_first() {
        let temp = TempDir::new("sign-targets");
        let app = temp.path().join("Lark.app");
        let fw_a = app.join("Contents/Frameworks/A.framework");
        let b_app = fw_a.join("Versions/A/Resources/B.app");
        let libx = fw_a.join("Versions/A/Libraries/libx.dylib");
        let c_app = app.join("Contents/PlugIns/C.app");
        fs::create_dir_all(&b_app).unwrap();
        fs::create_dir_all(&c_app).unwrap();
        write_file(&libx, &macho_magic_bytes());

        let targets = collect_sign_targets(&app, &[]).expect("收集签名对象应成功");
        let names: Vec<String> = targets
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        let pos_lib = names
            .iter()
            .position(|n| n == "libx.dylib")
            .expect("松散 dylib 必须在签名清单中");
        let pos_b = names.iter().position(|n| n == "B.app").unwrap();
        let pos_a = names.iter().position(|n| n == "A.framework").unwrap();
        let pos_c = names.iter().position(|n| n == "C.app").unwrap();
        // 关键不变量：libx.dylib 与 B.app（等深内层）先于 A.framework
        assert!(pos_lib < pos_a);
        assert!(pos_b < pos_a);
        // libx.dylib 与 B.app 等深，同级按路径字典序：Libraries < Resources
        assert!(pos_lib < pos_b);
        // A.framework 与 C.app 同层，Frameworks < PlugIns
        assert!(pos_a < pos_c);
    }

    /// 主可执行排除：符合命名约定的 app/framework 主可执行由 bundle 签名
    /// 覆盖，不得重复出现在松散清单；已封堵的 updater 无需签名。
    #[test]
    fn sign_targets_exclude_main_execs_and_blocked_updaters() {
        let temp = TempDir::new("sign-exclude");
        let app = temp.path().join("Lark.app");
        // 外层主可执行（Electron 约定：Contents/MacOS/<bundle 名>）
        write_file(&app.join("Contents/MacOS/Lark"), &macho_magic_bytes());
        // helper app 主可执行（约定命名）
        write_file(
            &app.join("Contents/Frameworks/Helper.app/Contents/MacOS/Helper"),
            &macho_magic_bytes(),
        );
        // framework 主可执行（真实版本目录，非 Current 符号链接）
        write_file(
            &app.join("Contents/Frameworks/F.framework/Versions/A/F"),
            &macho_magic_bytes(),
        );
        // framework 内松散 dylib：必须在清单中
        write_file(
            &app.join("Contents/Frameworks/F.framework/Versions/A/Libraries/libbackend.dylib"),
            &macho_magic_bytes(),
        );
        // 已封堵的 updater：必须排除
        write_file(
            &app.join("Contents/Frameworks/darwin_updater"),
            &macho_magic_bytes(),
        );

        let targets = collect_sign_targets(&app, &["Frameworks/darwin_updater".to_string()])
            .expect("收集签名对象应成功");
        let names: Vec<String> = targets
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(!names.contains(&"Lark".to_string()), "外层主可执行应被排除");
        assert!(
            !names.contains(&"Helper".to_string()),
            "helper 主可执行应被排除"
        );
        assert!(
            !names.contains(&"F".to_string()),
            "framework 主可执行应被排除"
        );
        assert!(
            !names.contains(&"darwin_updater".to_string()),
            "已封堵 updater 应被排除"
        );
        assert!(
            names.contains(&"libbackend.dylib".to_string()),
            "framework 内松散 dylib 必须在清单中"
        );
    }

    /// 连带影响面：签名排除集与封堵同口径——版本号路径下的更新器不进
    /// 签名清单（否则签名恢复可执行性，更新器运行后覆盖补丁文件使双开
    /// 静默失效）。
    #[test]
    fn sign_targets_exclude_blocked_updater_suffix() {
        let temp = TempDir::new("sign-exclude-suffix");
        let app = temp.path().join("Lark.app");
        // 版本号目录下的真实更新器路径（v1.7.0 飞书真机取证形态）
        let updater = app.join(
            "Contents/Frameworks/F.framework/Versions/131.0.6778.268/Libraries/darwin_updater",
        );
        write_file(&updater, &macho_magic_bytes());

        let targets = collect_sign_targets(&app, &["Libraries/darwin_updater".to_string()])
            .expect("收集签名对象应成功");
        assert!(
            !targets.contains(&updater),
            "后缀命中的更新器必须被排除出签名清单：{:?}",
            targets
        );
    }

    /// 保守回退：主可执行命名不符合约定（捷径未命中）→ 不排除该 bundle
    /// 的任何 Mach-O，宁可多签一次也不漏签（漏签 = 运行时崩溃）。
    #[test]
    fn sign_targets_conservative_when_exec_convention_misses() {
        let temp = TempDir::new("sign-conservative");
        let app = temp.path().join("Lark.app");
        // 主可执行叫 Feishu 而非 bundle 名 Lark → 捷径推导路径不存在
        write_file(&app.join("Contents/MacOS/Feishu"), &macho_magic_bytes());

        let targets = collect_sign_targets(&app, &[]).expect("收集签名对象应成功");
        let names: Vec<String> = targets
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.contains(&"Feishu".to_string()),
            "捷径未命中时主可执行应保守进入松散清单"
        );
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
        let result = sign_layered(temp.path(), &[]);
        std::env::remove_var("VXMO_WALKTHROUGH_FAIL_SIGN");
        assert_eq!(result.unwrap_err(), "模拟签名失败（走查注入）");
    }
}
