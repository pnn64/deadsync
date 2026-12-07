use deadlib_platform::logging;
use std::{fs, path::PathBuf, process::Command, time::SystemTime};

const CHILD_DIR: &str = "DEADLIB_LOG_RUNTIME_TEST_DIR";

#[test]
fn logging_runtime_child() {
    let Some(root) = std::env::var_os(CHILD_DIR) else {
        return;
    };
    let root = PathBuf::from(root);
    let path = root.join("runtime.log");
    logging::init(true, path.clone());
    assert_eq!(log::max_level(), log::LevelFilter::Trace);
    log::set_max_level(log::LevelFilter::Warn);
    log::info!(target:"ordinary","filtered global level");
    log::warn!(target:"wgpu_core::device","visible GPU warning");
    log::error!(target:"ureq_proto::util","suppressed protocol fixture");
    logging::write_report_block(
        "startup fixture",
        &["startup info bypasses global max".to_owned()],
    );
    logging::with_file_context(std::path::Path::new("track.ogg"), || {
        log::warn!(target:"audio","first\nsecond");
    });
    let before = fs::read(&path).unwrap();
    logging::set_file_logging_enabled(false);
    log::error!(target:"fixture","console only");
    assert_eq!(fs::read(&path).unwrap(), before);
    logging::set_file_logging_enabled(true);
    log::warn!(target:"fixture","file enabled again");
    log::logger().flush();
}

#[test]
fn runtime_logging_preserves_stderr_file_policy_and_startup_records() {
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "deadlib-runtime-log-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir(&root).unwrap();
    let path = root.join("runtime.log");
    fs::write(&path, "previous run").unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "logging_runtime_child", "--nocapture"])
        .env(CHILD_DIR, &root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8(output.stderr).unwrap();
    let file = fs::read_to_string(&path).unwrap();
    for expected in [
        "WARN  wgpu_core::device] visible GPU warning",
        "INFO  startup] startup fixture:",
        "INFO  startup] startup info bypasses global max",
        "WARN  audio] first    second [file: track.ogg]",
        "WARN  fixture] file enabled again",
    ] {
        assert!(stderr.contains(expected), "{expected}");
        assert!(file.contains(expected), "{expected}");
    }
    assert!(stderr.contains("ERROR fixture] console only"));
    assert!(!file.contains("console only"));
    for forbidden in ["filtered global level", "suppressed protocol fixture"] {
        assert!(!stderr.contains(forbidden));
        assert!(!file.contains(forbidden));
    }
    assert!(
        stderr
            .lines()
            .filter(|line| !line.contains("console only"))
            .eq(file.lines())
    );
    let backup = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p != &path)
        .unwrap();
    assert_eq!(fs::read_to_string(&backup).unwrap(), "previous run");
    fs::remove_file(backup).unwrap();
    fs::remove_file(path).unwrap();
    fs::remove_dir(root).unwrap();
}
