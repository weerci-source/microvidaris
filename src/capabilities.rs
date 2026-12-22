//! Device capability data shared by the CLI and future capture adapters.

use std::{
    fmt,
    path::{Path, PathBuf},
    time::Duration,
};

const VIDEO_CAPTURE: u32 = 0x0000_0001;
const VIDEO_CAPTURE_MPLANE: u32 = 0x0000_1000;
const META_CAPTURE: u32 = 0x0080_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub node: PathBuf,
    pub name: String,
    pub by_id: Vec<PathBuf>,
    pub by_path: Vec<PathBuf>,
}

impl DeviceInfo {
    pub fn preferred_path(&self) -> &Path {
        self.by_id
            .first()
            .or_else(|| self.by_path.first())
            .map(PathBuf::as_path)
            .unwrap_or(&self.node)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceCapabilities {
    pub driver: String,
    pub card: String,
    /// Capability flags for the selected node, as reported by V4L2.
    pub node_flags: u32,
    pub formats: Vec<CaptureFormat>,
    pub controls: Vec<ControlInfo>,
}

impl DeviceCapabilities {
    pub fn captures_video(&self) -> bool {
        self.node_flags & (VIDEO_CAPTURE | VIDEO_CAPTURE_MPLANE) != 0
    }

    pub fn captures_metadata(&self) -> bool {
        self.node_flags & META_CAPTURE != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FourCc(pub [u8; 4]);

impl fmt::Display for FourCc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut bytes = self.0;
        let big_endian = bytes[3] & 0x80 != 0;
        bytes[3] &= 0x7f;
        for byte in bytes {
            if byte.is_ascii_graphic() || byte == b' ' {
                write!(f, "{}", char::from(byte))?;
            } else {
                write!(f, "\\x{byte:02x}")?;
            }
        }
        if big_endian {
            f.write_str("-BE")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CaptureFormat {
    pub fourcc: FourCc,
    pub description: String,
    pub sizes: Vec<FrameSize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dimensions {
    pub width: u32,
    pub height: u32,
}

impl fmt::Display for Dimensions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum FrameSize {
    Discrete {
        size: Dimensions,
        intervals: Vec<FrameInterval>,
    },
    Continuous {
        min: Dimensions,
        max: Dimensions,
    },
    Stepwise {
        min: Dimensions,
        max: Dimensions,
        step: Dimensions,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FrameInterval {
    /// Both values are rounded by v4l2-ctl, independently of each other.
    Discrete {
        period: Duration,
        reported_fps: Option<f64>,
    },
    Continuous {
        min: Duration,
        max: Duration,
    },
    Stepwise {
        min: Duration,
        max: Duration,
        step: Duration,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlInfo {
    pub id: u32,
    pub name: String,
    pub kind: ControlKind,
    pub minimum: Option<i64>,
    pub maximum: Option<i64>,
    pub step: Option<u64>,
    pub default: Option<ControlValue>,
    pub current: Option<ControlValue>,
    pub flags: Vec<ControlFlag>,
    pub menu: Vec<MenuEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlKind {
    Integer,
    Integer64,
    Boolean,
    Menu,
    IntegerMenu,
    Button,
    Bitmask,
    String,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlValue {
    Integer(i64),
    Boolean(bool),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlFlag {
    Inactive,
    ReadOnly,
    WriteOnly,
    Disabled,
    Grabbed,
    Volatile,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuEntry {
    pub index: u32,
    pub value: ControlValue,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportField {
    Driver,
    Card,
    NodeFlags,
    Format,
    FrameSize,
    FrameInterval,
    Control,
    MenuEntry,
}

impl fmt::Display for ReportField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unrecognized V4L2 diagnostic field: {self:?}")
    }
}

impl std::error::Error for ReportField {}
