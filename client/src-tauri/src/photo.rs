use microvidaris::{backend, locale::Locale};
use serde::{Deserialize, Serialize};
use tauri::{
    ipc::{InvokeBody, Request},
    WebviewWindow,
};
use tauri_plugin_dialog::DialogExt;

use crate::{
    api::{ApiError, ApiResult},
    preview::{self, Mode},
};

// A 16,777,216-pixel preview can occupy up to 64 MiB uncompressed.
const MAX_SNAPSHOT_BYTES: usize = 80 * 1024 * 1024;
const MAX_METADATA_BYTES: usize = 4096;
const PNG_HEADER_BYTES: usize = 33;
const PNG_END: &[u8] = b"\x00\x00\x00\x00IEND\xaeB\x60\x82";
const CAPTURE_KEYWORD: &str = "Microvidaris Capture";

#[derive(Deserialize, Serialize)]
struct CaptureMetadata {
    mode: Mode,
    sequence: u32,
    received_unix_ms: Option<u64>,
    device_name: Option<String>,
}

fn png_with_metadata(packet: &[u8]) -> ApiResult<Vec<u8>> {
    let invalid = || ApiError::new("capture", "photo_invalid_metadata");
    let (length, rest) = packet.split_first_chunk::<4>().ok_or_else(invalid)?;
    let length = u32::from_le_bytes(*length) as usize;
    if length > MAX_METADATA_BYTES {
        return Err(invalid());
    }
    let (metadata, png) = rest.split_at_checked(length).ok_or_else(invalid)?;
    let metadata: CaptureMetadata = serde_json::from_slice(metadata)
        .map_err(|source| ApiError::diagnostic("capture", "photo_invalid_metadata", source))?;
    let info = backend::png_info(png)?;
    if !png.ends_with(PNG_END)
        || png.len() <= PNG_HEADER_BYTES + PNG_END.len()
        || png.len() > MAX_SNAPSHOT_BYTES
    {
        return Err(ApiError::new("capture", "photo_invalid_data"));
    }
    let mode = &metadata.mode;
    let supported = mode
        .fourcc
        .as_bytes()
        .try_into()
        .is_ok_and(preview::supports_fourcc);
    if !supported
        || (info.width, info.height) != (mode.width, mode.height)
        || mode
            .interval
            .is_some_and(|(numerator, denominator)| numerator == 0 || denominator == 0)
    {
        return Err(invalid());
    }

    let value = serde_json::json!({
        "version": 1,
        "representation": "decoded_preview",
        "capture": metadata,
    });
    let mut text = CAPTURE_KEYWORD.as_bytes().to_vec();
    // Keyword separator, uncompressed flag and method, empty language and translated keyword.
    text.extend_from_slice(&[0; 5]);
    serde_json::to_writer(&mut text, &value).map_err(ApiError::internal)?;

    let mut crc = crc32fast::Hasher::new();
    crc.update(b"iTXt");
    crc.update(&text);
    let mut output = Vec::with_capacity(png.len() + text.len() + 12);
    output.extend_from_slice(&png[..PNG_HEADER_BYTES]);
    output.extend_from_slice(&(text.len() as u32).to_be_bytes());
    output.extend_from_slice(b"iTXt");
    output.extend_from_slice(&text);
    output.extend_from_slice(&crc.finalize().to_be_bytes());
    output.extend_from_slice(&png[PNG_HEADER_BYTES..]);
    Ok(output)
}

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
    let max_packet = MAX_SNAPSHOT_BYTES + MAX_METADATA_BYTES + 4;
    let packet = match request.body() {
        InvokeBody::Raw(bytes) if !bytes.is_empty() && bytes.len() <= max_packet => bytes.clone(),
        InvokeBody::Json(value) => value
            .as_array()
            .filter(|bytes| !bytes.is_empty() && bytes.len() <= max_packet)
            .and_then(|bytes| {
                bytes
                    .iter()
                    .map(|value| value.as_u64().and_then(|n| u8::try_from(n).ok()))
                    .collect()
            })
            .ok_or_else(invalid)?,
        _ => return Err(invalid()),
    };
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = png_with_metadata(&packet)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const PIXELS: [u8; 6] = [0, 0, 0, 255, 255, 255];

    fn png() -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&PIXELS).unwrap();
        writer.finish().unwrap();
        bytes
    }

    fn packet(metadata_width: u32, png: &[u8]) -> Vec<u8> {
        let metadata = serde_json::to_vec(&serde_json::json!({
            "mode": {"width": metadata_width, "height": 1, "fourcc": "YUYV", "stride": 4, "interval": [1001, 30000]},
            "device_name": "Синтетический микроскоп",
            "sequence": 17,
            "received_unix_ms": 1798000000123u64,
        })).unwrap();
        let mut packet = (metadata.len() as u32).to_le_bytes().to_vec();
        packet.extend_from_slice(&metadata);
        packet.extend_from_slice(png);
        packet
    }

    #[test]
    fn embeds_capture_metadata_without_reencoding_the_png() {
        let png = png();
        let exported = png_with_metadata(&packet(2, &png)).unwrap();
        assert_eq!(&exported[..PNG_HEADER_BYTES], &png[..PNG_HEADER_BYTES]);
        assert!(exported.ends_with(&png[PNG_HEADER_BYTES..]));
        let decoder = png::Decoder::new(Cursor::new(exported));
        let mut reader = decoder.read_info().unwrap();
        let info = reader.info();
        let chunk = &info.utf8_text[0];
        assert_eq!(chunk.keyword, CAPTURE_KEYWORD);
        let metadata: serde_json::Value = serde_json::from_str(&chunk.get_text().unwrap()).unwrap();
        assert_eq!(metadata["version"], 1);
        assert_eq!(metadata["representation"], "decoded_preview");
        assert_eq!(metadata["capture"]["sequence"], 17);
        assert_eq!(metadata["capture"]["received_unix_ms"], 1798000000123u64);
        assert_eq!(
            metadata["capture"]["device_name"],
            "Синтетический микроскоп"
        );
        assert_eq!(
            metadata["capture"]["mode"]["interval"],
            serde_json::json!([1001, 30000])
        );

        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((frame.width, frame.height), (2, 1));
        assert_eq!(pixels, PIXELS);
    }

    #[test]
    fn rejects_metadata_for_different_image_dimensions() {
        let result = png_with_metadata(&packet(3, &png()));
        assert_eq!(result.unwrap_err().key(), "photo_invalid_metadata");
    }

    #[test]
    fn rejects_a_truncated_png_before_saving() {
        let mut png = png();
        png.pop();
        let result = png_with_metadata(&packet(2, &png));
        assert_eq!(result.unwrap_err().key(), "photo_invalid_data");
    }
}
