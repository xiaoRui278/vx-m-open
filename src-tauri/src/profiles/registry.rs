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
    vec![("wechat", WECHAT_JSON)]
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
}
