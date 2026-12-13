use deadlib_platform::logging;
use log_compat as log;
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
    assert_eq!(deadlib_log::max_level(), deadlib_log::LevelFilter::Trace);
    assert_eq!(log::max_level(), log::LevelFilter::Trace);
    deadlib_log::set_max_level(deadlib_log::LevelFilter::Warn);
    assert_eq!(log::max_level(), log::LevelFilter::Warn);
    deadlib_log::info!(target:"ordinary","filtered global level");
    log::info!(target:"ordinary","filtered external global level");
    log::warn!(target:"calloop::loop_logic","visible GPU warning");
    deadlib_log::warn!(target:"native","visible native warning");
    log::error!(target:"ureq_proto::util","suppressed protocol fixture");
    deadlib_log::error!(target:"ureq_proto::util","suppressed native protocol fixture");
    logging::write_report_block(
        "startup fixture",
        &["startup info bypasses global max".to_owned()],
    );
    logging::with_file_context(std::path::Path::new("track.ogg"), || {
        deadlib_log::warn!(target:"audio","first\nsecond");
        log::warn!(target:"external_audio","third\nfourth");
    });
    let before = fs::read(&path).unwrap();
    logging::set_file_logging_enabled(false);
    deadlib_log::error!(target:"fixture","console only");
    assert_eq!(fs::read(&path).unwrap(), before);
    logging::set_file_logging_enabled(true);
    deadlib_log::warn!(target:"fixture","file enabled again");
    deadlib_log::set_max_level(deadlib_log::LevelFilter::Trace);
    assert_eq!(log::max_level(), log::LevelFilter::Trace);
    log::debug!(target:"ordinary","external level restored");
    deadlib_log::logger().flush();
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
        "WARN  calloop::loop_logic] visible GPU warning",
        "WARN  native] visible native warning",
        "WARN  external_audio] third    fourth [file: track.ogg]",
        "DEBUG ordinary] external level restored",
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
    for forbidden in [
        "filtered global level",
        "filtered external global level",
        "suppressed protocol fixture",
        "suppressed native protocol fixture",
    ] {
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
