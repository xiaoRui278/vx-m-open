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
    Vec::from([("wechat", WECHAT_JSON)])
        .into_iter()
        .chain(EXTRA_SOURCES.iter().copied())
        .collect()
}

/// 按 id 查询内置 profile；未知 id 返回 None（调用方必须显式报错，禁止静默回退微信）
pub fn get(profile_id: &str) -> Option<&'static AppProfile> {
    REGISTRY.get(profile_id)
}

/// 兼容入口：唯一内置 profile（release 构建恒为 wechat）。
/// v1.6 过渡期保留，v1.7 多 profile 后由调用方显式传 id 取代。
pub fn builtin() -> &'static AppProfile {
    get("wechat").expect("内置微信 profile 缺失（编程错误）")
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
