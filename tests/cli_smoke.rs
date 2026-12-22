use std::process::Command;

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_microvidaris-cli"))
}

#[test]
fn help_does_not_require_hardware() {
    let result = cli().arg("--help").output().unwrap();
    assert!(result.status.success());
    assert!(String::from_utf8_lossy(&result.stdout).contains("capture DEVICE"));
}

#[test]
fn version_is_reported() {
    let result = cli().arg("--version").output().unwrap();
    assert!(result.status.success());
    assert!(String::from_utf8_lossy(&result.stdout).contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn invalid_command_returns_usage_error() {
    let result = cli().arg("wrong-command").output().unwrap();
    assert_eq!(result.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("invalid arguments: unknown command"));
    assert!(stderr.contains("Use --help for usage."));
}

#[test]
fn rejects_non_camera() {
    let result = cli().args(["probe", "/dev/null"]).output().unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("is not a V4L2 video node"));
}

#[test]
fn will_not_overwrite_existing_output() {
    let dir = std::env::temp_dir().join(format!("microvidaris-test-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("existing.png");
    std::fs::write(&path, b"preserve").unwrap();
    let result = cli()
        .arg("capture")
        .arg("/dev/null")
        .arg(&path)
        .output()
        .unwrap();
    let contents = std::fs::read(&path).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("output already exists"));
    assert_eq!(contents, b"preserve");
}
