//! 引擎入口：按 profileId 查 Registry 路由到对应 profile 的平台实现。
//!
//! 对上（commands 层）暴露带 `profile_id` 首参的函数集；profile 中未声明
//! 当前平台时报错。涉及 pid 的操作（terminate/activate/process_identity_alive）
//! 先经 `owns_process` 校验进程归属，防止跨应用误操作。

use super::{LaunchTarget, PlatformResult, WeChatInfo};
use crate::profiles::AppProfile;

/// 平台策略接口：由 macos.rs / windows.rs 针对自己的 profile 结构实现
pub trait EnginePlatform {
    fn detect_app(&self) -> PlatformResult<WeChatInfo>;
    /// `default_label` 为主程序无备注时的展示名（profile 默认名，前端 i18n 映射）
    fn launch_targets(
        &self,
        main_alias: Option<&str>,
        default_label: &str,
        slots: &super::SlotSnapshot,
    ) -> PlatformResult<Vec<LaunchTarget>>;
    fn launch(&self, path: &str) -> PlatformResult<Option<super::ProcessIdentity>>;
    /// 进程身份是否仍存活（pid + 启动时间 + 受管 exe 口径）
    fn process_identity_alive(&self, pid: u32, started_at: u64) -> bool;
    /// 当前存活的受管微信进程身份（升级迁移用）
    fn live_identities(&self) -> Vec<super::ProcessIdentity>;
    /// pid 是否属于本 profile 管辖的进程；进程已退出或枚举失败一律返回
    /// false（拒绝操作比误放行安全）。
    /// 契约：判定来源必须是 profile 的平台声明参数，禁止硬编码应用名；
    /// 各平台口径选择理由随实现注释维护
    /// （Windows=exeNames：mutex 模型不产生副本；macOS=executableSuffix：
    /// copy 模型副本改名后 .app 名不再是 appNames 之一）
    fn owns_process(&self, pid: u32) -> bool;
    /// pid 是否仍在进程表中（不校验归属，仅存在性）；用于把
    /// 「进程已退出」的良性竞态与「跨应用进程」区分开
    fn process_exists(&self, pid: u32) -> bool;
    fn activate(&self, path: &str, pid: Option<u32>, started_at: Option<u64>)
        -> PlatformResult<()>;
    fn terminate(&self, pid: u32, started_at: u64) -> PlatformResult<()>;
    fn generate_with_progress(&self, name: &str, on_step: &dyn Fn(u32)) -> PlatformResult<()>;
    fn rename(&self, path: &str, new_name: &str) -> PlatformResult<()>;
    fn delete(&self, path: &str) -> PlatformResult<()>;
    fn rebuild(&self, path: &str) -> PlatformResult<()>;
}

/// 按 id 查内置 profile 注册表；未知 id 统一报错并回显请求的 id
fn resolve(profile_id: &str) -> Result<&'static AppProfile, String> {
    crate::profiles::registry::get(profile_id).ok_or_else(|| format!("未知应用（{profile_id}）"))
}

/// 取当前平台的 profile 声明；profile 未声明该平台时统一报错
/// （同时兜底非 macOS/Windows 平台，取代原 unsupported 占位模块）
#[cfg(target_os = "macos")]
fn require(p: &AppProfile) -> Result<&dyn EnginePlatform, String> {
    p.macos
        .as_ref()
        .map(|m| m as &dyn EnginePlatform)
        .ok_or_else(|| "profile 未声明 macOS 平台参数".into())
}

#[cfg(target_os = "windows")]
fn require(p: &AppProfile) -> Result<&dyn EnginePlatform, String> {
    p.windows
        .as_ref()
        .map(|w| w as &dyn EnginePlatform)
        .ok_or_else(|| "profile 未声明 Windows 平台参数".into())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn require(_p: &AppProfile) -> Result<&'static dyn EnginePlatform, String> {
    Err("当前平台尚未支持".into())
}

/// profile 是否声明当前平台（list_profiles 可用性判定的唯一口径，与 require 同
/// cfg 结构）；第三平台一律 false，杜绝把 wechat 误报成可用
#[cfg(target_os = "macos")]
pub fn supports_current_platform(p: &AppProfile) -> bool {
    p.macos.is_some()
}

#[cfg(target_os = "windows")]
pub fn supports_current_platform(p: &AppProfile) -> bool {
    p.windows.is_some()
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn supports_current_platform(_p: &AppProfile) -> bool {
    false
}

pub fn detect(profile_id: &str) -> PlatformResult<WeChatInfo> {
    let p = resolve(profile_id)?;
    require(p)?.detect_app()
}

pub fn launch_targets(
    profile_id: &str,
    main_alias: Option<&str>,
    slots: &super::SlotSnapshot,
) -> PlatformResult<Vec<LaunchTarget>> {
    let p = resolve(profile_id)?;
    let mut targets = require(p)?.launch_targets(main_alias, &p.name.en, slots)?;
    for t in &mut targets {
        t.profile_id = p.id.clone();
    }
    Ok(targets)
}

pub fn launch(profile_id: &str, path: &str) -> PlatformResult<Option<super::ProcessIdentity>> {
    let p = resolve(profile_id)?;
    require(p)?.launch(path)
}

pub fn process_identity_alive(profile_id: &str, pid: u32, started_at: u64) -> bool {
    resolve(profile_id)
        .and_then(|p| require(p))
        .map(|engine| engine.owns_process(pid) && engine.process_identity_alive(pid, started_at))
        .unwrap_or(false)
}

pub fn live_identities(profile_id: &str) -> Vec<super::ProcessIdentity> {
    resolve(profile_id)
        .and_then(|p| require(p))
        .map(|engine| engine.live_identities())
        .unwrap_or_default()
}

/// 进程归属门禁：pid 已退出属良性竞态（与平台层「进程已退出」文案一致），
/// 仅对「仍在运行但归属不符」的进程报跨应用告警
fn ensure_own_process(engine: &dyn EnginePlatform, pid: u32) -> Result<(), String> {
    if engine.owns_process(pid) {
        return Ok(());
    }
    if !engine.process_exists(pid) {
        return Err("进程身份校验失败：进程已退出".into());
    }
    Err("目标进程不属于该应用，已拒绝操作".into())
}

pub fn activate(
    profile_id: &str,
    path: &str,
    pid: Option<u32>,
    started_at: Option<u64>,
) -> PlatformResult<()> {
    let p = resolve(profile_id)?;
    let engine = require(p)?;
    // macOS activate 允许只带 path（无 pid 可验时放行）；带 pid 则必须归属本 profile
    if let Some(pid) = pid {
        ensure_own_process(engine, pid)?;
    }
    engine.activate(path, pid, started_at)
}

pub fn terminate(profile_id: &str, pid: u32, started_at: u64) -> PlatformResult<()> {
    let p = resolve(profile_id)?;
    let engine = require(p)?;
    ensure_own_process(engine, pid)?;
    engine.terminate(pid, started_at)
}

pub fn generate_with_progress(
    profile_id: &str,
    name: &str,
    on_step: &dyn Fn(u32),
) -> PlatformResult<()> {
    let p = resolve(profile_id)?;
    require(p)?.generate_with_progress(name, on_step)
}

pub fn rename(profile_id: &str, path: &str, new_name: &str) -> PlatformResult<()> {
    let p = resolve(profile_id)?;
    require(p)?.rename(path, new_name)
}

pub fn delete(profile_id: &str, path: &str) -> PlatformResult<()> {
    let p = resolve(profile_id)?;
    require(p)?.delete(path)
}

pub fn rebuild(profile_id: &str, path: &str) -> PlatformResult<()> {
    let p = resolve(profile_id)?;
    require(p)?.rebuild(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_rejects_unknown_profile_with_id_in_message() {
        let err = resolve("no-such-app").unwrap_err();
        assert!(err.contains("no-such-app"), "实际错误：{err}");
    }

    #[test]
    fn detect_unknown_profile_errors() {
        assert!(detect("no-such-app").is_err());
    }

    #[test]
    fn process_identity_alive_unknown_profile_is_false() {
        assert!(!process_identity_alive("no-such-app", 1, 1));
        assert!(live_identities("no-such-app").is_empty());
    }

    /// 正向路由：test/debug 构建下 sample 测试 Profile 已注册，
    /// 钉住「路由到非 wechat profile」的核心意图
    #[test]
    fn sample_profile_routes_in_test_build() {
        assert!(crate::profiles::registry::get("sample").is_some());
        assert_eq!(resolve("sample").unwrap().id, "sample");
    }
}
