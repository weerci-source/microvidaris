use std::path::Path;

use microvidaris_v4l2::{combine, CaptureError as StreamError, Failure};
pub use microvidaris_v4l2::{CaptureRequest, CaptureSession};

use crate::{
    error::{CaptureError, DeviceError},
    Error, Result,
};

pub fn start_capture_session(path: &Path, request: CaptureRequest) -> Result<CaptureSession> {
    super::validate_device(path)?;
    CaptureSession::start(path, request).map_err(|source| stream_error(path, source))
}

/// Runs a bounded capture operation and reports any failure to release the queue.
pub fn with_capture_session<T>(
    path: &Path,
    request: CaptureRequest,
    capture: impl FnOnce(&mut CaptureSession) -> std::result::Result<T, StreamError>,
) -> Result<T> {
    let mut session = start_capture_session(path, request)?;
    let result = capture(&mut session);
    combine(result, session.stop()).map_err(|source| stream_error(path, source))
}

fn stream_error(path: &Path, source: StreamError) -> Error {
    match source.failure() {
        Failure::Busy | Failure::Disconnected | Failure::AccessDenied => Error::Device {
            path: path.to_owned(),
            reason: DeviceError::NativeStream(source),
        },
        _ => Error::Capture(CaptureError::NativeStream(source)),
    }
}
