use microvidaris::{backend, locale::Locale};
use tauri::{
    ipc::{InvokeBody, Request},
    WebviewWindow,
};
use tauri_plugin_dialog::DialogExt;

use crate::api::{ApiError, ApiResult};

// A 16,777,216-pixel preview can occupy up to 64 MiB uncompressed.
const MAX_SNAPSHOT_BYTES: usize = 80 * 1024 * 1024;

#[tauri::command]
pub async fn save_preview_photo(
    window: WebviewWindow,
    request: Request<'_>,
) -> ApiResult<Option<String>> {
    let invalid = || ApiError::new("capture", "photo_invalid_data");
    let locale = request
        .headers()
        .get("X-Microvidaris-Language")
        .and_then(|value| value.to_str().ok())
        .map_or(Locale::English, Locale::from_name);
    let bytes = match request.body() {
        InvokeBody::Raw(bytes) if !bytes.is_empty() && bytes.len() <= MAX_SNAPSHOT_BYTES => {
            bytes.clone()
        }
        InvokeBody::Json(value) => value
            .as_array()
            .filter(|bytes| !bytes.is_empty() && bytes.len() <= MAX_SNAPSHOT_BYTES)
            .and_then(|bytes| {
                bytes
                    .iter()
                    .map(|value| value.as_u64().and_then(|n| u8::try_from(n).ok()))
                    .collect()
            })
            .ok_or_else(invalid)?,
        _ => return Err(invalid()),
    };
    backend::png_info(&bytes)?;
    tauri::async_runtime::spawn_blocking(move || {
        let selection = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title(locale.translate("photo_save", &[]))
            .set_file_name("microvidaris.png")
            .add_filter("PNG", &["png"])
            .blocking_save_file();
        let Some(selection) = selection else {
            return Ok(None);
        };
        let mut path = selection.into_path().map_err(ApiError::internal)?;
        if path.extension().is_none() {
            path.set_extension("png");
        }
        backend::save_png(&path, &bytes)?;
        let filename = path
            .file_name()
            .ok_or_else(|| ApiError::internal("saved PNG path has no filename"))?;
        Ok(Some(filename.to_string_lossy().into_owned()))
    })
    .await
    .map_err(ApiError::internal)?
}
