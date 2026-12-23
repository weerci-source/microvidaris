use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use microvidaris::{
    backend::{self, CaptureRequest},
    locale::Locale,
};
use microvidaris_v4l2::{CaptureError, CaptureMode, Failure};
use serde::{Deserialize, Serialize};
use tauri::{ipc::Response, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::{
    api::{ApiError, ApiResult},
    recording::{Input, Recording, RecordingStatus},
};

#[derive(Default)]
pub struct Preview {
    next_id: AtomicU32,
    closing: AtomicBool,
    job: Mutex<Option<Job>>,
}

struct Job {
    id: u32,
    shared: Arc<Mutex<Snapshot>>,
    stop: Arc<AtomicBool>,
    worker: JoinHandle<()>,
}

struct Snapshot {
    status: Status,
    latest: Option<PreviewFrame>,
    recording: Option<Recording>,
}

struct PreviewFrame {
    sequence: u32,
    received_unix_ms: u64,
    bytes: Arc<Vec<u8>>,
}

impl PreviewFrame {
    fn into_packet(self) -> Vec<u8> {
        if self.bytes.is_empty() {
            return Vec::new();
        }
        // Keep the frame number and receipt time attached to the exact byte payload.
        let mut packet = Vec::with_capacity(12 + self.bytes.len());
        packet.extend_from_slice(&self.sequence.to_le_bytes());
        packet.extend_from_slice(&self.received_unix_ms.to_le_bytes());
        packet.extend_from_slice(&self.bytes);
        packet
    }
}

impl Snapshot {
    fn recording_status(&mut self) -> RecordingStatus {
        self.recording
            .as_mut()
            .map_or(RecordingStatus::Idle, Recording::status)
    }
}

#[derive(Serialize)]
pub struct PreviewStatus {
    #[serde(flatten)]
    capture: Status,
    recording: RecordingStatus,
}

#[derive(Clone, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    Starting,
    Running { mode: Mode },
    Stopped,
    Failed { error: ApiError },
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub fourcc: String,
    pub stride: u32,
    pub interval: Option<(u32, u32)>,
}

#[derive(Deserialize)]
pub struct Request {
    path: PathBuf,
    fourcc: String,
    width: Option<u32>,
    height: Option<u32>,
    interval: Option<(u32, u32)>,
}

pub fn supports_fourcc(fourcc: [u8; 4]) -> bool {
    matches!(
        &fourcc,
        b"YUYV" | b"UYVY" | b"GREY" | b"RGB3" | b"BGR3" | b"MJPG" | b"JPEG"
    )
}

fn usable_size((width, height): (u32, u32)) -> bool {
    (1..=8192).contains(&width)
        && (1..=8192).contains(&height)
        && u64::from(width) * u64::from(height) <= 16_777_216
}

impl Mode {
    fn from_capture(mode: &CaptureMode) -> Result<Self, CaptureError> {
        let [plane] = mode.planes.as_slice() else {
            return Err(CaptureError::UnsupportedMode);
        };
        if !supports_fourcc(mode.fourcc) || !usable_size(mode.size) {
            return Err(CaptureError::UnsupportedMode);
        }
        Ok(Self {
            width: mode.size.0,
            height: mode.size.1,
            fourcc: microvidaris::capabilities::FourCc(mode.fourcc).to_string(),
            stride: plane.bytes_per_line,
            interval: mode.interval,
        })
    }
}

impl Preview {
    fn with_job<T>(&self, id: u32, use_job: impl FnOnce(&Job) -> ApiResult<T>) -> ApiResult<T> {
        let job = self.job.lock().map_err(ApiError::internal)?;
        let current = job
            .as_ref()
            .filter(|job| job.id == id)
            .ok_or_else(|| ApiError::new("capture", "preview_session_ended"))?;
        use_job(current)
    }
}

pub fn close_requested(window: &tauri::Window, request: &tauri::CloseRequestApi) {
    let state = window.state::<Preview>();
    let Ok(slot) = state.job.lock() else { return };
    let Some(job) = slot.as_ref() else { return };
    job.stop.store(true, Ordering::Relaxed);
    let Ok(mut snapshot) = job.shared.lock() else {
        return;
    };
    if matches!(
        snapshot.recording_status(),
        RecordingStatus::Recording | RecordingStatus::Finishing
    ) {
        request.prevent_close();
        if state.closing.swap(true, Ordering::Relaxed) {
            return;
        }
        if let Some(recording) = snapshot.recording.as_mut() {
            recording.finish();
        }
        let window = window.clone();
        let shared = Arc::clone(&job.shared);
        tauri::async_runtime::spawn_blocking(move || {
            loop {
                let pending = shared.lock().is_ok_and(|mut snapshot| {
                    matches!(snapshot.recording_status(), RecordingStatus::Finishing)
                });
                if !pending {
                    break;
                }
                thread::sleep(Duration::from_millis(40));
            }
            let _ = window.destroy();
        });
    }
}

#[tauri::command]
pub fn start_preview(state: State<'_, Preview>, request: Request) -> ApiResult<u32> {
    let fourcc = request
        .fourcc
        .as_bytes()
        .try_into()
        .ok()
        .filter(|code| supports_fourcc(*code))
        .ok_or_else(|| ApiError::new("capture", "capture_unsupported_mode"))?;
    let size = match (request.width, request.height) {
        (None, None) => None,
        (Some(width), Some(height)) if usable_size((width, height)) => Some((width, height)),
        _ => return Err(ApiError::new("usage", "preview_invalid_size")),
    };
    if request
        .interval
        .is_some_and(|(numerator, denominator)| numerator == 0 || denominator == 0)
    {
        return Err(ApiError::new("usage", "usage_invalid_fps"));
    }
    let mut slot = state.job.lock().map_err(ApiError::internal)?;
    if slot.as_ref().is_some_and(|job| !job.worker.is_finished()) {
        return Err(ApiError::new("device", "device_busy"));
    }
    if let Some(job) = slot.as_ref() {
        let mut snapshot = job.shared.lock().map_err(ApiError::internal)?;
        ensure_recording_idle(&mut snapshot)?;
    }
    let id = state.next_id.fetch_add(1, Ordering::Relaxed);
    let stop = Arc::new(AtomicBool::new(false));
    let shared = Arc::new(Mutex::new(Snapshot {
        status: Status::Starting,
        latest: None,
        recording: None,
    }));
    let worker_stop = Arc::clone(&stop);
    let worker_state = Arc::clone(&shared);
    let capture = CaptureRequest {
        size,
        fourcc: Some(fourcc),
        interval: request.interval,
    };
    let worker = thread::Builder::new()
        .name("microvidaris-preview".into())
        .spawn(move || {
            let outcome = run(&request.path, capture, &worker_stop, &worker_state);
            if let Ok(mut snapshot) = worker_state.lock() {
                if let Some(recording) = snapshot.recording.as_mut() {
                    match &outcome {
                        Ok(()) => recording.finish(),
                        Err(_) => recording.abort("recording_interrupted"),
                    }
                }
                snapshot.status = match outcome {
                    Ok(()) => Status::Stopped,
                    Err(error) => Status::Failed { error },
                };
                snapshot.latest = None;
            }
        })
        .map_err(ApiError::internal)?;
    *slot = Some(Job {
        id,
        shared,
        stop,
        worker,
    });
    Ok(id)
}

fn run(
    path: &Path,
    request: CaptureRequest,
    stop: &AtomicBool,
    shared: &Mutex<Snapshot>,
) -> ApiResult<()> {
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    backend::with_capture_session(path, request, |session| {
        let mode = Mode::from_capture(session.mode())?;
        let patience = mode.interval.map_or(Duration::from_secs(3), |(n, d)| {
            Duration::from_secs_f64(f64::from(n) / f64::from(d))
                .saturating_mul(3)
                .clamp(Duration::from_secs(3), Duration::from_secs(15))
        });
        if let Ok(mut snapshot) = shared.lock() {
            snapshot.status = Status::Running { mode };
        }
        let mut last_frame = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            match session.next_frame(Duration::from_millis(150)) {
                Ok(frame) => {
                    last_frame = Instant::now();
                    let received_unix_ms = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .ok()
                        .and_then(|time| u64::try_from(time.as_millis()).ok())
                        .unwrap_or_default();
                    if let (Ok(mut snapshot), Some(plane)) =
                        (shared.lock(), frame.planes.into_iter().next())
                    {
                        let bytes = Arc::new(plane.bytes);
                        if let Some(recording) = snapshot.recording.as_mut() {
                            recording.push(frame.sequence, Arc::clone(&bytes));
                        }
                        snapshot.latest = Some(PreviewFrame {
                            sequence: frame.sequence,
                            received_unix_ms,
                            bytes,
                        });
                    }
                }
                Err(error)
                    if error.failure() == Failure::Timeout && last_frame.elapsed() < patience => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    })?;
    Ok(())
}

#[tauri::command]
pub fn preview_status(state: State<'_, Preview>, id: u32) -> ApiResult<PreviewStatus> {
    state.with_job(id, |job| {
        let mut snapshot = job.shared.lock().map_err(ApiError::internal)?;
        let capture = snapshot.status.clone();
        if job.worker.is_finished() && matches!(capture, Status::Starting | Status::Running { .. })
        {
            return Err(ApiError::internal(
                "preview worker stopped without a terminal state",
            ));
        }
        Ok(PreviewStatus {
            capture,
            recording: snapshot.recording_status(),
        })
    })
}

#[tauri::command]
pub fn preview_frame(state: State<'_, Preview>, id: u32) -> ApiResult<Response> {
    state.with_job(id, |job| {
        let latest = job.shared.lock().map_err(ApiError::internal)?.latest.take();
        Ok(Response::new(
            latest.map(PreviewFrame::into_packet).unwrap_or_default(),
        ))
    })
}

fn ensure_recording_idle(snapshot: &mut Snapshot) -> ApiResult<()> {
    match snapshot.recording_status() {
        RecordingStatus::Recording | RecordingStatus::Finishing => {
            Err(ApiError::new("capture", "recording_busy"))
        }
        _ => Ok(()),
    }
}

#[tauri::command]
pub async fn start_recording(window: WebviewWindow, id: u32, language: String) -> ApiResult<bool> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = window.state::<Preview>();
        let read_mode = |snapshot: &mut Snapshot| {
            ensure_recording_idle(snapshot)?;
            match &snapshot.status {
                Status::Running { mode } => Input::new(
                    mode.width,
                    mode.height,
                    mode.stride,
                    &mode.fourcc,
                    mode.interval,
                ),
                _ => Err(ApiError::new("capture", "preview_session_ended")),
            }
        };
        state.with_job(id, |job| {
            let mut snapshot = job.shared.lock().map_err(ApiError::internal)?;
            read_mode(&mut snapshot).map(|_| ())
        })?;
        let locale = Locale::from_name(&language);
        let selection = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title(locale.translate("recording_start", &[]))
            .set_file_name("microvidaris.mkv")
            .add_filter("Matroska", &["mkv"])
            .blocking_save_file();
        let Some(selection) = selection else {
            return Ok(false);
        };
        let path = selection.into_path().map_err(ApiError::internal)?;
        state.with_job(id, |job| {
            let mut snapshot = job.shared.lock().map_err(ApiError::internal)?;
            if job.stop.load(Ordering::Relaxed) {
                return Err(ApiError::new("capture", "preview_session_ended"));
            }
            let input = read_mode(&mut snapshot)?;
            snapshot.recording = Some(Recording::start(path, input)?);
            Ok(true)
        })
    })
    .await
    .map_err(ApiError::internal)?
}

#[tauri::command]
pub fn stop_recording(state: State<'_, Preview>, id: u32) -> ApiResult<()> {
    state.with_job(id, |job| {
        let mut snapshot = job.shared.lock().map_err(ApiError::internal)?;
        if let Some(recording) = snapshot.recording.as_mut() {
            recording.finish();
        }
        Ok(())
    })
}

#[tauri::command]
pub fn stop_preview(state: State<'_, Preview>, id: u32) -> ApiResult<()> {
    state.with_job(id, |job| {
        job.stop.store(true, Ordering::Relaxed);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_packet_prefix_matches_the_frame_payload() {
        let frame = PreviewFrame {
            sequence: 17,
            received_unix_ms: 1798000000123,
            bytes: Arc::new(vec![16, 128, 235, 128]),
        };
        let packet = frame.into_packet();
        assert_eq!(&packet[..4], &17u32.to_le_bytes());
        assert_eq!(&packet[4..12], &1798000000123u64.to_le_bytes());
        assert_eq!(&packet[12..], &[16, 128, 235, 128]);
    }

    #[test]
    fn empty_frame_keeps_the_empty_ipc_response() {
        let frame = PreviewFrame {
            sequence: 18,
            received_unix_ms: 1798000000124,
            bytes: Arc::new(Vec::new()),
        };
        assert!(frame.into_packet().is_empty());
    }
}
