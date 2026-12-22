use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use microvidaris::backend::{self, CaptureRequest};
use microvidaris_v4l2::{CaptureError, CaptureMode, Failure};
use serde::{Deserialize, Serialize};
use tauri::{ipc::Response, State};

use crate::api::{ApiError, ApiResult};

#[derive(Default)]
pub struct Preview {
    next_id: AtomicU32,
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
    latest: Option<Vec<u8>>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    Starting,
    Running { mode: Mode },
    Stopped,
    Failed { error: ApiError },
}

#[derive(Clone, Serialize)]
pub struct Mode {
    width: u32,
    height: u32,
    fourcc: String,
    stride: u32,
    interval: Option<(u32, u32)>,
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

    pub fn cancel(&self) {
        if let Ok(job) = self.job.lock() {
            if let Some(job) = job.as_ref() {
                job.stop.store(true, Ordering::Relaxed);
            }
        }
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
    let id = state.next_id.fetch_add(1, Ordering::Relaxed);
    let stop = Arc::new(AtomicBool::new(false));
    let shared = Arc::new(Mutex::new(Snapshot {
        status: Status::Starting,
        latest: None,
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
                    if let (Ok(mut snapshot), Some(plane)) =
                        (shared.lock(), frame.planes.into_iter().next())
                    {
                        snapshot.latest = Some(plane.bytes);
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
pub fn preview_status(state: State<'_, Preview>, id: u32) -> ApiResult<Status> {
    state.with_job(id, |job| {
        let status = job
            .shared
            .lock()
            .map_err(ApiError::internal)?
            .status
            .clone();
        if job.worker.is_finished() && matches!(status, Status::Starting | Status::Running { .. }) {
            return Err(ApiError::internal(
                "preview worker stopped without a terminal state",
            ));
        }
        Ok(status)
    })
}

#[tauri::command]
pub fn preview_frame(state: State<'_, Preview>, id: u32) -> ApiResult<Response> {
    state.with_job(id, |job| {
        let bytes = job
            .shared
            .lock()
            .map_err(ApiError::internal)?
            .latest
            .take()
            .unwrap_or_default();
        Ok(Response::new(bytes))
    })
}

#[tauri::command]
pub fn stop_preview(state: State<'_, Preview>, id: u32) -> ApiResult<()> {
    state.with_job(id, |job| {
        job.stop.store(true, Ordering::Relaxed);
        Ok(())
    })
}
