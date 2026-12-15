//! 双 Profile 共存与隔离验证（策略 §7.4 退出标准，单测层）
//!
//! 运行时隔离（引擎 owns_process / 跨 Profile 进程拒绝）由平台层单测覆盖
//! （macos.rs `engine_rejects_cross_profile_process`）；此处钉死的是
//! lib 根导出可达性下的 Registry 跨模块组合语义。

use vx_m_open_lib::profiles::registry;

#[test]
fn dual_profiles_coexist() {
    let wechat = registry::get("wechat").expect("wechat 在册");
    let lark = registry::get("lark").expect("lark 在册（正式支持，全构建注入）");
    let sample = registry::get("sample").expect("sample 在册（test/debug 构建注入）");
    assert_eq!(wechat.id, "wechat");
    assert_eq!(lark.id, "lark");
    assert_eq!(sample.id, "sample");
    // 三者 id 互异（Registry 按 id 键控，冲突会在初始化 panic，此处显式钉死）
    assert_ne!(wechat.id, lark.id);
    assert_ne!(wechat.id, sample.id);
    assert_ne!(lark.id, sample.id);
    // lark windows 块为 PoC 测试声明（mutex 策略，真机验证用，非正式支持，
    // 见 registry.rs 溯源注释）；与 wechat（正式双平台）/sample 形成互补
    assert!(lark.windows.is_some(), "lark PoC 临时声明 Windows");
    assert!(lark.macos.is_some());
}

#[test]
fn unknown_profile_ids_rejected() {
    assert!(registry::get("nope").is_none(), "未知 id 必须返回 None");
    assert!(registry::get("").is_none(), "空 id 必须返回 None");
}

#[test]
fn capabilities_declared_not_inferred() {
    let w = registry::get("wechat").unwrap().capabilities;
    let l = registry::get("lark").unwrap().capabilities;
    let s = registry::get("sample").unwrap().capabilities;
    // 能力来自 JSON 声明而非推断：各 profile 均显式声明
    assert!(w.can_create, "wechat.can_create 应为声明值 true");
    assert!(l.can_create, "lark.can_create 应为声明值 true");
    assert!(s.can_create, "sample.can_create 应为声明值 true");
    assert!(!w.can_group, "wechat.can_group 应为声明值 false");
    assert!(!l.can_group, "lark.can_group 应为声明值 false");
    assert!(!s.can_group, "sample.can_group 应为声明值 false");
}
