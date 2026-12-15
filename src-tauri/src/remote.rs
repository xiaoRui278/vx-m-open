//! 远程兼容清单：验签、严格解析、落盘缓存、门控。
//! 公钥内嵌 = 轮换必须发新版（见 docs/KEY_MANAGEMENT.md）。

use std::path::Path;

use minisign_verify::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// 用给定 minisign 公钥验签清单字节；签名文本为 minisign 文件格式
pub fn verify_manifest(
    pubkey_b64: &str,
    manifest_bytes: &[u8],
    signature_text: &str,
) -> Result<(), String> {
    let key =
        PublicKey::from_base64(pubkey_b64.trim()).map_err(|e| format!("公钥解析失败：{e}"))?;
    let sig = Signature::decode(signature_text).map_err(|e| format!("签名解析失败：{e}"))?;
    key.verify(manifest_bytes, &sig, false)
        .map_err(|e| format!("清单验签失败：{e}"))
}

/// 严格三段数字 SemVer 比较；任何非数字/缺段 → None（不可比较）
pub fn strict_semver_cmp(a: &str, b: &str) -> Option<Ordering> {
    let parse = |s: &str| -> Option<(u64, u64, u64)> {
        let parts: Vec<&str> = s.split('.').collect();
        if parts.len() != 3 {
            return None;
        }
        Some((
            parts[0].parse::<u64>().ok()?,
            parts[1].parse::<u64>().ok()?,
            parts[2].parse::<u64>().ok()?,
        ))
    };
    let (a, b) = (parse(a)?, parse(b)?);
    Some(a.cmp(&b))
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalizedMessage {
    pub zh: String,
    pub en: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RemoteStatus {
    Ok,
    Degraded,
    Broken,
    Disabled,
}

impl RemoteStatus {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "ok" => RemoteStatus::Ok,
            "degraded" => RemoteStatus::Degraded,
            "broken" => RemoteStatus::Broken,
            "disabled" => RemoteStatus::Disabled,
            _ => return None,
        })
    }
}

/// 按平台的实例数上限（maxInstances 对象形态的值，微信下发 `{"windows": 4}`）。
/// 键缺省 = 该平台不限；未知键在解析层直接忽略（不会出现在反序列化结果里）
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct PerPlatformCaps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub macos: Option<u32>,
}

/// 清单下发的实例数上限（maxInstances 两种形态归一化）：
/// 数字 → Uniform（统一上限，lark 现状语义）；对象 → PerPlatform（按平台上限）。
/// serde untagged 同时兼容旧缓存文件（数字）与新对象形态
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(untagged)]
pub enum InstanceCap {
    /// 统一上限：所有平台同一数值
    Uniform(u32),
    /// 按平台上限：键缺省 = 该平台不限
    PerPlatform(PerPlatformCaps),
}

impl InstanceCap {
    /// 指定平台（true = Windows / false = 非 Windows）的实例上限；未限制 = None
    pub fn for_platform(&self, windows: bool) -> Option<u32> {
        match self {
            InstanceCap::Uniform(n) => Some(*n),
            InstanceCap::PerPlatform(p) => {
                if windows {
                    p.windows
                } else {
                    p.macos
                }
            }
        }
    }

    /// 当前编译目标平台的实例上限。客户端只在当前平台执行操作，
    /// 平台口径与 supports_current_platform 同源（cfg!(target_os)）
    pub fn for_current_platform(&self) -> Option<u32> {
        self.for_platform(cfg!(target_os = "windows"))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProfileRemoteStatus {
    pub status: RemoteStatus,
    pub message: Option<LocalizedMessage>,
    /// 清单下发的实例数上限，两种形态（手工解析，schemaVersion 保持 2）：
    /// 数字 = 统一上限（lark）；对象 = 按平台上限（微信 `{"windows": 4}`，macOS 键缺省 = 不限）。
    /// 缺失/其他类型/数字坏值/对象全坏 → None（不限）；
    /// `default` 兼容旧缓存文件（该字段缺失），`skip_serializing_if` 保持
    /// 未下发时缓存与快照输出与 v1.7 前完全一致（微信路径零变化）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_instances: Option<InstanceCap>,
}

const SUPPORTED_SCHEMA_VERSION: u64 = 2;

/// 严格解析 schemaVersion 2 清单；任何结构性不合法 → None（整体拒绝）
pub fn parse_manifest(
    raw: &serde_json::Value,
) -> Option<std::collections::HashMap<String, ProfileRemoteStatus>> {
    let obj = raw.as_object()?;
    if obj.get("schemaVersion")?.as_u64()? != SUPPORTED_SCHEMA_VERSION {
        return None;
    }
    // generatedAt 必须是合法 RFC3339（过期判定在缓存层做，这里只保证可解析）
    let generated_at = obj.get("generatedAt")?.as_str()?;
    parse_rfc3339_secs(generated_at)?;
    let profiles = obj.get("profiles")?.as_object()?;
    let mut out = std::collections::HashMap::new();
    for (id, entry) in profiles {
        // 条目级不合法（未知 status / 坏 message / 坏 minAppVersion）只丢弃该条，
        // 不影响其他条目；结构性不合法（schemaVersion/generatedAt/profiles）才整体拒绝
        let Some(entry) = entry.as_object() else {
            continue;
        };
        let Some(status) = entry
            .get("status")
            .and_then(|v| v.as_str())
            .and_then(RemoteStatus::parse)
        else {
            continue;
        };
        let message = entry.get("message").and_then(|m| {
            let m = m.as_object()?;
            let zh = m.get("zh")?.as_str()?;
            let en = m.get("en")?.as_str()?;
            Some(LocalizedMessage {
                zh: zh.to_string(),
                en: en.to_string(),
            })
        });
        // minAppVersion 仅接受严格三段数字格式；其他值视为条目无效，丢弃
        let min_app = entry
            .get("minAppVersion")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if !min_app.is_empty() && strict_semver_cmp(min_app, "0.0.0").is_none() {
            continue;
        }
        // maxInstances：可选下发的实例数上限，两形态（语义见 ProfileRemoteStatus 注释）。
        // 数字 ≥ 1 → Uniform；对象 → 逐平台键取 u64（≥1 过滤、未知键忽略）；
        // 缺失/其他类型/数字坏值/对象全坏 → None（不限），条目仍有效
        let max_instances = entry.get("maxInstances").and_then(parse_instance_cap);
        out.insert(
            id.clone(),
            ProfileRemoteStatus {
                status,
                message,
                max_instances,
            },
        );
    }
    Some(out)
}

/// maxInstances 两形态解析：数字（统一上限）或对象（按平台键 windows/macos）。
/// 值口径与数字形态一致：≥1 且不超 u32，坏值记 None；对象全部键坏/缺 → 整体 None
fn parse_instance_cap(v: &serde_json::Value) -> Option<InstanceCap> {
    if let Some(n) = v.as_u64() {
        return u32::try_from(n)
            .ok()
            .filter(|n| *n >= 1)
            .map(InstanceCap::Uniform);
    }
    let obj = v.as_object()?;
    let parse_key = |key: &str| -> Option<u32> {
        obj.get(key)?
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n >= 1)
    };
    let caps = PerPlatformCaps {
        windows: parse_key("windows"),
        macos: parse_key("macos"),
    };
    if caps.windows.is_none() && caps.macos.is_none() {
        return None;
    }
    Some(InstanceCap::PerPlatform(caps))
}

/// 极简 RFC3339 → Unix 秒（仅支持 Z 结尾的 UTC；解析失败返回 None）
fn parse_rfc3339_secs(s: &str) -> Option<i64> {
    let s = s.strip_suffix('Z')?;
    let (date, time) = s.split_once('T')?;
    let (y, mo, d): (i64, i64, i64) = {
        let p: Vec<&str> = date.split('-').collect();
        (
            p.first()?.parse().ok()?,
            p.get(1)?.parse().ok()?,
            p.get(2)?.parse().ok()?,
        )
    };
    let (h, mi, sec): (i64, i64, i64) = {
        let p: Vec<&str> = time.split(':').collect();
        (
            p.first()?.parse().ok()?,
            p.get(1)?.parse().ok()?,
            p.get(2)?.parse().ok()?,
        )
    };
    let days = days_from_civil(y, mo, d)?;
    if !(0..24).contains(&h) || !(0..60).contains(&mi) || !(0..60).contains(&sec) {
        return None;
    }
    Some(days * 86400 + h * 3600 + mi * 60 + sec)
}

/// Howard Hinnant 的 days_from_civil 算法（公历日期 → Unix 天数），纯整数无依赖
fn days_from_civil(y: i64, m: i64, d: i64) -> Option<i64> {
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || y < 1970 {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146097 + doe - 719468)
}

// ---------- 落盘缓存 ----------

/// 缓存过期阈值：7 天
pub const STALE_SECS: u64 = 7 * 86400;
const CACHE_SCHEMA: u64 = 1;

#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CacheFile {
    pub schema_version: u64,
    pub fetched_at: u64,
    pub statuses: std::collections::HashMap<String, ProfileRemoteStatus>,
}

pub fn is_stale(fetched_at: u64, now: u64) -> bool {
    now.saturating_sub(fetched_at) >= STALE_SECS
}

/// 读缓存；损坏文件改名隔离（沿用 config.rs 口径），缺失/损坏均返回 None
pub fn load_cache_file(file: &Path) -> Option<CacheFile> {
    let text = std::fs::read_to_string(file).ok()?;
    match serde_json::from_str::<CacheFile>(&text) {
        Ok(c) if c.schema_version == CACHE_SCHEMA => Some(c),
        _ => {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let _ = std::fs::rename(file, file.with_extension(format!("json.corrupt-{stamp}")));
            None
        }
    }
}

/// 原子写缓存（临时文件 + fsync + rename，同 config.rs 口径）
pub fn write_cache_file(
    file: &Path,
    fetched_at: u64,
    statuses: &std::collections::HashMap<String, ProfileRemoteStatus>,
) -> Result<(), String> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    let cache = CacheFile {
        schema_version: CACHE_SCHEMA,
        fetched_at,
        statuses: statuses.clone(),
    };
    let json = serde_json::to_vec_pretty(&cache).map_err(|e| e.to_string())?;
    let tmp = file.with_file_name(format!(
        "{}.{}.tmp",
        file.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("status-cache.json"),
        std::process::id()
    ));
    let write = (|| -> Result<(), String> {
        use std::io::Write;
        let mut h = std::fs::File::create(&tmp).map_err(|e| format!("创建临时文件失败：{e}"))?;
        h.write_all(&json)
            .map_err(|e| format!("写入缓存失败：{e}"))?;
        h.sync_all().map_err(|e| format!("同步缓存失败：{e}"))?;
        std::fs::rename(&tmp, file).map_err(|e| format!("提交缓存失败：{e}"))
    })();
    if write.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    write
}

// ---------- 进程内状态与回退链 ----------

/// 进程内状态缓存：门控查询不落网络；None = 从未成功（默认放行）
static REMOTE_STATUS: std::sync::OnceLock<std::sync::RwLock<Option<CacheFile>>> =
    std::sync::OnceLock::new();

fn status_cell() -> &'static std::sync::RwLock<Option<CacheFile>> {
    REMOTE_STATUS.get_or_init(|| std::sync::RwLock::new(None))
}

pub fn cached_statuses() -> Option<CacheFile> {
    status_cell()
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
}

pub fn set_cached(cache: Option<CacheFile>) {
    *status_cell().write().unwrap_or_else(|p| p.into_inner()) = cache;
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RemoteStatusSnapshot {
    /// 空 = default（从未成功，前端等价全 ok）
    pub statuses: std::collections::HashMap<String, ProfileRemoteStatus>,
    pub source: &'static str,
    pub fetched_at: Option<u64>,
    pub stale: bool,
}

/// 官网清单地址（与 v1.3 前端 MANIFEST_URL 同源）
pub const MANIFEST_URL: &str = "https://vxmo.cting.vip/profiles/manifest.json";
/// 生产公钥（与 tauri.conf.json plugins.updater.pubkey 同钥；轮换时两处同步）
pub const PROD_PUBKEY_B64: &str = "RWRupRmYwilZojLrZsbQkDcCZcz7CAhQsLR5dxo0bBw1OwZS9g1zQFPd";

/// 回退链：拉取+验签+解析 → fresh；失败 → cache；无缓存 → default
pub async fn refresh_status(app_version: &str, cache_file: &Path) -> RemoteStatusSnapshot {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Some(snapshot) = fetch_and_verify(app_version, cache_file, now).await {
        return snapshot;
    }
    if let Some(cache) = load_cache_file(cache_file) {
        set_cached(Some(cache.clone()));
        let stale = is_stale(cache.fetched_at, now);
        return RemoteStatusSnapshot {
            statuses: cache.statuses,
            source: "cache",
            fetched_at: Some(cache.fetched_at),
            stale,
        };
    }
    RemoteStatusSnapshot {
        statuses: Default::default(),
        source: "default",
        fetched_at: None,
        stale: false,
    }
}

async fn fetch_and_verify(
    app_version: &str,
    cache_file: &Path,
    now: u64,
) -> Option<RemoteStatusSnapshot> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .ok()?;
    let manifest_bytes = client
        .get(MANIFEST_URL)
        .header("Cache-Control", "no-store")
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .bytes()
        .await
        .ok()?;
    let sig_text = client
        .get(format!("{MANIFEST_URL}.sig"))
        .header("Cache-Control", "no-store")
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .text()
        .await
        .ok()?;
    verify_manifest(PROD_PUBKEY_B64, &manifest_bytes, &sig_text).ok()?;
    let raw: serde_json::Value = serde_json::from_slice(&manifest_bytes).ok()?;
    let mut statuses = parse_manifest(&raw)?;
    // minAppVersion 高于客户端 → 整条跳过（回退内置快照）；条目原始值从已验签文本重读
    let entries = raw.get("profiles")?.as_object()?.clone();
    statuses.retain(|id, _| {
        let min = entries
            .get(id)
            .and_then(|e| e.get("minAppVersion"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        !matches!(strict_semver_cmp(min, app_version), Some(Ordering::Greater))
    });
    if write_cache_file(cache_file, now, &statuses).is_err() {
        // 缓存写失败只影响下次冷启动回退质量，不阻断当前流程
    }
    set_cached(Some(CacheFile {
        schema_version: CACHE_SCHEMA,
        fetched_at: now,
        statuses: statuses.clone(),
    }));
    Some(RemoteStatusSnapshot {
        statuses,
        source: "fresh",
        fetched_at: Some(now),
        stale: false,
    })
}

// ---------- 后端门控 ----------

#[derive(Clone, Copy)]
pub enum GateAction {
    /// 新建类：generate_copy / launch_instance
    Create,
    /// 管理类：rename/delete/rebuild/rebuild_all/activate/terminate
    Manage,
}

/// 该 profile 的清单下发实例数上限（当前编译目标平台口径：数字形态全平台同值，
/// 对象形态取本平台键，键缺省 = 不限）；无缓存/无条目/未下发/该平台未限制 = None。
/// 与 gate 同源（进程内状态缓存，从未成功拉取时为 None 放行）
pub fn max_instances_for(profile_id: &str) -> Option<u32> {
    let cache = cached_statuses()?;
    let cap = cache.statuses.get(profile_id)?.max_instances.as_ref()?;
    cap.for_current_platform()
}

/// 后端门控：broken 拒 Create、disabled 全拒；状态未知（从未成功拉取）放行。
/// 错误文案为通用兜底；清单 message 的展示由前端横幅承担。
pub fn gate(profile: &str, action: GateAction) -> Result<(), String> {
    let Some(cache) = cached_statuses() else {
        return Ok(());
    };
    let Some(status) = cache.statuses.get(profile).map(|s| s.status) else {
        return Ok(());
    };
    let deny = matches!(
        (status, action),
        (RemoteStatus::Broken, GateAction::Create)
            | (RemoteStatus::Disabled, GateAction::Create)
            | (RemoteStatus::Disabled, GateAction::Manage)
    );
    if deny {
        return Err(match status {
            RemoteStatus::Broken => {
                "当前应用被远程兼容状态标记为不兼容（broken），新建实例已暂停；已有实例不受影响"
            }
            _ => "当前应用远程兼容状态已停用（disabled），操作被拒绝",
        }
        .to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::verify_manifest;

    const TEST_PUBKEY_B64: &str = include_str!("../tests/fixtures/test-pub.b64");
    const TEST2_PUBKEY_B64: &str = include_str!("../tests/fixtures/test2-pub.b64");
    const MANIFEST_BYTES: &[u8] = include_bytes!("../tests/fixtures/manifest-test.json");
    const SIG_TEXT: &str = include_str!("../tests/fixtures/manifest-test.json.sig");

    #[test]
    fn verify_ok() {
        assert!(
            verify_manifest(TEST_PUBKEY_B64, MANIFEST_BYTES, SIG_TEXT).is_ok(),
            "err={:?}",
            verify_manifest(TEST_PUBKEY_B64, MANIFEST_BYTES, SIG_TEXT).err()
        );
    }

    #[test]
    fn verify_rejects_tampered_manifest() {
        let mut tampered = MANIFEST_BYTES.to_vec();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        assert!(verify_manifest(TEST_PUBKEY_B64, &tampered, SIG_TEXT).is_err());
    }

    #[test]
    fn verify_rejects_wrong_key() {
        assert!(verify_manifest(TEST2_PUBKEY_B64, MANIFEST_BYTES, SIG_TEXT).is_err());
    }

    use super::{parse_manifest, strict_semver_cmp, InstanceCap, PerPlatformCaps};

    fn base_ok() -> serde_json::Value {
        serde_json::json!({
            "schemaVersion": 2,
            "generatedAt": "2026-12-04T00:00:00Z",
            "profiles": { "wechat": { "status": "ok", "message": {"zh":"好","en":"fine"}, "minAppVersion": "" } }
        })
    }

    #[test]
    fn parse_accepts_valid_v2() {
        let out = parse_manifest(&base_ok()).unwrap();
        let wechat = out.get("wechat").unwrap();
        assert_eq!(wechat.status, RemoteStatus::Ok);
        assert_eq!(wechat.message.as_ref().unwrap().zh, "好");
    }

    #[test]
    fn parse_rejects_wrong_schema_version() {
        let mut v = base_ok();
        v["schemaVersion"] = serde_json::json!(1);
        assert!(parse_manifest(&v).is_none());
        v["schemaVersion"] = serde_json::json!(3);
        assert!(parse_manifest(&v).is_none());
    }

    #[test]
    fn parse_rejects_bad_generated_at() {
        let mut v = base_ok();
        v["generatedAt"] = serde_json::json!("昨天");
        assert!(parse_manifest(&v).is_none());
    }

    #[test]
    fn parse_drops_unknown_status_entry() {
        let mut v = base_ok();
        v["profiles"]["evil"] = serde_json::json!({"status": "superior"});
        v["profiles"]["second"] = serde_json::json!({"status": "broken"});
        let out = parse_manifest(&v).unwrap();
        assert!(!out.contains_key("evil"), "未知 status 条目必须丢弃");
        assert_eq!(out["second"].status, RemoteStatus::Broken);
    }

    #[test]
    fn parse_drops_bad_message() {
        let mut v = base_ok();
        v["profiles"]["wechat"]["message"] = serde_json::json!({"zh": "只有中文"});
        let out = parse_manifest(&v).unwrap();
        assert!(out["wechat"].message.is_none());
    }

    #[test]
    fn parse_optional_max_instances() {
        // 合法值：数字 ≥ 1 → Uniform 原样带出（lark 现状语义零变化）
        let mut v = base_ok();
        v["profiles"]["lark"] = serde_json::json!({"status": "ok", "maxInstances": 2});
        let out = parse_manifest(&v).unwrap();
        assert_eq!(out["lark"].max_instances, Some(InstanceCap::Uniform(2)));

        // 非数字 / 0 / 超出 u32 → None（条目仍有效，不整条丢弃）
        let mut v = base_ok();
        v["profiles"]["lark"] = serde_json::json!({ "status": "ok", "maxInstances": "two" });
        assert_eq!(parse_manifest(&v).unwrap()["lark"].max_instances, None);
        v["profiles"]["lark"] = serde_json::json!({ "status": "ok", "maxInstances": 0 });
        assert_eq!(parse_manifest(&v).unwrap()["lark"].max_instances, None);
        v["profiles"]["lark"] =
            serde_json::json!({ "status": "ok", "maxInstances": 5000000000u64 });
        assert_eq!(parse_manifest(&v).unwrap()["lark"].max_instances, None);
        assert_eq!(
            parse_manifest(&v).unwrap()["lark"].status,
            RemoteStatus::Ok,
            "坏 maxInstances 只归一化字段，不整条丢弃"
        );

        // 缺失 → None（v1.7 前微信既有条目零变化）
        let out = parse_manifest(&base_ok()).unwrap();
        assert_eq!(out["wechat"].max_instances, None);
    }

    #[test]
    fn parse_max_instances_object_form() {
        // 对象形态：仅 windows 键（微信下发形态），macos 缺省 = macOS 不限
        let mut v = base_ok();
        v["profiles"]["wechat"] =
            serde_json::json!({"status": "ok", "maxInstances": {"windows": 4}});
        let cap = parse_manifest(&v).unwrap()["wechat"]
            .max_instances
            .clone()
            .unwrap();
        assert_eq!(
            cap,
            InstanceCap::PerPlatform(PerPlatformCaps {
                windows: Some(4),
                macos: None
            })
        );
        assert_eq!(cap.for_platform(true), Some(4), "Windows 取 windows 键");
        assert_eq!(cap.for_platform(false), None, "macOS 键缺省 = 不限");

        // 双键并存；对象值同样受 ≥1 与 u32 越界过滤
        let mut v = base_ok();
        v["profiles"]["wechat"] = serde_json::json!({
            "status": "ok",
            "maxInstances": {"windows": 4, "macos": 99}
        });
        let cap = parse_manifest(&v).unwrap()["wechat"]
            .max_instances
            .clone()
            .unwrap();
        assert_eq!(cap.for_platform(true), Some(4));
        assert_eq!(cap.for_platform(false), Some(99));

        // 未知键忽略；坏值（非数字/0/越界）归 None；全坏 → 整体 None（不限）
        for bad in [
            serde_json::json!({"linux": 3}),
            serde_json::json!({}),
            serde_json::json!({"windows": "four"}),
            serde_json::json!({"windows": 0}),
            serde_json::json!({"windows": 5000000000u64}),
        ] {
            let mut v = base_ok();
            v["profiles"]["wechat"] = serde_json::json!({"status": "ok", "maxInstances": bad});
            let out = parse_manifest(&v).unwrap();
            assert_eq!(out["wechat"].max_instances, None, "bad={bad}");
            assert_eq!(out["wechat"].status, RemoteStatus::Ok, "坏对象不整条丢弃");
        }

        // 其他顶层类型（字符串/数组/布尔）→ None
        for bad in [
            serde_json::json!("two"),
            serde_json::json!([4]),
            serde_json::json!(true),
        ] {
            let mut v = base_ok();
            v["profiles"]["wechat"] = serde_json::json!({"status": "ok", "maxInstances": bad});
            assert_eq!(parse_manifest(&v).unwrap()["wechat"].max_instances, None);
        }
    }

    #[test]
    fn instance_cap_platform_resolution() {
        // Uniform：两平台同值（lark 数字形态语义）
        let cap = InstanceCap::Uniform(2);
        assert_eq!(cap.for_platform(true), Some(2));
        assert_eq!(cap.for_platform(false), Some(2));

        // PerPlatform：各取各键，缺键 = None
        let cap = InstanceCap::PerPlatform(PerPlatformCaps {
            windows: Some(4),
            macos: None,
        });
        assert_eq!(cap.for_platform(true), Some(4));
        assert_eq!(cap.for_platform(false), None);
    }

    #[test]
    fn cache_round_trip_keeps_max_instances() {
        let file = temp_cache("maxinst");
        let mut v = base_ok();
        v["profiles"]["lark"] = serde_json::json!({"status": "ok", "maxInstances": 2});
        // 微信对象形态随缓存往返
        v["profiles"]["wechat"] =
            serde_json::json!({"status": "ok", "maxInstances": {"windows": 4}});
        let statuses = parse_manifest(&v).unwrap();
        write_cache_file(&file, 1764800000, &statuses).unwrap();
        let loaded = load_cache_file(&file).unwrap();
        assert_eq!(
            loaded.statuses["lark"].max_instances,
            Some(InstanceCap::Uniform(2))
        );
        assert_eq!(
            loaded.statuses["wechat"].max_instances,
            Some(InstanceCap::PerPlatform(PerPlatformCaps {
                windows: Some(4),
                macos: None
            })),
            "对象形态随缓存往返保持按平台键（旧缓存数字形态经 untagged 同样兼容）"
        );
    }

    #[test]
    fn semver_compare_is_strict() {
        use std::cmp::Ordering;
        assert_eq!(strict_semver_cmp("1.5.0", "1.4.9"), Some(Ordering::Greater));
        assert_eq!(strict_semver_cmp("1.4.1", "1.4.1"), Some(Ordering::Equal));
        assert_eq!(
            strict_semver_cmp("1.10.0", "1.9.0"),
            Some(Ordering::Greater)
        );
        assert!(strict_semver_cmp("1.5.0-beta", "1.5.0").is_none());
        assert!(strict_semver_cmp("abc", "1.0.0").is_none());
    }

    use super::{is_stale, load_cache_file, write_cache_file};

    fn temp_cache(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("vxmo-remote-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("status-cache.json")
    }

    #[test]
    fn cache_round_trip_and_corrupt_isolation() {
        let file = temp_cache("rt");
        assert!(load_cache_file(&file).is_none(), "缺失文件 = 无缓存");
        let statuses = parse_manifest(&base_ok()).unwrap();
        write_cache_file(&file, 1764800000, &statuses).unwrap();
        let loaded = load_cache_file(&file).unwrap();
        assert_eq!(loaded.fetched_at, 1764800000);
        assert_eq!(loaded.statuses["wechat"].status, RemoteStatus::Ok);
        std::fs::write(&file, "{bad").unwrap();
        assert!(load_cache_file(&file).is_none());
        assert!(!file.exists(), "损坏文件应被改名隔离");
    }

    use super::{
        gate, set_cached, CacheFile, GateAction, ProfileRemoteStatus, RemoteStatus, PROD_PUBKEY_B64,
    };
    use minisign_verify::PublicKey;

    fn set_status(status: Option<RemoteStatus>) {
        // 直接写进程内缓存，绕过网络
        let cache = status.map(|s| CacheFile {
            schema_version: 1,
            fetched_at: 1764800000,
            statuses: std::iter::once((
                "wechat".to_string(),
                ProfileRemoteStatus {
                    status: s,
                    message: None,
                    max_instances: None,
                },
            ))
            .collect(),
        });
        set_cached(cache);
    }

    #[test]
    fn prod_pubkey_is_valid_minisign_key() {
        // 生产公钥必须能被 minisign-verify 解析；坏值会让所有清单拉取静默回退
        assert!(PublicKey::from_base64(PROD_PUBKEY_B64).is_ok());
    }

    #[test]
    fn gate_matrix() {
        set_status(None);
        assert!(
            gate("wechat", GateAction::Create).is_ok(),
            "从未成功 = 放行"
        );
        assert!(gate("wechat", GateAction::Manage).is_ok());

        set_status(Some(RemoteStatus::Ok));
        assert!(gate("wechat", GateAction::Create).is_ok());
        assert!(gate("wechat", GateAction::Manage).is_ok());

        set_status(Some(RemoteStatus::Broken));
        assert!(
            gate("wechat", GateAction::Create).is_err(),
            "broken 拒绝新建"
        );
        assert!(
            gate("wechat", GateAction::Manage).is_ok(),
            "broken 放行管理"
        );
        assert!(
            gate("other", GateAction::Create).is_ok(),
            "清单外 profile 不拦"
        );

        set_status(Some(RemoteStatus::Disabled));
        assert!(gate("wechat", GateAction::Create).is_err());
        assert!(gate("wechat", GateAction::Manage).is_err(), "disabled 全拒");
        set_status(None);
    }

    #[test]
    fn stale_after_seven_days() {
        let now = 1764800000u64;
        assert!(!is_stale(now - 6 * 86400, now));
        assert!(is_stale(now - 7 * 86400, now));
        assert!(is_stale(now - 30 * 86400, now));
    }

    #[test]
    fn verify_rejects_empty_signature() {
        assert!(verify_manifest(TEST_PUBKEY_B64, MANIFEST_BYTES, "").is_err());
    }
}
