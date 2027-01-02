//! Optional two-slot resizable persistent PBO staging for immediate YUV uploads.
use super::{MAP_FLAGS, TextureData, gl, gl_check};
use std::ptr::{self, NonNull};

const VIDEO_SLOTS: usize = 2;

struct VideoSlot {
    name: u32,
    mapped: NonNull<u8>,
    capacity: usize,
    retire_after: u64,
}

impl VideoSlot {
    fn try_create(g: &gl::Gl, capacity: usize) -> Option<Self> {
        let bytes = isize::try_from(capacity).ok()?;
        let api = g.modern.as_ref()?;
        let storage = api.buffer_storage?;
        let mut name = 0;
        unsafe {
            (g.gen_buffers)(1, &mut name);
            if name == 0 {
                let _ = gl_check(g, "generate video buffer");
                return None;
            }
            (g.bind_buffer)(gl::PIXEL_UNPACK_BUFFER, name);
            storage(gl::PIXEL_UNPACK_BUFFER, bytes, ptr::null(), MAP_FLAGS);
            let mut mapped = None;
            if gl_check(g, "allocate video buffer").is_ok() {
                let addr = (api.map_buffer_range)(gl::PIXEL_UNPACK_BUFFER, 0, bytes, MAP_FLAGS);
                if gl_check(g, "map video buffer").is_ok() {
                    mapped = NonNull::new(addr.cast());
                }
            }
            (g.bind_buffer)(gl::PIXEL_UNPACK_BUFFER, 0);
            let Some(mapped) = mapped else {
                (g.delete_buffers)(1, &name);
                return None;
            };
            Some(Self {
                name,
                mapped,
                capacity,
                retire_after: 0,
            })
        }
    }

    fn write_yuv(&mut self, y: &[u8], u: &[u8], v: &[u8], retire_after: u64) -> u32 {
        self.retire_after = retire_after;
        let mut offset = 0;
        for plane in [y, u, v] {
            // SAFETY: The persistent coherent mapping covers all three planes.
            // Their source slices are external to the renderer. The previous GPU
            // read has completed, and each plane occupies a disjoint byte range.
            unsafe {
                ptr::copy_nonoverlapping(
                    plane.as_ptr(),
                    self.mapped.as_ptr().add(offset),
                    plane.len(),
                );
            }
            offset += plane.len();
        }
        self.name
    }

    fn destroy(self, g: &gl::Gl) {
        // Deleting the buffer also unmaps it.
        unsafe { (g.delete_buffers)(1, &self.name) };
    }
}

pub(super) struct VideoBuffer {
    slots: [Option<VideoSlot>; VIDEO_SLOTS],
    next: usize,
}

fn plane_bytes(data: TextureData<'_>) -> Option<usize> {
    let TextureData::Yuv420 { y, u, v, .. } = data else {
        return None;
    };
    y.len().checked_add(u.len())?.checked_add(v.len())
}

impl VideoBuffer {
    /// Called at YUV texture creation. Failure leaves the direct upload path usable.
    pub(super) fn try_create(g: &gl::Gl, data: TextureData<'_>) -> Option<Self> {
        let capacity = plane_bytes(data)?;
        let first = VideoSlot::try_create(g, capacity)?;
        Some(Self {
            slots: [Some(first), None],
            next: 0,
        })
    }

    fn select_slot(&self, needed: usize, completed: u64) -> Option<(usize, bool)> {
        // Prefer an already-allocated retired slot that fits without reallocation.
        for step in 0..VIDEO_SLOTS {
            let idx = (self.next + step) % VIDEO_SLOTS;
            if let Some(slot) = &self.slots[idx]
                && completed >= slot.retire_after
                && slot.capacity >= needed
            {
                return Some((idx, false));
            }
        }
        // Otherwise lazily initialize an empty slot or grow a retired undersized slot.
        for step in 0..VIDEO_SLOTS {
            let idx = (self.next + step) % VIDEO_SLOTS;
            match &self.slots[idx] {
                None => return Some((idx, true)),
                Some(slot) if completed >= slot.retire_after => return Some((idx, true)),
                Some(_) => {}
            }
        }
        None
    }

    /// The upload precedes the next draw's fence. Even if that draw is deferred,
    /// never reuse a slot mapping until that serial has actually retired.
    pub(super) fn stage(
        &mut self,
        g: &gl::Gl,
        data: TextureData<'_>,
        submitted: u64,
        completed: u64,
    ) -> Option<u32> {
        let needed = plane_bytes(data)?;
        let retire_after = submitted.checked_add(1)?;
        let TextureData::Yuv420 { y, u, v, .. } = data else {
            return None;
        };
        let (idx, needs_alloc) = self.select_slot(needed, completed)?;
        if needs_alloc {
            if let Some(old) = self.slots[idx].take() {
                old.destroy(g);
            }
            let created = VideoSlot::try_create(g, needed)?;
            self.slots[idx] = Some(created);
        }
        let name = self.slots[idx]
            .as_mut()?
            .write_yuv(y, u, v, retire_after);
        self.next = (idx + 1) % VIDEO_SLOTS;
        Some(name)
    }

    pub(super) fn destroy(mut self, g: &gl::Gl) {
        for slot in &mut self.slots {
            if let Some(slot) = slot.take() {
                slot.destroy(g);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame<'a>(y: &'a [u8], u: &'a [u8], v: &'a [u8]) -> TextureData<'a> {
        TextureData::Yuv420 {
            width: 2,
            height: 2,
            y,
            u,
            v,
            levels: [0.; 4],
            coeffs: [0.; 4],
        }
    }

    #[test]
    fn two_slots_ping_pong_while_first_slot_is_in_flight() {
        let mut bytes0 = [0u8; 6];
        let mut bytes1 = [0u8; 6];
        let mut buffer = VideoBuffer {
            slots: [
                Some(VideoSlot {
                    name: 7,
                    mapped: NonNull::new(bytes0.as_mut_ptr()).unwrap(),
                    capacity: bytes0.len(),
                    retire_after: 0,
                }),
                Some(VideoSlot {
                    name: 8,
                    mapped: NonNull::new(bytes1.as_mut_ptr()).unwrap(),
                    capacity: bytes1.len(),
                    retire_after: 0,
                }),
            ],
            next: 0,
        };
        let first = frame(&[1, 2, 3, 4], &[5], &[6]);
        let second = frame(&[7, 8, 9, 10], &[11], &[12]);

        // Slot 0 stages for submitted=5 (retire_after=6).
        let (idx0, alloc0) = buffer.select_slot(6, 4).unwrap();
        assert_eq!((idx0, alloc0), (0, false));
        assert_eq!(
            buffer.slots[idx0]
                .as_mut()
                .unwrap()
                .write_yuv(&[1, 2, 3, 4], &[5], &[6], 6),
            7
        );
        buffer.next = (idx0 + 1) % VIDEO_SLOTS;

        // While slot 0 is still in flight (completed=5), slot 1 is available!
        let (idx1, alloc1) = buffer.select_slot(6, 5).unwrap();
        assert_eq!((idx1, alloc1), (1, false));
        assert_eq!(
            buffer.slots[idx1]
                .as_mut()
                .unwrap()
                .write_yuv(&[7, 8, 9, 10], &[11], &[12], 7),
            8
        );
        buffer.next = (idx1 + 1) % VIDEO_SLOTS;
        assert_eq!(bytes0, [1, 2, 3, 4, 5, 6]);
        assert_eq!(bytes1, [7, 8, 9, 10, 11, 12]);

        // Both slots in flight (completed=5 < 6 and < 7) => None (fallback).
        assert_eq!(buffer.select_slot(6, 5), None);

        // Once serial 6 retires, slot 0 is free again; larger upload requests resize.
        assert_eq!(buffer.select_slot(6, 6), Some((0, false)));
        assert_eq!(buffer.select_slot(24, 6), Some((0, true)));
        assert_eq!(plane_bytes(first), Some(6));
        assert_eq!(plane_bytes(second), Some(6));
    }

    #[test]
    fn unsupported_inputs_are_rejected_without_touching_slots() {
        let rgba = TextureData::Rgba {
            width: 1,
            height: 1,
            pixels: &[255; 4],
        };
        assert_eq!(plane_bytes(rgba), None);
    }
}
