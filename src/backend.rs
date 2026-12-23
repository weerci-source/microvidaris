//! Linux adapter. Discovery uses sysfs and udev links; probe and capture use
//! established userspace tools. No dependency on a fixed camera index.
use crate::{
    capabilities::{ControlInfo, DeviceCapabilities},
    error::{CaptureError, DeviceError, IoOperation, ToolError, ToolExitReason, UsageError},
    Error, Result,
};

use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Output, Stdio},
};

mod report;
#[cfg(target_pointer_width = "64")]
mod stream;

#[cfg(target_pointer_width = "64")]
pub use stream::{
    discrete_frame_periods, set_scalar_control, start_capture_session, with_capture_session,
    CaptureRequest, CaptureSession,
};

pub use crate::capabilities::DeviceInfo as VideoDevice;

fn is_video_name(name: &OsStr) -> bool {
    name.to_str()
        .and_then(|s| s.strip_prefix("video"))
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

fn device_links(directory: &Path) -> Result<Vec<(PathBuf, PathBuf)>> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error::io(IoOperation::ReadDirectory, directory, e)),
    };
    let mut links = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|e| Error::io(IoOperation::ReadEntry, directory, e))?
            .path();
        // Ignore an unplugged device whose symlink disappeared during enumeration.
        match fs::canonicalize(&path) {
            Ok(node) => links.push((path, node)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::io(IoOperation::ResolvePath, &path, e)),
        }
    }
    links.sort();
    Ok(links)
}

pub fn discover() -> Result<Vec<VideoDevice>> {
    discover_in(Path::new("/dev"), Path::new("/sys/class/video4linux"))
}

fn discover_in(dev_root: &Path, sys_root: &Path) -> Result<Vec<VideoDevice>> {
    let ids = device_links(&dev_root.join("v4l/by-id"))?;
    let paths = device_links(&dev_root.join("v4l/by-path"))?;
    let entries =
        fs::read_dir(dev_root).map_err(|e| Error::io(IoOperation::ReadDirectory, dev_root, e))?;
    let mut devices = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(IoOperation::ReadEntry, dev_root, e))?;
        let filename = entry.file_name();
        if !is_video_name(&filename) {
            continue;
        }
        let node = entry.path();
        let kind = match entry.file_type() {
            Ok(kind) => kind,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(Error::io(IoOperation::InspectPath, &node, e)),
        };
        if !kind.is_char_device() {
            continue;
        }
        let canonical = match fs::canonicalize(&node) {
            Ok(path) => path,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(Error::io(IoOperation::ResolvePath, &node, e)),
        };
        let name = fs::read_to_string(sys_root.join(&filename).join("name"))
            .map(|s| s.trim().to_owned())
            .unwrap_or_else(|_| filename.to_string_lossy().into_owned());
        let aliases = |links: &[(PathBuf, PathBuf)]| {
            links
                .iter()
                .filter(|(_, target)| target == &canonical)
                .map(|(alias, _)| alias.clone())
                .collect()
        };
        devices.push(VideoDevice {
            node,
            name,
            by_id: aliases(&ids),
            by_path: aliases(&paths),
        });
    }
    devices.sort_by_key(|d| {
        d.node
            .file_name()
            .and_then(OsStr::to_str)
            .and_then(|n| n.strip_prefix("video"))
            .and_then(|n| n.parse::<u32>().ok())
            .unwrap_or(u32::MAX)
    });
    Ok(devices)
}

/// Resolve a V4L2 device without accepting files, URLs, or arbitrary inputs.
pub fn validate_device(path: &Path) -> Result<()> {
    let error = |reason| Error::Device {
        path: path.to_owned(),
        reason,
    };
    if !path.is_absolute() {
        return Err(error(DeviceError::RelativePath));
    }
    let canonical = fs::canonicalize(path).map_err(|e| error(DeviceError::Resolve(e)))?;
    if canonical.parent() != Some(Path::new("/dev"))
        || !canonical.file_name().is_some_and(is_video_name)
    {
        return Err(error(DeviceError::NotVideoNode));
    }
    let metadata = fs::metadata(&canonical).map_err(|e| error(DeviceError::Inspect(e)))?;
    if !metadata.file_type().is_char_device() {
        return Err(error(DeviceError::NotCharacterDevice));
    }
    Ok(())
}

fn tool_exit_reason(status: ExitStatus, diagnostic: &str, device: Option<&Path>) -> ToolExitReason {
    match status.code() {
        Some(124) => return ToolExitReason::Timeout,
        None | Some(137) => return ToolExitReason::Terminated,
        Some(126 | 127) if diagnostic.starts_with("timeout:") => {
            return ToolExitReason::Unavailable
        }
        _ => {}
    }
    let Some(device) = device else {
        return ToolExitReason::Failed;
    };

    // The adapter runs tools in the C locale. Match specific diagnostics and
    // leave unfamiliar ones as generic tool failures.
    for line in diagnostic.lines().map(str::trim_end) {
        if line.ends_with(": Device or resource busy") {
            return ToolExitReason::Busy;
        }
        if line.ends_with(": Permission denied") {
            return ToolExitReason::AccessDenied;
        }
        if line.ends_with(": No such device") || line.ends_with(": No such device or address") {
            return ToolExitReason::Disconnected;
        }
        if line.contains("Cannot find a proper format for codec")
            || line.contains("Unknown V4L2 pixel format equivalent")
            || line.contains("No such input format:")
            || line.contains("No such pixel format:")
        {
            return ToolExitReason::UnsupportedMode;
        }
    }
    match fs::metadata(device) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => ToolExitReason::Disconnected,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => ToolExitReason::AccessDenied,
        _ => ToolExitReason::Failed,
    }
}

fn run(
    program: &'static str,
    args: &[OsString],
    seconds: u32,
    device: Option<&Path>,
) -> Result<Output> {
    let result = Command::new("timeout")
        .arg("--kill-after=2s")
        .arg(format!("{seconds}s"))
        .arg(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .map_err(|source| Error::Tool(ToolError::Start { program, source }))?;
    if !result.status.success() {
        let diagnostic = String::from_utf8_lossy(&result.stderr).trim().to_owned();
        let reason = tool_exit_reason(result.status, &diagnostic, device);
        return Err(Error::Tool(ToolError::Exit {
            program,
            status: result.status,
            reason,
            diagnostic,
        }));
    }
    Ok(result)
}

#[derive(Debug)]
pub struct ProbeReport {
    pub information: String,
    pub formats: String,
    pub controls: String,
}

pub fn probe(device: &Path) -> Result<ProbeReport> {
    validate_device(device)?;
    Ok(ProbeReport {
        information: query(device, "--all")?,
        formats: query(device, "--list-formats-ext")?,
        controls: query(device, "--list-ctrls-menus")?,
    })
}

fn query(device: &Path, flag: &str) -> Result<String> {
    let args = ["-d".into(), device.as_os_str().to_owned(), flag.into()];
    let result = run("v4l2-ctl", &args, 10, Some(device))?;
    Ok(String::from_utf8_lossy(&result.stdout).into_owned())
}

/// Read capabilities from one explicitly selected node without streaming.
pub fn capabilities(device: &Path) -> Result<DeviceCapabilities> {
    validate_device(device)?;
    let invalid_report = |field| Error::Device {
        path: device.to_owned(),
        reason: DeviceError::InvalidCapabilities(field),
    };
    let mut result = report::information(&query(device, "--info")?).map_err(invalid_report)?;
    if result.captures_video() {
        result.formats =
            report::formats(&query(device, "--list-formats-ext")?).map_err(invalid_report)?;
    }
    result.controls = read_camera_controls(device)?;
    Ok(result)
}

pub fn camera_controls(device: &Path) -> Result<Vec<ControlInfo>> {
    validate_device(device)?;
    read_camera_controls(device)
}

fn read_camera_controls(device: &Path) -> Result<Vec<ControlInfo>> {
    report::controls(&query(device, "--list-ctrls-menus")?).map_err(|field| Error::Device {
        path: device.to_owned(),
        reason: DeviceError::InvalidCapabilities(field),
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CaptureOptions {
    /// Omit to use the default mode negotiated by FFmpeg and the driver.
    pub size: Option<(u32, u32)>,
    pub fps: Option<u32>,
    pub input_format: Option<String>,
}

impl CaptureOptions {
    pub fn validate(&self) -> Result<()> {
        validate_capture_mode(self.size, self.fps)?;
        if self.input_format.as_ref().is_some_and(|f| {
            f.is_empty()
                || f.len() > 32
                || !f.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        }) {
            return Err(UsageError::InvalidInputFormat.into());
        }
        Ok(())
    }
}

pub(crate) fn validate_capture_mode(size: Option<(u32, u32)>, fps: Option<u32>) -> Result<()> {
    if size.is_some_and(|(w, h)| !(1..=8192).contains(&w) || !(1..=8192).contains(&h)) {
        return Err(UsageError::SizeOutOfRange.into());
    }
    if fps.is_some_and(|fps| !(1..=240).contains(&fps)) {
        return Err(UsageError::FpsOutOfRange.into());
    }
    Ok(())
}

fn capture_arguments(device: &Path, options: &CaptureOptions) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "v4l2",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    if let Some((w, h)) = options.size {
        args.extend([OsString::from("-video_size"), format!("{w}x{h}").into()]);
    }
    if let Some(fps) = options.fps {
        args.extend([OsString::from("-framerate"), fps.to_string().into()]);
    }
    if let Some(format) = &options.input_format {
        args.extend([
            OsString::from("-input_format"),
            OsString::from(format.as_str()),
        ]);
    }
    args.extend([OsString::from("-i"), device.as_os_str().to_owned()]);
    args.extend(
        [
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-threads",
            "1",
            "-c:v",
            "png",
            "-f",
            "image2pipe",
            "pipe:1",
        ]
        .into_iter()
        .map(OsString::from),
    );
    args
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureInfo {
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
}

/// Reads the dimensions from the PNG header.
pub fn png_info(data: &[u8]) -> Result<CaptureInfo> {
    if data.len() < 33
        || &data[..8] != b"\x89PNG\r\n\x1a\n"
        || &data[8..12] != b"\0\0\0\r"
        || &data[12..16] != b"IHDR"
    {
        return Err(Error::Capture(CaptureError::MissingPngHeader));
    }
    let width = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
    let height = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
    if width == 0 || height == 0 {
        return Err(Error::Capture(CaptureError::InvalidPngDimensions));
    }
    Ok(CaptureInfo {
        width,
        height,
        bytes: data.len(),
    })
}

fn check_output_path(output: &Path) -> Result<()> {
    if !output
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        return Err(UsageError::InvalidOutputExtension.into());
    }
    match fs::symlink_metadata(output) {
        Ok(_) => Err(Error::Capture(CaptureError::OutputExists {
            path: output.to_owned(),
            source: None,
        })),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(Error::Capture(CaptureError::InspectOutput {
            path: output.to_owned(),
            source,
        })),
    }
}

fn remove_partial_output(output: &Path, file: &File) -> io::Result<()> {
    let expected = file.metadata()?;
    let actual = match fs::symlink_metadata(output) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if (expected.dev(), expected.ino()) != (actual.dev(), actual.ino()) {
        return Err(io::Error::other(
            "the output path now refers to a different file",
        ));
    }
    fs::remove_file(output)
}

fn save_new(output: &Path, data: &[u8]) -> Result<()> {
    // create_new prevents replacing an existing file or following an existing symlink.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|source| {
            let path = output.to_owned();
            Error::Capture(if source.kind() == io::ErrorKind::AlreadyExists {
                CaptureError::OutputExists {
                    path,
                    source: Some(source),
                }
            } else {
                CaptureError::CreateOutput { path, source }
            })
        })?;
    if let Err(source) = file.write_all(data).and_then(|_| file.sync_all()) {
        let cleanup_error = remove_partial_output(output, &file).err();
        return Err(Error::Capture(CaptureError::WriteOutput {
            path: output.to_owned(),
            source,
            cleanup_error,
        }));
    }
    Ok(())
}

/// Writes an encoded PNG without replacing an existing file or following a symlink.
pub fn save_png(output: &Path, data: &[u8]) -> Result<CaptureInfo> {
    check_output_path(output)?;
    let info = png_info(data)?;
    save_new(output, data)?;
    Ok(info)
}

pub fn capture(device: &Path, output: &Path, options: &CaptureOptions) -> Result<CaptureInfo> {
    options.validate()?;
    check_output_path(output)?;
    validate_device(device)?;
    let response = run(
        "ffmpeg",
        &capture_arguments(device, options),
        20,
        Some(device),
    )?;
    save_png(output, &response.stdout)
}

pub fn tool_versions() -> Vec<(&'static str, Result<String>)> {
    let version = |tool, version_flag: &str| {
        run(tool, &[version_flag.into()], 5, None).map(|r| {
            String::from_utf8_lossy(&r.stdout)
                .lines()
                .next()
                .unwrap_or("")
                .to_owned()
        })
    };
    let timeout = version("timeout", "--version");
    if timeout.is_err() {
        return vec![("timeout", timeout)];
    }
    vec![
        ("v4l2-ctl", version("v4l2-ctl", "--version")),
        ("ffmpeg", version("ffmpeg", "-version")),
        ("timeout", timeout),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn classifies_known_device_tool_failures() {
        let cases = [
            (
                "Error opening input: Device or resource busy",
                ToolExitReason::Busy,
            ),
            (
                "ioctl(VIDIOC_DQBUF): No such device",
                ToolExitReason::Disconnected,
            ),
            (
                "Cannot open video device /dev/example: Permission denied",
                ToolExitReason::AccessDenied,
            ),
            (
                "Cannot find a proper format for codec 'example'",
                ToolExitReason::UnsupportedMode,
            ),
            (
                "No such input format: example.",
                ToolExitReason::UnsupportedMode,
            ),
            ("unrecognized diagnostic", ToolExitReason::Failed),
        ];
        let status = ExitStatus::from_raw(1 << 8);
        for (diagnostic, expected) in cases {
            assert_eq!(
                tool_exit_reason(status, diagnostic, Some(Path::new("/dev/null"))),
                expected
            );
        }
        assert_eq!(
            tool_exit_reason(status, cases[0].0, None),
            ToolExitReason::Failed
        );
    }

    #[test]
    fn distinguishes_timeout_from_termination() {
        let timed_out = ExitStatus::from_raw(124 << 8);
        let terminated = ExitStatus::from_raw(9);
        assert_eq!(
            tool_exit_reason(timed_out, "", None),
            ToolExitReason::Timeout
        );
        assert_eq!(
            tool_exit_reason(terminated, "", None),
            ToolExitReason::Terminated
        );
    }

    #[test]
    fn video_node_names_are_strict() {
        for name in ["video0", "video2", "video99"] {
            assert!(is_video_name(OsStr::new(name)));
        }
        for name in ["video", "video-1", "video2x", "media0", "video/2"] {
            assert!(!is_video_name(OsStr::new(name)));
        }
    }

    #[test]
    fn aliases_are_preferred_over_dynamic_index() {
        let device = VideoDevice {
            node: "/dev/video2".into(),
            name: "USB camera".into(),
            by_id: vec!["/dev/v4l/by-id/example".into()],
            by_path: vec!["/dev/v4l/by-path/example".into()],
        };
        assert_eq!(device.preferred_path(), Path::new("/dev/v4l/by-id/example"));
        let device = VideoDevice {
            by_id: vec![],
            ..device
        };
        assert_eq!(
            device.preferred_path(),
            Path::new("/dev/v4l/by-path/example")
        );
    }

    #[test]
    fn frame_input_options_precede_input() {
        let args = capture_arguments(
            Path::new("/dev/video2"),
            &CaptureOptions {
                size: Some((640, 480)),
                fps: Some(30),
                input_format: Some("yuyv422".into()),
            },
        );
        let args: Vec<_> = args.iter().map(|a| a.to_string_lossy()).collect();
        let input = args.iter().position(|a| a == "-i").unwrap();
        assert_eq!(args[input + 1], "/dev/video2");
        assert!(args[..input].iter().any(|a| a == "640x480"));
        assert!(args[..input].iter().any(|a| a == "yuyv422"));
        assert_eq!(args.last().unwrap(), "pipe:1");
    }

    #[test]
    fn png_header_dimensions() {
        let mut bytes = vec![0; 33];
        bytes[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        bytes[8..12].copy_from_slice(&13u32.to_be_bytes());
        bytes[12..16].copy_from_slice(b"IHDR");
        bytes[16..20].copy_from_slice(&640u32.to_be_bytes());
        bytes[20..24].copy_from_slice(&480u32.to_be_bytes());
        let info = png_info(&bytes).unwrap();
        assert_eq!((info.width, info.height), (640, 480));
        assert!(png_info(b"not PNG").is_err());
    }

    #[test]
    fn rejects_non_device_paths() {
        assert_eq!(
            validate_device(Path::new("/dev/null")).unwrap_err().key(),
            "device_not_video_node"
        );
        assert_eq!(
            validate_device(Path::new("video2")).unwrap_err().key(),
            "device_relative_path"
        );
    }

    #[test]
    fn default_capture_options_are_valid() {
        assert!(CaptureOptions::default().validate().is_ok());
        assert!(CaptureOptions {
            fps: Some(0),
            ..Default::default()
        }
        .validate()
        .is_err());
    }
}
