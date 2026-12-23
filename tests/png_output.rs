use microvidaris::backend::save_png;
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 0, 0,
    0, 0, 58, 126, 155, 85, 0, 0, 0, 10, 73, 68, 65, 84, 120, 156, 99, 248, 15, 0, 1, 1, 1, 0, 177,
    56, 246, 20, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

struct OutputDirectory(PathBuf);

impl OutputDirectory {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("microvidaris-png-{}-{nonce}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for OutputDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn png_export_preserves_original_bytes_and_refuses_a_second_write() {
    let dir = OutputDirectory::new();
    let path = dir.0.join("snapshot.png");
    let info = save_png(&path, PNG).unwrap();
    assert_eq!((info.width, info.height, info.bytes), (1, 1, PNG.len()));
    assert_eq!(
        save_png(&path, PNG).unwrap_err().key(),
        "capture_output_exists"
    );
    assert_eq!(fs::read(path).unwrap(), PNG);
}

#[test]
fn png_export_leaves_no_file_when_the_header_is_invalid() {
    let dir = OutputDirectory::new();
    let path = dir.0.join("invalid.png");
    let result = save_png(&path, b"invalid data");
    assert_eq!(result.unwrap_err().key(), "capture_missing_png_header");
    assert!(!path.exists());
}
