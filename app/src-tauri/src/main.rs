// No console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod content;
mod game;
mod settings;
mod state;
mod tasks;

use std::sync::Arc;
use std::time::Instant;
use tauri::Manager;

fn main() {
    let started = Instant::now();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,tao=warn,wry=warn".into()),
        )
        .init();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let state = state::AppState::new(started).map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;
            tracing::info!(data = %state.layout.root().display(), setup_ms = started.elapsed().as_millis() as u64, "core ready");
            app.manage(Arc::new(state));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_ready,
            commands::app_info,
            commands::list_instances,
            commands::categories,
            commands::sync_instances,
            commands::get_instance,
            commands::create_instance,
            commands::update_instance,
            commands::clone_instance,
            commands::delete_instance,
            commands::open_instance_folder,
            commands::open_data_folder,
            commands::set_instance_icon,
            commands::instance_icon,
            commands::list_versions,
            commands::loader_versions,
            commands::launch_instance,
            commands::stop_instance,
            commands::running_instances,
            commands::game_log,
            commands::repair_instance,
            commands::tasks_snapshot,
            commands::clear_finished_tasks,
            commands::accounts_list,
            commands::account_login_start,
            commands::open_url,
            commands::account_remove,
            commands::account_set_default,
            commands::get_settings,
            commands::save_settings,
            commands::java_list,
            commands::set_background,
            commands::clear_background,
            commands::background_src,
            content::curseforge_status,
            content::set_curseforge_key,
            content::content_categories,
            content::content_search,
            content::content_project,
            content::content_versions,
            content::content_list,
            content::content_plan,
            content::content_install,
            content::content_set_enabled,
            content::content_remove,
            content::content_updates,
            content::content_apply_updates,
            content::content_add_files,
            content::open_content_folder,
        ])
        .run(tauri::generate_context!())
        .expect("failed to start the application");
}
