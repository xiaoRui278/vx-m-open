//! Profile Registry：内置 JSON 加载 + 禁用字段扫描 + 查表。
//!
//! 声明式红线（策略 §6.1）：Profile 只能引用引擎已有策略，禁止携带
//! command / args / script / env / shell 等可执行内容——加载期扫描拒绝。
//!
//! 溯源注释（原 WECHAT 常量）：
//! - macOS 侧来自 platform/macos.rs 原 MAIN_APP_NAME / MAIN_BUNDLE_ID /
//!   MAIN_EXE_SUFFIX 常量与搜索目录、Bundle 编号规则（start 2 起）、
//!   SIGTERM 宽限轮询（2000ms / 150ms × 13）
//! - Windows 侧来自 platform/windows.rs 原 EXE_NAMES / REG_SUBKEYS /
//!   DEFAULT_DIRS / WECHAT_MUTEX_MARKS 常量与 WM_QUIT 宽限（2000ms）
//! - Windows terminate 的 poll 字段仅 SigtermThenKill 使用（WM_QUIT 宽限由
//!   WaitForSingleObject 单次等待实现），terminateProcess 置 0
//! - mutexMarks 第三条 App_Instance_Identity_Mutex 已覆盖前两条片段，
//!   单独列出是为了明确表达对 4.x 改名的兼容意图

use std::collections::HashMap;
use std::sync::LazyLock;

use super::AppProfile;

/// 内置微信 profile（编译期打进二进制，运行时解析校验）
const WECHAT_JSON: &str = include_str!("../../profiles/builtin/wechat.json");

/// 内置飞书 profile（正式支持的第二个应用，仅声明 macOS 平台）。
/// 溯源（本机取证 /Applications/Lark.app v131.0.6778.268 + feishu-clone 先例）：
/// - Bundle ID com.electron.lark，可执行名 Feishu，Developer ID XY6NLV7YTS + hardened runtime，无 App Sandbox
/// - 单实例锁 = Chromium ProcessSingleton，锚定硬编码数据目录名 LarkShell（13 个 Mach-O 文件 15 处），
///   不随 Bundle ID / --user-data-dir / HOME 迁移（本机三项实测均失败）
/// - ElectronPatch 管线：复制 → LarkShell 等长补丁 → 封堵 darwin_updater → 改 Bundle ID → 逐层 ad-hoc 重签
/// - 补丁目标名 LarkShe1l（数字 1，非笔误）
/// - updaterPaths 语义为「组件级路径后缀匹配」（JSON 无注释，语义在此溯源）：
///   真实更新器路径带版本号目录 `Versions/131.0.6778.268/Libraries/darwin_updater`
///   （v1.7.0 真机取证 /Applications/副本 2.app），随飞书版本变化——首发版
///   声明 `Contents/Frameworks/darwin_updater` 精确匹配必然落空，封堵静默
///   失效且更新器被正常重签恢复可执行性。改声明 `Libraries/darwin_updater`
///   后版本号无关；validation 强制声明项含路径分隔符，防误伤全树同名文件
///
/// **windows 块 = PoC 测试声明（非正式支持，v1.7.0 临时加入，结论回填后本块去留待定）**：
/// - 目的：让用户 Windows 真机验证「mutex 路径能否让飞书 Windows 独立第二实例」——这是唯一待回答的问题
/// - mutexMarks 取值依据：`close_wechat_mutex_inner`（windows.rs）对目标进程 Mutant 句柄名做
///   **大小写敏感的子串包含匹配**（`n.contains(mark)`），故取广谱大小写片段
///   `Feishu / Lark / lark / Singleton`——全部为**未实测猜测**；命中失败时引擎返回的
///   Mutant 名称样本即真实互斥体名，据此回填精确片段
/// - 注册表键 `Software\Lark Office` / `Software\Feishu`、installPathValue=InstallPath：未验证猜测
/// - `%LOCALAPPDATA%` 回退目录**引擎不展开环境变量**（`detect()` 直接把字符串交给
///   `find_exe`，windows.rs 无任何 env 展开逻辑），该条目恒探测落空，实际探测靠注册表与
///   Program Files 两条；保留是为了 PoC 期声明完整，正式化时需引擎侧加展开或改为具体路径
/// - 数据目录隔离机制在 Windows **完全未知**：Mac 侧 Chromium ProcessSingleton 锚定硬编码
///   数据目录名 LarkShell，Windows 是否同样锚定、双开是否共用同一数据目录引发锁冲突，
///   均待真机 PoC 回答
const LARK_JSON: &str = include_str!("../../profiles/builtin/lark.json");

/// 测试 Profile（仅 test/debug 构建注入；release 构建不存在，见 `EXTRA_SOURCES`）
#[cfg(any(test, debug_assertions))]
const SAMPLE_JSON: &str = include_str!("../../profiles/test/sample.json");

/// 内置 wechat 之外的附加 profile 源；release 构建为空表
#[cfg(any(test, debug_assertions))]
const EXTRA_SOURCES: &[(&str, &str)] = &[("sample", SAMPLE_JSON)];
#[cfg(not(any(test, debug_assertions)))]
const EXTRA_SOURCES: &[(&str, &str)] = &[];

/// JSON 对象键的禁用精确匹配集（trim + 小写后整键比对，不做子串匹配，防误伤）
const FORBIDDEN_KEYS: [&str; 5] = ["command", "args", "script", "env", "shell"];

fn scan_forbidden_keys(value: &serde_json::Value) -> Result<(), String> {
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                if FORBIDDEN_KEYS.contains(&k.trim().to_lowercase().as_str()) {
                    return Err(format!("禁用字段「{k}」：Profile 只能声明式引用引擎策略"));
                }
                scan_forbidden_keys(v)?;
            }
            Ok(())
        }
        serde_json::Value::Array(items) => {
            for v in items {
                scan_forbidden_keys(v)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// 单个 profile JSON 的完整加载管线：禁用字段扫描 → 反序列化 → Schema 校验
pub fn load_profile_json(json: &str) -> Result<AppProfile, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("Profile JSON 解析失败：{e}"))?;
    scan_forbidden_keys(&value)?;
    let profile: AppProfile =
        serde_json::from_value(value).map_err(|e| format!("Profile Schema 校验失败：{e}"))?;
    super::validate(&profile).map_err(|e| format!("Profile 参数校验失败：{e}"))?;
    Ok(profile)
}

static REGISTRY: LazyLock<HashMap<String, AppProfile>> = LazyLock::new(|| {
    let mut map = HashMap::new();
    for (name, json) in builtin_sources() {
        let p = load_profile_json(json)
            .unwrap_or_else(|e| panic!("内置 profile「{name}」非法（编程错误）：{e}"));
        let collided = map.insert(p.id.clone(), p);
        assert!(
            collided.is_none(),
            "内置 profile id 冲突：{}",
            collided.unwrap().id
        );
    }
    map
});

fn builtin_sources() -> Vec<(&'static str, &'static str)> {
    Vec::from([("wechat", WECHAT_JSON), ("lark", LARK_JSON)])
        .into_iter()
        .chain(EXTRA_SOURCES.iter().copied())
        .collect()
}

/// 按 id 查询内置 profile；未知 id 返回 None（调用方必须显式报错，禁止静默回退微信）
pub fn get(profile_id: &str) -> Option<&'static AppProfile> {
    REGISTRY.get(profile_id)
}

/// 全部内置 profile id（确定性顺序：wechat 恒首，其余字典序）。
/// HashMap 遍历序不稳定，UI 列表必须走此函数拿到稳定排序。
/// 排序键用布尔元组：false < true 保证 wechat 恒首，其余按 id 字典序。
pub fn all_ids() -> Vec<String> {
    let mut ids: Vec<String> = REGISTRY.keys().cloned().collect();
    ids.sort_by_key(|s| (s != "wechat", s.clone()));
    ids
}

/// 全部内置 profile（顺序同 all_ids：wechat 恒首，其余字典序）；
/// 供命令层直接取元信息，免去 id→get 回程
pub fn all() -> Vec<&'static AppProfile> {
    all_ids().iter().filter_map(|id| REGISTRY.get(id)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forbidden_key_rejected() {
        let bad = r#"{ "id": "x", "name": {"zh":"a","en":"b"}, "schemaVersion": 1,
            "capabilities": {"canCreate":false,"canDelete":false,"canRebuild":false,"canGroup":false},
            "command": "rm -rf /" }"#;
        let err = load_profile_json(bad).unwrap_err();
        assert!(err.contains("禁用字段"), "实际错误：{err}");
    }

    #[test]
    fn forbidden_key_case_insensitive_exact_match() {
        // 大小写变体命中；但含 "environment" 这类长词不命中（非子串匹配）
        let bad = r#"{ "id": "x", "name": {"zh":"a","en":"b"}, "schemaVersion": 1,
            "capabilities": {"canCreate":false,"canDelete":false,"canRebuild":false,"canGroup":false},
            "nested": { "ENV": "something" } }"#;
        assert!(load_profile_json(bad).unwrap_err().contains("ENV"));
        let ok_key = r#"{ "id": "x", "name": {"zh":"a","en":"b"}, "schemaVersion": 1,
            "capabilities": {"canCreate":false,"canDelete":false,"canRebuild":false,"canGroup":false},
            "environment": "fine" }"#;
        // environment 是禁用集外的键，只会被 deny_unknown_fields 拦（错误不含"禁用字段"）
        let err = load_profile_json(ok_key).unwrap_err();
        assert!(!err.contains("禁用字段"), "不应被禁用字段扫描拦下：{err}");
    }

    #[test]
    fn malformed_json_readable_error() {
        let err = load_profile_json("{ not json").unwrap_err();
        assert!(err.contains("解析失败"));
    }

    #[test]
    fn unknown_field_rejected() {
        let bad = r#"{ "id": "x", "name": {"zh":"a","en":"b"}, "schemaVersion": 1,
            "capabilities": {"canCreate":false,"canDelete":false,"canRebuild":false,"canGroup":false},
            "unknownField": 1 }"#;
        assert!(
            load_profile_json(bad).is_err(),
            "未知字段应被 serde deny_unknown_fields 拒绝"
        );
    }

    #[test]
    fn sample_profile_only_in_test_or_dev() {
        // test/debug 构建下 Registry 含 sample；release 构建只有 wechat
        // （sample 由 cfg(any(test, debug_assertions)) 门控）。
        // 本测试在 cargo test 下运行，此时 cfg(test) 成立，必须可见。
        assert!(get("sample").is_some(), "测试构建应包含 sample profile");
        assert!(get("wechat").is_some());
        assert!(get("nonexistent").is_none(), "未知 id 必须返回 None");
    }

    #[test]
    fn sample_validate_passes() {
        let p = get("sample").unwrap();
        super::super::validate(p).unwrap();
    }

    #[test]
    fn all_ids_deterministic_wechat_first() {
        // 顺序契约（UI 数据源 list_profiles 依赖）：wechat 恒首位，其余字典序。
        // HashMap 遍历序不稳定，此测试防排序被误删/改动。
        // test 构建下 Registry 含 wechat + lark + sample。
        let ids = all_ids();
        assert_eq!(ids.first().map(String::as_str), Some("wechat"));
        assert_eq!(ids, vec!["wechat", "lark", "sample"]);
    }

    #[test]
    fn lark_profile_in_all_builds() {
        let p = get("lark").expect("lark 在册");
        assert_eq!(p.id, "lark");
        // windows 块为 PoC 测试声明（mutex 策略，真机验证用，非正式支持——见上方溯源注释）
        let w = p.windows.as_ref().expect("lark PoC 临时声明 Windows");
        assert_eq!(
            w.multi_instance.strategy,
            crate::profiles::strategy::MultiInstanceStrategy::Mutex
        );
        assert!(p.macos.is_some());
    }

    #[test]
    fn lark_patch_params_match_source_of_truth() {
        let p = get("lark").unwrap();
        let mi = &p.macos.as_ref().unwrap().multi_instance;
        let patch = mi.data_dir_patch.as_ref().unwrap();
        assert_eq!(patch.from, "LarkShell");
        assert_eq!(patch.to.len(), patch.from.len());
        // 数字 1 是刻意选择（feishu-clone 先例），勿「修正」为可读写法——
        // 改值 = 改已建副本的数据目录名，会造成 rebuild 找不到旧目录
        assert_eq!(patch.to, "LarkShe1l");
        assert!(mi
            .updater_paths
            .iter()
            .any(|s| s.contains("darwin_updater")));
    }

    #[test]
    fn lark_json_serde_roundtrip_stable() {
        // default + skip_serializing_if 组合的往返一致性（Task 1 审查移交）
        let p = get("lark").unwrap();
        let s = serde_json::to_string(p).unwrap();
        let back: super::super::AppProfile = serde_json::from_str(&s).unwrap();
        assert_eq!(*p, back);
    }

    // ---- Task 3 审查移交的两个测试缺口 ----

    #[test]
    fn invalid_enum_value_rejected() {
        // 枚举值非法（launch: "bogus" 无此变体）→ serde 反序列化错误路径
        let bad = r#"{ "id": "x", "name": {"zh":"a","en":"b"}, "schemaVersion": 1,
            "capabilities": {"canCreate":false,"canDelete":false,"canRebuild":false,"canGroup":false},
            "macos": {
                "detect": {"strategy":"bundleScan","appNames":["A.app"],"bundleIdPrefix":"c.x",
                    "searchDirs":["/Applications"],"executableSuffix":"/Contents/MacOS/A",
                    "versionStrategy":"plistKey","versionKey":"V"},
                "multiInstance": {"strategy":"clone","copy":{"strategy":"apfsClone","fallback":"recursiveCopy"},
                    "bundleIdPattern":"c.x{n}","bundleIdStartAt":2,"displayNameKeys":["CFBundleName"],"sign":"adhoc"},
                "launch": "bogus",
                "activate": "openApp",
                "terminate": {"strategy":"sigtermThenKill","graceMs":2000,"pollIntervalMs":150,"maxPolls":13},
                "delete": "moveToTrash",
                "rebuild": "cloneReplace"
            } }"#;
        let err = load_profile_json(bad).unwrap_err();
        assert!(err.contains("Schema 校验失败"), "实际错误：{err}");
        // 锚定失败字段确为非法枚举值（serde unknown-variant 错误含变体名）
        assert!(err.contains("bogus"), "实际错误：{err}");
    }

    #[test]
    fn cross_validation_via_full_pipeline() {
        // 交叉校验（canDelete=true 但全平台 delete=unsupported）经 load_profile_json 全管线触发
        let bad = r#"{ "id": "x", "name": {"zh":"a","en":"b"}, "schemaVersion": 1,
            "capabilities": {"canCreate":false,"canDelete":true,"canRebuild":false,"canGroup":false},
            "windows": {
                "detect": {"strategy":"registryThenPaths","exeNames":["A.exe"],
                    "registryKeys":["Software\\A"],"installPathValue":"InstallPath",
                    "fallbackDirs":["C:\\A"],"versionStrategy":"fileVersion"},
                "multiInstance": {"strategy":"mutex","mutexMarks":["m"]},
                "launch": "suspendedThenCloseMutex",
                "activate": "focusWindowByPid",
                "terminate": {"strategy":"terminateProcess","graceMs":2000,"pollIntervalMs":0,"maxPolls":0},
                "delete": "unsupported",
                "rebuild": "unsupported"
            } }"#;
        let err = load_profile_json(bad).unwrap_err();
        assert!(
            err.contains("canDelete"),
            "交叉校验应经全管线触发并报 canDelete：{err}"
        );
    }
}
