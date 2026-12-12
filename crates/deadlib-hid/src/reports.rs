//! Callback based backends keep the most recent 32 reports per open handle.
//! Allocate the payload storage once, never on a callback or a read.
use crate::{HidResult, error};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

const SLOTS: usize = 32;
pub(super) struct Reports {
    state: Mutex<State>,
    ready: Condvar,
}
struct State {
    data: Box<[u8]>,
    lengths: [usize; SLOTS],
    head: usize,
    count: usize,
    disconnected: bool,
}
impl Reports {
    pub fn new(max_len: usize) -> Self {
        Self {
            state: Mutex::new(State {
                data: vec![0; max_len * SLOTS].into_boxed_slice(),
                lengths: [0; SLOTS],
                head: 0,
                count: 0,
                disconnected: false,
            }),
            ready: Condvar::new(),
        }
    }
    pub fn push(&self, data: &[u8]) {
        let mut s = self.state.lock().unwrap();
        let stride = s.data.len() / SLOTS;
        let slot = (s.head + s.count) % SLOTS;
        let n = data.len().min(stride);
        s.data[slot * stride..slot * stride + n].copy_from_slice(&data[..n]);
        s.lengths[slot] = n;
        if s.count == SLOTS {
            s.head = (s.head + 1) % SLOTS
        } else {
            s.count += 1
        }
        drop(s);
        self.ready.notify_one();
    }
    pub fn disconnect(&self) {
        self.state.lock().unwrap().disconnected = true;
        self.ready.notify_all();
    }
    #[cfg(any(test, target_os = "macos"))]
    pub fn disconnected(&self) -> bool {
        self.state.lock().unwrap().disconnected
    }
    pub fn read(&self, out: &mut [u8], ms: i32) -> HidResult<usize> {
        let mut s = self.state.lock().unwrap();
        let empty = |s: &mut State| s.count == 0 && !s.disconnected;
        if empty(&mut s) {
            if ms == -1 {
                s = self.ready.wait_while(s, empty).unwrap()
            } else if ms > 0 {
                s = self
                    .ready
                    .wait_timeout_while(s, Duration::from_millis(ms as u64), empty)
                    .unwrap()
                    .0
            }
        }
        if s.count == 0 {
            if s.disconnected {
                return Err(error(if cfg!(target_os = "freebsd") {
                    "hid_error is not implemented yet"
                } else {
                    "hid_read_timeout: device disconnected"
                }));
            }
            return Ok(0);
        }
        let offset = s.head * (s.data.len() / SLOTS);
        let n = out.len().min(s.lengths[s.head]);
        out[..n].copy_from_slice(&s.data[offset..offset + n]);
        s.head = (s.head + 1) % SLOTS;
        s.count -= 1;
        Ok(n)
    }
}

pub(super) fn split_report(data: &[u8]) -> HidResult<(u8, &[u8])> {
    let &id = data.first().ok_or(crate::HidError::InvalidZeroSizeData)?;
    Ok((id, &data[usize::from(id == 0)..]))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_number_is_in_band_only_for_numbered_devices() {
        assert_eq!(split_report(&[0, 8]).unwrap(), (0, &[8][..]));
        assert_eq!(split_report(&[7, 8]).unwrap(), (7, &[7, 8][..]));
        assert!(split_report(&[]).is_err());
    }
    #[test]
    fn overflow_and_removal_preserve_most_recent_reports() {
        let q = Reports::new(4);
        let mut out = [0; 2];
        assert!(!q.disconnected());
        assert_eq!(q.read(&mut out, 1).unwrap(), 0);
        for id in 0..65 {
            q.push(&[id, 1, 2, 3]);
        }
        q.disconnect();
        for id in 33..65 {
            assert_eq!(q.read(&mut out, 0).unwrap(), 2);
            assert_eq!(out, [id, 1]);
        }
        assert!(q.read(&mut out, -1).is_err());
    }
    #[test]
    fn wake_reader_on_disconnect() {
        let q = Reports::new(64);
        std::thread::scope(|s| {
            let reader = s.spawn(|| q.read(&mut [0; 64], -1));
            q.disconnect();
            assert!(reader.join().unwrap().is_err());
        });
    }
}
