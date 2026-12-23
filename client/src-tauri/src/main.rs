#![forbid(unsafe_code)]

mod api;
mod photo;
mod preview;

use tauri::Manager;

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
        ])
        .on_window_event(|window, event| {
            if window.label() == "main"
                && matches!(event, tauri::WindowEvent::CloseRequested { .. })
            {
                window.state::<preview::Preview>().cancel();
            }
        })
        .run(tauri::generate_context!())
}
