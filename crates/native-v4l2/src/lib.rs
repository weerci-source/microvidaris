//! Owns the V4L2 queue and its mappings. Frames crossing this boundary own their bytes.
#![deny(unsafe_op_in_unsafe_fn)]

use edgefirst_v4l2::{
    controls::{self, ControlType, ControlValue},
    device::{Device, Fraction, FrameIntervals, Size},
    queue::{BufType, Dequeued, Mapping, Memory, Plane, Queue},
    uapi::{v4l2_format, V4L2_FIELD_ANY},
    Error as DriverError, ErrorKind,
};
use std::{
    collections::HashMap,
    error, fmt, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub use edgefirst_v4l2::queue::{TimestampClock, TimestampSource};

pub const MAX_FRAME_WAIT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CaptureRequest {
    pub size: Option<(u32, u32)>,
    pub fourcc: Option<[u8; 4]>,
    pub interval: Option<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureMode {
    pub size: (u32, u32),
    pub fourcc: [u8; 4],
    pub interval: Option<(u32, u32)>,
    pub planes: Vec<PlaneLayout>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaneLayout {
    pub bytes_per_line: u32,
    pub size_image: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub sequence: u32,
    pub timestamp: Duration,
    pub timestamp_clock: TimestampClock,
    pub timestamp_source: TimestampSource,
    pub field: u32,
    pub planes: Vec<FramePlane>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FramePlane {
    pub bytes_used: u32,
    pub data_offset: u32,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub enum CaptureError {
    Driver(DriverError),
    Disconnected(DriverError),
    UnsupportedNode,
    UnsupportedMode,
    ControlUnavailable,
    InvalidControlValue,
    InvalidRequest,
    InvalidBuffer,
    Timeout,
    Cleanup {
        cause: Box<Self>,
        cleanup: Box<Self>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Disconnected,
    Busy,
    AccessDenied,
    UnsupportedMode,
    UnsupportedNode,
    ControlUnavailable,
    InvalidControlValue,
    InvalidRequest,
    InvalidBuffer,
    Timeout,
    Io,
}

impl CaptureError {
    pub fn failure(&self) -> Failure {
        match self {
            Self::Disconnected(_) => Failure::Disconnected,
            Self::Driver(source) => match source.kind() {
                ErrorKind::Disconnected => Failure::Disconnected,
                ErrorKind::Busy => Failure::Busy,
                ErrorKind::PermissionDenied => Failure::AccessDenied,
                ErrorKind::InvalidArgument | ErrorKind::Unsupported
                    if matches!(source.op(), "VIDIOC_S_FMT" | "VIDIOC_S_PARM") =>
                {
                    Failure::UnsupportedMode
                }
                ErrorKind::InvalidArgument | ErrorKind::Unsupported
                    if matches!(
                        source.op(),
                        "VIDIOC_QUERY_EXT_CTRL" | "VIDIOC_QUERYCTRL" | "VIDIOC_QUERYMENU"
                    ) =>
                {
                    Failure::ControlUnavailable
                }
                ErrorKind::InvalidArgument if source.op() == "VIDIOC_S_EXT_CTRLS" => {
                    Failure::InvalidControlValue
                }
                _ => Failure::Io,
            },
            Self::UnsupportedNode => Failure::UnsupportedNode,
            Self::UnsupportedMode => Failure::UnsupportedMode,
            Self::ControlUnavailable => Failure::ControlUnavailable,
            Self::InvalidControlValue => Failure::InvalidControlValue,
            Self::InvalidRequest => Failure::InvalidRequest,
            Self::InvalidBuffer => Failure::InvalidBuffer,
            Self::Timeout => Failure::Timeout,
            Self::Cleanup { cause, .. } => cause.failure(),
        }
    }

    pub fn with_cleanup(self, cleanup: Self) -> Self {
        Self::Cleanup {
            cause: Box::new(self),
            cleanup: Box::new(cleanup),
        }
    }
}

impl From<DriverError> for CaptureError {
    fn from(source: DriverError) -> Self {
        Self::Driver(source)
    }
}

impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Driver(source) | Self::Disconnected(source) => source.fmt(f),
            Self::Cleanup { cause, cleanup } => write!(f, "{cause} (cleanup: {cleanup})"),
            _ => write!(f, "{:?}", self.failure()),
        }
    }
}

impl error::Error for CaptureError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::Driver(source) | Self::Disconnected(source) => Some(source),
            Self::Cleanup { cause, .. } => Some(cause.as_ref()),
            _ => None,
        }
    }
}

type Result<T> = std::result::Result<T, CaptureError>;

pub type FormatSize = ([u8; 4], (u32, u32));
pub type DiscreteFramePeriods = HashMap<FormatSize, Vec<(u32, u32)>>;

/// Reads exact seconds-per-frame fractions without changing or starting the stream.
pub fn discrete_frame_periods(
    path: &Path,
    modes: impl IntoIterator<Item = FormatSize>,
) -> Result<DiscreteFramePeriods> {
    let mut modes = modes.into_iter().peekable();
    if modes.peek().is_none() {
        return Ok(HashMap::new());
    }
    let device = Device::open(path).map_err(|error| source_at(path, error))?;
    let mut periods = HashMap::new();
    for mode @ (fourcc, (width, height)) in modes {
        match device.frame_intervals(u32::from_le_bytes(fourcc), Size { width, height }) {
            Ok(FrameIntervals::Discrete(intervals)) => {
                periods.insert(
                    mode,
                    intervals
                        .into_iter()
                        .map(|f| (f.numerator, f.denominator))
                        .collect(),
                );
            }
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::Unsupported => {}
            Err(error) => return Err(source_at(path, error)),
        }
    }
    Ok(periods)
}

/// Writes a readable scalar control after checking the driver's current flags and domain.
pub fn set_scalar_control(path: &Path, id: u32, value: i32) -> Result<()> {
    let device = Device::open(path).map_err(|error| source_at(path, error))?;
    let info = controls::query(&device, id).map_err(|error| source_at(path, error))?;
    if info.flags.is_inactive()
        || info.flags.is_read_only()
        || info.flags.is_write_only()
        || info.flags.is_disabled()
        || info.flags.is_grabbed()
        || info.uses_payload()
    {
        return Err(CaptureError::ControlUnavailable);
    }
    let valid = match info.control_type {
        ControlType::Menu | ControlType::IntegerMenu => {
            u32::try_from(value).is_ok_and(|index| info.menu.iter().any(|item| item.index == index))
        }
        ControlType::Boolean | ControlType::Integer => {
            let value = i64::from(value);
            (info.minimum..=info.maximum).contains(&value)
                && (info.step == 0 || value.abs_diff(info.minimum).is_multiple_of(info.step))
        }
        _ => return Err(CaptureError::ControlUnavailable),
    };
    if !valid {
        return Err(CaptureError::InvalidControlValue);
    }
    controls::set(&device, &info, &ControlValue::Integer(value))
        .map(|_| ())
        .map_err(|error| source_at(path, error))
}

pub struct CaptureSession {
    // Close the queue fd before dropping mappings if STREAMOFF fails.
    queue: Queue,
    mappings: Vec<Vec<Mapping>>,
    path: PathBuf,
    mode: CaptureMode,
    active: bool,
}

impl CaptureSession {
    pub fn start(path: &Path, request: CaptureRequest) -> Result<Self> {
        if request.size.is_some_and(|(w, h)| w == 0 || h == 0)
            || request.interval.is_some_and(|(n, d)| n == 0 || d == 0)
        {
            return Err(CaptureError::InvalidRequest);
        }
        let device = Device::open(path).map_err(|error| source_at(path, error))?;
        let caps = device.capabilities();
        if !caps.is_capture() || !caps.has_streaming() {
            return Err(CaptureError::UnsupportedNode);
        }
        let buffer_type = caps
            .capture_buf_type()
            .ok_or(CaptureError::UnsupportedNode)?;
        let mode = negotiate(&device, buffer_type, request)?;
        let mut queue = Queue::new(&device, buffer_type)?;
        let count = queue.request(Memory::Mmap, 3)?;
        if count == 0 || queue.num_planes() != mode.planes.len() {
            return Err(CaptureError::InvalidBuffer);
        }
        let mut mappings = Vec::new();
        let planes = vec![Plane::mmap(); queue.num_planes()];
        for index in 0..count {
            mappings.push(queue.map(index)?);
            queue.enqueue(index, &planes, None)?;
        }
        queue.stream_on()?;
        Ok(Self {
            queue,
            mappings,
            path: path.to_owned(),
            mode,
            active: true,
        })
    }

    pub fn mode(&self) -> &CaptureMode {
        &self.mode
    }

    pub fn next_frame(&mut self, timeout: Duration) -> Result<Frame> {
        if timeout > MAX_FRAME_WAIT {
            return Err(CaptureError::InvalidRequest);
        }
        let mut remaining = timeout;
        let started = Instant::now();
        let buffer = loop {
            if !self
                .queue
                .wait(Some(remaining))
                .map_err(|error| source_at(&self.path, error))?
            {
                return Err(CaptureError::Timeout);
            }
            if let Some(buffer) = self
                .queue
                .dequeue()
                .map_err(|error| source_at(&self.path, error))?
            {
                break buffer;
            }
            remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err(CaptureError::Timeout);
            }
        };

        let frame = self.copy_frame(buffer);
        let planes = vec![Plane::mmap(); self.queue.num_planes()];
        let requeue = self
            .queue
            .enqueue(buffer.index, &planes, None)
            .map_err(|error| source_at(&self.path, error));
        combine(frame, requeue)
    }

    pub fn stop(mut self) -> Result<()> {
        let result = self
            .queue
            .stream_off()
            .map_err(|error| source_at(&self.path, error));
        self.active = false;
        result?;
        self.mappings.clear();
        self.queue
            .free()
            .map_err(|error| source_at(&self.path, error))
    }

    fn copy_frame(&self, buffer: Dequeued) -> Result<Frame> {
        let mappings = self
            .mappings
            .get(buffer.index as usize)
            .ok_or(CaptureError::InvalidBuffer)?;
        let usage = buffer.planes();
        if buffer.flags.is_error() || usage.len() != mappings.len() {
            return Err(CaptureError::InvalidBuffer);
        }
        let mut planes = Vec::with_capacity(usage.len());
        for (plane, mapping) in usage.iter().zip(mappings) {
            let range = payload_range(plane.data_offset, plane.bytesused, mapping.len())?;
            // SAFETY: dequeue transferred this index to this session. The queue is
            // private, and next_frame requeues only after the bytes have been copied.
            let bytes = unsafe { mapping.as_slice() }[range].to_vec();
            planes.push(FramePlane {
                bytes_used: plane.bytesused,
                data_offset: plane.data_offset,
                bytes,
            });
        }
        Ok(Frame {
            sequence: buffer.sequence,
            timestamp: buffer.timestamp,
            timestamp_clock: buffer.flags.timestamp_clock(),
            timestamp_source: buffer.flags.timestamp_source(),
            field: buffer.field,
            planes,
        })
    }
}

impl Drop for CaptureSession {
    fn drop(&mut self) {
        if self.active {
            let _ = self.queue.stream_off();
        }
    }
}

pub fn combine<T>(result: Result<T>, cleanup: Result<()>) -> Result<T> {
    match (result, cleanup) {
        (Ok(value), Ok(())) => Ok(value),
        (Err(cause), Err(cleanup)) => Err(cause.with_cleanup(cleanup)),
        (Err(error), Ok(())) | (Ok(_), Err(error)) => Err(error),
    }
}

fn source_at(path: &Path, source: DriverError) -> CaptureError {
    if std::fs::metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound) {
        CaptureError::Disconnected(source)
    } else {
        source.into()
    }
}

fn payload_range(offset: u32, used: u32, mapped_len: usize) -> Result<std::ops::Range<usize>> {
    if offset >= used || used as usize > mapped_len {
        return Err(CaptureError::InvalidBuffer);
    }
    Ok(offset as usize..used as usize)
}

enum FormatView<'a> {
    Single(&'a mut edgefirst_v4l2::uapi::v4l2_pix_format),
    Multi(&'a mut edgefirst_v4l2::uapi::v4l2_pix_format_mplane),
}

fn format_view(format: &mut v4l2_format, buffer_type: BufType) -> Result<FormatView<'_>> {
    if format.type_ != buffer_type.raw() {
        return Err(CaptureError::InvalidBuffer);
    }
    match buffer_type {
        // SAFETY: the matching capture buffer type was checked above.
        BufType::VideoCapture => Ok(FormatView::Single(unsafe { format.pix() })),
        // SAFETY: the matching multi-planar capture buffer type was checked above.
        BufType::VideoCaptureMplane => Ok(FormatView::Multi(unsafe { format.pix_mp() })),
        _ => Err(CaptureError::UnsupportedNode),
    }
}

fn apply_format(format: FormatView<'_>, request: CaptureRequest) {
    let (width, height, fourcc, field) = match format {
        FormatView::Single(format) => (
            &mut format.width,
            &mut format.height,
            &mut format.pixelformat,
            &mut format.field,
        ),
        FormatView::Multi(format) => (
            &mut format.width,
            &mut format.height,
            &mut format.pixelformat,
            &mut format.field,
        ),
    };
    if let Some((w, h)) = request.size {
        (*width, *height) = (w, h);
    }
    if let Some(bytes) = request.fourcc {
        *fourcc = u32::from_le_bytes(bytes);
    }
    *field = V4L2_FIELD_ANY;
}

fn negotiate(
    device: &Device,
    buffer_type: BufType,
    request: CaptureRequest,
) -> Result<CaptureMode> {
    let mut format = device.format(buffer_type)?;
    if request.size.is_some() || request.fourcc.is_some() {
        apply_format(format_view(&mut format, buffer_type)?, request);
        device.set_format(&mut format)?;
    }
    let interval = match request.interval {
        Some((numerator, denominator)) => Some(device.set_frame_interval(
            buffer_type,
            Fraction {
                numerator,
                denominator,
            },
        )?),
        None => match device.frame_interval(buffer_type) {
            Err(error) if error.kind() == ErrorKind::Unsupported => None,
            result => result?,
        },
    };
    let interval = interval.and_then(|interval| {
        (interval.numerator != 0 && interval.denominator != 0)
            .then_some((interval.numerator, interval.denominator))
    });
    let (size, fourcc, planes) = match format_view(&mut format, buffer_type)? {
        FormatView::Single(format) => (
            (format.width, format.height),
            format.pixelformat,
            vec![PlaneLayout {
                bytes_per_line: format.bytesperline,
                size_image: format.sizeimage,
            }],
        ),
        FormatView::Multi(format) => {
            let planes = format
                .plane_fmt
                .get(..usize::from(format.num_planes))
                .ok_or(CaptureError::InvalidBuffer)?;
            (
                (format.width, format.height),
                format.pixelformat,
                planes
                    .iter()
                    .map(|plane| PlaneLayout {
                        bytes_per_line: plane.bytesperline,
                        size_image: plane.sizeimage,
                    })
                    .collect(),
            )
        }
    };
    if size.0 == 0 || size.1 == 0 || planes.is_empty() {
        return Err(CaptureError::InvalidBuffer);
    }
    Ok(CaptureMode {
        size,
        fourcc: fourcc.to_le_bytes(),
        interval,
        planes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_range_excludes_padding_and_rejects_out_of_bounds() {
        assert_eq!(payload_range(8, 24, 64).unwrap(), 8..24);
        assert!(payload_range(8, 65, 64).is_err());
        assert!(payload_range(24, 24, 64).is_err());
    }

    #[test]
    fn cleanup_preserves_the_original_failure() {
        let error = combine::<()>(Err(CaptureError::Timeout), Err(CaptureError::InvalidBuffer))
            .unwrap_err();
        assert_eq!(error.failure(), Failure::Timeout);
        assert!(
            matches!(error, CaptureError::Cleanup { cleanup, .. } if cleanup.failure() == Failure::InvalidBuffer)
        );
    }
}
