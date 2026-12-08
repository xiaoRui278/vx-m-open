//! 平台抽象层。
//!
//! 结构为『引擎（engine）+ profile（参数）+ 平台策略实现（macos/windows）』：
//! `engine.rs` 持有内置 profile，按当前平台分派给策略实现；平台实现只含
//! 机制逻辑，所有应用专属参数（App 名、Bundle ID、互斥体片段、注册表键等）
//! 来自 `crate::profiles` 的声明。

use serde::{Deserialize, Serialize};

/// 进程身份：pid + 启动时间双键，与各平台 `ensure_managed_process` 同口径
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProcessIdentity {
    pub pid: u32,
    pub started_at: u64,
}

/// Windows 持久化实例槽位（关闭微信后仍保留）
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct InstanceSlot {
    pub id: String,
    /// 创建序号，从 1 递增；删除不复用、不重排
    pub number: u32,
    /// 空串 = 未命名，前端显示“实例 N”
    pub name: String,
    pub created_at: u64,
}

/// 槽位与运行进程的绑定（随配置落盘，工具重启后可对账）
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SlotBinding {
    pub slot_id: String,
    pub pid: u32,
    pub started_at: u64,
}

#[derive(Clone, Debug, Default)]
// 字段仅 Windows 目标读取；macOS 实现忽略，避免按目标编译时 dead_code 告警
#[allow(dead_code)]
pub struct SlotSnapshot {
    pub slots: Vec<InstanceSlot>,
    pub bindings: Vec<SlotBinding>,
}

#[cfg(target_os = "macos")]
pub mod macos;

/// ElectronPatch 策略的 macOS 专属实现（Mach-O 补丁 / 封堵更新器 / 逐层重签）
#[cfg(target_os = "macos")]
pub mod macos_patch;

#[cfg(target_os = "windows")]
pub mod windows;

pub mod engine;

/// 平台实现统一错误别名
pub type PlatformResult<T> = Result<T, String>;

/// 引擎入口即 provider：commands 层面向 `provider::*` 调用，不感知 profile 细节
pub use engine as provider;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WeChatInfo {
    pub installed: bool,
    pub path: Option<String>,
    pub version: Option<String>,
    pub bundle_id: Option<String>,
}

/// 一个可管理的目标：主程序或副本（含运行状态）
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LaunchTarget {
    /// .app 完整路径
    pub path: String,
    /// .app 目录名（如 WeChat.app）
    pub app_name: String,
    /// 展示名：主程序用备注名（无则用 profile 默认名，前端 i18n 映射），副本用目录名
    pub label: String,
    pub version: Option<String>,
    pub is_main: bool,
    pub running: bool,
    pub pid: Option<u32>,
    /// 进程启动时间（Unix 秒）
    pub started_at: Option<u64>,
    /// 副本版本落后于主程序（微信升级后）
    pub outdated: bool,
    /// 运行实例数（Windows 主程序多开时 > 1；macOS 恒为 0 或 1）
    pub instance_count: u32,
    /// 所属应用 profile（微信恒 "wechat"；UI 暂不展示，v1.3+ 供分组/路由）
    pub profile_id: String,
    /// Windows 持久化槽位 id；macOS / 主程序 / 未关联进程为 None
    pub slot_id: Option<String>,
    /// 槽位创建序号（自动命名“实例 N”用）；非槽位行 None
    pub slot_number: Option<u32>,
}
