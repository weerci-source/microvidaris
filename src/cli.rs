use crate::{
    backend::{self, CaptureOptions},
    capabilities::{DeviceCapabilities, FrameInterval, FrameSize},
    error::{ErrorCode, ToolError, UsageError},
    keys,
    locale::Locale,
    Error, Result,
};
use std::{ffi::OsString, path::PathBuf};

pub const HELP: &str = "\
Microvidaris CLI 0.1 — Linux V4L2 diagnostics

Usage:
  microvidaris-cli doctor
  microvidaris-cli list
  microvidaris-cli probe DEVICE
  microvidaris-cli capabilities DEVICE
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
    Capabilities(PathBuf),
    Capture {
        device: PathBuf,
        output: PathBuf,
        options: CaptureOptions,
    },
}

pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Action> {
    let mut args = args.into_iter();
    let command = args.next().unwrap_or_else(|| "--help".into());
    let action = match command.to_str() {
        Some("--help" | "-h" | "help") => Action::Help,
        Some("--version" | "-V") => Action::Version,
        Some("doctor") => Action::Doctor,
        Some("list") => Action::List,
        Some("probe") => Action::Probe(required_path(&mut args, "probe", "DEVICE")?),
        Some("capabilities") => {
            Action::Capabilities(required_path(&mut args, "capabilities", "DEVICE")?)
        }
        Some("capture") => {
            let device = required_path(&mut args, "capture", "DEVICE")?;
            let output = required_path(&mut args, "capture", "OUTPUT.png")?;
            let mut options = CaptureOptions::default();
            while let Some(flag) = args.next() {
                let Some(value) = args.next() else {
                    return Err(UsageError::MissingOptionValue(flag).into());
                };
                let value = value.to_str().ok_or(UsageError::NonUtf8OptionValue)?;
                match flag.to_str() {
                    Some("--size") if options.size.is_none() => {
                        let (w, h) = value.split_once('x').ok_or(UsageError::InvalidSizeSyntax)?;
                        options.size = Some((
                            w.parse().map_err(UsageError::InvalidWidth)?,
                            h.parse().map_err(UsageError::InvalidHeight)?,
                        ));
                    }
                    Some("--fps") if options.fps.is_none() => {
                        options.fps = Some(value.parse().map_err(UsageError::InvalidFps)?);
                    }
                    Some("--input-format") if options.input_format.is_none() => {
                        options.input_format = Some(value.to_owned());
                    }
                    _ => return Err(UsageError::UnknownOrRepeatedOption(flag).into()),
                }
            }
            options.validate()?;
            return Ok(Action::Capture {
                device,
                output,
                options,
            });
        }
        _ => return Err(UsageError::UnknownCommand(command).into()),
    };
    if let Some(extra) = args.next() {
        return Err(UsageError::UnexpectedArgument(extra).into());
    }
    Ok(action)
}

fn required_path(
    args: &mut impl Iterator<Item = OsString>,
    command: &'static str,
    argument: &'static str,
) -> Result<PathBuf> {
    let path = args
        .next()
        .ok_or(UsageError::MissingArgument { command, argument })?;
    Ok(path.into())
}

pub fn execute(action: Action) -> Result<()> {
    execute_localized(action, Locale::from_env())
}

pub fn execute_localized(action: Action, locale: Locale) -> Result<()> {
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
                        eprintln!("{}", error_message(&error, locale));
                    }
                }
            }
            if failed {
                return Err(Error::Tool(ToolError::ChecksFailed));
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
        Action::Capabilities(device) => {
            let report = backend::capabilities(&device)?;
            println!("Device: {}", device.display());
            print_capabilities(&report);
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
            if let Some((width, height)) = options
                .size
                .filter(|size| *size != (info.width, info.height))
            {
                let message = locale.translate(
                    keys::CAPTURE_SIZE_ADJUSTED,
                    &[
                        format!("{width}x{height}"),
                        format!("{}x{}", info.width, info.height),
                    ],
                );
                eprintln!("{}", locale.translate(keys::CLI_WARNING, &[message]));
            }
        }
    }
    Ok(())
}

fn print_capabilities(report: &DeviceCapabilities) {
    println!("{} ({})", report.card, report.driver);
    println!("Video capture: {}", report.captures_video());
    println!("Metadata capture: {}", report.captures_metadata());
    for format in &report.formats {
        println!("{} ({})", format.fourcc, format.description);
        for size in &format.sizes {
            match size {
                FrameSize::Discrete { size, intervals } => {
                    println!("  {size}");
                    for interval in intervals {
                        match interval {
                            FrameInterval::Discrete {
                                period,
                                reported_fps: Some(fps),
                            } => println!("    {} s ({fps} fps)", period.as_secs_f64()),
                            FrameInterval::Discrete {
                                period,
                                reported_fps: None,
                            } => println!("    {} s", period.as_secs_f64()),
                            FrameInterval::Continuous { min, max } => println!(
                                "    {}–{} s (continuous)",
                                min.as_secs_f64(),
                                max.as_secs_f64()
                            ),
                            FrameInterval::Stepwise { min, max, step } => println!(
                                "    {}–{} s (step {} s)",
                                min.as_secs_f64(),
                                max.as_secs_f64(),
                                step.as_secs_f64()
                            ),
                        }
                    }
                }
                FrameSize::Continuous { min, max } => println!("  {min}–{max} (continuous)"),
                FrameSize::Stepwise { min, max, step } => println!("  {min}–{max} (step {step})"),
            }
        }
    }
    println!("Controls: {}", report.controls.len());
    for control in &report.controls {
        println!(
            "  {} (0x{:08x}, {:?})",
            control.name, control.id, control.kind
        );
        if !control.flags.is_empty() {
            println!("    Flags: {:?}", control.flags);
        }
        if let (Some(min), Some(max), Some(step)) = (control.minimum, control.maximum, control.step)
        {
            println!("    Range: {min}–{max} (step {step})");
        }
        if let Some(value) = &control.current {
            println!("    Current: {value:?}");
        }
        if let Some(value) = &control.default {
            println!("    Default: {value:?}");
        }
        for entry in &control.menu {
            let label = entry
                .label
                .as_deref()
                .map_or_else(|| format!("{:?}", entry.value), str::to_owned);
            println!("    {}: {label}", entry.index);
        }
    }
}

pub fn error_message(error: &Error, locale: Locale) -> String {
    let details = error.details();
    let mut message = locale.translate_error(&details);
    if details.code == ErrorCode::Usage {
        message = locale.translate(keys::CLI_INVALID_ARGUMENTS, &[message]);
    }
    let mut message = locale.translate(keys::CLI_ERROR, &[message]);
    if error.cleanup_error().is_some() {
        message.push_str(". ");
        message.push_str(&locale.translate(keys::CAPTURE_CLEANUP_FAILED, &[]));
    }
    message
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
        let error = p(&["capture", "/dev/video2", "a.png", "--fps", "bad"]).unwrap_err();
        assert_eq!(error.key(), "usage_invalid_fps");
        assert!(std::error::Error::source(&error)
            .unwrap()
            .is::<std::num::ParseIntError>());
    }
}
