mod cache;
mod commands;
mod error;
mod file_kind;
mod folder;
mod state;
mod thumbnail;

use state::AppState;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let state = AppState::new();
            app.asset_protocol_scope()
                .allow_directory(&state.cache_dir, true)?;
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::activate_root,
            commands::list_folder,
            commands::list_folders,
            commands::cancel_thumbnails,
            commands::current_generation,
            commands::request_thumbnail,
            commands::cache_directory,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
