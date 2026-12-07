//! 本地小配置（主程序备注名 + Windows 实例槽位），存于应用配置目录的 aliases.json。
//! 注意：这只影响本工具内的显示，不触碰微信本体。
//!
//! Schema v3：`{ schemaVersion, profiles: { <profileId>: { mainAlias, windowsSlots, slotBindings } } }`。
//! v2（instanceRemarks）与 v1 平铺结构读取时自动迁移并原子写回。
//! 所有读改写在同一进程内互斥，临时文件唯一命名并 fsync 后 rename。
//!
//! 存量数据归属口径（读取侧回填，零迁移零 schema 变化）：v1.6 按 profileId
//! 参数化之前，所有数据只写入过 `wechat` 分区——v1 平铺结构（无 schemaVersion、
//! 无分区）是唯一的无主数据，在 `load_config` 加载迁移时归入 wechat；v2/v3 只
//! 写过 wechat 键。该键与内置微信 profile id 同名，故存量槽位/备注对
//! profile_id="wechat" 的读写天然可见，schema 版本保持 3 不动。

use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, MutexGuard,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::Manager;

use crate::platform::{InstanceSlot, SlotBinding, SlotSnapshot};

const SCHEMA_VERSION: u32 = 3;
const MAX_SLOTS: usize = 50;

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
struct ProfileConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    main_alias: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    windows_slots: Vec<InstanceSlot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    slot_bindings: Vec<SlotBinding>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct ConfigFile {
    schema_version: u32,
    #[serde(default)]
    profiles: BTreeMap<String, ProfileConfig>,
}

impl ConfigFile {
    fn empty() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            profiles: BTreeMap::new(),
        }
    }

    /// 读语义：按 profileId 取分区；不存在返回 None（缺失是正常态，如首次运行，
    /// 调用方按空数据兜底，不作为内部错误串透传 UI）
    fn profile(&self, profile_id: &str) -> Option<&ProfileConfig> {
        self.profiles.get(profile_id)
    }

    /// 写语义：按 profileId 取分区，不存在则插入空分区。
    /// 契约：profile_id 必须是已注册 id，本层不校验（白名单在 commands 层 ensure_profile）
    fn profile_mut(&mut self, profile_id: &str) -> &mut ProfileConfig {
        self.profiles.entry(profile_id.to_string()).or_default()
    }
}

/// 旧版（无 schemaVersion）平铺结构
#[derive(serde::Deserialize, Debug, Default)]
struct LegacyAliases {
    #[serde(default)]
    main: Option<String>,
    #[serde(default)]
    instances: Vec<InstanceRemarkV2>,
}

#[derive(serde::Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct InstanceRemarkV2 {
    pid: u32,
    started_at: u64,
    remark: String,
}

#[derive(serde::Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
struct ProfileConfigV2 {
    #[serde(default)]
    main_alias: Option<String>,
    #[serde(default)]
    instance_remarks: Vec<InstanceRemarkV2>,
}

#[derive(serde::Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct ConfigFileV2 {
    schema_version: u32,
    #[serde(default)]
    profiles: BTreeMap<String, ProfileConfigV2>,
}

/// v2 → v3：每条临时备注转一个持久化槽位（名字保留，pid+启动时间原样作为绑定）
fn migrate_v2_to_v3(v2: ConfigFileV2) -> ConfigFile {
    let mut out = ConfigFile::empty();
    for (profile_id, old) in v2.profiles {
        let mut profile = ProfileConfig {
            main_alias: old.main_alias,
            ..ProfileConfig::default()
        };
        for (idx, remark) in old.instance_remarks.into_iter().enumerate() {
            let number = idx as u32 + 1;
            let id = format!("v2-{number}");
            profile.windows_slots.push(InstanceSlot {
                id: id.clone(),
                number,
                name: remark.remark,
                created_at: number as u64,
            });
            profile.slot_bindings.push(SlotBinding {
                slot_id: id,
                pid: remark.pid,
                started_at: remark.started_at,
            });
        }
        out.profiles.insert(profile_id, profile);
    }
    out
}

/// 解析结果与是否需要迁移
struct LoadedConfig {
    config: ConfigFile,
    migrated: bool,
}

/// 进程内读改写互斥；配置操作都是短临界区，不跨 await
static CONFIG_LOCK: Mutex<()> = Mutex::new(());
/// 临时文件序号，避免同一进程内并发写撞名
static WRITE_SEQ: AtomicU64 = AtomicU64::new(0);

fn lock_config() -> MutexGuard<'static, ()> {
    CONFIG_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn config_file(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("获取配置目录失败：{e}"))?;
    Ok(dir.join("aliases.json"))
}

/// 在配置互斥区内执行读改写
fn with_config<T>(
    app: &tauri::AppHandle,
    f: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    let _guard = lock_config();
    let file = config_file(app)?;
    f(&file)
}

/// 读取配置；文件不存在 = 首次运行。损坏文件隔离保留，版本过新则原样拒绝。
/// 旧版结构自动迁移并写回 v3。
fn load_config(file: &Path) -> Result<LoadedConfig, String> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Ok(LoadedConfig {
                config: ConfigFile::empty(),
                migrated: false,
            });
        }
        Err(e) => return Err(format!("读取配置失败：{e}")),
    };

    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(e) => {
            let backup = quarantine_corrupt(file);
            return Err(match backup {
                Ok(backup) => format!(
                    "配置文件解析失败：{e}；原文件已保留为 {}，请检查后重试",
                    backup.display()
                ),
                Err(backup_err) => format!(
                    "配置文件解析失败：{e}；备份原文件失败：{backup_err}，已停止写入以免覆盖"
                ),
            });
        }
    };

    let loaded = match value.get("schemaVersion") {
        Some(version) => {
            let version = version
                .as_u64()
                .ok_or_else(|| "配置 schemaVersion 不是整数，已停止写入以免覆盖".to_string())?;
            if version > u64::from(SCHEMA_VERSION) {
                return Err(format!(
                    "配置版本 {version} 高于当前支持的 {SCHEMA_VERSION}，请升级应用后再试（原文件未改动）"
                ));
            }
            if version == 2 {
                let v2: ConfigFileV2 = serde_json::from_value(value)
                    .map_err(|e| format!("v2 配置结构解析失败：{e}（原文件未改动）"))?;
                if v2.schema_version != 2 {
                    return Err("配置 schemaVersion 字段不一致，已停止写入以免覆盖".into());
                }
                LoadedConfig {
                    config: migrate_v2_to_v3(v2),
                    migrated: true,
                }
            } else {
                let config: ConfigFile = serde_json::from_value(value).map_err(|e| {
                    format!("配置结构不符合 schemaVersion {version}：{e}（原文件未改动）")
                })?;
                if config.schema_version != SCHEMA_VERSION {
                    return Err(format!(
                        "配置 schemaVersion 字段不一致：{version}，已停止写入以免覆盖"
                    ));
                }
                LoadedConfig {
                    config,
                    migrated: false,
                }
            }
        }
        None => {
            let legacy: LegacyAliases = serde_json::from_value(value)
                .map_err(|e| format!("旧版配置解析失败：{e}（原文件未改动）"))?;
            // 存量归属口径：v1 平铺结构是参数化前唯一的无主数据，
            // 加载迁移时归入 wechat 分区（见模块头注释）
            let v2 = ConfigFileV2 {
                schema_version: 2,
                profiles: BTreeMap::from([(
                    "wechat".to_string(),
                    ProfileConfigV2 {
                        main_alias: legacy.main,
                        instance_remarks: legacy.instances,
                    },
                )]),
            };
            LoadedConfig {
                config: migrate_v2_to_v3(v2),
                migrated: true,
            }
        }
    };
    Ok(loaded)
}

fn read_config(file: &Path) -> Result<ConfigFile, String> {
    let loaded = load_config(file)?;
    if loaded.migrated {
        write_config(file, &loaded.config)?;
    }
    Ok(loaded.config)
}

/// 把损坏的配置文件改名保留，返回备份路径
fn quarantine_corrupt(file: &Path) -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup = file.with_extension(format!("json.corrupt-{stamp}"));
    fs::rename(file, &backup).map_err(|e| e.to_string())?;
    Ok(backup)
}

/// 原子写：唯一临时文件 → fsync → rename → 父目录 fsync。
fn write_config(file: &Path, config: &ConfigFile) -> Result<(), String> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败：{e}"))?;
    }
    let json = serde_json::to_vec_pretty(config).map_err(|e| e.to_string())?;
    let seq = WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = file.with_file_name(format!(
        "{}.{}.{seq}.tmp",
        file.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("aliases.json"),
        std::process::id()
    ));
    let written = (|| -> Result<(), String> {
        let mut handle =
            fs::File::create(&tmp).map_err(|e| format!("创建临时配置文件失败：{e}"))?;
        handle
            .write_all(&json)
            .map_err(|e| format!("写入配置失败：{e}"))?;
        handle
            .sync_all()
            .map_err(|e| format!("同步配置失败：{e}"))?;
        fs::rename(&tmp, file).map_err(|e| format!("提交配置失败：{e}"))?;
        #[cfg(unix)]
        if let Some(parent) = file.parent() {
            if let Ok(dir) = fs::File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        Ok(())
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

pub fn main_alias(app: &tauri::AppHandle, profile_id: &str) -> Result<Option<String>, String> {
    with_config(app, |file| {
        let config = read_config(file)?;
        Ok(main_alias_of(&config, profile_id))
    })
}

/// 纯逻辑读变体（不做 IO，不吃锁/落盘）：按 profileId 取备注名；分区不存在
/// （首次运行）视为无备注；兼容旧版本可能已写入的 "WeChat" 备注：读取侧一并
/// 过滤（写入侧已拒绝该值）
fn main_alias_of(config: &ConfigFile, profile_id: &str) -> Option<String> {
    config
        .profile(profile_id)
        .and_then(|p| p.main_alias.clone())
        .filter(|s| !s.trim().is_empty() && !s.trim().eq_ignore_ascii_case("WeChat"))
}

pub fn set_main_alias(app: &tauri::AppHandle, profile_id: &str, name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    // "WeChat" 是后端「无备注」的标记值（前端按此映射 i18n 显示名），
    // 用户设置同名备注会与标记值混淆，故拒绝（大小写不敏感）
    if trimmed.eq_ignore_ascii_case("WeChat") {
        return Err("备注名不能为 WeChat，会与主程序默认显示名冲突".into());
    }
    with_config(app, |file| {
        let mut config = read_config(file)?;
        // 保留现有的槽位与绑定，避免整体覆盖丢失
        config.profile_mut(profile_id).main_alias = Some(trimmed.to_string());
        write_config(file, &config)
    })
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn validate_slot_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.chars().count() > 36 {
        return Err("实例名称过长（最多 36 个字符）".into());
    }
    Ok(trimmed.to_string())
}

/// 调用方必须已持有配置互斥锁（`with_config` 或测试辅助）
fn create_slot_with_binding_at(
    file: &Path,
    profile_id: &str,
    name: &str,
    pid: u32,
    started_at: u64,
) -> Result<InstanceSlot, String> {
    let name = validate_slot_name(name)?;
    let mut config = read_config(file)?;
    let profile = config.profile_mut(profile_id);
    if profile.windows_slots.len() >= MAX_SLOTS {
        return Err(format!(
            "实例槽位已达上限（{MAX_SLOTS} 个），请先删除不用的实例"
        ));
    }
    let number = profile
        .windows_slots
        .iter()
        .map(|s| s.number)
        .max()
        .unwrap_or(0)
        + 1;
    let created_at = now_secs();
    let slot = InstanceSlot {
        id: format!("{created_at}-{number}"),
        number,
        name,
        created_at,
    };
    profile.windows_slots.push(slot.clone());
    profile
        .slot_bindings
        .retain(|b| b.slot_id != slot.id && !(b.pid == pid && b.started_at == started_at));
    profile.slot_bindings.push(SlotBinding {
        slot_id: slot.id.clone(),
        pid,
        started_at,
    });
    write_config(file, &config)?;
    Ok(slot)
}

/// 调用方必须已持有配置互斥锁
fn bind_slot_at(
    file: &Path,
    profile_id: &str,
    slot_id: &str,
    pid: u32,
    started_at: u64,
    name: Option<&str>,
) -> Result<(), String> {
    let mut config = read_config(file)?;
    // 归属校验：目标槽位必须存在于该 profile 分区；分区缺失等同槽位不存在
    // （读侧 get_mut 不插空分区，失败路径不残留无主空分区）
    let Some(profile) = config
        .profiles
        .get_mut(profile_id)
        .filter(|p| p.windows_slots.iter().any(|s| s.id == slot_id))
    else {
        return Err(format!("实例槽位不存在（{slot_id}）"));
    };
    if let Some(name) = name {
        let name = validate_slot_name(name)?;
        if !name.is_empty() {
            if let Some(slot) = profile.windows_slots.iter_mut().find(|s| s.id == slot_id) {
                slot.name = name;
            }
        }
    }
    profile
        .slot_bindings
        .retain(|b| b.slot_id != slot_id && !(b.pid == pid && b.started_at == started_at));
    profile.slot_bindings.push(SlotBinding {
        slot_id: slot_id.to_string(),
        pid,
        started_at,
    });
    write_config(file, &config)
}

/// 调用方必须已持有配置互斥锁
fn rename_slot_at(file: &Path, profile_id: &str, slot_id: &str, name: &str) -> Result<(), String> {
    let name = validate_slot_name(name)?;
    let mut config = read_config(file)?;
    // 槽位归属校验：只在目标 profile 分区内查找，跨应用槽位报「不存在」；
    // 分区缺失等同槽位不存在（读侧 get_mut 不插空分区）
    let slot = config
        .profiles
        .get_mut(profile_id)
        .and_then(|p| p.windows_slots.iter_mut().find(|s| s.id == slot_id))
        .ok_or_else(|| format!("实例槽位不存在（{slot_id}）"))?;
    slot.name = name;
    write_config(file, &config)
}

/// 调用方必须已持有配置互斥锁
fn delete_slot_at(file: &Path, profile_id: &str, slot_id: &str) -> Result<(), String> {
    let mut config = read_config(file)?;
    // 槽位归属校验：目标槽位必须存在于该 profile 的分区，
    // 防止「传 profile B 的 id 删 profile A 的槽位」（跨应用误删）；
    // 分区缺失等同槽位不存在（读侧 get_mut 不插空分区）
    let Some(profile) = config
        .profiles
        .get_mut(profile_id)
        .filter(|p| p.windows_slots.iter().any(|s| s.id == slot_id))
    else {
        return Err(format!("实例槽位不存在（{slot_id}）"));
    };
    profile.windows_slots.retain(|s| s.id != slot_id);
    profile.slot_bindings.retain(|b| b.slot_id != slot_id);
    write_config(file, &config)
}

/// 当前槽位与绑定快照（Windows 列表合并用）
pub fn slot_snapshot(app: &tauri::AppHandle, profile_id: &str) -> Result<SlotSnapshot, String> {
    with_config(app, |file| {
        let config = read_config(file)?;
        Ok(slot_snapshot_of(&config, profile_id))
    })
}

/// 纯逻辑读变体（不做 IO，不吃锁/落盘）：分区不存在（首次运行）返回空快照
fn slot_snapshot_of(config: &ConfigFile, profile_id: &str) -> SlotSnapshot {
    let profile = config.profile(profile_id).cloned().unwrap_or_default();
    SlotSnapshot {
        slots: profile.windows_slots,
        bindings: profile.slot_bindings,
    }
}

pub fn create_slot_with_binding(
    app: &tauri::AppHandle,
    profile_id: &str,
    name: &str,
    pid: u32,
    started_at: u64,
) -> Result<InstanceSlot, String> {
    with_config(app, |file| {
        create_slot_with_binding_at(file, profile_id, name, pid, started_at)
    })
}

pub fn bind_slot(
    app: &tauri::AppHandle,
    profile_id: &str,
    slot_id: &str,
    pid: u32,
    started_at: u64,
    name: Option<&str>,
) -> Result<(), String> {
    with_config(app, |file| {
        bind_slot_at(file, profile_id, slot_id, pid, started_at, name)
    })
}

pub fn rename_slot(
    app: &tauri::AppHandle,
    profile_id: &str,
    slot_id: &str,
    name: &str,
) -> Result<(), String> {
    with_config(app, |file| rename_slot_at(file, profile_id, slot_id, name))
}

pub fn delete_slot(app: &tauri::AppHandle, profile_id: &str, slot_id: &str) -> Result<(), String> {
    with_config(app, |file| delete_slot_at(file, profile_id, slot_id))
}

/// 升级首启迁移：v2 临时备注只保留「进程仍存活」的条目转槽位；
/// 死进程备注是 v2 临时态的历史残留，直接丢弃，
/// 避免首次打开出现幽灵“已关闭”槽位。已是 v3 的配置原样不动。
/// 仅微信口径（存量数据均归属 wechat 分区，见模块头注释）。
pub fn upgrade_legacy_remarks(
    app: &tauri::AppHandle,
    profile_id: &str,
    live: &[crate::platform::ProcessIdentity],
) -> Result<(), String> {
    with_config(app, |file| {
        upgrade_legacy_remarks_at(file, profile_id, live)
    })
}

fn upgrade_legacy_remarks_at(
    file: &Path,
    profile_id: &str,
    live: &[crate::platform::ProcessIdentity],
) -> Result<(), String> {
    let loaded = load_config(file)?;
    // 已是 v3（或首次运行无文件）：无需处理
    if !loaded.migrated {
        return Ok(());
    }
    let mut config = loaded.config;
    let profile = config.profile_mut(profile_id);
    let old_slots = std::mem::take(&mut profile.windows_slots);
    let mut kept_slots = Vec::new();
    let mut kept_bindings = Vec::new();
    for slot in old_slots {
        let binding = profile
            .slot_bindings
            .iter()
            .find(|b| b.slot_id == slot.id)
            .cloned();
        match binding {
            // 绑定进程仍存活 → 保留槽位与绑定
            Some(b)
                if live
                    .iter()
                    .any(|i| i.pid == b.pid && i.started_at == b.started_at) =>
            {
                kept_slots.push(slot);
                kept_bindings.push(b);
            }
            // 无绑定记录的槽位（非迁移来源）保留
            None => kept_slots.push(slot),
            // 绑定进程已死 → v2 历史残留，槽位与绑定一并丢弃
            Some(_) => {}
        }
    }
    profile.windows_slots = kept_slots;
    profile.slot_bindings = kept_bindings;
    write_config(file, &config)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_config(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("vxmo-config-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("aliases.json")
    }

    fn create_slot_with_binding(
        file: &Path,
        profile_id: &str,
        name: &str,
        pid: u32,
        started_at: u64,
    ) -> Result<InstanceSlot, String> {
        let _guard = lock_config();
        create_slot_with_binding_at(file, profile_id, name, pid, started_at)
    }

    fn rename_slot(file: &Path, profile_id: &str, slot_id: &str, name: &str) -> Result<(), String> {
        let _guard = lock_config();
        rename_slot_at(file, profile_id, slot_id, name)
    }

    fn delete_slot(file: &Path, profile_id: &str, slot_id: &str) -> Result<(), String> {
        let _guard = lock_config();
        delete_slot_at(file, profile_id, slot_id)
    }

    /// 测试用：在互斥区内追加一条槽位记录（并发写测试；固定 wechat 分区）
    fn add_slot_at(file: &Path, name: &str, pid: u32, started_at: u64) {
        let _guard = lock_config();
        let mut config = read_config(file).unwrap();
        let profile = config.profile_mut("wechat");
        let number = profile
            .windows_slots
            .iter()
            .map(|s| s.number)
            .max()
            .unwrap_or(0)
            + 1;
        let id = format!("test-{number}");
        profile.windows_slots.push(InstanceSlot {
            id: id.clone(),
            number,
            name: name.to_string(),
            created_at: number as u64,
        });
        profile.slot_bindings.push(SlotBinding {
            slot_id: id,
            pid,
            started_at,
        });
        write_config(file, &config).unwrap();
    }

    #[test]
    fn missing_file_returns_empty_v3() {
        let file = temp_config("missing");
        let config = read_config(&file).unwrap();
        assert_eq!(config.schema_version, SCHEMA_VERSION);
        assert!(config.profile("wechat").is_none());
    }

    /// 「分区缺失」兜底语义：无备注、空快照，不作为错误（wechat/sample 双 id
    /// 各验一遍，顺带钉死读侧按 profileId 隔离）
    fn assert_missing_partition_semantics(config: &ConfigFile) {
        assert!(main_alias_of(config, "wechat").is_none());
        assert!(main_alias_of(config, "sample").is_none());
        for profile_id in ["wechat", "sample"] {
            let snapshot = slot_snapshot_of(config, profile_id);
            assert!(snapshot.slots.is_empty(), "{profile_id} 应返回空槽位快照");
            assert!(
                snapshot.bindings.is_empty(),
                "{profile_id} 应返回空绑定快照"
            );
        }
    }

    #[test]
    fn alias_and_snapshot_fallback_when_file_missing() {
        let file = temp_config("no-file");
        let config = read_config(&file).unwrap();
        assert_missing_partition_semantics(&config);
    }

    #[test]
    fn alias_and_snapshot_fallback_when_no_partitions() {
        // v3 文件存在但 profiles 空表：同样命中「分区缺失」兜底路径
        let file = temp_config("no-partition");
        fs::write(&file, r#"{"schemaVersion":3,"profiles":{}}"#).unwrap();
        let config = read_config(&file).unwrap();
        assert_missing_partition_semantics(&config);
    }

    #[test]
    fn alias_and_snapshot_return_existing_partition() {
        // fixture 与 legacy 迁移测试逐字节相同：经 v1 迁移链到达「分区存在」状态
        let file = temp_config("has-partition");
        fs::write(
            &file,
            r#"{"main":"工作号","instances":[{"pid":1,"startedAt":2,"remark":"旧备注"}]}"#,
        )
        .unwrap();
        let config = read_config(&file).unwrap();
        assert_eq!(main_alias_of(&config, "wechat").as_deref(), Some("工作号"));
        let snapshot = slot_snapshot_of(&config, "wechat");
        assert_eq!(snapshot.slots.len(), 1);
        assert_eq!(snapshot.slots[0].name, "旧备注");
        assert_eq!(snapshot.bindings.len(), 1);
        assert_eq!(snapshot.bindings[0].pid, 1);
        assert_eq!(snapshot.bindings[0].started_at, 2);
        // 跨 profile 读隔离：仅有 wechat 数据时，sample 分区缺失读侧为空
        assert!(main_alias_of(&config, "sample").is_none());
        let sample_snapshot = slot_snapshot_of(&config, "sample");
        assert!(sample_snapshot.slots.is_empty());
        assert!(sample_snapshot.bindings.is_empty());
    }

    #[test]
    fn main_alias_of_filters_blank_and_wechat_marker() {
        // 读取侧过滤兜底：空白备注与 "WeChat" 标记值（大小写不敏感）均视为无备注
        let file = temp_config("alias-filter");
        fs::write(
            &file,
            r#"{"schemaVersion":3,"profiles":{"a":{"mainAlias":"   "},"b":{"mainAlias":"WeChat"},"c":{"mainAlias":"wechat"}}}"#,
        )
        .unwrap();
        let config = read_config(&file).unwrap();
        assert!(main_alias_of(&config, "a").is_none(), "空白备注应被过滤");
        assert!(
            main_alias_of(&config, "b").is_none(),
            "标记值 WeChat 应被过滤"
        );
        assert!(
            main_alias_of(&config, "c").is_none(),
            "标记值匹配大小写不敏感"
        );
    }

    #[test]
    fn legacy_flat_file_is_migrated_to_v3_with_slots() {
        let file = temp_config("legacy");
        fs::write(
            &file,
            r#"{"main":"工作号","instances":[{"pid":1,"startedAt":2,"remark":"旧备注"}]}"#,
        )
        .unwrap();
        let config = read_config(&file).unwrap();
        let wechat = config.profile("wechat").unwrap();
        assert_eq!(wechat.main_alias.as_deref(), Some("工作号"));
        assert_eq!(wechat.windows_slots.len(), 1);
        assert_eq!(wechat.windows_slots[0].name, "旧备注");
        assert_eq!(wechat.slot_bindings.len(), 1);
        assert_eq!(wechat.slot_bindings[0].pid, 1);
        assert_eq!(wechat.slot_bindings[0].started_at, 2);

        let written: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(written["schemaVersion"], 3);
        assert_eq!(
            written["profiles"]["wechat"]["windowsSlots"][0]["name"],
            "旧备注"
        );
        assert!(written["profiles"]["wechat"]
            .get("instanceRemarks")
            .is_none());
        assert!(written.get("main").is_none());
    }

    #[test]
    fn v2_file_is_migrated_to_v3() {
        let file = temp_config("v2");
        fs::write(
            &file,
            r#"{"schemaVersion":2,"profiles":{"wechat":{"mainAlias":"工作号","instanceRemarks":[{"pid":7,"startedAt":8,"remark":"客服A"}]}}}"#,
        )
        .unwrap();
        let config = read_config(&file).unwrap();
        let wechat = config.profile("wechat").unwrap();
        assert_eq!(wechat.main_alias.as_deref(), Some("工作号"));
        assert_eq!(wechat.windows_slots.len(), 1);
        assert_eq!(wechat.windows_slots[0].number, 1);
        assert_eq!(wechat.slot_bindings[0].slot_id, wechat.windows_slots[0].id);
    }

    #[test]
    fn slot_create_numbers_are_monotonic_and_capped() {
        let file = temp_config("slots");
        for i in 1..=50 {
            create_slot_with_binding(
                &file,
                "wechat",
                &format!("槽位 {i}"),
                1000 + i as u32,
                2000 + i as u64,
            )
            .unwrap();
        }
        let config = read_config(&file).unwrap();
        let numbers: Vec<u32> = config
            .profile("wechat")
            .unwrap()
            .windows_slots
            .iter()
            .map(|s| s.number)
            .collect();
        assert_eq!(numbers.first(), Some(&1));
        assert_eq!(numbers.last(), Some(&50));
        let error = create_slot_with_binding(&file, "wechat", "第 51 个", 99, 100).unwrap_err();
        assert!(error.contains("上限"), "unexpected: {error}");
    }

    #[test]
    fn rename_empty_clears_name_and_delete_prunes_binding() {
        let file = temp_config("slot-rename");
        let slot = create_slot_with_binding(&file, "wechat", "客服A", 42, 43).unwrap();
        rename_slot(&file, "wechat", &slot.id, "  ").unwrap();
        let config = read_config(&file).unwrap();
        assert_eq!(config.profile("wechat").unwrap().windows_slots[0].name, "");
        delete_slot(&file, "wechat", &slot.id).unwrap();
        let config = read_config(&file).unwrap();
        assert!(config.profile("wechat").unwrap().windows_slots.is_empty());
        assert!(config.profile("wechat").unwrap().slot_bindings.is_empty());
    }

    #[test]
    fn slot_ops_reject_foreign_profile_partition() {
        // 归属校验：槽位存在于 wechat 分区时，用其他 profile id 改名/删除必须被拒，
        // 且原槽位不受影响（防「传 profile B 的 id 删 profile A 的槽位」）
        let file = temp_config("foreign");
        let slot = create_slot_with_binding(&file, "wechat", "客服A", 42, 43).unwrap();
        let err = rename_slot(&file, "sample", &slot.id, "改名").unwrap_err();
        assert!(err.contains("不存在"), "unexpected: {err}");
        let err = delete_slot(&file, "sample", &slot.id).unwrap_err();
        assert!(err.contains("不存在"), "unexpected: {err}");
        // 失败操作后重新落盘读取：sample 分区从未被创建，wechat 槽位无损
        let config = read_config(&file).unwrap();
        assert!(config.profile("sample").is_none());
        let wechat = config.profile("wechat").unwrap();
        assert_eq!(wechat.windows_slots.len(), 1);
        assert_eq!(wechat.windows_slots[0].name, "客服A");
        // 正例：归属 profile 操作正常，效果落盘
        rename_slot(&file, "wechat", &slot.id, "改名").unwrap();
        let config = read_config(&file).unwrap();
        assert_eq!(
            config.profile("wechat").unwrap().windows_slots[0].name,
            "改名"
        );
        delete_slot(&file, "wechat", &slot.id).unwrap();
        let config = read_config(&file).unwrap();
        assert!(config.profile("wechat").unwrap().windows_slots.is_empty());
    }

    #[test]
    fn future_schema_version_is_refused_without_touching_file() {
        let file = temp_config("future");
        let original = r#"{"schemaVersion":99,"profiles":{}}"#;
        fs::write(&file, original).unwrap();
        let err = read_config(&file).unwrap_err();
        assert!(err.contains("高于当前支持"), "unexpected: {err}");
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
    }

    #[test]
    fn corrupt_file_is_quarantined_not_overwritten() {
        let file = temp_config("corrupt");
        fs::write(&file, "{not json").unwrap();
        let err = read_config(&file).unwrap_err();
        assert!(err.contains("配置文件解析失败"), "unexpected: {err}");
        assert!(
            !file.exists(),
            "corrupt file must be moved away before any write"
        );
        let dir = file.parent().unwrap();
        let backups: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("corrupt"))
            .collect();
        assert_eq!(backups.len(), 1);
        let backup = backups[0].path();
        assert_eq!(fs::read_to_string(&backup).unwrap(), "{not json");
    }

    #[test]
    fn upgrade_legacy_remarks_drops_dead_processes() {
        let file = temp_config("upgrade");
        fs::write(
            &file,
            r#"{"schemaVersion":2,"profiles":{"wechat":{"instanceRemarks":[{"pid":1,"startedAt":2,"remark":"旧号"},{"pid":3,"startedAt":4,"remark":"在线号"}]}}}"#,
        )
        .unwrap();
        upgrade_legacy_remarks_at(
            &file,
            "wechat",
            &[crate::platform::ProcessIdentity {
                pid: 3,
                started_at: 4,
            }],
        )
        .unwrap();
        let config = read_config(&file).unwrap();
        let wechat = config.profile("wechat").unwrap();
        assert_eq!(wechat.windows_slots.len(), 1);
        assert_eq!(wechat.windows_slots[0].name, "在线号");
        assert_eq!(wechat.slot_bindings[0].pid, 3);
        // 已是 v3 后再调用不再改动（即使传空存活表）
        upgrade_legacy_remarks_at(&file, "wechat", &[]).unwrap();
        assert_eq!(
            read_config(&file)
                .unwrap()
                .profile("wechat")
                .unwrap()
                .windows_slots
                .len(),
            1
        );
    }

    #[test]
    fn concurrent_updates_keep_all_records() {
        let file = temp_config("concurrent");
        let mut handles = Vec::new();
        for i in 0..50 {
            let file = file.clone();
            handles.push(std::thread::spawn(move || {
                add_slot_at(
                    &file,
                    &format!("备注-{i}"),
                    1000 + i as u32,
                    2000 + i as u64,
                );
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
        let config = read_config(&file).unwrap();
        let slots = &config.profile("wechat").unwrap().windows_slots;
        assert_eq!(slots.len(), 50);
        let unique: std::collections::BTreeSet<_> = slots.iter().map(|s| &s.name).collect();
        assert_eq!(unique.len(), 50, "records must not be overwritten");
    }
}
