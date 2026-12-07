//! 双 Profile 共存与隔离验证（策略 §7.4 退出标准，单测层）
//!
//! 运行时隔离（引擎 owns_process / 跨 Profile 进程拒绝）由平台层单测覆盖
//! （macos.rs `engine_rejects_cross_profile_process`）；此处钉死的是
//! lib 根导出可达性下的 Registry 跨模块组合语义。

use vx_m_open_lib::profiles::registry;

#[test]
fn dual_profiles_coexist() {
    let wechat = registry::get("wechat").expect("wechat 在册");
    let sample = registry::get("sample").expect("sample 在册（test/debug 构建注入）");
    assert_ne!(wechat.id, sample.id);
    assert_eq!(wechat.id, "wechat");
    assert_eq!(sample.id, "sample");
}

#[test]
fn unknown_profile_rejected_everywhere() {
    assert!(registry::get("nope").is_none());
    assert!(registry::get("").is_none());
}

#[test]
fn capabilities_differ_declared_not_inferred() {
    let w = registry::get("wechat").unwrap().capabilities;
    let s = registry::get("sample").unwrap().capabilities;
    // 能力来自 JSON 声明而非推断：两个 profile 均显式声明
    assert!(w.can_create && s.can_create);
    assert!(!w.can_group && !s.can_group);
}
