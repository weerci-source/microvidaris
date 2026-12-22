//! Linux adapter. Discovery uses sysfs and udev links; probe and capture use
//! established userspace tools. No dependency on a fixed camera index.
use crate::{Error, Result};
use std::{
    ffi::{OsStr, OsString},
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::FileTypeExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoDevice {
    pub node: PathBuf,
    pub name: String,
    pub by_id: Vec<PathBuf>,
    pub by_path: Vec<PathBuf>,
}

impl VideoDevice {
    pub fn preferred_path(&self) -> &Path {
        self.by_id
            .first()
            .or_else(|| self.by_path.first())
            .map(PathBuf::as_path)
            .unwrap_or(&self.node)
    }
}

fn is_video_name(name: &OsStr) -> bool {
    name.to_str()
        .and_then(|s| s.strip_prefix("video"))
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

fn device_links(directory: &Path) -> Result<Vec<(PathBuf, PathBuf)>> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error::io(format!("read {}", directory.display()), e)),
    };
    let mut links = Vec::new();
    for entry in entries {
        let path = entry.map_err(|e| Error::io("read device link", e))?.path();
        // Ignore an unplugged device whose symlink disappeared during enumeration.
        match fs::canonicalize(&path) {
            Ok(node) => links.push((path, node)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::io(format!("resolve {}", path.display()), e)),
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
        fs::read_dir(dev_root).map_err(|e| Error::io(format!("read {}", dev_root.display()), e))?;
    let mut devices = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| Error::io("read device directory", e))?;
        let filename = entry.file_name();
        if !is_video_name(&filename) {
            continue;
        }
        let node = entry.path();
        let kind = match entry.file_type() {
            Ok(kind) => kind,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(Error::io(format!("inspect {}", node.display()), e)),
        };
        if !kind.is_char_device() {
            continue;
        }
        let canonical = match fs::canonicalize(&node) {
            Ok(path) => path,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(Error::io(format!("resolve {}", node.display()), e)),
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
    if !path.is_absolute() {
        return Err(Error::Device(
            "use an absolute /dev/videoN or /dev/v4l/... path".into(),
        ));
    }
    let canonical = fs::canonicalize(path)
        .map_err(|e| Error::io(format!("resolve device {}", path.display()), e))?;
    if canonical.parent() != Some(Path::new("/dev"))
        || !canonical.file_name().is_some_and(is_video_name)
    {
        return Err(Error::Device(format!(
            "{} is not a V4L2 video node",
            path.display()
        )));
    }
    let metadata = fs::metadata(&canonical)
        .map_err(|e| Error::io(format!("inspect {}", canonical.display()), e))?;
    if !metadata.file_type().is_char_device() {
        return Err(Error::Device(format!(
            "{} is not a character device",
            canonical.display()
        )));
    }
    Ok(())
}

fn run(program: &'static str, args: &[OsString], seconds: u32) -> Result<Output> {
    let result = Command::new("timeout")
        .arg("--kill-after=2s")
        .arg(format!("{seconds}s"))
        .arg(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::io(format!("start {program} via GNU timeout (coreutils)"), e))?;
    if !result.status.success() {
        return Err(Error::Tool {
            program,
            code: result.status.code(),
            diagnostic: String::from_utf8_lossy(&result.stderr).trim().to_owned(),
        });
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
    let query = |flag: &str| -> Result<String> {
        let args = ["-d".into(), device.as_os_str().to_owned(), flag.into()];
        let result = run("v4l2-ctl", &args, 10)?;
        Ok(String::from_utf8_lossy(&result.stdout).into_owned())
    };
    Ok(ProbeReport {
        information: query("--all")?,
        formats: query("--list-formats-ext")?,
        controls: query("--list-ctrls-menus")?,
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
        if self
            .size
            .is_some_and(|(w, h)| !(1..=8192).contains(&w) || !(1..=8192).contains(&h))
        {
            return Err(Error::Usage(
                "size must be WIDTHxHEIGHT, each in 1..8192".into(),
            ));
        }
        if self.fps.is_some_and(|fps| !(1..=240).contains(&fps)) {
            return Err(Error::Usage("fps must be in 1..240".into()));
        }
        if self.input_format.as_ref().is_some_and(|f| {
            f.is_empty()
                || f.len() > 32
                || !f.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        }) {
            return Err(Error::Usage("invalid FFmpeg input pixel format".into()));
        }
        Ok(())
    }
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

fn png_info(data: &[u8]) -> Result<CaptureInfo> {
    if data.len() < 33
        || &data[..8] != b"\x89PNG\r\n\x1a\n"
        || &data[8..12] != b"\0\0\0\r"
        || &data[12..16] != b"IHDR"
    {
        return Err(Error::Capture("FFmpeg did not return a PNG header".into()));
    }
    let width = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
    let height = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
    if width == 0 || height == 0 {
        return Err(Error::Capture("invalid PNG dimensions".into()));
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
        return Err(Error::Usage("the output path must end in .png".into()));
    }
    match fs::symlink_metadata(output) {
        Ok(_) => Err(Error::Capture(format!(
            "output already exists: {}",
            output.display()
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::io(format!("inspect {}", output.display()), e)),
    }
}

fn save_new(output: &Path, data: &[u8]) -> Result<()> {
    // create_new prevents replacing an existing file or following an existing symlink.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)
        .map_err(|e| Error::io(format!("create {}", output.display()), e))?;
    if let Err(e) = file.write_all(data).and_then(|_| file.sync_all()) {
        drop(file);
        // Best-effort cleanup of an incomplete output.
        let _ = fs::remove_file(output);
        return Err(Error::io(format!("write {}", output.display()), e));
    }
    Ok(())
}

pub fn capture(device: &Path, output: &Path, options: &CaptureOptions) -> Result<CaptureInfo> {
    options.validate()?;
    check_output_path(output)?;
    validate_device(device)?;
    let response = run("ffmpeg", &capture_arguments(device, options), 20)?;
    let info = png_info(&response.stdout)?;
    save_new(output, &response.stdout)?;
    Ok(info)
}

pub fn tool_versions() -> Vec<(&'static str, Result<String>)> {
    [
        ("v4l2-ctl", "--version"),
        ("ffmpeg", "-version"),
        ("timeout", "--version"),
    ]
    .into_iter()
    .map(|(tool, version_flag)| {
        let result = run(tool, &[version_flag.into()], 5).map(|r| {
            String::from_utf8_lossy(&r.stdout)
                .lines()
                .next()
                .unwrap_or("")
                .to_owned()
        });
        (tool, result)
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(validate_device(Path::new("/dev/null")).is_err());
        assert!(validate_device(Path::new("video2")).is_err());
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
