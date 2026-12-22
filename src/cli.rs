use crate::{
    backend::{self, CaptureOptions},
    capabilities::{DeviceCapabilities, FourCc, FrameInterval, FrameSize},
    error::{ErrorCode, ToolError, UsageError},
    locale::Locale,
    Error, Result,
};
use std::{
    ffi::OsString,
    num::NonZeroU32,
    path::{Path, PathBuf},
};

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Help,
    Version,
    Doctor,
    List,
    Probe(PathBuf),
    Capabilities(PathBuf),
    Stream {
        device: PathBuf,
        options: StreamOptions,
    },
    Capture {
        device: PathBuf,
        output: PathBuf,
        options: CaptureOptions,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub struct StreamOptions {
    frames: u32,
    timeout_ms: u32,
    size: Option<(u32, u32)>,
    fourcc: Option<FourCc>,
    fps: Option<u32>,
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
        Some("stream") => {
            let device = required_path(&mut args, "stream", "DEVICE")?;
            let options = parse_stream_options(&mut args)?;
            Action::Stream { device, options }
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
                        options.size = Some(parse_size(value)?);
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

fn parse_size(value: &str) -> Result<(u32, u32)> {
    let (width, height) = value.split_once('x').ok_or(UsageError::InvalidSizeSyntax)?;
    Ok((
        width.parse().map_err(UsageError::InvalidWidth)?,
        height.parse().map_err(UsageError::InvalidHeight)?,
    ))
}

fn parse_stream_options(args: &mut impl Iterator<Item = OsString>) -> Result<StreamOptions> {
    let mut frames = None;
    let mut timeout_ms = None;
    let mut size = None;
    let mut fourcc = None;
    let mut fps = None;
    while let Some(flag) = args.next() {
        let Some(value) = args.next() else {
            return Err(UsageError::MissingOptionValue(flag).into());
        };
        let value = value.to_str().ok_or(UsageError::NonUtf8OptionValue)?;
        match flag.to_str() {
            Some("--frames") if frames.is_none() => {
                frames = Some(
                    value
                        .parse::<NonZeroU32>()
                        .map_err(UsageError::InvalidFrameCount)?
                        .get(),
                );
            }
            Some("--timeout-ms") if timeout_ms.is_none() => {
                let millis = value.parse::<u32>().map_err(UsageError::InvalidFrameWait)?;
                if millis > 60_000 {
                    return Err(UsageError::FrameWaitOutOfRange.into());
                }
                timeout_ms = Some(millis);
            }
            Some("--size") if size.is_none() => size = Some(parse_size(value)?),
            Some("--fps") if fps.is_none() => {
                fps = Some(value.parse().map_err(UsageError::InvalidFps)?)
            }
            Some("--fourcc") if fourcc.is_none() => {
                let bytes: [u8; 4] = value
                    .as_bytes()
                    .try_into()
                    .map_err(|_| UsageError::InvalidFourCc)?;
                if !bytes.iter().all(|byte| (b' '..=b'~').contains(byte)) {
                    return Err(UsageError::InvalidFourCc.into());
                }
                fourcc = Some(FourCc(bytes));
            }
            _ => return Err(UsageError::UnknownOrRepeatedOption(flag).into()),
        }
    }
    backend::validate_capture_mode(size, fps)?;
    Ok(StreamOptions {
        frames: frames.unwrap_or(3),
        timeout_ms: timeout_ms.unwrap_or(2000),
        size,
        fourcc,
        fps,
    })
}

pub fn execute(action: Action) -> Result<()> {
    execute_localized(action, Locale::from_env())
}

pub fn execute_localized(action: Action, locale: Locale) -> Result<()> {
    match action {
        Action::Help => print!(
            "{}",
            locale.translate("cli_help", &[env!("CARGO_PKG_VERSION").into()])
        ),
        Action::Version => println!("microvidaris-cli {}", env!("CARGO_PKG_VERSION")),
        Action::Doctor => {
            let mut failed = false;
            for (name, version) in backend::tool_versions() {
                match version {
                    Ok(version) => println!(
                        "{}",
                        locale.translate("cli_tool_ok", &[name.into(), version])
                    ),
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
                println!("{}", locale.translate("cli_list_empty", &[]));
            }
            for device in devices {
                println!("{} — {}", device.node.display(), device.name);
                println!(
                    "  {}",
                    locale.translate(
                        "cli_list_preferred_path",
                        &[device.preferred_path().display().to_string()]
                    )
                );
                for path in device.by_id.iter().chain(&device.by_path) {
                    println!(
                        "  {}",
                        locale.translate("cli_list_alias", &[path.display().to_string()])
                    );
                }
            }
            println!("{}", locale.translate("cli_list_probe_hint", &[]));
        }
        Action::Probe(device) => {
            let report = backend::probe(&device)?;
            println!(
                "{}\n\n=== {} ===\n{}\n=== {} ===\n{}\n=== {} ===\n{}",
                locale.translate("cli_device_heading", &[device.display().to_string()]),
                locale.translate("cli_probe_information", &[]),
                report.information,
                locale.translate("cli_probe_formats", &[]),
                report.formats,
                locale.translate("cli_probe_controls", &[]),
                report.controls
            );
        }
        Action::Capabilities(device) => {
            let report = backend::capabilities(&device)?;
            println!(
                "{}",
                locale.translate("cli_device_heading", &[device.display().to_string()])
            );
            print_capabilities(&report, locale);
        }
        Action::Stream { device, options } => execute_stream(&device, options, locale)?,
        Action::Capture {
            device,
            output,
            options,
        } => {
            let info = backend::capture(&device, &output, &options)?;
            println!(
                "{}",
                locale.translate(
                    "cli_capture_saved",
                    &[
                        output.display().to_string(),
                        info.width.to_string(),
                        info.height.to_string(),
                        info.bytes.to_string(),
                    ]
                )
            );
            if let Some((width, height)) = options
                .size
                .filter(|size| *size != (info.width, info.height))
            {
                warn(
                    locale,
                    "capture_size_adjusted",
                    &[
                        format!("{width}x{height}"),
                        format!("{}x{}", info.width, info.height),
                    ],
                );
            }
        }
    }
    Ok(())
}

#[cfg(target_pointer_width = "64")]
fn execute_stream(device: &Path, options: StreamOptions, locale: Locale) -> Result<()> {
    let request = backend::CaptureRequest {
        size: options.size,
        fourcc: options.fourcc.map(|code| code.0),
        interval: options.fps.map(|fps| (1, fps)),
    };
    let timeout = std::time::Duration::from_millis(u64::from(options.timeout_ms));
    backend::with_capture_session(device, request, |session| {
        let mode = session.mode();
        let (width, height) = mode.size;
        let fourcc = FourCc(mode.fourcc);
        println!(
            "{}",
            locale.translate(
                "cli_stream_negotiated",
                &[width.to_string(), height.to_string(), fourcc.to_string()]
            )
        );
        if let Some((w, h)) = request.size.filter(|size| *size != mode.size) {
            warn(
                locale,
                "capture_size_adjusted",
                &[format!("{w}x{h}"), format!("{width}x{height}")],
            );
        }
        if let Some(requested) = options.fourcc.filter(|requested| *requested != fourcc) {
            warn(
                locale,
                "capture_fourcc_adjusted",
                &[requested.to_string(), fourcc.to_string()],
            );
        }
        match mode.interval {
            Some((numerator, denominator)) => {
                println!(
                    "{}",
                    locale.translate(
                        "cli_stream_interval",
                        &[numerator.to_string(), denominator.to_string()]
                    )
                );
                if let Some(fps) = options
                    .fps
                    .filter(|fps| u64::from(numerator) * u64::from(*fps) != u64::from(denominator))
                {
                    warn(
                        locale,
                        "capture_interval_adjusted",
                        &[
                            fps.to_string(),
                            numerator.to_string(),
                            denominator.to_string(),
                        ],
                    );
                }
            }
            None => println!(
                "{}",
                locale.translate("cli_stream_interval_unavailable", &[])
            ),
        }
        for (index, plane) in mode.planes.iter().enumerate() {
            println!(
                "{}",
                locale.translate(
                    "cli_stream_plane",
                    &[
                        index.to_string(),
                        plane.bytes_per_line.to_string(),
                        plane.size_image.to_string()
                    ]
                )
            );
        }
        for _ in 0..options.frames {
            let frame = session.next_frame(timeout)?;
            let bytes: usize = frame.planes.iter().map(|plane| plane.bytes.len()).sum();
            println!(
                "{}",
                locale.translate(
                    "cli_stream_frame",
                    &[
                        frame.sequence.to_string(),
                        bytes.to_string(),
                        frame.timestamp.as_micros().to_string(),
                        format!("{:?}", frame.timestamp_clock),
                        format!("{:?}", frame.timestamp_source),
                    ]
                )
            );
        }
        Ok(())
    })
}

#[cfg(not(target_pointer_width = "64"))]
fn execute_stream(_device: &Path, _options: StreamOptions, _locale: Locale) -> Result<()> {
    Err(Error::Capture(
        crate::error::CaptureError::StreamPlatformUnsupported,
    ))
}

fn warn(locale: Locale, key: &str, args: &[String]) {
    let message = locale.translate(key, args);
    eprintln!("{}", locale.translate("cli_warning", &[message]));
}

fn print_capabilities(report: &DeviceCapabilities, locale: Locale) {
    println!("{} ({})", report.card, report.driver);
    let yes_no = |enabled| {
        locale.translate(
            if enabled {
                "cli_enabled"
            } else {
                "cli_disabled"
            },
            &[],
        )
    };
    println!(
        "{}",
        locale.translate("cli_capabilities_video", &[yes_no(report.captures_video())])
    );
    println!(
        "{}",
        locale.translate(
            "cli_capabilities_metadata",
            &[yes_no(report.captures_metadata())]
        )
    );
    for format in &report.formats {
        println!("{} ({})", format.fourcc, format.description);
        for size in &format.sizes {
            match size {
                FrameSize::Discrete { size, intervals } => {
                    println!("  {size}");
                    for interval in intervals {
                        println!("    {}", interval_text(interval, locale));
                    }
                }
                FrameSize::Continuous { min, max } => println!(
                    "  {}",
                    locale.translate("cli_size_continuous", &[min.to_string(), max.to_string()])
                ),
                FrameSize::Stepwise { min, max, step } => println!(
                    "  {}",
                    locale.translate(
                        "cli_size_stepwise",
                        &[min.to_string(), max.to_string(), step.to_string()]
                    )
                ),
            }
        }
    }
    println!(
        "{}",
        locale.translate("cli_controls_count", &[report.controls.len().to_string()])
    );
    for control in &report.controls {
        println!(
            "  {} (0x{:08x}, {:?})",
            control.name, control.id, control.kind
        );
        if !control.flags.is_empty() {
            println!(
                "    {}",
                locale.translate("cli_control_flags", &[format!("{:?}", control.flags)])
            );
        }
        if let (Some(min), Some(max), Some(step)) = (control.minimum, control.maximum, control.step)
        {
            println!(
                "    {}",
                locale.translate(
                    "cli_control_range",
                    &[min.to_string(), max.to_string(), step.to_string()]
                )
            );
        }
        if let Some(value) = &control.current {
            println!(
                "    {}",
                locale.translate("cli_control_current", &[format!("{value:?}")])
            );
        }
        if let Some(value) = &control.default {
            println!(
                "    {}",
                locale.translate("cli_control_default", &[format!("{value:?}")])
            );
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

fn interval_text(interval: &FrameInterval, locale: Locale) -> String {
    match interval {
        FrameInterval::Discrete {
            period,
            reported_fps: Some(fps),
        } => locale.translate(
            "cli_interval_with_fps",
            &[period.as_secs_f64().to_string(), fps.to_string()],
        ),
        FrameInterval::Discrete {
            period,
            reported_fps: None,
        } => locale.translate("cli_interval_seconds", &[period.as_secs_f64().to_string()]),
        FrameInterval::Continuous { min, max } => locale.translate(
            "cli_interval_continuous",
            &[min.as_secs_f64().to_string(), max.as_secs_f64().to_string()],
        ),
        FrameInterval::Stepwise { min, max, step } => locale.translate(
            "cli_interval_stepwise",
            &[
                min.as_secs_f64().to_string(),
                max.as_secs_f64().to_string(),
                step.as_secs_f64().to_string(),
            ],
        ),
    }
}

pub fn error_message(error: &Error, locale: Locale) -> String {
    let details = error.details();
    let mut message = locale.translate_error(&details);
    if details.code == ErrorCode::Usage {
        message = locale.translate("cli_invalid_arguments", &[message]);
    }
    let mut message = locale.translate("cli_error", &[message]);
    if let Some(key) = error.cleanup_key() {
        message.push_str(". ");
        message.push_str(&locale.translate(key, &[]));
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
        assert!(p(&["stream"]).is_err());
        assert!(p(&["capture", "/dev/video2"]).is_err());
    }

    #[test]
    fn parses_stream_mode_and_accepts_nonblocking_wait() {
        let action = p(&[
            "stream",
            "/dev/video7",
            "--size",
            "800x600",
            "--fourcc",
            "YUYV",
            "--fps",
            "25",
            "--frames",
            "4",
            "--timeout-ms",
            "0",
        ])
        .unwrap();
        assert_eq!(
            action,
            Action::Stream {
                device: "/dev/video7".into(),
                options: StreamOptions {
                    frames: 4,
                    timeout_ms: 0,
                    size: Some((800, 600)),
                    fourcc: Some(FourCc(*b"YUYV")),
                    fps: Some(25),
                },
            }
        );
        assert_eq!(
            p(&["stream", "/dev/video7", "--timeout-ms", "60001"])
                .unwrap_err()
                .key(),
            "usage_invalid_frame_wait"
        );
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
