// No console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bedrock;
mod commands;
mod content;
mod contents;
mod data_folder;
mod game;
mod geyser;
mod packs;
mod servers;
mod settings;
mod skins;
mod state;
mod tasks;
mod updates;

use std::sync::Arc;
use std::time::Instant;
use tauri::{Emitter, Manager};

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
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updates::Updates::default())
        .setup(move |app| {
            let state = match state::AppState::new(started) {
                Ok(s) => s,
                Err(e) => {
                    // No window yet: without this the app would just not open.
                    data_folder::show_error(&e);
                    std::process::exit(1);
                }
            };
            tracing::info!(data = %state.layout.root().display(), setup_ms = started.elapsed().as_millis() as u64, "core ready");
            app.manage(Arc::new(state));
            Ok(())
        })
        .on_window_event(|window, event| {
            // Quitting would leave servers behind with nobody at the console.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if servers::any_running(&window.state::<Arc<state::AppState>>()) {
                    api.prevent_close();
                    let _ = window.emit("close-blocked", ());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_ready,
            commands::app_info,
            updates::update_supported,
            updates::update_check,
            updates::update_install,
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
            data_folder::data_folder_status,
            data_folder::data_folder_check,
            data_folder::data_folder_change,
            data_folder::data_folder_delete_old,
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
            commands::java_releases,
            commands::java_install,
            commands::java_remove,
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
            content::content_icon,
            content::content_suggest,
            content::content_plan,
            content::content_install,
            content::content_set_enabled,
            content::content_remove,
            content::content_updates,
            content::content_apply_updates,
            content::content_add_files,
            content::open_content_folder,
            packs::pack_read_file,
            packs::pack_fetch,
            packs::pack_install,
            packs::pack_status,
            packs::pack_get_missing,
            packs::pack_dismiss_missing,
            packs::pack_versions,
            packs::pack_plan_update,
            packs::pack_apply_update,
            packs::instance_game_entries,
            packs::pack_export,
            contents::worlds_list,
            contents::world_backup,
            contents::world_backups,
            contents::world_restore,
            contents::world_backup_delete,
            contents::world_delete,
            contents::world_open_folder,
            contents::screenshots_list,
            contents::screenshot_delete,
            contents::screenshot_open,
            contents::servers_list,
            contents::servers_save,
            contents::server_ping,
            bedrock::bedrock_installed,
            bedrock::bedrock_launch,
            bedrock::bedrock_join,
            geyser::geyser_support,
            geyser::server_bedrock_set,
            servers::servers_all,
            servers::servers_states,
            servers::server_details,
            servers::server_suggest,
            servers::server_mod_sides,
            servers::server_create,
            servers::server_update,
            servers::server_accept_eula,
            servers::server_delete,
            servers::server_open,
            servers::server_make_client,
            servers::server_repair,
            servers::server_set_icon,
            servers::server_start,
            servers::server_command,
            servers::server_stop,
            servers::server_kill,
            servers::servers_stop_and_quit,
            servers::server_players,
            servers::server_player,
            servers::server_backups,
            servers::server_backup,
            servers::server_restore,
            servers::server_backup_delete,
            servers::server_new_world,
            skins::skins_list,
            skins::skins_add,
            skins::skins_update,
            skins::skins_remove,
            skins::skins_texture,
            skins::account_wardrobe,
            skins::account_wear_skin,
            skins::account_reset_skin,
            skins::account_set_cape,
        ])
        .run(tauri::generate_context!())
        .expect("failed to start the application");
}
