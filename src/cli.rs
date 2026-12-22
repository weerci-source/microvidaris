use crate::{
    backend::{self, CaptureOptions},
    Error, Result,
};
use std::{ffi::OsString, path::PathBuf};

pub const HELP: &str = "\
Microvidaris CLI 0.1 — Linux V4L2 diagnostics

Usage:
  microvidaris-cli doctor
  microvidaris-cli list
  microvidaris-cli probe DEVICE
  microvidaris-cli capture DEVICE OUTPUT.png [--size WIDTHxHEIGHT]
                           [--fps FPS] [--input-format FORMAT]
  microvidaris-cli --help
  microvidaris-cli --version

DEVICE: explicit /dev/videoN or a stable /dev/v4l/by-id/... link.
No camera is opened automatically. Output files are never overwritten.
";

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Help,
    Version,
    Doctor,
    List,
    Probe(PathBuf),
    Capture {
        device: PathBuf,
        output: PathBuf,
        options: CaptureOptions,
    },
}

fn usage(message: impl Into<String>) -> Error {
    Error::Usage(message.into())
}

pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Action> {
    let mut args = args.into_iter();
    let command = args.next().unwrap_or_else(|| "--help".into());
    let action = match command.to_str() {
        Some("--help" | "-h" | "help") => Action::Help,
        Some("--version" | "-V") => Action::Version,
        Some("doctor") => Action::Doctor,
        Some("list") => Action::List,
        Some("probe") => Action::Probe(PathBuf::from(
            args.next().ok_or_else(|| usage("probe requires DEVICE"))?,
        )),
        Some("capture") => {
            let device = args
                .next()
                .ok_or_else(|| usage("capture requires DEVICE"))?
                .into();
            let output = args
                .next()
                .ok_or_else(|| usage("capture requires OUTPUT.png"))?
                .into();
            let mut options = CaptureOptions::default();
            while let Some(flag) = args.next() {
                let value = args
                    .next()
                    .ok_or_else(|| usage(format!("missing value for {flag:?}")))?;
                let value = value
                    .to_str()
                    .ok_or_else(|| usage("option value must be UTF-8"))?;
                match flag.to_str() {
                    Some("--size") if options.size.is_none() => {
                        let (w, h) = value
                            .split_once('x')
                            .ok_or_else(|| usage("expected WIDTHxHEIGHT"))?;
                        options.size = Some((
                            w.parse().map_err(|_| usage("invalid width"))?,
                            h.parse().map_err(|_| usage("invalid height"))?,
                        ));
                    }
                    Some("--fps") if options.fps.is_none() => {
                        options.fps = Some(value.parse().map_err(|_| usage("invalid fps"))?);
                    }
                    Some("--input-format") if options.input_format.is_none() => {
                        options.input_format = Some(value.to_owned());
                    }
                    _ => return Err(usage(format!("unknown or repeated option {flag:?}"))),
                }
            }
            options.validate()?;
            return Ok(Action::Capture {
                device,
                output,
                options,
            });
        }
        _ => return Err(usage(format!("unknown command {command:?}"))),
    };
    if let Some(extra) = args.next() {
        return Err(usage(format!("unexpected argument {extra:?}")));
    }
    Ok(action)
}

pub fn execute(action: Action) -> Result<()> {
    match action {
        Action::Help => print!("{HELP}"),
        Action::Version => println!("microvidaris-cli {}", env!("CARGO_PKG_VERSION")),
        Action::Doctor => {
            let mut failed = false;
            for (name, version) in backend::tool_versions() {
                match version {
                    Ok(version) => println!("{name}: OK ({version})"),
                    Err(error) => {
                        failed = true;
                        eprintln!("{name}: {error}");
                    }
                }
            }
            if failed {
                return Err(Error::Device(
                    "install required tools: v4l-utils, ffmpeg, coreutils".into(),
                ));
            }
        }
        Action::List => {
            let devices = backend::discover()?;
            if devices.is_empty() {
                println!("No V4L2 video nodes found.");
            }
            for device in devices {
                println!("{} — {}", device.node.display(), device.name);
                println!("  Preferred path: {}", device.preferred_path().display());
                for path in device.by_id.iter().chain(&device.by_path) {
                    println!("  Alias: {}", path.display());
                }
            }
            println!("Use probe to verify video capture capabilities of a particular node.");
        }
        Action::Probe(device) => {
            let report = backend::probe(&device)?;
            println!(
                "Device: {}\n\n=== Information ===\n{}\n=== Formats ===\n{}\n=== Controls ===\n{}",
                device.display(),
                report.information,
                report.formats,
                report.controls
            );
        }
        Action::Capture {
            device,
            output,
            options,
        } => {
            let info = backend::capture(&device, &output, &options)?;
            println!(
                "Saved {}: {}x{}, {} bytes (PNG)",
                output.display(),
                info.width,
                info.height,
                info.bytes
            );
            if let Some(size) = options.size {
                if size != (info.width, info.height) {
                    eprintln!("Warning: driver returned a different size from the requested mode.");
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(args: &[&str]) -> Result<Action> {
        parse(args.iter().map(|a| OsString::from(*a)))
    }

    #[test]
    fn parses_list() {
        assert_eq!(p(&["list"]).unwrap(), Action::List);
        assert!(p(&["list", "extra"]).is_err());
    }

    #[test]
    fn explicit_device_required() {
        assert!(p(&["capture"]).is_err());
        assert!(p(&["probe"]).is_err());
        assert!(p(&["capture", "/dev/video2"]).is_err());
    }

    #[test]
    fn parses_capture_options() {
        let action = p(&[
            "capture",
            "/dev/video2",
            "a.png",
            "--size",
            "640x480",
            "--fps",
            "30",
            "--input-format",
            "yuyv422",
        ])
        .unwrap();
        match action {
            Action::Capture { options, .. } => {
                assert_eq!(options.size, Some((640, 480)));
                assert_eq!(options.fps, Some(30));
                assert_eq!(options.input_format.as_deref(), Some("yuyv422"));
            }
            _ => panic!("expected capture"),
        }
    }

    #[test]
    fn rejects_invalid_options() {
        assert!(p(&["capture", "/dev/video2", "a.png", "--size", "0x480"]).is_err());
        assert!(p(&[
            "capture",
            "/dev/video2",
            "a.png",
            "--fps",
            "30",
            "--fps",
            "15"
        ])
        .is_err());
        assert!(p(&["capture", "/dev/video2", "a.png", "--fps"]).is_err());
    }
}
