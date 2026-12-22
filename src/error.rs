use crate::capabilities::ReportField;
use std::{
    error,
    ffi::OsString,
    fmt, io,
    num::ParseIntError,
    path::{Path, PathBuf},
    process::ExitStatus,
};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Usage(UsageError),
    Device {
        path: PathBuf,
        reason: DeviceError,
    },
    Io {
        operation: IoOperation,
        path: PathBuf,
        source: io::Error,
    },
    Tool(ToolError),
    Capture(CaptureError),
}

#[derive(Debug)]
pub enum UsageError {
    UnknownCommand(OsString),
    UnexpectedArgument(OsString),
    MissingArgument {
        command: &'static str,
        argument: &'static str,
    },
    MissingOptionValue(OsString),
    NonUtf8OptionValue,
    UnknownOrRepeatedOption(OsString),
    InvalidSizeSyntax,
    InvalidWidth(ParseIntError),
    InvalidHeight(ParseIntError),
    InvalidFps(ParseIntError),
    SizeOutOfRange,
    FpsOutOfRange,
    InvalidFourCc,
    InvalidFrameCount(ParseIntError),
    InvalidFrameWait(ParseIntError),
    FrameWaitOutOfRange,
    InvalidInputFormat,
    InvalidOutputExtension,
}

#[derive(Debug)]
pub enum DeviceError {
    RelativePath,
    NotVideoNode,
    NotCharacterDevice,
    Resolve(io::Error),
    Inspect(io::Error),
    InvalidCapabilities(ReportField),
    #[cfg(target_pointer_width = "64")]
    NativeStream(microvidaris_v4l2::CaptureError),
}

#[derive(Debug, Clone, Copy)]
pub enum IoOperation {
    ReadDirectory,
    ReadEntry,
    ResolvePath,
    InspectPath,
}

#[derive(Debug)]
pub enum ToolError {
    ChecksFailed,
    Start {
        program: &'static str,
        source: io::Error,
    },
    Exit {
        program: &'static str,
        status: ExitStatus,
        reason: ToolExitReason,
        diagnostic: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolExitReason {
    Timeout,
    Terminated,
    Unavailable,
    Busy,
    Disconnected,
    AccessDenied,
    UnsupportedMode,
    Failed,
}

#[derive(Debug)]
pub enum CaptureError {
    #[cfg(target_pointer_width = "64")]
    NativeStream(microvidaris_v4l2::CaptureError),
    StreamPlatformUnsupported,
    MissingPngHeader,
    InvalidPngDimensions,
    OutputExists {
        path: PathBuf,
        source: Option<io::Error>,
    },
    InspectOutput {
        path: PathBuf,
        source: io::Error,
    },
    CreateOutput {
        path: PathBuf,
        source: io::Error,
    },
    WriteOutput {
        path: PathBuf,
        source: io::Error,
        cleanup_error: Option<io::Error>,
    },
}

impl CaptureError {
    fn output_path(&self) -> Option<&Path> {
        match self {
            #[cfg(target_pointer_width = "64")]
            Self::NativeStream(_) => None,
            Self::StreamPlatformUnsupported
            | Self::MissingPngHeader
            | Self::InvalidPngDimensions => None,
            Self::OutputExists { path, .. }
            | Self::InspectOutput { path, .. }
            | Self::CreateOutput { path, .. }
            | Self::WriteOutput { path, .. } => Some(path),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    Usage,
    Device,
    Io,
    Tool,
    Capture,
}

impl ErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Usage => "usage",
            Self::Device => "device",
            Self::Io => "io",
            Self::Tool => "tool",
            Self::Capture => "capture",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorSeverity {
    Info,
    Warning,
    Error,
    Critical,
}

impl ErrorSeverity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Critical => "critical",
        }
    }
}

/// Boundary data for presentation. Diagnostic sources, stderr and paths stay in Rust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorDetails {
    pub code: ErrorCode,
    pub key: &'static str,
    pub severity: ErrorSeverity,
    pub args: Vec<String>,
}

impl From<UsageError> for Error {
    fn from(reason: UsageError) -> Self {
        Self::Usage(reason)
    }
}

impl Error {
    pub(crate) fn io(operation: IoOperation, path: &Path, source: io::Error) -> Self {
        Self::Io {
            operation,
            path: path.to_owned(),
            source,
        }
    }

    pub fn exit_code(&self) -> u8 {
        if matches!(self, Self::Usage(_)) {
            2
        } else {
            1
        }
    }

    pub const fn code(&self) -> ErrorCode {
        match self {
            Self::Usage(_) => ErrorCode::Usage,
            Self::Device { .. } => ErrorCode::Device,
            Self::Io { .. } => ErrorCode::Io,
            Self::Tool(ToolError::Exit {
                reason:
                    ToolExitReason::Busy | ToolExitReason::Disconnected | ToolExitReason::AccessDenied,
                ..
            }) => ErrorCode::Device,
            Self::Tool(ToolError::Exit {
                reason: ToolExitReason::UnsupportedMode,
                ..
            })
            | Self::Capture(_) => ErrorCode::Capture,
            Self::Tool(_) => ErrorCode::Tool,
        }
    }

    pub fn key(&self) -> &'static str {
        match self {
            Self::Usage(reason) => match reason {
                UsageError::UnknownCommand(_) => "usage_unknown_command",
                UsageError::UnexpectedArgument(_) => "usage_unexpected_argument",
                UsageError::MissingArgument { .. } => "usage_missing_argument",
                UsageError::MissingOptionValue(_) => "usage_missing_option_value",
                UsageError::NonUtf8OptionValue => "usage_non_utf8_option_value",
                UsageError::UnknownOrRepeatedOption(_) => "usage_unknown_or_repeated_option",
                UsageError::InvalidSizeSyntax => "usage_invalid_size_syntax",
                UsageError::InvalidWidth(_) => "usage_invalid_width",
                UsageError::InvalidHeight(_) => "usage_invalid_height",
                UsageError::InvalidFps(_) => "usage_invalid_fps",
                UsageError::SizeOutOfRange => "usage_size_out_of_range",
                UsageError::FpsOutOfRange => "usage_fps_out_of_range",
                UsageError::InvalidFourCc => "usage_invalid_fourcc",
                UsageError::InvalidFrameCount(_) => "usage_invalid_frame_count",
                UsageError::InvalidFrameWait(_) | UsageError::FrameWaitOutOfRange => {
                    "usage_invalid_frame_wait"
                }
                UsageError::InvalidInputFormat => "usage_invalid_input_format",
                UsageError::InvalidOutputExtension => "usage_invalid_output_extension",
            },
            Self::Device { reason, .. } => match reason {
                DeviceError::RelativePath => "device_relative_path",
                DeviceError::NotVideoNode => "device_not_video_node",
                DeviceError::NotCharacterDevice => "device_not_character_device",
                DeviceError::InvalidCapabilities(_) => "device_capabilities_invalid",
                #[cfg(target_pointer_width = "64")]
                DeviceError::NativeStream(source) => native_stream_key(source),
                DeviceError::Resolve(source) | DeviceError::Inspect(source) => {
                    match source.kind() {
                        io::ErrorKind::NotFound => "device_not_found",
                        io::ErrorKind::PermissionDenied => "device_access_denied",
                        _ => "device_inspection_failed",
                    }
                }
            },
            Self::Io { operation, .. } => match operation {
                IoOperation::ReadDirectory => "io_read_directory_failed",
                IoOperation::ReadEntry => "io_read_entry_failed",
                IoOperation::ResolvePath => "io_resolve_path_failed",
                IoOperation::InspectPath => "io_inspect_path_failed",
            },
            Self::Tool(reason) => match reason {
                ToolError::ChecksFailed => "tool_checks_failed",
                ToolError::Start { .. } => "tool_start_failed",
                ToolError::Exit { reason, .. } => match reason {
                    ToolExitReason::Timeout => "tool_timeout",
                    ToolExitReason::Terminated => "tool_terminated",
                    ToolExitReason::Unavailable => "tool_unavailable",
                    ToolExitReason::Busy => "device_busy",
                    ToolExitReason::Disconnected => "device_disconnected",
                    ToolExitReason::AccessDenied => "device_access_denied",
                    ToolExitReason::UnsupportedMode => "capture_unsupported_mode",
                    ToolExitReason::Failed => "tool_failed",
                },
            },
            Self::Capture(reason) => match reason {
                #[cfg(target_pointer_width = "64")]
                CaptureError::NativeStream(source) => native_stream_key(source),
                CaptureError::StreamPlatformUnsupported => "capture_stream_unsupported_platform",
                CaptureError::MissingPngHeader => "capture_missing_png_header",
                CaptureError::InvalidPngDimensions => "capture_invalid_png_dimensions",
                CaptureError::OutputExists { .. } => "capture_output_exists",
                CaptureError::InspectOutput { source, .. } => {
                    output_error_key(source, "capture_inspect_output_failed")
                }
                CaptureError::CreateOutput { source, .. } => {
                    output_error_key(source, "capture_create_output_failed")
                }
                CaptureError::WriteOutput { source, .. } => {
                    output_error_key(source, "capture_write_output_failed")
                }
            },
        }
    }

    pub fn details(&self) -> ErrorDetails {
        let args = match self {
            Self::Usage(UsageError::MissingArgument { command, argument }) => {
                vec![(*command).into(), (*argument).into()]
            }
            Self::Capture(reason) => reason
                .output_path()
                .into_iter()
                .map(|path| {
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect(),
            Self::Tool(ToolError::Exit { program, .. }) if self.code() == ErrorCode::Tool => {
                vec![(*program).into()]
            }
            _ => Vec::new(),
        };
        ErrorDetails {
            code: self.code(),
            key: self.key(),
            severity: ErrorSeverity::Error,
            args,
        }
    }

    pub fn cleanup_error(&self) -> Option<&io::Error> {
        match self {
            Self::Capture(CaptureError::WriteOutput { cleanup_error, .. }) => {
                cleanup_error.as_ref()
            }
            _ => None,
        }
    }

    pub(crate) fn cleanup_key(&self) -> Option<&'static str> {
        match self {
            #[cfg(target_pointer_width = "64")]
            Self::Capture(CaptureError::NativeStream(
                microvidaris_v4l2::CaptureError::Cleanup { .. },
            ))
            | Self::Device {
                reason: DeviceError::NativeStream(microvidaris_v4l2::CaptureError::Cleanup { .. }),
                ..
            } => Some("capture_stream_cleanup_failed"),
            _ if self.cleanup_error().is_some() => Some("capture_cleanup_failed"),
            _ => None,
        }
    }
}

#[cfg(target_pointer_width = "64")]
fn native_stream_key(source: &microvidaris_v4l2::CaptureError) -> &'static str {
    use microvidaris_v4l2::Failure;
    match source.failure() {
        Failure::Busy => "device_busy",
        Failure::Disconnected => "device_disconnected",
        Failure::AccessDenied => "device_access_denied",
        Failure::UnsupportedMode => "capture_unsupported_mode",
        Failure::UnsupportedNode => "capture_stream_unsupported_node",
        Failure::ControlUnavailable => "device_control_unavailable",
        Failure::InvalidControlValue => "device_control_invalid_value",
        Failure::InvalidBuffer => "capture_stream_invalid_buffer",
        Failure::Timeout => "capture_stream_timeout",
        Failure::InvalidRequest | Failure::Io => "capture_stream_failed",
    }
}

fn output_error_key(source: &io::Error, fallback: &'static str) -> &'static str {
    match source.kind() {
        io::ErrorKind::PermissionDenied => "capture_output_access_denied",
        io::ErrorKind::NotFound => "capture_output_directory_missing",
        io::ErrorKind::NotADirectory => "capture_output_not_a_directory",
        io::ErrorKind::StorageFull => "capture_output_no_space",
        io::ErrorKind::FileTooLarge => "capture_output_file_too_large",
        _ => fallback,
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code().as_str(), self.key())?;
        match self {
            Self::Tool(ToolError::Start { program, .. }) => write!(f, " (timeout {program})")?,
            Self::Tool(ToolError::Exit {
                program, status, ..
            }) => write!(f, " ({program}, {status})")?,
            _ => {}
        }
        if let Some(source) = error::Error::source(self) {
            write!(f, ": {source}")?;
        }
        if let Some(cleanup_error) = self.cleanup_error() {
            write!(f, " (cleanup: {cleanup_error})")?;
        }
        Ok(())
    }
}

impl error::Error for Error {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::Device {
                reason: DeviceError::InvalidCapabilities(source),
                ..
            } => Some(source),
            Self::Usage(
                UsageError::InvalidWidth(source)
                | UsageError::InvalidHeight(source)
                | UsageError::InvalidFps(source)
                | UsageError::InvalidFrameCount(source)
                | UsageError::InvalidFrameWait(source),
            ) => Some(source),
            #[cfg(target_pointer_width = "64")]
            Self::Capture(CaptureError::NativeStream(source))
            | Self::Device {
                reason: DeviceError::NativeStream(source),
                ..
            } => Some(source),
            Self::Io { source, .. }
            | Self::Device {
                reason: DeviceError::Resolve(source) | DeviceError::Inspect(source),
                ..
            }
            | Self::Tool(ToolError::Start { source, .. })
            | Self::Capture(
                CaptureError::OutputExists {
                    source: Some(source),
                    ..
                }
                | CaptureError::InspectOutput { source, .. }
                | CaptureError::CreateOutput { source, .. }
                | CaptureError::WriteOutput { source, .. },
            ) => Some(source),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{error::Error as _, os::unix::process::ExitStatusExt};

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn stream_cleanup_keeps_the_primary_error_until_cli_translation() {
        use microvidaris_v4l2::CaptureError as NativeError;

        let source = NativeError::Timeout.with_cleanup(NativeError::InvalidBuffer);
        let error = Error::Capture(CaptureError::NativeStream(source));
        assert_eq!(error.code(), ErrorCode::Capture);
        assert_eq!(error.key(), "capture_stream_timeout");
        assert!(error.details().args.is_empty());
        assert!(error
            .source()
            .is_some_and(|source| source.is::<NativeError>()));
        let text = crate::cli::error_message(&error, crate::locale::Locale::Russian);
        assert_eq!(
            text,
            "Ошибка: истекло время ожидания кадра. Не удалось штатно остановить поток"
        );
    }

    #[test]
    fn output_conflict_keeps_only_the_filename_in_public_arguments() {
        let error = Error::Capture(CaptureError::OutputExists {
            path: "/private/research/sample.png".into(),
            source: Some(io::Error::from(io::ErrorKind::AlreadyExists)),
        });
        assert_eq!(
            error.details(),
            ErrorDetails {
                code: ErrorCode::Capture,
                key: "capture_output_exists",
                severity: ErrorSeverity::Error,
                args: vec!["sample.png".into()],
            }
        );
        assert_eq!(
            error
                .source()
                .unwrap()
                .downcast_ref::<io::Error>()
                .unwrap()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        let text = crate::locale::Locale::Russian.translate_error(&error.details());
        assert!(text.contains("файл sample.png уже существует"));
        assert!(!text.contains("/private/research"));
    }

    #[test]
    fn tool_diagnostic_stays_out_of_public_details_and_cli_text() {
        let status = ExitStatus::from_raw(240 << 8);
        let diagnostic =
            "Error opening private device /dev/v4l/by-id/serial: Device or resource busy";
        let error = Error::Tool(ToolError::Exit {
            program: "ffmpeg",
            status,
            reason: ToolExitReason::Busy,
            diagnostic: diagnostic.into(),
        });
        assert_eq!(
            error.details(),
            ErrorDetails {
                code: ErrorCode::Device,
                key: "device_busy",
                severity: ErrorSeverity::Error,
                args: Vec::new(),
            }
        );
        let text = crate::cli::error_message(&error, crate::locale::Locale::English);
        assert!(text.contains("device is busy"));
        assert!(!text.contains("/dev/v4l/by-id/serial"));
        assert!(
            matches!(error, Error::Tool(ToolError::Exit { diagnostic: stored, .. }) if stored == diagnostic)
        );
    }

    #[test]
    fn failed_cleanup_keeps_the_write_error_as_the_source() {
        let error = Error::Capture(CaptureError::WriteOutput {
            path: "frame.png".into(),
            source: io::Error::other("write failed"),
            cleanup_error: Some(io::Error::from(io::ErrorKind::PermissionDenied)),
        });
        assert_eq!(error.key(), "capture_write_output_failed");
        assert_eq!(error.source().unwrap().to_string(), "write failed");
        assert_eq!(
            error.cleanup_error().unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );
        let text = crate::cli::error_message(&error, crate::locale::Locale::Russian);
        assert!(text.contains("Не удалось удалить неполный файл"));
        assert!(!text.contains("write failed"));
    }
}
