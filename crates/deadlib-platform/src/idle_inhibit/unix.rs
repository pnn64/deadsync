//! Hold a dedicated X11 connection until the application releases the display.
mod connection;

use connection::Connection;
use deadlib_log::{debug, info, warn};

pub struct IdleInhibitor {
    conn: Connection,
    // Only undo requests that succeeded. DPMS may have started disabled.
    restore_dpms: Option<(u8, bool)>,
    resume_saver: Option<u8>,
}

impl IdleInhibitor {
    pub fn acquire() -> Option<Self> {
        if !connection::display_set() {
            debug!("No X11 DISPLAY set; idle display inhibition unavailable");
            return None;
        }
        let (conn, dpms, saver) = match Connection::open() {
            Ok(result) => result,
            Err(err) => {
                warn!("Failed to open X11 display for idle inhibition: {err}");
                return None;
            }
        };
        if dpms.is_none() && saver.is_none() {
            debug!("X11 idle inhibition unavailable: DPMS and MIT-SCREEN-SAVER are missing");
            return None;
        }

        let restore_dpms = match dpms {
            Some(opcode) => disable_dpms(&conn, opcode).map(|enabled| (opcode, enabled)),
            None => {
                debug!("X11 DPMS extension missing; display power management was not disabled");
                None
            }
        };
        let resume_saver = saver.filter(|&opcode| match conn.suspend(opcode, true) {
            Ok(()) => true,
            Err(err) => {
                warn!("Failed to suspend X11 screensaver: {err}");
                false
            }
        });
        if restore_dpms.is_none() && resume_saver.is_none() {
            debug!("X11 idle inhibition unavailable: no inhibit request succeeded");
            return None;
        }
        info!(
            "X11 idle inhibition active: dpms={} screensaver={}",
            restore_dpms.is_some(),
            resume_saver.is_some()
        );
        Some(Self {
            conn,
            restore_dpms,
            resume_saver,
        })
    }
}

impl Drop for IdleInhibitor {
    fn drop(&mut self) {
        if let Some(opcode) = self.resume_saver
            && let Err(err) = self.conn.suspend(opcode, false)
        {
            warn!("Failed to resume X11 screensaver: {err}");
        }
        if let Some((opcode, enabled)) = self.restore_dpms
            && let Err(err) = self.conn.set_dpms(opcode, enabled)
        {
            warn!("Failed to restore X11 DPMS state: {err}");
        }
    }
}

fn disable_dpms(conn: &Connection, opcode: u8) -> Option<bool> {
    let enabled = match conn.dpms_enabled(opcode) {
        Ok(enabled) => enabled,
        Err(err) => {
            warn!("Failed to read X11 DPMS state: {err}");
            return None;
        }
    };
    if let Err(err) = conn.set_dpms(opcode, false) {
        warn!("Failed to disable X11 DPMS: {err}");
        return None;
    }
    Some(enabled)
}
