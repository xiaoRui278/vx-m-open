//! 加载管线第三段：schema 反序列化后的参数完整性与组合合法性校验，
//! 内置 profile 与 v1.7 外部 profile 共用。

use super::strategy;
use super::AppProfile;

pub(crate) fn validate(p: &AppProfile) -> Result<(), String> {
    if p.schema_version == 0 {
        return Err("schemaVersion 必须大于 0".into());
    }
    if p.id.trim().is_empty() {
        return Err("id 不能为空".into());
    }
    if p.name.zh.trim().is_empty() || p.name.en.trim().is_empty() {
        return Err("name 中英文均不能为空".into());
    }
    // capabilities ↔ 平台策略交叉校验：声明了能力，就必须至少有一个平台块支持该操作；
    // 两平台全不支持却声明 = 自相矛盾（canCreate 无策略对应物、canGroup 恒 false，均不校验）
    if p.capabilities.can_delete
        && p.macos
            .iter()
            .map(|m| m.delete)
            .chain(p.windows.iter().map(|w| w.delete))
            .all(|d| d == strategy::DeleteStrategy::Unsupported)
    {
        return Err("capabilities.canDelete=true 但所有平台块的 delete 均不支持".into());
    }
    if p.capabilities.can_rebuild
        && p.macos
            .iter()
            .map(|m| m.rebuild)
            .chain(p.windows.iter().map(|w| w.rebuild))
            .all(|r| r == strategy::RebuildStrategy::Unsupported)
    {
        return Err("capabilities.canRebuild=true 但所有平台块的 rebuild 均不支持".into());
    }
    if let Some(m) = &p.macos {
        match m.multi_instance.strategy {
            strategy::MultiInstanceStrategy::Clone => {
                if m.multi_instance.data_dir_patch.is_some()
                    || !m.multi_instance.updater_paths.is_empty()
                    || m.multi_instance.max_instances.is_some()
                {
                    return Err(
                        "macOS Clone 模型不应声明 dataDirPatch/updaterPaths/maxInstances".into(),
                    );
                }
            }
            strategy::MultiInstanceStrategy::ElectronPatch => {
                let Some(patch) = &m.multi_instance.data_dir_patch else {
                    return Err("macOS ElectronPatch 需要声明 dataDirPatch".into());
                };
                if patch.from.is_empty() || patch.from.len() != patch.to.len() {
                    return Err(
                        "macOS ElectronPatch：dataDirPatch 的 from/to 必须非空且等长".into(),
                    );
                }
                if patch.from == patch.to {
                    return Err(
                        "macOS ElectronPatch：dataDirPatch 的 to 不得与 from 相同（no-op 补丁）"
                            .into(),
                    );
                }
                if m.multi_instance.updater_paths.is_empty() {
                    return Err(
                        "macOS ElectronPatch 需要声明 updaterPaths（封堵内置更新器）".into(),
                    );
                }
                // updaterPaths 为组件级路径后缀匹配：纯文件名声明会误伤全树
                // 同名文件，加载期即拒绝
                if m.multi_instance
                    .updater_paths
                    .iter()
                    .any(|p| !p.contains('/'))
                {
                    return Err(
                        "macOS ElectronPatch：updaterPaths 各项需含路径分隔符「/」（后缀匹配，纯文件名会误伤全树同名文件）"
                            .into(),
                    );
                }
                // 本地默认实例数上限：声明即须 ≥ 2（总实例数含主程序，1 = 不许有副本，
                // 与副本模型自相矛盾）；未声明 = None（远程清单 maxInstances 优先，本地兜底）
                if let Some(n) = m.multi_instance.max_instances {
                    if n < 2 {
                        return Err(
                            "macOS ElectronPatch：maxInstances 必须 ≥ 2（总实例数上限，含主程序）"
                                .into(),
                        );
                    }
                }
            }
            strategy::MultiInstanceStrategy::None => {
                return Err("macOS 不支持 None 多开".into());
            }
            strategy::MultiInstanceStrategy::Mutex => {
                return Err("macOS 不支持 Mutex 多开".into());
            }
        }
        // 走到这里 strategy 必为 Clone 或 ElectronPatch（其余分支已在上方 match 拒绝），
        // 两者均为副本模型，统一要求 OpenApp 启动/激活（ElectronPatch 启动复用 OpenApp）
        if m.launch != strategy::LaunchStrategy::OpenApp
            || m.activate != strategy::ActivateStrategy::OpenApp
        {
            return Err("macOS 仅支持 OpenApp 启动/激活组合".into());
        }
        // Clone 与 ElectronPatch 均以克隆副本方式重建，rebuild/delete 约束一致
        if m.delete == strategy::DeleteStrategy::RemoveDir
            || m.rebuild != strategy::RebuildStrategy::CloneReplace
        {
            return Err(
                "macOS 副本模型（Clone/ElectronPatch）要求 rebuild=CloneReplace 且 delete 不得为 RemoveDir"
                    .into(),
            );
        }
        let d = &m.detect;
        if d.app_names.is_empty() || d.search_dirs.is_empty() {
            return Err("macOS detect：appNames / searchDirs 不能为空".into());
        }
        if d.bundle_id_prefix.trim().is_empty()
            || d.executable_suffix.trim().is_empty()
            || d.version_key.trim().is_empty()
        {
            return Err(
                "macOS detect：bundleIdPrefix / executableSuffix / versionKey 不能为空".into(),
            );
        }
        let mi = &m.multi_instance;
        if !mi.bundle_id_pattern.contains("{n}") {
            return Err("macOS multiInstance：bundleIdPattern 必须含 {n} 占位".into());
        }
        if mi.bundle_id_start_at < 2 {
            return Err("macOS multiInstance：bundleIdStartAt 必须 ≥ 2（主程序占 1）".into());
        }
        if mi.display_name_keys.is_empty() {
            return Err("macOS multiInstance：displayNameKeys 不能为空".into());
        }
        if m.terminate.strategy == strategy::TerminateStrategy::SigtermThenKill
            && (m.terminate.grace_ms == 0
                || m.terminate.poll_interval_ms == 0
                || m.terminate.max_polls == 0)
        {
            return Err("macOS terminate：SigtermThenKill 需要正数的 grace/poll 参数".into());
        }
    }
    if let Some(w) = &p.windows {
        match w.multi_instance.strategy {
            strategy::MultiInstanceStrategy::Mutex => {
                if w.launch != strategy::LaunchStrategy::SuspendedThenCloseMutex {
                    return Err("Windows Mutex 多开要求 launch=SuspendedThenCloseMutex".into());
                }
                if w.multi_instance.mutex_marks.is_empty() {
                    return Err("Windows multiInstance：mutexMarks 不能为空".into());
                }
            }
            strategy::MultiInstanceStrategy::None => {
                // Direct 启动已由引擎实现（windows.rs launch_direct），无需互斥体处理
                if w.launch != strategy::LaunchStrategy::Direct {
                    return Err("Windows None 多开要求 launch=Direct".into());
                }
                if !w.multi_instance.mutex_marks.is_empty() {
                    return Err("Windows None 多开不应声明 mutexMarks".into());
                }
            }
            strategy::MultiInstanceStrategy::Clone => {
                return Err("Windows 不支持 Clone 多开".into());
            }
            strategy::MultiInstanceStrategy::ElectronPatch => {
                return Err("Windows 不支持 ElectronPatch 多开".into());
            }
        }
        if w.activate != strategy::ActivateStrategy::FocusWindowByPid {
            return Err("Windows 当前仅支持 FocusWindowByPid 激活".into());
        }
        let d = &w.detect;
        if d.exe_names.is_empty() || d.registry_keys.is_empty() || d.fallback_dirs.is_empty() {
            return Err("Windows detect：exeNames / registryKeys / fallbackDirs 不能为空".into());
        }
        if d.install_path_value.trim().is_empty() {
            return Err("Windows detect：installPathValue 不能为空".into());
        }
        if w.terminate.strategy == strategy::TerminateStrategy::TerminateProcess
            && w.terminate.grace_ms == 0
        {
            return Err("Windows terminate：TerminateProcess 需要正数的 graceMs".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::{builtin, schema};

    /// 内置微信 profile 必须通过自检且关键参数与溯源值一致
    #[test]
    fn builtin_wechat_valid() {
        let p = builtin();
        assert_eq!(p.id, "wechat");
        assert_eq!(p.schema_version, 1);
        let m = p.macos.as_ref().unwrap();
        assert_eq!(m.detect.bundle_id_prefix, "com.tencent.xinWeChat");
        assert_eq!(m.multi_instance.bundle_id_start_at, 2);
        assert_eq!(m.terminate.grace_ms, 2000);
        assert_eq!(m.terminate.max_polls, 13);
        let w = p.windows.as_ref().unwrap();
        assert_eq!(w.multi_instance.mutex_marks.len(), 3);
        assert_eq!(w.detect.fallback_dirs.len(), 3);
        validate(p).unwrap();
    }

    #[test]
    fn reject_unsupported_strategy_combos() {
        let mut p = builtin().clone();
        // macOS + None 多开 = 不支持
        if let Some(m) = p.macos.as_mut() {
            m.multi_instance.strategy = strategy::MultiInstanceStrategy::None;
        }
        let err = validate(&p).unwrap_err();
        assert!(err.contains("macOS"), "实际错误：{err}");
        let mut p = builtin().clone();
        // Windows + Clone 多开 = 不支持
        if let Some(w) = p.windows.as_mut() {
            w.multi_instance.strategy = strategy::MultiInstanceStrategy::Clone;
        }
        let err = validate(&p).unwrap_err();
        assert!(err.contains("Windows 不支持 Clone"), "实际错误：{err}");
        let mut p = builtin().clone();
        // Windows None 多开但 launch 仍是关互斥体 = 不支持
        if let Some(w) = p.windows.as_mut() {
            w.multi_instance.strategy = strategy::MultiInstanceStrategy::None;
        }
        let err = validate(&p).unwrap_err();
        assert!(err.contains("Direct"), "实际错误：{err}");
    }

    #[test]
    fn wechat_capabilities_declared() {
        assert_eq!(
            builtin().capabilities,
            schema::Capabilities {
                can_create: true,
                can_delete: true,
                can_rebuild: true,
                can_group: false,
            }
        );
    }

    #[test]
    fn reject_can_delete_without_platform_delete_support() {
        // 两平台 delete 均 Unsupported 却声明 canDelete = 自相矛盾
        let mut p = builtin().clone();
        if let Some(m) = p.macos.as_mut() {
            m.delete = strategy::DeleteStrategy::Unsupported;
        }
        if let Some(w) = p.windows.as_mut() {
            w.delete = strategy::DeleteStrategy::Unsupported;
        }
        let err = validate(&p).unwrap_err();
        assert!(err.contains("canDelete"), "实际错误：{err}");
    }

    #[test]
    fn electron_patch_requires_data_dir_patch_fields() {
        let mut p = builtin().clone();
        if let Some(m) = p.macos.as_mut() {
            m.multi_instance.strategy = strategy::MultiInstanceStrategy::ElectronPatch;
        }
        let err = validate(&p).unwrap_err();
        assert!(err.contains("ElectronPatch"), "实际错误：{err}");
    }

    #[test]
    fn electron_patch_rejects_unequal_length_patch() {
        let mut p = builtin().clone();
        if let Some(m) = p.macos.as_mut() {
            m.multi_instance.strategy = strategy::MultiInstanceStrategy::ElectronPatch;
            m.multi_instance.data_dir_patch = Some(schema::DataDirPatch {
                from: "LarkShell".into(),
                to: "Lark".into(), // 不等长
            });
            m.multi_instance.updater_paths = vec!["Contents/Frameworks/darwin_updater".into()];
        }
        let err = validate(&p).unwrap_err();
        assert!(err.contains("等长"), "实际错误：{err}");
    }

    #[test]
    fn electron_patch_rejects_no_op_patch() {
        let mut p = builtin().clone();
        if let Some(m) = p.macos.as_mut() {
            m.multi_instance.strategy = strategy::MultiInstanceStrategy::ElectronPatch;
            m.multi_instance.data_dir_patch = Some(schema::DataDirPatch {
                from: "LarkShell".into(),
                to: "LarkShell".into(), // 与 from 相同 = no-op 补丁
            });
            m.multi_instance.updater_paths = vec!["Contents/Frameworks/darwin_updater".into()];
        }
        let err = validate(&p).unwrap_err();
        assert!(err.contains("no-op"), "实际错误：{err}");
    }

    #[test]
    fn clone_strategy_must_not_declare_patch_fields() {
        let mut p = builtin().clone();
        if let Some(m) = p.macos.as_mut() {
            m.multi_instance.data_dir_patch = Some(schema::DataDirPatch {
                from: "LarkShell".into(),
                to: "LarkShe1l".into(),
            });
        }
        let err = validate(&p).unwrap_err();
        assert!(err.contains("dataDirPatch"), "实际错误：{err}");
    }

    #[test]
    fn clone_strategy_must_not_declare_updater_paths() {
        // Clone 分支半分支用例：只声明 updaterPaths（dataDirPatch 为 None）同样拒绝
        let mut p = builtin().clone();
        if let Some(m) = p.macos.as_mut() {
            m.multi_instance.updater_paths = vec!["Contents/Frameworks/darwin_updater".into()];
        }
        let err = validate(&p).unwrap_err();
        assert!(err.contains("dataDirPatch"), "实际错误：{err}");
    }

    #[test]
    fn clone_strategy_must_not_declare_max_instances() {
        // Clone 分支半分支用例：只声明 maxInstances（微信 Clone 不声明上限）同样拒绝
        let mut p = builtin().clone();
        if let Some(m) = p.macos.as_mut() {
            m.multi_instance.max_instances = Some(2);
        }
        let err = validate(&p).unwrap_err();
        assert!(err.contains("maxInstances"), "实际错误：{err}");
    }

    #[test]
    fn builtin_lark_max_instances_valid() {
        // 内置飞书 profile：ElectronPatch + maxInstances=2 的合法正组合，
        // 经全管线（load_profile_json 含 validate）放行
        let p = crate::profiles::registry::get("lark").unwrap();
        let mi = &p.macos.as_ref().unwrap().multi_instance;
        assert_eq!(mi.strategy, strategy::MultiInstanceStrategy::ElectronPatch);
        assert_eq!(mi.max_instances, Some(2));
        validate(p).unwrap();
    }

    #[test]
    fn electron_patch_rejects_max_instances_below_two() {
        // ElectronPatch 声明 maxInstances<2 = 总实例只剩主程序，与副本模型自相矛盾
        let mut p = builtin().clone();
        if let Some(m) = p.macos.as_mut() {
            m.multi_instance.strategy = strategy::MultiInstanceStrategy::ElectronPatch;
            m.multi_instance.data_dir_patch = Some(schema::DataDirPatch {
                from: "LarkShell".into(),
                to: "LarkShe1l".into(),
            });
            m.multi_instance.updater_paths = vec!["Contents/Frameworks/darwin_updater".into()];
            m.multi_instance.max_instances = Some(1);
        }
        let err = validate(&p).unwrap_err();
        assert!(err.contains("maxInstances"), "实际错误：{err}");
    }

    #[test]
    fn electron_patch_max_instances_two_accepted() {
        // maxInstances=2（飞书首发口径）在合法 ElectronPatch 组合下放行
        let mut p = builtin().clone();
        if let Some(m) = p.macos.as_mut() {
            m.multi_instance.strategy = strategy::MultiInstanceStrategy::ElectronPatch;
            m.multi_instance.data_dir_patch = Some(schema::DataDirPatch {
                from: "LarkShell".into(),
                to: "LarkShe1l".into(),
            });
            m.multi_instance.updater_paths = vec!["Contents/Frameworks/darwin_updater".into()];
            m.multi_instance.max_instances = Some(2);
        }
        let r = validate(&p);
        assert!(r.is_ok(), "maxInstances=2 合法组合被拒绝：{:?}", r);
    }

    #[test]
    fn electron_patch_rejected_on_windows() {
        let mut p = builtin().clone();
        if let Some(w) = p.windows.as_mut() {
            w.multi_instance.strategy = strategy::MultiInstanceStrategy::ElectronPatch;
        }
        let err = validate(&p).unwrap_err();
        assert!(err.contains("ElectronPatch"), "实际错误：{err}");
    }

    #[test]
    fn electron_patch_valid_combo_accepted() {
        let mut p = builtin().clone();
        if let Some(m) = p.macos.as_mut() {
            m.multi_instance.strategy = strategy::MultiInstanceStrategy::ElectronPatch;
            m.multi_instance.data_dir_patch = Some(schema::DataDirPatch {
                from: "LarkShell".into(),
                to: "LarkShe1l".into(),
            });
            m.multi_instance.updater_paths = vec!["Contents/Frameworks/darwin_updater".into()];
        }
        let r = validate(&p);
        assert!(r.is_ok(), "合法 ElectronPatch 组合被拒绝：{:?}", r);
    }

    #[test]
    fn electron_patch_rejects_updater_path_without_separator() {
        // updaterPaths 为组件级后缀匹配：纯文件名声明会误伤全树同名文件，
        // 加载期即拒绝（错误文案需含「需含路径分隔符」）
        let mut p = builtin().clone();
        if let Some(m) = p.macos.as_mut() {
            m.multi_instance.strategy = strategy::MultiInstanceStrategy::ElectronPatch;
            m.multi_instance.data_dir_patch = Some(schema::DataDirPatch {
                from: "LarkShell".into(),
                to: "LarkShe1l".into(),
            });
            m.multi_instance.updater_paths = vec!["darwin_updater".into()];
        }
        let err = validate(&p).unwrap_err();
        assert!(err.contains("需含路径分隔符"), "实际错误：{err}");
    }

    #[test]
    fn accept_windows_none_direct_combo() {
        // Windows None 多开 + Direct 启动的合法正组合必须放行
        let mut p = builtin().clone();
        if let Some(w) = p.windows.as_mut() {
            w.multi_instance.strategy = strategy::MultiInstanceStrategy::None;
            w.multi_instance.mutex_marks = vec![];
            w.launch = strategy::LaunchStrategy::Direct;
        }
        assert_eq!(
            p.windows.as_ref().unwrap().activate,
            strategy::ActivateStrategy::FocusWindowByPid
        );
        validate(&p).unwrap();
    }
}
