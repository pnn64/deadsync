//! Optional agent input channel for driving the real game from a script.
//!
//! When `DEADSYNC_AGENT_INPUT=<path>` is set, a Unix domain socket is bound at
//! that path. Each line is one command and gets one `ok` / `err <reason>` reply:
//!
//! - `press <KeyCode>`: key down then up
//! - `down <KeyCode>` / `up <KeyCode>`: hold and release
//! - `screen`: reply with the contents of `save/current_screen.txt`
//!
//! `<KeyCode>` uses the `[Keymaps]` names without the `KeyCode::` prefix
//! (`Enter`, `ArrowDown`, `F8`; parsed by [`deadsync_input::agent_command`]). Events enter the app as [`UserEvent::AgentKey`],
//! the same path the platform backends feed, but skip the window-focus gate.

use crate::UserEvent;
use deadlib_platform::input::RawKeyboardEvent;
use deadsync_input::agent_command::{Command, parse_command};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use winit::event_loop::EventLoopProxy;
use winit::keyboard::KeyCode;

const ENV_VAR: &str = "DEADSYNC_AGENT_INPUT";
const PRESS_HOLD: Duration = Duration::from_millis(30);

/// Start the listener if `DEADSYNC_AGENT_INPUT` is set; otherwise do nothing.
pub fn start(proxy: &EventLoopProxy<UserEvent>, data_dir: &Path) {
    let Some(path) = std::env::var_os(ENV_VAR).map(PathBuf::from) else {
        return;
    };
    // A stale socket from a previous run would make `bind` fail.
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(e) => {
            log::error!("Agent input: cannot bind {}: {e}", path.display());
            return;
        }
    };
    log::info!("Agent input listening on {}", path.display());
    let proxy = proxy.clone();
    let screen_file = data_dir.join("save").join("current_screen.txt");
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let proxy = proxy.clone();
            let screen_file = screen_file.clone();
            std::thread::spawn(move || serve(stream, &proxy, &screen_file));
        }
    });
}

fn serve(stream: UnixStream, proxy: &EventLoopProxy<UserEvent>, screen_file: &Path) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let reply = match parse_command(&line) {
            Ok(Command::Screen) => std::fs::read_to_string(screen_file)
                .map(|name| name.trim().to_owned())
                .map_err(|e| format!("{}: {e} (is WriteCurrentScreen on?)", screen_file.display())),
            Ok(Command::Press(code)) => send(proxy, code, true)
                .and_then(|()| {
                    std::thread::sleep(PRESS_HOLD);
                    send(proxy, code, false)
                })
                .map(|()| "ok".to_owned()),
            Ok(Command::Down(code)) => send(proxy, code, true).map(|()| "ok".to_owned()),
            Ok(Command::Up(code)) => send(proxy, code, false).map(|()| "ok".to_owned()),
            Err(e) => Err(e),
        };
        let reply = reply.unwrap_or_else(|e| format!("err {e}"));
        if writeln!(writer, "{reply}").is_err() {
            return;
        }
    }
}

fn send(proxy: &EventLoopProxy<UserEvent>, code: KeyCode, pressed: bool) -> Result<(), String> {
    log::debug!("Agent input: {code:?} pressed={pressed}");
    proxy
        .send_event(UserEvent::AgentKey(RawKeyboardEvent {
            code,
            pressed,
            repeat: false,
            timestamp: Instant::now(),
            host_nanos: deadlib_platform::host_time::now_nanos(),
        }))
        .map_err(|_| "event loop closed".to_owned())
}
