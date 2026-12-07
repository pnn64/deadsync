use super::{ButtonLight, CabinetLight, Player, State};
use deadlib_log::{info, warn};
use std::borrow::Cow;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::time::{Duration, Instant};

const REOPEN_INTERVAL: Duration = Duration::from_millis(1500);
const PLAYER_SEXTETS: usize = 6;
const REPORT_SIZE: usize = 1 + PLAYER_SEXTETS * 2 + 1;
const LINE_FEED: u8 = b'\n';

pub struct Driver {
    name: &'static str,
    port: String,
    file: Option<File>,
    last_open_attempt: Option<Instant>,
    last_report: [u8; REPORT_SIZE],
    warned_missing: bool,
}

impl Driver {
    pub const fn new(port: String) -> Self {
        Self::with_name("Litboard", port)
    }

    pub const fn win32_serial(port: String) -> Self {
        Self::with_name("Win32Serial", port)
    }

    const fn with_name(name: &'static str, port: String) -> Self {
        Self {
            name,
            port,
            file: None,
            last_open_attempt: None,
            last_report: [0; REPORT_SIZE],
            warned_missing: false,
        }
    }

    pub fn set(&mut self, state: &State) {
        let report = build_report(state);
        if report == self.last_report {
            return;
        }
        self.ensure_file();
        let Some(file) = self.file.as_mut() else {
            return;
        };
        if let Err(e) = file.write_all(&report) {
            warn!("{} lights write failed: {e}", self.name);
            self.drop_file();
            return;
        }
        self.last_report = report;
    }

    fn ensure_file(&mut self) {
        if self.file.is_some() {
            return;
        }
        let now = Instant::now();
        if self
            .last_open_attempt
            .is_some_and(|last| now.duration_since(last) < REOPEN_INTERVAL)
        {
            return;
        }
        self.last_open_attempt = Some(now);
        let port_path = platform_port_path(&self.port);
        match serial_open_options().open(port_path.as_ref()) {
            Ok(file) => {
                if let Err(e) = configure_serial(&file) {
                    if !self.warned_missing {
                        warn!("{} serial setup failed for {}: {e}", self.name, self.port);
                        self.warned_missing = true;
                    }
                    return;
                }
                info!("Opened {} serial lights output at {}", self.name, self.port);
                self.warned_missing = false;
                self.file = Some(file);
            }
            Err(e) => {
                if !self.warned_missing {
                    warn!(
                        "No {} serial lights output at {}: {e}",
                        self.name, self.port
                    );
                    self.warned_missing = true;
                }
            }
        }
    }

    fn drop_file(&mut self) {
        self.file = None;
    }
}

fn serial_open_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;

        // Windows communications resources require exclusive access, matching
        // ITGmania's CreateFile call with dwShareMode = 0.
        options.share_mode(0);
    }
    options
}

#[cfg(windows)]
fn platform_port_path(port: &str) -> Cow<'_, str> {
    if port.starts_with("\\\\.\\") {
        Cow::Borrowed(port)
    } else {
        Cow::Owned(format!("\\\\.\\{port}"))
    }
}

#[cfg(not(windows))]
fn platform_port_path(port: &str) -> Cow<'_, str> {
    Cow::Borrowed(port)
}

fn build_report(state: &State) -> [u8; REPORT_SIZE] {
    let mut report = [0u8; REPORT_SIZE];
    report[0] = pack_cabinet(state);
    pack_controller(state, Player::P1, &mut report[1..7]);
    pack_controller(state, Player::P2, &mut report[7..13]);
    report[13] = LINE_FEED;
    report
}

fn pack_cabinet(state: &State) -> u8 {
    pack_printable(
        state.cabinet(CabinetLight::MarqueeUpperLeft),
        state.cabinet(CabinetLight::MarqueeUpperRight),
        state.cabinet(CabinetLight::MarqueeLowerLeft),
        state.cabinet(CabinetLight::MarqueeLowerRight),
        state.cabinet(CabinetLight::BassLeft),
        state.cabinet(CabinetLight::BassRight),
    )
}

fn pack_controller(state: &State, player: Player, out: &mut [u8]) {
    let menu_left = state.menu_button(player, ButtonLight::Left);
    let menu_right = state.menu_button(player, ButtonLight::Right);
    let menu_up = state.menu_button(player, ButtonLight::Up);
    let menu_down = state.menu_button(player, ButtonLight::Down);
    let start = state.menu_button(player, ButtonLight::Start);
    let select = state.menu_button(player, ButtonLight::Select);
    let left = state.button(player, ButtonLight::Left);
    let right = state.button(player, ButtonLight::Right);
    let up = state.button(player, ButtonLight::Up);
    let down = state.button(player, ButtonLight::Down);

    out[0] = pack_printable(menu_left, menu_right, menu_up, menu_down, start, select);
    out[1] = pack_printable(false, false, false, false, false, false);
    out[2] = pack_printable(left, right, up, down, false, false);
    out[3] = pack_printable(false, false, false, false, false, false);
    out[4] = pack_printable(false, false, false, false, false, false);
    out[5] = pack_printable(false, false, false, false, false, false);
}

fn pack_printable(b0: bool, b1: bool, b2: bool, b3: bool, b4: bool, b5: bool) -> u8 {
    let plain = u8::from(b0)
        | (u8::from(b1) << 1)
        | (u8::from(b2) << 2)
        | (u8::from(b3) << 3)
        | (u8::from(b4) << 4)
        | (u8::from(b5) << 5);
    ((plain + 0x10) & 0x3f) + 0x30
}

#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "macos"))]
fn configure_serial(file: &File) -> io::Result<()> {
    use std::mem::zeroed;
    use std::os::fd::AsRawFd;

    let fd = file.as_raw_fd();
    // SAFETY: `termios` is an all-plain-data C struct; zeroed is the standard
    // initialization pattern before `tcgetattr` fills it for a valid fd.
    let mut termios: libc::termios = unsafe { zeroed() };
    // SAFETY: `fd` comes from a live `File` and `termios` points to valid memory.
    if unsafe { libc::tcgetattr(fd, &mut termios) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `termios` was initialized by `tcgetattr`.
    unsafe { libc::cfmakeraw(&mut termios) };
    // SAFETY: `termios` is valid and B115200 is a supported libc speed constant.
    if unsafe { libc::cfsetispeed(&mut termios, libc::B115200) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `termios` is valid and B115200 is a supported libc speed constant.
    if unsafe { libc::cfsetospeed(&mut termios, libc::B115200) } != 0 {
        return Err(io::Error::last_os_error());
    }
    termios.c_cflag |= libc::CLOCAL | libc::CREAD;
    termios.c_cflag &= !libc::PARENB;
    termios.c_cflag &= !libc::CSTOPB;
    termios.c_cflag &= !libc::CSIZE;
    termios.c_cflag |= libc::CS8;
    // SAFETY: `fd` comes from a live `File` and `termios` contains a valid
    // terminal configuration.
    if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &termios) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(windows)]
fn configure_serial(file: &File) -> io::Result<()> {
    use std::mem::size_of;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Devices::Communication::{
        COMMTIMEOUTS, DCB, GetCommState, NOPARITY, ONESTOPBIT, SetCommState, SetCommTimeouts,
    };
    use windows_sys::Win32::Foundation::HANDLE;

    let handle = file.as_raw_handle() as HANDLE;
    let mut dcb = DCB::default();
    dcb.DCBlength = size_of::<DCB>() as u32;
    // SAFETY: `handle` comes from a live COM port `File`; `dcb` is valid output memory.
    if unsafe { GetCommState(handle, &mut dcb) } == 0 {
        return Err(io::Error::last_os_error());
    }
    dcb.BaudRate = 115_200;
    dcb.ByteSize = 8;
    dcb.StopBits = ONESTOPBIT;
    dcb.Parity = NOPARITY;
    // SAFETY: `handle` comes from a live COM port `File`; `dcb` has a valid length and fields.
    if unsafe { SetCommState(handle, &dcb) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let timeouts = COMMTIMEOUTS {
        ReadIntervalTimeout: 50,
        ReadTotalTimeoutConstant: 50,
        ReadTotalTimeoutMultiplier: 10,
        WriteTotalTimeoutConstant: 50,
        WriteTotalTimeoutMultiplier: 10,
    };
    // SAFETY: `handle` comes from a live COM port `File`; `timeouts` is valid input memory.
    if unsafe { SetCommTimeouts(handle, &timeouts) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(all(
    not(windows),
    not(any(target_os = "linux", target_os = "freebsd", target_os = "macos"))
))]
fn configure_serial(_file: &File) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_serial_open_is_exclusive() {
        use std::time::{SystemTime, UNIX_EPOCH};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "deadsync-lights-serial-open-{}-{nonce}.tmp",
            std::process::id()
        ));
        let mut first_options = serial_open_options();
        let first = first_options
            .create(true)
            .truncate(true)
            .open(&path)
            .expect("exclusive test file should open");

        assert!(OpenOptions::new().read(true).open(&path).is_err());

        drop(first);
        std::fs::remove_file(path).expect("exclusive test file should be removable after close");
    }

    #[test]
    fn report_uses_sextet_stream_order() {
        let mut state = State::default();
        state.set_cabinet(CabinetLight::MarqueeUpperLeft, true);
        state.set_cabinet(CabinetLight::BassRight, true);
        state.set_button(Player::P1, ButtonLight::Left, true);
        state.set_menu_button(Player::P1, ButtonLight::Start, true);
        state.set_button(Player::P2, ButtonLight::Right, true);

        let report = build_report(&state);
        assert_eq!(report.len(), REPORT_SIZE);
        assert_eq!(report[0] & 0x3f, 0x21);
        assert_eq!(report[1] & 0x3f, 0x10);
        assert_eq!(report[3] & 0x3f, 0x01);
        assert_eq!(report[7] & 0x3f, 0x00);
        assert_eq!(report[9] & 0x3f, 0x02);
        assert_eq!(report[13], LINE_FEED);
    }
}
