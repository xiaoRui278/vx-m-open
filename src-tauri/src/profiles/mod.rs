//! 应用 Profile：把「某应用如何被多开」的参数从平台实现里抽出来，
//! 形成『引擎（策略实现）+ profile（参数声明）』的结构。
//!
//! 内置 profile 由 profiles/builtin/*.json 经 include_str! 编译加载
//! （见 registry 模块：禁用字段扫描 → serde 反序列化 → validate）；
//! 不引入外部 profile 文件；远程清单、多应用注册表是 v1.3+/v2.0 的事。

use serde::{Deserialize, Serialize};

pub mod registry;
pub mod schema;
pub mod strategy;
mod validation;

pub(crate) use validation::validate;

use schema::{LocalizedText, MacOsPlatform, WindowsPlatform};

/// 一个可多开应用的完整参数声明
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppProfile {
    /// Schema 版本（当前恒 1，v2.0 开放外部 profile 时启用不兼容校验）
    pub schema_version: u32,
    /// Profile 唯一标识（如 "wechat"），LaunchTarget.profileId 使用
    pub id: String,
    pub name: LocalizedText,
    /// 前端能力开关（UI 按此渲染按钮，不再硬编码）
    pub capabilities: schema::Capabilities,
    /// 平台参数声明；某平台无实现时为 None
    pub macos: Option<MacOsPlatform>,
    pub windows: Option<WindowsPlatform>,
}

/// 内置 profile 注册表兼容入口：恒为微信（缺失属编程错误，显式 panic）。
/// v1.6 引擎已全面按 profileId 路由，生产调用方仅剩 macOS 升级恢复路径；
/// v1.7 多 profile 后由调用方显式传 id 取代。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn builtin() -> &'static AppProfile {
    registry::get("wechat").expect("内置微信 profile 缺失（编程错误）")
}
