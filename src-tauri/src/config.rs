//! 本地小配置（如主程序备注名），存于应用配置目录的 aliases.json。
//! 注意：这只影响本工具内的显示，不触碰微信本体。
//!
//! Schema v2：`{ schemaVersion, profiles: { wechat: { mainAlias, instanceRemarks } } }`。
//! 旧版平铺结构（`main` / `instances`）读取时自动迁移并原子写回。
//! 所有读改写在同一进程内互斥，临时文件唯一命名并 fsync 后 rename。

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

const SCHEMA_VERSION: u32 = 2;
const WECHAT_PROFILE: &str = "wechat";

/// Windows 运行实例的临时备注（按 pid + 启动时间匹配，进程关闭即失效）
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct InstanceRemark {
    pub pid: u32,
    pub started_at: u64,
    pub remark: String,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
struct ProfileConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    main_alias: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    instance_remarks: Vec<InstanceRemark>,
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

    fn wechat(&self) -> Option<&ProfileConfig> {
        self.profiles.get(WECHAT_PROFILE)
    }

    fn wechat_mut(&mut self) -> &mut ProfileConfig {
        self.profiles.entry(WECHAT_PROFILE.to_string()).or_default()
    }
}

/// 旧版（无 schemaVersion）平铺结构
#[derive(serde::Deserialize, Debug, Default)]
struct LegacyAliases {
    #[serde(default)]
    main: Option<String>,
    #[serde(default)]
    instances: Vec<InstanceRemark>,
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
/// 旧版结构自动迁移并写回 v2。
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
        None => {
            let legacy: LegacyAliases = serde_json::from_value(value)
                .map_err(|e| format!("旧版配置解析失败：{e}（原文件未改动）"))?;
            let mut config = ConfigFile::empty();
            config.profiles.insert(
                WECHAT_PROFILE.to_string(),
                ProfileConfig {
                    main_alias: legacy.main,
                    instance_remarks: legacy.instances,
                },
            );
            LoadedConfig {
                config,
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

/// 原子写 v2：唯一临时文件 → fsync → rename → 父目录 fsync。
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

pub fn main_alias(app: &tauri::AppHandle) -> Result<Option<String>, String> {
    with_config(app, |file| {
        let config = read_config(file)?;
        // 兼容旧版本可能已写入的 "WeChat" 备注：读取侧一并过滤（写入侧已拒绝该值）
        Ok(config
            .wechat()
            .and_then(|p| p.main_alias.clone())
            .filter(|s| !s.trim().is_empty() && !s.trim().eq_ignore_ascii_case("WeChat")))
    })
}

pub fn set_main_alias(app: &tauri::AppHandle, name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    // "WeChat" 是后端「无备注」的标记值（前端按此映射 i18n 显示名），
    // 用户设置同名备注会与标记值混淆，故拒绝（大小写不敏感）
    if trimmed.eq_ignore_ascii_case("WeChat") {
        return Err("备注名不能为 WeChat，会与主程序默认显示名冲突".into());
    }
    with_config(app, |file| {
        let mut config = read_config(file)?;
        // 保留现有的实例备注，避免整体覆盖丢失
        config.wechat_mut().main_alias = Some(trimmed.to_string());
        write_config(file, &config)
    })
}

/// 列出所有 Windows 实例备注（可能包含已退出进程的残留项，由前端按 pid+时间匹配过滤）
pub fn list_instance_remarks(app: &tauri::AppHandle) -> Result<Vec<InstanceRemark>, String> {
    with_config(app, |file| {
        Ok(read_config(file)?
            .wechat()
            .map(|p| p.instance_remarks.clone())
            .unwrap_or_default())
    })
}

/// 设置单个实例备注：同一 pid+启动时间视为同一实例，upsert；空备注 = 删除该条
pub fn set_instance_remark(
    app: &tauri::AppHandle,
    pid: u32,
    started_at: u64,
    remark: &str,
) -> Result<(), String> {
    let trimmed = remark.trim();
    with_config(app, |file| {
        let mut config = read_config(file)?;
        let profile = config.wechat_mut();
        profile
            .instance_remarks
            .retain(|r| !(r.pid == pid && r.started_at == started_at));
        if !trimmed.is_empty() {
            profile.instance_remarks.push(InstanceRemark {
                pid,
                started_at,
                remark: trimmed.to_string(),
            });
        }
        // 上限 50 条，超出丢最旧的，防止无限增长
        if profile.instance_remarks.len() > 50 {
            let drop = profile.instance_remarks.len() - 50;
            profile.instance_remarks.drain(0..drop);
        }
        write_config(file, &config)
    })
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

    /// 测试用：在互斥区内对指定文件执行读改写
    fn update_at(file: &Path, remark: &str) {
        let _guard = lock_config();
        let mut config = read_config(file).unwrap();
        let profile = config.wechat_mut();
        profile.instance_remarks.push(InstanceRemark {
            pid: 1000,
            started_at: 2000,
            remark: remark.to_string(),
        });
        write_config(file, &config).unwrap();
    }

    #[test]
    fn missing_file_returns_empty_v2() {
        let file = temp_config("missing");
        let config = read_config(&file).unwrap();
        assert_eq!(config.schema_version, SCHEMA_VERSION);
        assert!(config.wechat().is_none());
    }

    #[test]
    fn legacy_flat_file_is_migrated_to_v2() {
        let file = temp_config("legacy");
        fs::write(
            &file,
            r#"{"main":"工作号","instances":[{"pid":1,"startedAt":2,"remark":"旧备注"}]}"#,
        )
        .unwrap();
        let config = read_config(&file).unwrap();
        let wechat = config.wechat().unwrap();
        assert_eq!(wechat.main_alias.as_deref(), Some("工作号"));
        assert_eq!(wechat.instance_remarks.len(), 1);

        let written: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(written["schemaVersion"], 2);
        assert_eq!(written["profiles"]["wechat"]["mainAlias"], "工作号");
        assert!(written.get("main").is_none());
    }

    #[test]
    fn v2_file_round_trips() {
        let file = temp_config("v2");
        fs::write(
            &file,
            r#"{"schemaVersion":2,"profiles":{"wechat":{"mainAlias":"工作号","instanceRemarks":[]}}}"#,
        )
        .unwrap();
        let config = read_config(&file).unwrap();
        assert_eq!(
            config.wechat().unwrap().main_alias.as_deref(),
            Some("工作号")
        );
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
    fn concurrent_updates_keep_all_records() {
        let file = temp_config("concurrent");
        let mut handles = Vec::new();
        for i in 0..40 {
            let file = file.clone();
            handles.push(std::thread::spawn(move || {
                update_at(&file, &format!("备注-{i}"));
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
        let config = read_config(&file).unwrap();
        let remarks = &config.wechat().unwrap().instance_remarks;
        assert_eq!(remarks.len(), 40);
        let unique: std::collections::BTreeSet<_> = remarks.iter().map(|r| &r.remark).collect();
        assert_eq!(unique.len(), 40, "records must not be overwritten");
    }
}
