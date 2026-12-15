mod commands;
mod config;
mod gh_star;
mod platform;
pub mod profiles;
pub mod remote;

#[cfg(test)]
mod walkthrough;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .invoke_handler(tauri::generate_handler![
            commands::detect_profile,
            commands::list_profiles,
            commands::check_remote_status,
            commands::list_launch_targets,
            commands::launch_instance,
            commands::activate_instance,
            commands::terminate_instance,
            commands::generate_copy,
            commands::rename_copy,
            commands::delete_copy,
            commands::rebuild_copy,
            commands::rebuild_all,
            commands::set_main_alias,
            commands::rename_instance_slot,
            commands::delete_instance_slot,
            commands::adopt_instance,
            commands::open_url,
            gh_star::gh_star_status,
            gh_star::gh_star_repo,
        ])
        .setup(|app| {
            // Windows 自绘 Fluent 标题栏：去掉系统边框，拖拽/窗口控制由前端实现
            if cfg!(windows) {
                use tauri::Manager;
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.set_decorations(false);
                }
            }
            // macOS：恢复上次中断的改名/重建事务（journal 扫描）
            #[cfg(target_os = "macos")]
            platform::macos::recover_pending_operations();
            // 升级首启：v2 临时备注只保留仍存活的进程，防止幽灵“已关闭”槽位
            // （失败时回退到读取时的自动迁移，只是可能多出历史残留槽位）
            // 升级迁移是微信口径：v1.6 只有多应用注册前，写死内置微信 profile id
            let live = platform::provider::live_identities("wechat");
            let _ = config::upgrade_legacy_remarks(app.handle(), "wechat", &live);
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
