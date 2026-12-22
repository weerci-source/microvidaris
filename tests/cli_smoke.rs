use std::process::Command;

fn cli() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_microvidaris-cli"));
    command.env("LC_ALL", "C");
    command
}

#[test]
fn help_does_not_require_hardware() {
    let result = cli().arg("--help").output().unwrap();
    assert!(result.status.success());
    assert!(String::from_utf8_lossy(&result.stdout).contains("capture DEVICE"));
}

#[test]
fn help_uses_the_embedded_russian_language_file() {
    let result = cli()
        .env("LC_ALL", "ru_RU.UTF-8")
        .current_dir(std::env::temp_dir())
        .arg("--help")
        .output()
        .unwrap();
    assert!(result.status.success());
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(stdout.contains("Использование:"));
    assert!(stdout.contains("capture DEVICE"));
    assert!(stdout.contains(env!("CARGO_PKG_VERSION")));
    assert!(result.stderr.is_empty());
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
fn localizes_cli_errors_using_the_effective_message_locale() {
    let russian = cli()
        .env_remove("LC_ALL")
        .env("LC_MESSAGES", "ru_RU.UTF-8")
        .env("LANG", "en_US.UTF-8")
        .arg("probe")
        .output()
        .unwrap();
    assert_eq!(russian.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&russian.stderr);
    assert!(stderr.contains("Ошибка: неверные аргументы: укажите DEVICE для команды probe"));
    assert!(stderr.contains("Для справки используйте --help."));

    let english = cli()
        .env("LC_MESSAGES", "ru_RU.UTF-8")
        .arg("probe")
        .output()
        .unwrap();
    assert_eq!(english.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&english.stderr).contains("probe requires DEVICE"));
}

#[test]
fn rejects_non_camera() {
    let result = cli().args(["probe", "/dev/null"]).output().unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("is not a V4L2 video node"));
}

#[test]
fn doctor_reports_an_unavailable_timeout_once() {
    let result = cli()
        .env("PATH", "/dev/null")
        .arg("doctor")
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert_eq!(stderr.lines().count(), 2, "{stderr}");
    assert!(
        stderr.starts_with("Error: could not start GNU timeout (coreutils)"),
        "{stderr}"
    );
}

#[test]
fn capability_report_requires_an_explicit_video_node() {
    let missing = cli().arg("capabilities").output().unwrap();
    assert_eq!(missing.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("capabilities requires DEVICE"));

    let non_camera = cli().args(["capabilities", "/dev/null"]).output().unwrap();
    assert_eq!(non_camera.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&non_camera.stderr).contains("not a V4L2 video node"));
}

#[test]
#[cfg(target_pointer_width = "64")]
fn stream_rejects_non_camera_without_external_tools() {
    let result = cli()
        .env("PATH", "/dev/null")
        .args(["stream", "/dev/null"])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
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
