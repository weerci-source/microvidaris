use std::{error, fmt, io};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Usage(String),
    Device(String),
    Io {
        context: String,
        source: io::Error,
    },
    Tool {
        program: &'static str,
        code: Option<i32>,
        diagnostic: String,
    },
    Capture(String),
}

impl Error {
    pub fn io(context: impl Into<String>, source: io::Error) -> Self {
        Self::Io {
            context: context.into(),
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
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(message) => write!(f, "invalid arguments: {message}"),
            Self::Device(message) => write!(f, "device: {message}"),
            Self::Io { context, source } => write!(f, "{context}: {source}"),
            Self::Tool {
                program,
                code,
                diagnostic,
            } => {
                if *code == Some(124) || *code == Some(137) {
                    write!(f, "{program}: timed out or was terminated")?;
                } else {
                    write!(f, "{program}: exit status {code:?}")?;
                }
                if !diagnostic.is_empty() {
                    write!(f, ": {diagnostic}")?;
                }
                Ok(())
            }
            Self::Capture(message) => write!(f, "capture: {message}"),
        }
    }
}

impl error::Error for Error {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
