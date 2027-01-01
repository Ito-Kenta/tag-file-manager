mod access;
mod cache;
mod commands;
mod error;
mod file_kind;
mod fingerprint;
mod folder;
mod fs_watch;
mod ignore;
mod media;
mod meta_commands;
mod meta_db;
mod metadata;
mod state;
#[cfg(test)]
mod thumb_gate;
mod thumbnail;

use crate::folder::is_dataless_path;
use media::{
    media_kind_for_path, plan_media_read, preview_path_allowed, read_planned_bytes,
    should_reject_cloud_only,
};
use state::AppState;
use tauri::Manager;

fn mime_for(path: &std::path::Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" | "heif" => "image/heic",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        _ => "application/octet-stream",
    }
}

fn media_response(
    status: u16,
    mime: &str,
    body: Vec<u8>,
    extra: &[(&str, String)],
) -> tauri::http::Response<Vec<u8>> {
    let mut builder = tauri::http::Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("Accept-Ranges", "bytes")
        .header("Access-Control-Allow-Origin", "*");
    for (key, value) in extra {
        builder = builder.header(*key, value);
    }
    builder.body(body).unwrap_or_else(|_| {
        tauri::http::Response::builder()
            .status(500)
            .body(Vec::new())
            .unwrap()
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .register_asynchronous_uri_scheme_protocol("media", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            std::thread::spawn(move || {
                let response = handle_media_request(&app, request);
                responder.respond(response);
            });
        })
        .setup(|app| {
            let state = AppState::new();
            app.asset_protocol_scope()
                .allow_directory(&state.cache_dir, true)?;
            app.manage(state);
            fs_watch::install(app.handle())?;
            metadata::install(app);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::activate_root,
            commands::list_folder,
            commands::list_folders,
            commands::cancel_thumbnails,
            commands::cancel_thumbnail_paths,
            commands::current_generation,
            commands::request_thumbnail,
            commands::probe_cloud_files,
            commands::cache_directory,
            meta_commands::metadata_db_path,
            meta_commands::upsert_file_fingerprint,
            meta_commands::get_file_metadata,
            meta_commands::set_file_metadata,
            meta_commands::rebind_file_metadata,
            meta_commands::set_file_full_hash,
            meta_commands::list_all_tags,
            meta_commands::get_tags_for_paths,
            meta_commands::bulk_add_tags,
            meta_commands::bulk_remove_tags,
            meta_commands::open_source_url,
            ignore::get_ignore_patterns,
            ignore::set_ignore_patterns,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

fn handle_media_request(
    app: &tauri::AppHandle,
    request: tauri::http::Request<Vec<u8>>,
) -> tauri::http::Response<Vec<u8>> {
    let raw_path = request.uri().path();
    let without_slash = raw_path.strip_prefix('/').unwrap_or(raw_path);
    let decoded = percent_encoding::percent_decode(without_slash.as_bytes())
        .decode_utf8_lossy()
        .into_owned();
    let path = std::path::PathBuf::from(decoded);
    let path = match std::fs::canonicalize(&path) {
        Ok(path) => path,
        Err(_) => return media_response(404, "text/plain", b"not found".to_vec(), &[]),
    };

    let state = app.state::<AppState>();
    let root = state.require_root().ok();
    let access = state.access.lock().expect("access lock");
    let allowed = preview_path_allowed(root.as_deref(), &state.cache_dir, &path)
        && (crate::access::path_is_within(&state.cache_dir, &path)
            || access.allows_user_path(&path));
    drop(access);
    if !allowed {
        return media_response(403, "text/plain", b"forbidden".to_vec(), &[]);
    }

    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(_) => return media_response(404, "text/plain", b"not found".to_vec(), &[]),
    };
    if should_reject_cloud_only(is_dataless_path(Some(&path), &meta)) {
        return media_response(
            403,
            "text/plain",
            b"cloud-only file is not downloaded".to_vec(),
            &[],
        );
    }
    let total = meta.len();
    let range = request.headers().get("range").and_then(|v| v.to_str().ok());
    let plan = match plan_media_read(total, range, media_kind_for_path(&path)) {
        Ok(plan) => plan,
        Err(()) => {
            return media_response(
                416,
                "text/plain",
                Vec::new(),
                &[("Content-Range", format!("bytes */{total}"))],
            )
        }
    };

    if request.method() == tauri::http::Method::HEAD {
        return media_response(
            200,
            mime_for(&path),
            Vec::new(),
            &[("Content-Length", total.to_string())],
        );
    }

    match read_planned_bytes(&path, &plan) {
        Ok(body) => {
            if plan.status == 206 {
                media_response(
                    206,
                    mime_for(&path),
                    body,
                    &[
                        (
                            "Content-Range",
                            format!("bytes {}-{}/{}", plan.start, plan.end, plan.total),
                        ),
                        ("Content-Length", plan.len().to_string()),
                    ],
                )
            } else {
                let length = if plan.reads_entire_file() {
                    plan.total
                } else {
                    plan.len()
                };
                media_response(
                    200,
                    mime_for(&path),
                    body,
                    &[("Content-Length", length.to_string())],
                )
            }
        }
        Err(_) => media_response(500, "text/plain", b"read error".to_vec(), &[]),
    }
}
