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

/// Boundary data for presentation. Diagnostic sources, stderr and paths stay in Rust.
#[derive(Debug, PartialEq, Eq)]
pub struct ErrorDetails {
    pub code: ErrorCode,
    pub key: &'static str,
    pub severity: &'static str,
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
                UsageError::InvalidInputFormat => "usage_invalid_input_format",
                UsageError::InvalidOutputExtension => "usage_invalid_output_extension",
            },
            Self::Device { reason, .. } => match reason {
                DeviceError::RelativePath => "device_relative_path",
                DeviceError::NotVideoNode => "device_not_video_node",
                DeviceError::NotCharacterDevice => "device_not_character_device",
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
                CaptureError::MissingPngHeader => "capture_missing_png_header",
                CaptureError::InvalidPngDimensions => "capture_invalid_png_dimensions",
                CaptureError::OutputExists { .. } => "capture_output_exists",
                CaptureError::InspectOutput { .. } => "capture_inspect_output_failed",
                CaptureError::CreateOutput { .. } => "capture_create_output_failed",
                CaptureError::WriteOutput { .. } => "capture_write_output_failed",
            },
        }
    }

    pub fn details(&self) -> ErrorDetails {
        let args = match self {
            Self::Usage(UsageError::MissingArgument { command, argument }) => {
                vec![(*command).into(), (*argument).into()]
            }
            Self::Capture(CaptureError::OutputExists { path, .. }) => {
                vec![path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()]
            }
            _ => Vec::new(),
        };
        ErrorDetails {
            code: self.code(),
            key: self.key(),
            severity: "error",
            args,
        }
    }
}

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownCommand(command) => write!(f, "unknown command {command:?}"),
            Self::UnexpectedArgument(arg) => write!(f, "unexpected argument {arg:?}"),
            Self::MissingArgument { command, argument } => {
                write!(f, "{command} requires {argument}")
            }
            Self::MissingOptionValue(flag) => write!(f, "missing value for {flag:?}"),
            Self::NonUtf8OptionValue => f.write_str("option value must be UTF-8"),
            Self::UnknownOrRepeatedOption(flag) => write!(f, "unknown or repeated option {flag:?}"),
            Self::InvalidSizeSyntax => f.write_str("expected WIDTHxHEIGHT"),
            Self::InvalidWidth(_) => f.write_str("invalid width"),
            Self::InvalidHeight(_) => f.write_str("invalid height"),
            Self::InvalidFps(_) => f.write_str("invalid fps"),
            Self::SizeOutOfRange => f.write_str("size must be WIDTHxHEIGHT, each in 1..8192"),
            Self::FpsOutOfRange => f.write_str("fps must be in 1..240"),
            Self::InvalidInputFormat => f.write_str("invalid FFmpeg input pixel format"),
            Self::InvalidOutputExtension => f.write_str("the output path must end in .png"),
        }
    }
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ChecksFailed => {
                f.write_str("required tool checks failed (v4l-utils, ffmpeg, coreutils)")
            }
            Self::Start { program, source } => {
                write!(f, "start {program} via GNU timeout (coreutils): {source}")
            }
            Self::Exit {
                program,
                status,
                reason,
                ..
            } => {
                let message = match reason {
                    ToolExitReason::Timeout => "timed out",
                    ToolExitReason::Terminated => "was terminated",
                    ToolExitReason::Unavailable => "could not start the required tool",
                    ToolExitReason::Busy => {
                        "device is busy. Close other applications using it and retry"
                    }
                    ToolExitReason::Disconnected => {
                        "selected device is no longer available. Reconnect it and select it again"
                    }
                    ToolExitReason::AccessDenied => {
                        "permission denied when using the selected device"
                    }
                    ToolExitReason::UnsupportedMode => {
                        "capture mode is unsupported. Run probe to check available modes"
                    }
                    ToolExitReason::Failed => "command failed",
                };
                write!(f, "{program}: {message} ({status})")
            }
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(reason) => write!(f, "invalid arguments: {reason}"),
            Self::Device { path, reason } => match reason {
                DeviceError::RelativePath => {
                    f.write_str("device: use an absolute /dev/videoN or /dev/v4l/... path")
                }
                DeviceError::NotVideoNode => {
                    write!(f, "device: {} is not a V4L2 video node", path.display())
                }
                DeviceError::NotCharacterDevice => {
                    write!(f, "device: {} is not a character device", path.display())
                }
                DeviceError::Resolve(source) => {
                    write!(f, "resolve device {}: {source}", path.display())
                }
                DeviceError::Inspect(source) => {
                    write!(f, "inspect device {}: {source}", path.display())
                }
            },
            Self::Io {
                operation,
                path,
                source,
            } => {
                let verb = match operation {
                    IoOperation::ReadDirectory => "read directory",
                    IoOperation::ReadEntry => "read entry in",
                    IoOperation::ResolvePath => "resolve",
                    IoOperation::InspectPath => "inspect",
                };
                write!(f, "{verb} {}: {source}", path.display())
            }
            Self::Tool(reason) => reason.fmt(f),
            Self::Capture(reason) => match reason {
                CaptureError::MissingPngHeader => {
                    f.write_str("capture: FFmpeg did not return a PNG header")
                }
                CaptureError::InvalidPngDimensions => {
                    f.write_str("capture: invalid PNG dimensions")
                }
                CaptureError::OutputExists { path, .. } => write!(
                    f,
                    "capture: output already exists: {}. Choose a new output path",
                    path.display()
                ),
                CaptureError::InspectOutput { path, source } => {
                    write!(f, "inspect {}: {source}", path.display())
                }
                CaptureError::CreateOutput { path, source } => {
                    write!(f, "create {}: {source}", path.display())
                }
                CaptureError::WriteOutput {
                    path,
                    source,
                    cleanup_error,
                } => {
                    write!(f, "write {}: {source}", path.display())?;
                    if let Some(cleanup_error) = cleanup_error {
                        write!(f, ". Incomplete output cleanup failed: {cleanup_error}")?;
                    }
                    Ok(())
                }
            },
        }
    }
}

impl error::Error for Error {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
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
                severity: "error",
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
                severity: "error",
                args: Vec::new(),
            }
        );
        assert!(error.to_string().contains("device is busy"));
        assert!(!error.to_string().contains("/dev/v4l/by-id/serial"));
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
        assert!(error
            .to_string()
            .contains("Incomplete output cleanup failed"));
    }
}
