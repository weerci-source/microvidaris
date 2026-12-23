use std::{
    ffi::OsStr,
    io::{self, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
        Arc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use microvidaris::{error::CaptureError, Error};
use serde::Serialize;
use tempfile::NamedTempFile;

use crate::api::{ApiError, ApiResult};

const OUTPUT_EXTENSION: &str = "mkv";
const FRAME_QUEUE: usize = 3;
const IO_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RecordingStatus {
    Idle,
    Recording,
    Finishing,
    Saved { filename: String },
    Failed { error: ApiError },
}

pub struct Recording {
    frames: Option<SyncSender<Frame>>,
    abort: Arc<AtomicBool>,
    completion: Receiver<ApiResult<String>>,
    failure: Option<ApiError>,
    status: RecordingStatus,
}

struct Frame {
    sequence: u32,
    bytes: Arc<Vec<u8>>,
}

impl Recording {
    pub fn start(output: PathBuf, input: Input) -> ApiResult<Self> {
        let encoder = Encoder::start(output, input)?;
        let (frames, receive) = mpsc::sync_channel(FRAME_QUEUE);
        let (result, completion) = mpsc::channel();
        let abort = Arc::new(AtomicBool::new(false));
        let worker_abort = Arc::clone(&abort);
        thread::Builder::new()
            .name("microvidaris-recording".into())
            .spawn(move || {
                let outcome = encoder.write_video(receive, &worker_abort);
                let _ = result.send(outcome);
            })
            .map_err(ApiError::internal)?;
        Ok(Self {
            frames: Some(frames),
            abort,
            completion,
            failure: None,
            status: RecordingStatus::Recording,
        })
    }

    pub fn push(&mut self, sequence: u32, bytes: Arc<Vec<u8>>) {
        if let Some(frames) = &self.frames {
            if let Err(TrySendError::Full(_)) = frames.try_send(Frame { sequence, bytes }) {
                self.abort("recording_queue_full");
            }
        }
    }

    pub fn finish(&mut self) {
        if self.frames.take().is_some() {
            self.status = RecordingStatus::Finishing;
        }
    }

    pub fn abort(&mut self, key: &'static str) {
        if self.frames.is_some() {
            self.failure = Some(ApiError::new("capture", key));
            self.abort.store(true, Ordering::Release);
            self.finish();
        }
    }

    pub fn status(&mut self) -> RecordingStatus {
        if matches!(
            self.status,
            RecordingStatus::Recording | RecordingStatus::Finishing
        ) {
            match self.completion.try_recv() {
                Ok(outcome) => {
                    self.frames = None;
                    self.status = match self.failure.take().map_or(outcome, Err) {
                        Ok(filename) => RecordingStatus::Saved { filename },
                        Err(error) => RecordingStatus::Failed { error },
                    };
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.frames = None;
                    self.status = RecordingStatus::Failed {
                        error: ApiError::internal("recording worker exited without a result"),
                    };
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        self.status.clone()
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.abort.store(true, Ordering::Release);
    }
}

pub struct Input {
    width: u32,
    height: u32,
    stride: usize,
    fourcc: String,
    interval: (u32, u32),
    packed: Option<(&'static str, usize)>,
}

impl Input {
    pub fn new(
        width: u32,
        height: u32,
        stride: u32,
        fourcc: &str,
        interval: Option<(u32, u32)>,
    ) -> ApiResult<Self> {
        let unsupported = || ApiError::new("capture", "recording_mode_unsupported");
        if width == 0 || height == 0 {
            return Err(unsupported());
        }
        let (numerator, denominator) = interval
            .filter(|&(n, d)| n != 0 && d != 0)
            .ok_or_else(unsupported)?;
        let width_bytes = width as usize;
        let packed = match fourcc {
            "YUYV" if width.is_multiple_of(2) => Some(("yuyv422", width_bytes * 2)),
            "UYVY" if width.is_multiple_of(2) => Some(("uyvy422", width_bytes * 2)),
            "GREY" => Some(("gray", width_bytes)),
            "RGB3" => Some(("rgb24", width_bytes * 3)),
            "BGR3" => Some(("bgr24", width_bytes * 3)),
            "MJPG" | "JPEG" => None,
            _ => return Err(unsupported()),
        };
        let stride = stride as usize;
        if packed.is_some_and(|(_, row_bytes)| stride < row_bytes) {
            return Err(unsupported());
        }
        Ok(Self {
            width,
            height,
            stride,
            fourcc: fourcc.to_owned(),
            interval: (numerator, denominator),
            packed,
        })
    }

    fn write_frame(&self, writer: &mut impl Write, bytes: &[u8]) -> ApiResult<()> {
        let invalid = || ApiError::new("capture", "recording_invalid_frame");
        let write_error =
            |error| ApiError::diagnostic("capture", "recording_encoder_failed", error);
        if bytes.is_empty() {
            return Err(invalid());
        }
        if let Some((_, row_bytes)) = self.packed {
            let height = self.height as usize;
            if self
                .stride
                .checked_mul(height - 1)
                .and_then(|offset| offset.checked_add(row_bytes))
                .is_none_or(|length| bytes.len() < length)
            {
                return Err(invalid());
            }
            if self.stride == row_bytes {
                writer
                    .write_all(&bytes[..row_bytes * height])
                    .map_err(write_error)?;
            } else {
                for row in bytes.chunks(self.stride).take(height) {
                    writer.write_all(&row[..row_bytes]).map_err(write_error)?;
                }
            }
        } else {
            writer.write_all(bytes).map_err(write_error)?;
        }
        Ok(())
    }
}

struct Encoder {
    child: Child,
    input: Input,
    socket: Option<UnixStream>,
    temp: Option<NamedTempFile>,
    output: PathBuf,
}

impl Encoder {
    fn start(mut output: PathBuf, input: Input) -> ApiResult<Self> {
        if output.extension().is_none() {
            output.set_extension(OUTPUT_EXTENSION);
        }
        if !output
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|ext| ext.eq_ignore_ascii_case(OUTPUT_EXTENSION))
        {
            return Err(ApiError::new("usage", "recording_extension"));
        }
        match output.symlink_metadata() {
            Ok(_) => return Err(output_exists(output, None)),
            Err(source) if source.kind() == io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(Error::Capture(CaptureError::InspectOutput {
                    path: output,
                    source,
                })
                .into())
            }
        }

        let directory = output
            .parent()
            .ok_or_else(|| ApiError::new("usage", "recording_extension"))?;
        let temp = tempfile::Builder::new()
            .prefix(".microvidaris-video-")
            .suffix(".part")
            .tempfile_in(directory)
            .map_err(|source| {
                Error::Capture(CaptureError::CreateOutput {
                    path: output.clone(),
                    source,
                })
            })?;
        let stdout = temp.as_file().try_clone().map_err(ApiError::internal)?;
        let (socket, read_end) = UnixStream::pair().map_err(ApiError::internal)?;
        socket
            .set_write_timeout(Some(IO_TIMEOUT))
            .map_err(ApiError::internal)?;
        let mut command = Command::new("ffmpeg");
        command.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-xerror",
            "-y",
            "-threads",
            "1",
        ]);
        match input.packed {
            Some((pixels, _)) => {
                command.args([
                    "-f",
                    "rawvideo",
                    "-pixel_format",
                    pixels,
                    "-video_size",
                    &format!("{}x{}", input.width, input.height),
                ]);
            }
            None => {
                command.args(["-f", "mjpeg"]);
            }
        }
        let (numerator, denominator) = input.interval;
        let start_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(ApiError::internal)?
            .as_millis();
        let child = command
            .args([
                "-framerate",
                &format!("{denominator}/{numerator}"),
                "-i",
                "pipe:0",
                "-map",
                "0:v:0",
                "-an",
                "-c:v",
                "ffv1",
                "-threads",
                "1",
                "-metadata",
                &format!("microvidaris_source_fourcc={}", input.fourcc),
                "-metadata",
                &format!("microvidaris_frame_interval={numerator}/{denominator}"),
                "-metadata",
                &format!("microvidaris_started_unix_ms={start_ms}"),
                "-f",
                "matroska",
                "/proc/self/fd/1",
            ])
            .stdin(Stdio::from(OwnedFd::from(read_end)))
            .stdout(Stdio::from(stdout))
            .spawn()
            .map_err(|source| ApiError::diagnostic("tool", "recording_encoder_failed", source))?;
        Ok(Self {
            child,
            input,
            socket: Some(socket),
            temp: Some(temp),
            output,
        })
    }

    fn write_video(mut self, frames: Receiver<Frame>, abort: &AtomicBool) -> ApiResult<String> {
        let mut previous = None::<u32>;
        let mut writer = self
            .socket
            .take()
            .ok_or_else(|| ApiError::internal("missing encoder input"))?;
        for frame in frames {
            if abort.load(Ordering::Acquire) {
                break;
            }
            if previous.is_some_and(|sequence| frame.sequence != sequence.wrapping_add(1)) {
                return Err(ApiError::new("capture", "recording_frame_gap"));
            }
            self.input.write_frame(&mut writer, &frame.bytes)?;
            previous = Some(frame.sequence);
        }
        drop(writer);
        if abort.load(Ordering::Acquire) {
            return Err(ApiError::new("capture", "recording_interrupted"));
        }
        if previous.is_none() {
            return Err(ApiError::new("capture", "recording_empty"));
        }
        let deadline = Instant::now() + IO_TIMEOUT;
        loop {
            let status = self.child.try_wait().map_err(ApiError::internal)?;
            if let Some(status) = status {
                if !status.success() {
                    return Err(ApiError::diagnostic(
                        "tool",
                        "recording_encoder_failed",
                        status,
                    ));
                }
                break;
            }
            if Instant::now() >= deadline {
                return Err(ApiError::new("capture", "recording_finalize_timeout"));
            }
            thread::sleep(Duration::from_millis(20));
        }
        if abort.load(Ordering::Acquire) {
            return Err(ApiError::new("capture", "recording_interrupted"));
        }
        let temp = self
            .temp
            .take()
            .ok_or_else(|| ApiError::internal("missing recording output"))?;
        temp.as_file().sync_all().map_err(|source| {
            Error::Capture(CaptureError::WriteOutput {
                path: self.output.clone(),
                source,
                cleanup_error: None,
            })
        })?;
        temp.persist_noclobber(&self.output).map_err(|failure| {
            let source = failure.error;
            if source.kind() == io::ErrorKind::AlreadyExists {
                output_exists(self.output.clone(), Some(source))
            } else {
                Error::Capture(CaptureError::CreateOutput {
                    path: self.output.clone(),
                    source,
                })
                .into()
            }
        })?;
        Ok(self
            .output
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into())
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn output_exists(path: PathBuf, source: Option<io::Error>) -> ApiError {
    Error::Capture(CaptureError::OutputExists { path, source }).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    fn input() -> Input {
        Input::new(4, 2, 10, "YUYV", Some((1001, 30000))).unwrap()
    }

    fn padded_frame() -> Vec<u8> {
        vec![
            16, 128, 235, 128, 80, 128, 180, 128, 3, 4, 235, 128, 16, 128, 180, 128, 80, 128,
        ]
    }

    #[test]
    fn removes_padding_even_when_the_last_row_has_no_padding_bytes() {
        let bytes = padded_frame();
        let mut packed = Vec::new();
        input().write_frame(&mut packed, &bytes).unwrap();
        assert_eq!(packed, [&bytes[..8], &bytes[10..]].concat());
        assert_eq!(
            input()
                .write_frame(&mut packed, &bytes[..17])
                .unwrap_err()
                .key(),
            "recording_invalid_frame"
        );
    }

    #[test]
    fn rejects_missing_timing_and_invalid_packed_stride() {
        assert_eq!(
            Input::new(4, 2, 8, "YUYV", None).err().unwrap().key(),
            "recording_mode_unsupported"
        );
        assert_eq!(
            Input::new(4, 2, 7, "YUYV", Some((1, 30)))
                .err()
                .unwrap()
                .key(),
            "recording_mode_unsupported"
        );
    }

    fn completed(recording: &mut Recording) -> RecordingStatus {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let status = recording.status();
            if !matches!(
                status,
                RecordingStatus::Recording | RecordingStatus::Finishing
            ) {
                return status;
            }
            assert!(Instant::now() < deadline, "recording did not finish");
            thread::sleep(Duration::from_millis(15));
        }
    }

    fn verify_tool(program: &str, args: &[&OsStr], path: &Path) -> Vec<u8> {
        let mut command = Command::new(program);
        for arg in args {
            command.arg(if *arg == OsStr::new("INPUT") {
                path.as_os_str()
            } else {
                arg
            });
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    #[test]
    #[ignore = "requires FFmpeg and ffprobe, uses only synthetic frames"]
    fn records_all_synthetic_frames_with_capture_metadata_and_decodes_exactly() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("capture.mkv");
        let mut recording = Recording::start(path.clone(), input()).unwrap();
        for sequence in [u32::MAX - 1, u32::MAX, 0] {
            recording.push(sequence, Arc::new(padded_frame()));
        }
        assert!(!path.exists());
        recording.finish();
        assert!(
            matches!(completed(&mut recording), RecordingStatus::Saved { filename } if filename == "capture.mkv")
        );
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
        let probe_args = [
            "-v",
            "error",
            "-count_frames",
            "-show_entries",
            "stream=codec_name,width,height,avg_frame_rate,nb_read_frames:format_tags",
            "-of",
            "default=nw=1",
            "INPUT",
        ];
        let metadata = verify_tool("ffprobe", &probe_args.map(OsStr::new), &path);
        let metadata = String::from_utf8(metadata).unwrap();
        for expected in [
            "codec_name=ffv1",
            "width=4",
            "height=2",
            "avg_frame_rate=30000/1001",
            "nb_read_frames=3",
            "TAG:MICROVIDARIS_FRAME_INTERVAL=1001/30000",
            "TAG:MICROVIDARIS_SOURCE_FOURCC=YUYV",
            "TAG:MICROVIDARIS_STARTED_UNIX_MS=",
        ] {
            assert!(
                metadata.contains(expected),
                "{expected} missing from {metadata}"
            );
        }
        let decode_args = [
            "-v", "error", "-i", "INPUT", "-threads", "1", "-f", "rawvideo", "-pix_fmt", "yuyv422",
            "-",
        ];
        let decoded = verify_tool("ffmpeg", &decode_args.map(OsStr::new), &path);
        let bytes = padded_frame();
        assert_eq!(decoded, [&bytes[..8], &bytes[10..]].concat().repeat(3));
    }

    #[test]
    #[ignore = "requires FFmpeg, uses only synthetic frames"]
    fn refuses_a_destination_created_during_recording() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("existing.mkv");
        let mut recording = Recording::start(path.clone(), input()).unwrap();
        fs::write(&path, b"preserve").unwrap();
        recording.push(7, Arc::new(padded_frame()));
        recording.finish();
        assert!(
            matches!(completed(&mut recording), RecordingStatus::Failed { error } if error.key() == "capture_output_exists")
        );
        assert_eq!(fs::read(path).unwrap(), b"preserve");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    #[ignore = "requires FFmpeg, uses only synthetic frames"]
    fn records_a_sequence_of_synthetic_mjpeg_frames() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("compressed.mkv");
        let generate = [
            "-v",
            "error",
            "-filter_threads",
            "1",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=8x4:rate=1",
            "-frames:v",
            "1",
            "-c:v",
            "mjpeg",
            "-threads",
            "1",
            "-f",
            "image2pipe",
            "-",
        ];
        let jpeg = Arc::new(verify_tool("ffmpeg", &generate.map(OsStr::new), &path));
        let input = Input::new(8, 4, 0, "MJPG", Some((1, 25))).unwrap();
        let mut recording = Recording::start(path.clone(), input).unwrap();
        recording.push(7, Arc::clone(&jpeg));
        recording.push(8, jpeg);
        recording.finish();
        assert!(matches!(
            completed(&mut recording),
            RecordingStatus::Saved { .. }
        ));
        let decode = [
            "-v", "error", "-i", "INPUT", "-threads", "1", "-f", "rawvideo", "-pix_fmt", "rgb24",
            "-",
        ];
        let output = verify_tool("ffmpeg", &decode.map(OsStr::new), &path);
        assert_eq!(output.len(), 2 * 8 * 4 * 3);
        assert_eq!(output[..96], output[96..]);
    }

    #[test]
    #[ignore = "requires FFmpeg, uses only synthetic frames"]
    fn leaves_no_output_after_a_gap_or_source_interruption() {
        let directory = tempfile::tempdir().unwrap();
        let mut gap = Recording::start(directory.path().join("gap.mkv"), input()).unwrap();
        gap.push(4, Arc::new(padded_frame()));
        gap.push(6, Arc::new(padded_frame()));
        gap.finish();
        assert!(
            matches!(completed(&mut gap), RecordingStatus::Failed { error } if error.key() == "recording_frame_gap")
        );

        let mut interrupted =
            Recording::start(directory.path().join("interrupted.mkv"), input()).unwrap();
        interrupted.push(7, Arc::new(padded_frame()));
        interrupted.abort("recording_interrupted");
        assert!(
            matches!(completed(&mut interrupted), RecordingStatus::Failed { error } if error.key() == "recording_interrupted")
        );
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
    }
}
