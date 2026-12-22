//! Interpretation of v4l2-ctl diagnostics in the C locale.

use crate::capabilities::{
    CaptureFormat, ControlFlag, ControlInfo, ControlKind, ControlValue, DeviceCapabilities,
    Dimensions, FourCc, FrameInterval, FrameSize, MenuEntry, ReportField,
};
use std::time::Duration;

pub(super) fn information(input: &str) -> Result<DeviceCapabilities, ReportField> {
    let field = |key| {
        input
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find_map(|(name, value)| {
                (name.trim() == key)
                    .then(|| value.trim())
                    .filter(|value| !value.is_empty())
            })
    };
    let flags = field("Capabilities")
        .and_then(hex_u32)
        .ok_or(ReportField::NodeFlags)?;
    // The global mask describes all interfaces of this physical device.
    let node_flags = if flags & 0x8000_0000 != 0 {
        field("Device Caps")
            .and_then(hex_u32)
            .ok_or(ReportField::NodeFlags)?
    } else {
        flags
    };
    Ok(DeviceCapabilities {
        driver: field("Driver name").ok_or(ReportField::Driver)?.to_owned(),
        card: field("Card type").ok_or(ReportField::Card)?.to_owned(),
        node_flags,
        formats: Vec::new(),
        controls: Vec::new(),
    })
}

fn hex_u32(input: &str) -> Option<u32> {
    u32::from_str_radix(input.strip_prefix("0x")?, 16).ok()
}

pub(super) fn formats(input: &str) -> Result<Vec<CaptureFormat>, ReportField> {
    let mut formats = Vec::<CaptureFormat>::new();
    for line in input.lines().map(str::trim) {
        if line.starts_with('[') {
            formats.push(parse_format(line).ok_or(ReportField::Format)?);
        } else if let Some(size) = line.strip_prefix("Size: ") {
            let format = formats.last_mut().ok_or(ReportField::FrameSize)?;
            format
                .sizes
                .push(parse_size(size).ok_or(ReportField::FrameSize)?);
        } else if let Some(interval) = line.strip_prefix("Interval: ") {
            // The interval is reported for the preceding individual resolution.
            let size = formats
                .last_mut()
                .and_then(|format| format.sizes.last_mut());
            let Some(FrameSize::Discrete { intervals, .. }) = size else {
                return Err(ReportField::FrameInterval);
            };
            intervals.push(parse_interval(interval).ok_or(ReportField::FrameInterval)?);
        }
    }
    if formats.is_empty()
        && !input
            .lines()
            .map(str::trim)
            .any(|line| line.starts_with("Type: Video Capture"))
    {
        return Err(ReportField::Format);
    }
    Ok(formats)
}

fn parse_format(line: &str) -> Option<CaptureFormat> {
    let (index, format) = line.strip_prefix('[')?.split_once("]:")?;
    index.parse::<u32>().ok()?;
    let format = format.trim_start().strip_prefix('\'')?;
    let mut code: [u8; 4] = format.as_bytes().get(..4)?.try_into().ok()?;
    let mut rest = format.get(4..)?;
    if let Some(suffix) = rest.strip_prefix("-BE") {
        code[3] |= 0x80;
        rest = suffix;
    }
    let description = rest.strip_prefix('\'')?.trim();
    let description = description
        .strip_prefix('(')
        .and_then(|text| text.strip_suffix(')'))
        .unwrap_or(description);
    Some(CaptureFormat {
        fourcc: FourCc(code),
        description: description.into(),
        sizes: Vec::new(),
    })
}

fn dimensions(input: &str, separator: char) -> Option<Dimensions> {
    let (width, height) = input.trim().split_once(separator)?;
    let (width, height) = (width.parse().ok()?, height.parse().ok()?);
    (width != 0 && height != 0).then_some(Dimensions { width, height })
}

fn parse_size(input: &str) -> Option<FrameSize> {
    let (kind, values) = input.split_once(' ')?;
    if kind == "Discrete" {
        return Some(FrameSize::Discrete {
            size: dimensions(values, 'x')?,
            intervals: Vec::new(),
        });
    }
    let (min, max, step) = range_parts(values)?;
    let (min, max) = (dimensions(min, 'x')?, dimensions(max, 'x')?);
    if min.width > max.width || min.height > max.height {
        return None;
    }
    match kind {
        "Continuous" => Some(FrameSize::Continuous { min, max }),
        "Stepwise" => Some(FrameSize::Stepwise {
            min,
            max,
            step: dimensions(step?, '/')?,
        }),
        _ => None,
    }
}

fn range_parts(input: &str) -> Option<(&str, &str, Option<&str>)> {
    let (min, rest) = input.split_once(" - ")?;
    let (max, step) = rest
        .split_once(" with step ")
        .map_or((rest, None), |(max, step)| (max, Some(step)));
    Some((min, max, step))
}

fn seconds(input: &str) -> Option<Duration> {
    let value = input.strip_suffix('s')?;
    let (integral, decimals) = value.split_once('.').unwrap_or((value, ""));
    let seconds = integral.parse().ok()?;
    let nanos = if decimals.is_empty() {
        0
    } else {
        let digits = u32::try_from(decimals.len()).ok()?;
        let multiplier = 10_u32.checked_pow(9_u32.checked_sub(digits)?)?;
        if !decimals.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        decimals.parse::<u32>().ok()? * multiplier
    };
    Some(Duration::new(seconds, nanos))
}

fn parse_interval(input: &str) -> Option<FrameInterval> {
    let (kind, values) = input.split_once(' ')?;
    let (times, rate) = values
        .split_once(" (")
        .map_or((values, None), |(times, rate)| (times, Some(rate)));
    if kind == "Discrete" {
        let reported_fps = rate
            .and_then(|rate| rate.strip_suffix(" fps)"))
            .and_then(|rate| rate.parse::<f64>().ok())
            .filter(|rate| rate.is_finite() && *rate > 0.0);
        return Some(FrameInterval::Discrete {
            period: seconds(times)?,
            reported_fps,
        });
    }
    let (min, max, step) = range_parts(times)?;
    let (min, max) = (seconds(min)?, seconds(max)?);
    if min > max {
        return None;
    }
    match kind {
        "Continuous" => Some(FrameInterval::Continuous { min, max }),
        "Stepwise" => Some(FrameInterval::Stepwise {
            min,
            max,
            step: seconds(step?)?,
        }),
        _ => None,
    }
}

pub(super) fn controls(input: &str) -> Result<Vec<ControlInfo>, ReportField> {
    let mut controls = Vec::<ControlInfo>::new();
    for line in input.lines().map(str::trim) {
        let Some((first, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let rest = rest.trim_start();
        if rest.starts_with("0x") {
            controls.push(parse_control(first, rest).ok_or(ReportField::Control)?);
        } else if let Some(index) = first
            .strip_suffix(':')
            .and_then(|index| index.parse::<u32>().ok())
        {
            let control = controls.last_mut().ok_or(ReportField::MenuEntry)?;
            let (value, label) = match control.kind {
                ControlKind::Menu => (ControlValue::Integer(i64::from(index)), Some(rest.into())),
                ControlKind::IntegerMenu => {
                    let value = rest
                        .split_whitespace()
                        .next()
                        .and_then(integer)
                        .ok_or(ReportField::MenuEntry)?;
                    (ControlValue::Integer(value), None)
                }
                _ => return Err(ReportField::MenuEntry),
            };
            control.menu.push(MenuEntry {
                index,
                value,
                label,
            });
        }
    }
    Ok(controls)
}

fn parse_control(name: &str, input: &str) -> Option<ControlInfo> {
    let (id, rest) = input.split_once(char::is_whitespace)?;
    let (kind, rest) = rest.trim_start().strip_prefix('(')?.split_once(')')?;
    let kind = match kind.trim() {
        "int" => ControlKind::Integer,
        "int64" => ControlKind::Integer64,
        "bool" => ControlKind::Boolean,
        "menu" => ControlKind::Menu,
        "intmenu" => ControlKind::IntegerMenu,
        "button" => ControlKind::Button,
        "bitmask" => ControlKind::Bitmask,
        "str" | "string" => ControlKind::String,
        other => ControlKind::Other(other.into()),
    };
    let mut control = ControlInfo {
        id: hex_u32(id)?,
        name: name.into(),
        kind,
        minimum: None,
        maximum: None,
        step: None,
        default: None,
        current: None,
        flags: Vec::new(),
        menu: Vec::new(),
    };
    let mut fields = rest.trim_start().strip_prefix(':')?.trim_start();
    while let Some((key, value)) = fields.split_once('=') {
        if key == "flags" {
            control.flags = value
                .split(',')
                .map(str::trim)
                .filter(|flag| !flag.is_empty())
                .map(control_flag)
                .collect();
            break;
        }
        let (value, rest) = take_value(value)?;
        match key {
            "min" => control.minimum = Some(integer(value)?),
            "max" => control.maximum = Some(integer(value)?),
            "step" => control.step = Some(value.parse().ok()?),
            "default" => control.default = Some(control_value(value, &control.kind)),
            "value" => control.current = Some(control_value(value, &control.kind)),
            _ => {}
        }
        fields = rest.trim_start();
    }
    Some(control)
}

fn take_value(input: &str) -> Option<(&str, &str)> {
    let Some(quote @ ('\'' | '"')) = input.chars().next() else {
        return Some(input.split_once(char::is_whitespace).unwrap_or((input, "")));
    };
    let mut escaped = false;
    for (offset, ch) in input[1..].char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == quote {
            return Some((&input[1..offset + 1], &input[offset + 2..]));
        }
    }
    None
}

fn integer(input: &str) -> Option<i64> {
    match input.strip_prefix("0x") {
        Some(hex) => i64::from_str_radix(hex, 16).ok(),
        None => input.parse().ok(),
    }
}

fn control_value(value: &str, kind: &ControlKind) -> ControlValue {
    match (kind, value) {
        (ControlKind::Boolean, "0") => ControlValue::Boolean(false),
        (ControlKind::Boolean, "1") => ControlValue::Boolean(true),
        (ControlKind::String, _) => ControlValue::Text(value.into()),
        _ => integer(value).map_or_else(|| ControlValue::Text(value.into()), ControlValue::Integer),
    }
}

fn control_flag(flag: &str) -> ControlFlag {
    match flag {
        "inactive" => ControlFlag::Inactive,
        "read-only" => ControlFlag::ReadOnly,
        "write-only" => ControlFlag::WriteOnly,
        "disabled" => ControlFlag::Disabled,
        "grabbed" => ControlFlag::Grabbed,
        "volatile" => ControlFlag::Volatile,
        other => ControlFlag::Other(other.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_the_node_mask_instead_of_the_physical_devices_mask() {
        let report = "Driver name : example\nCard type : Example\nCapabilities : 0x84800001\nDevice Caps : 0x04800000\n";
        let caps = information(report).unwrap();
        assert!(caps.captures_metadata());
        assert!(!caps.captures_video());
    }

    #[test]
    fn preserves_unknown_fourcc_and_reported_period_and_rate() {
        let report = "[0]: 'Z1  -BE' (Vendor format)\n\
                      Size: Discrete 160x120\n\
                      Interval: Discrete 0.033s (30.000 fps)\n";
        let formats = formats(report).unwrap();
        assert_eq!(formats[0].fourcc.0, [b'Z', b'1', b' ', b' ' | 0x80]);
        assert_eq!(
            formats[0].sizes,
            vec![FrameSize::Discrete {
                size: Dimensions {
                    width: 160,
                    height: 120
                },
                intervals: vec![FrameInterval::Discrete {
                    period: Duration::from_millis(33),
                    reported_fps: Some(30.0),
                }],
            }]
        );
    }

    #[test]
    fn keeps_ranges_without_inventing_discrete_modes() {
        let report = "[0]: 'YUYV' (YUYV)\n\
                      Size: Stepwise 32x24 - 1920x1080 with step 2/4\n\
                      Size: Continuous 64x32 - 256x256 with step 1/1\n\
                      Size: Discrete 160x120\n\
                      Interval: Stepwise 0.033s - 0.200s with step 0.010s (5.000-30.000 fps)\n";
        let formats = formats(report).unwrap();
        assert_eq!(
            formats[0].sizes[0],
            FrameSize::Stepwise {
                min: Dimensions {
                    width: 32,
                    height: 24
                },
                max: Dimensions {
                    width: 1920,
                    height: 1080
                },
                step: Dimensions {
                    width: 2,
                    height: 4
                },
            }
        );
        assert!(matches!(formats[0].sizes[1], FrameSize::Continuous { .. }));
        assert!(
            matches!(&formats[0].sizes[2], FrameSize::Discrete { intervals, .. } if matches!(intervals.as_slice(), [FrameInterval::Stepwise { .. }]))
        );
    }

    #[test]
    fn preserves_sparse_menus_flags_and_unknown_controls() {
        let report = "exposure 0x009a0901 (menu) : min=0 max=3 default=3 value=3 flags=inactive, read-only\n\
                      1: Manual Mode\n3: Aperture Priority Mode\n\
                      selector 0x12345678 (intmenu) : min=0 max=2 default=2 value=2\n\
                      0: 25 (0x19)\n2: 100 (0x64)\n\
                      vendor 0x12345679 (future_type) : value='vendor value' flags=vendor-flag\n";
        let controls = controls(report).unwrap();
        assert_eq!(
            controls[0]
                .menu
                .iter()
                .map(|item| item.index)
                .collect::<Vec<_>>(),
            [1, 3]
        );
        assert_eq!(controls[0].menu[0].label.as_deref(), Some("Manual Mode"));
        assert_eq!(
            controls[0].flags,
            [ControlFlag::Inactive, ControlFlag::ReadOnly]
        );
        assert_eq!(controls[1].menu[1].value, ControlValue::Integer(100));
        assert_eq!(controls[2].kind, ControlKind::Other("future_type".into()));
        assert_eq!(
            controls[2].current,
            Some(ControlValue::Text("vendor value".into()))
        );
        assert_eq!(
            controls[2].flags,
            [ControlFlag::Other("vendor-flag".into())]
        );
    }

    #[test]
    fn rejects_a_malformed_mode_instead_of_returning_partial_data() {
        assert_eq!(
            formats("[0]: 'YUYV' (YUYV)\nSize: Discrete 640x0"),
            Err(ReportField::FrameSize)
        );
        assert_eq!(formats("unexpected report"), Err(ReportField::Format));
    }
}
