use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use microvidaris::{
    backend,
    capabilities::{ControlFlag, ControlInfo, ControlKind, ControlValue, FrameSize},
    Error,
};
use serde::Serialize;

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug, Clone, Serialize)]
pub struct ApiError {
    code: &'static str,
    key: &'static str,
    severity: &'static str,
    args: Vec<String>,
    request_id: u64,
}

impl ApiError {
    #[cfg(test)]
    pub(crate) fn key(&self) -> &'static str {
        self.key
    }

    pub fn new(code: &'static str, key: &'static str) -> Self {
        static NEXT_REQUEST_ID: AtomicU64 = AtomicU64::new(1);
        Self {
            code,
            key,
            severity: "error",
            args: Vec::new(),
            request_id: NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed),
        }
    }

    pub fn internal(source: impl std::fmt::Display) -> Self {
        Self::diagnostic("internal", "internal_error", source)
    }

    pub fn diagnostic(
        code: &'static str,
        key: &'static str,
        source: impl std::fmt::Display,
    ) -> Self {
        let error = Self::new(code, key);
        eprintln!("request {}: {source}", error.request_id);
        error
    }
}

impl From<Error> for ApiError {
    fn from(source: Error) -> Self {
        let details = source.details();
        let mut error = Self::new(details.code.as_str(), details.key);
        error.severity = details.severity.as_str();
        error.args = details.args;
        eprintln!("request {}: {source}", error.request_id);
        error
    }
}

#[derive(Serialize)]
pub struct Device {
    path: String,
    node: String,
    name: String,
}

#[tauri::command]
pub async fn list_devices() -> ApiResult<Vec<Device>> {
    tauri::async_runtime::spawn_blocking(|| {
        Ok(backend::discover()?
            .into_iter()
            .filter_map(|device| {
                Some(Device {
                    path: device.preferred_path().to_str()?.to_owned(),
                    node: device.node.to_str()?.to_owned(),
                    name: device.name,
                })
            })
            .collect())
    })
    .await
    .map_err(ApiError::internal)?
}

#[derive(Serialize)]
pub struct DeviceSettings {
    video: bool,
    formats: Vec<Format>,
    controls: Vec<Control>,
}

#[derive(Serialize)]
struct Format {
    fourcc: String,
    description: String,
    sizes: Vec<Size>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Size {
    Discrete {
        width: u32,
        height: u32,
        rates: Vec<Rate>,
    },
    Range {
        min: [u32; 2],
        max: [u32; 2],
        step: [u32; 2],
    },
}

#[derive(Serialize)]
struct Rate {
    fps: f64,
    interval: [u32; 2],
}

impl Rate {
    fn from_period((numerator, denominator): (u32, u32)) -> Option<Self> {
        (numerator != 0 && denominator != 0).then(|| Self {
            fps: f64::from(denominator) / f64::from(numerator),
            interval: [numerator, denominator],
        })
    }
}

#[derive(Serialize)]
pub struct Control {
    id: u32,
    name: String,
    kind: &'static str,
    current: Option<i32>,
    min: Option<i32>,
    max: Option<i32>,
    step: Option<u32>,
    editable: bool,
    menu: Vec<MenuItem>,
}

#[derive(Serialize)]
struct MenuItem {
    index: u32,
    label: String,
}

#[tauri::command]
pub async fn inspect_device(path: String) -> ApiResult<DeviceSettings> {
    tauri::async_runtime::spawn_blocking(move || settings(Path::new(&path)))
        .await
        .map_err(ApiError::internal)?
}

fn settings(path: &Path) -> ApiResult<DeviceSettings> {
    let report = backend::capabilities(path)?;
    let video = report.captures_video();
    let supported_formats = report
        .formats
        .into_iter()
        .filter(|format| crate::preview::supports_fourcc(format.fourcc.0))
        .collect::<Vec<_>>();
    let periods = backend::discrete_frame_periods(
        path,
        supported_formats.iter().flat_map(|format| {
            format.sizes.iter().filter_map(move |size| match size {
                FrameSize::Discrete { size, .. } => {
                    Some((format.fourcc.0, (size.width, size.height)))
                }
                _ => None,
            })
        }),
    )?;
    let formats = supported_formats
        .into_iter()
        .map(|format| {
            let sizes = format
                .sizes
                .into_iter()
                .map(|size| match size {
                    FrameSize::Discrete { size, .. } => Size::Discrete {
                        width: size.width,
                        height: size.height,
                        rates: periods
                            .get(&(format.fourcc.0, (size.width, size.height)))
                            .into_iter()
                            .flatten()
                            .copied()
                            .filter_map(Rate::from_period)
                            .collect(),
                    },
                    FrameSize::Continuous { min, max } => Size::Range {
                        min: [min.width, min.height],
                        max: [max.width, max.height],
                        step: [1, 1],
                    },
                    FrameSize::Stepwise { min, max, step } => Size::Range {
                        min: [min.width, min.height],
                        max: [max.width, max.height],
                        step: [step.width, step.height],
                    },
                })
                .collect();
            Format {
                fourcc: format.fourcc.to_string(),
                description: format.description,
                sizes,
            }
        })
        .collect();
    Ok(DeviceSettings {
        video,
        formats,
        controls: displayable_controls(report.controls),
    })
}

fn displayable_controls(controls: Vec<ControlInfo>) -> Vec<Control> {
    controls
        .into_iter()
        .filter_map(|control| {
            let kind = match control.kind {
                ControlKind::Integer => "integer",
                ControlKind::Boolean => "boolean",
                ControlKind::Menu | ControlKind::IntegerMenu => "menu",
                _ => return None,
            };
            let current = control.current.and_then(|value| match value {
                ControlValue::Integer(value) => i32::try_from(value).ok(),
                ControlValue::Boolean(value) => Some(i32::from(value)),
                ControlValue::Text(_) => None,
            });
            let min = control.minimum.and_then(|value| i32::try_from(value).ok());
            let max = control.maximum.and_then(|value| i32::try_from(value).ok());
            let step = control.step.and_then(|value| u32::try_from(value).ok());
            let menu: Vec<_> = control
                .menu
                .into_iter()
                .map(|entry| MenuItem {
                    index: entry.index,
                    label: entry.label.unwrap_or_else(|| match entry.value {
                        ControlValue::Text(value) => value,
                        ControlValue::Integer(value) => value.to_string(),
                        ControlValue::Boolean(value) => value.to_string(),
                    }),
                })
                .collect();
            let editable = current.is_some()
                && match kind {
                    "integer" => {
                        min.is_some() && max.is_some() && step.is_some_and(|step| step > 0)
                    }
                    "menu" => !menu.is_empty(),
                    _ => true,
                }
                && !control.flags.iter().any(|flag| {
                    matches!(
                        flag,
                        ControlFlag::Inactive
                            | ControlFlag::ReadOnly
                            | ControlFlag::WriteOnly
                            | ControlFlag::Disabled
                            | ControlFlag::Grabbed
                    )
                });
            Some(Control {
                id: control.id,
                name: control.name,
                kind,
                current,
                min,
                max,
                step,
                editable,
                menu,
            })
        })
        .collect()
}

#[tauri::command]
pub async fn set_camera_control(path: PathBuf, id: u32, value: i32) -> ApiResult<Vec<Control>> {
    tauri::async_runtime::spawn_blocking(move || {
        backend::set_scalar_control(&path, id, value)?;
        Ok(displayable_controls(backend::camera_controls(&path)?))
    })
    .await
    .map_err(ApiError::internal)?
}

#[cfg(test)]
mod tests {
    use super::Rate;

    #[test]
    fn preview_rate_preserves_the_fraction_reported_by_v4l2() {
        let rate = Rate::from_period((1001, 30000)).unwrap();
        assert_eq!(rate.interval, [1001, 30000]);
        assert!((rate.fps - 29.97002997).abs() < 1e-8);
        assert!(Rate::from_period((0, 30)).is_none());
        assert!(Rate::from_period((1, 0)).is_none());
    }
}
