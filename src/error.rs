use crate::{capabilities::ReportField, keys};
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
            Self::MissingPngHeader | Self::InvalidPngDimensions => None,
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
                UsageError::UnknownCommand(_) => keys::USAGE_UNKNOWN_COMMAND,
                UsageError::UnexpectedArgument(_) => keys::USAGE_UNEXPECTED_ARGUMENT,
                UsageError::MissingArgument { .. } => keys::USAGE_MISSING_ARGUMENT,
                UsageError::MissingOptionValue(_) => keys::USAGE_MISSING_OPTION_VALUE,
                UsageError::NonUtf8OptionValue => "usage_non_utf8_option_value",
                UsageError::UnknownOrRepeatedOption(_) => keys::USAGE_UNKNOWN_OR_REPEATED_OPTION,
                UsageError::InvalidSizeSyntax => keys::USAGE_INVALID_SIZE_SYNTAX,
                UsageError::InvalidWidth(_) => keys::USAGE_INVALID_WIDTH,
                UsageError::InvalidHeight(_) => keys::USAGE_INVALID_HEIGHT,
                UsageError::InvalidFps(_) => keys::USAGE_INVALID_FPS,
                UsageError::SizeOutOfRange => keys::USAGE_SIZE_OUT_OF_RANGE,
                UsageError::FpsOutOfRange => keys::USAGE_FPS_OUT_OF_RANGE,
                UsageError::InvalidInputFormat => keys::USAGE_INVALID_INPUT_FORMAT,
                UsageError::InvalidOutputExtension => keys::USAGE_INVALID_OUTPUT_EXTENSION,
            },
            Self::Device { reason, .. } => match reason {
                DeviceError::RelativePath => keys::DEVICE_RELATIVE_PATH,
                DeviceError::NotVideoNode => keys::DEVICE_NOT_VIDEO_NODE,
                DeviceError::NotCharacterDevice => keys::DEVICE_NOT_CHARACTER_DEVICE,
                DeviceError::InvalidCapabilities(_) => keys::DEVICE_CAPABILITIES_INVALID,
                DeviceError::Resolve(source) | DeviceError::Inspect(source) => {
                    match source.kind() {
                        io::ErrorKind::NotFound => keys::DEVICE_NOT_FOUND,
                        io::ErrorKind::PermissionDenied => keys::DEVICE_ACCESS_DENIED,
                        _ => keys::DEVICE_INSPECTION_FAILED,
                    }
                }
            },
            Self::Io { operation, .. } => match operation {
                IoOperation::ReadDirectory => keys::IO_READ_DIRECTORY_FAILED,
                IoOperation::ReadEntry => keys::IO_READ_ENTRY_FAILED,
                IoOperation::ResolvePath => keys::IO_RESOLVE_PATH_FAILED,
                IoOperation::InspectPath => keys::IO_INSPECT_PATH_FAILED,
            },
            Self::Tool(reason) => match reason {
                ToolError::ChecksFailed => keys::TOOL_CHECKS_FAILED,
                ToolError::Start { .. } => keys::TOOL_START_FAILED,
                ToolError::Exit { reason, .. } => match reason {
                    ToolExitReason::Timeout => keys::TOOL_TIMEOUT,
                    ToolExitReason::Terminated => keys::TOOL_TERMINATED,
                    ToolExitReason::Unavailable => keys::TOOL_UNAVAILABLE,
                    ToolExitReason::Busy => keys::DEVICE_BUSY,
                    ToolExitReason::Disconnected => keys::DEVICE_DISCONNECTED,
                    ToolExitReason::AccessDenied => keys::DEVICE_ACCESS_DENIED,
                    ToolExitReason::UnsupportedMode => keys::CAPTURE_UNSUPPORTED_MODE,
                    ToolExitReason::Failed => keys::TOOL_FAILED,
                },
            },
            Self::Capture(reason) => match reason {
                CaptureError::MissingPngHeader => keys::CAPTURE_MISSING_PNG_HEADER,
                CaptureError::InvalidPngDimensions => keys::CAPTURE_INVALID_PNG_DIMENSIONS,
                CaptureError::OutputExists { .. } => keys::CAPTURE_OUTPUT_EXISTS,
                CaptureError::InspectOutput { source, .. } => {
                    output_error_key(source, keys::CAPTURE_INSPECT_OUTPUT_FAILED)
                }
                CaptureError::CreateOutput { source, .. } => {
                    output_error_key(source, keys::CAPTURE_CREATE_OUTPUT_FAILED)
                }
                CaptureError::WriteOutput { source, .. } => {
                    output_error_key(source, keys::CAPTURE_WRITE_OUTPUT_FAILED)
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
            Self::Tool(ToolError::Start { program, .. }) => vec![(*program).into()],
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
}

fn output_error_key(source: &io::Error, fallback: &'static str) -> &'static str {
    match source.kind() {
        io::ErrorKind::PermissionDenied => keys::CAPTURE_OUTPUT_ACCESS_DENIED,
        io::ErrorKind::NotFound => keys::CAPTURE_OUTPUT_DIRECTORY_MISSING,
        io::ErrorKind::NotADirectory => keys::CAPTURE_OUTPUT_NOT_A_DIRECTORY,
        io::ErrorKind::StorageFull => keys::CAPTURE_OUTPUT_NO_SPACE,
        io::ErrorKind::FileTooLarge => keys::CAPTURE_OUTPUT_FILE_TOO_LARGE,
        _ => fallback,
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code().as_str(), self.key())?;
        if let Self::Tool(ToolError::Exit {
            program, status, ..
        }) = self
        {
            write!(f, " ({program}, {status})")?;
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
                | UsageError::InvalidFps(source),
            ) => Some(source),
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
