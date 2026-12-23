#![forbid(unsafe_code)]

mod api;
mod photo;
mod preview;
mod recording;

fn main() -> Result<(), tauri::Error> {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(preview::Preview::default())
        .invoke_handler(tauri::generate_handler![
            api::list_devices,
            api::inspect_device,
            api::set_camera_control,
            photo::save_preview_photo,
            preview::start_preview,
            preview::preview_status,
            preview::preview_frame,
            preview::stop_preview,
            preview::start_recording,
            preview::stop_recording,
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                preview::close_requested(window, api);
            }
        })
        .run(tauri::generate_context!())
}
