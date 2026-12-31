//! Optional single-buffer staging for immediate YUV uploads.
use super::{MAP_FLAGS, TextureData, gl, gl_check};
use std::ptr::{self, NonNull};

pub(super) struct VideoBuffer {
    name: u32,
    mapped: NonNull<u8>,
    capacity: usize,
    retire_after: u64,
}

fn plane_bytes(data: TextureData<'_>) -> Option<usize> {
    let TextureData::Yuv420 { y, u, v, .. } = data else {
        return None;
    };
    y.len().checked_add(u.len())?.checked_add(v.len())
}

impl VideoBuffer {
    /// Called only at texture creation. Failure leaves the existing direct upload path usable.
    pub(super) fn try_create(g: &gl::Gl, data: TextureData<'_>) -> Option<Self> {
        let capacity = plane_bytes(data)?;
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

    /// The upload precedes the next draw's fence. Even if that draw is deferred,
    /// never reuse the mapping until that serial has actually retired.
    pub(super) fn stage(
        &mut self,
        data: TextureData<'_>,
        submitted: u64,
        completed: u64,
    ) -> Option<u32> {
        if completed < self.retire_after || plane_bytes(data)? > self.capacity {
            return None;
        }
        let TextureData::Yuv420 { y, u, v, .. } = data else {
            return None;
        };
        self.retire_after = submitted.checked_add(1)?;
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
        Some(self.name)
    }

    pub(super) fn destroy(self, g: &gl::Gl) {
        // Deleting the buffer also unmaps it. The renderer has finished all draws.
        unsafe { (g.delete_buffers)(1, &self.name) };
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
    fn staged_bytes_survive_multiple_updates_and_deferred_draws() {
        let mut bytes = [0u8; 6];
        let mut buffer = VideoBuffer {
            name: 7,
            mapped: NonNull::new(bytes.as_mut_ptr()).unwrap(),
            capacity: bytes.len(),
            retire_after: 0,
        };
        let first = frame(&[1, 2, 3, 4], &[5], &[6]);
        let next = frame(&[7, 8, 9, 10], &[11], &[12]);
        assert_eq!(buffer.stage(first, 5, 4), Some(7));
        assert_eq!(buffer.stage(next, 5, 5), None);
        assert_eq!(buffer.stage(next, 6, 5), None);
        assert_eq!(bytes, [1, 2, 3, 4, 5, 6]);
        assert_eq!(buffer.stage(next, 7, 6), Some(7));
        assert_eq!(bytes, [7, 8, 9, 10, 11, 12]);
    }

    #[test]
    fn unsupported_and_oversize_uploads_leave_the_buffer_available() {
        let mut bytes = [0u8; 6];
        let mut buffer = VideoBuffer {
            name: 7,
            mapped: NonNull::new(bytes.as_mut_ptr()).unwrap(),
            capacity: bytes.len(),
            retire_after: 0,
        };
        let rgba = TextureData::Rgba {
            width: 1,
            height: 1,
            pixels: &[255; 4],
        };
        let large = TextureData::Yuv420 {
            width: 4,
            height: 2,
            y: &[1; 8],
            u: &[2; 2],
            v: &[3; 2],
            levels: [0.; 4],
            coeffs: [0.; 4],
        };
        assert_eq!(buffer.stage(rgba, 0, 0), None);
        assert_eq!(buffer.stage(large, 0, 0), None);
        assert_eq!(buffer.stage(frame(&[1; 4], &[2], &[3]), u64::MAX, 0), None);
        assert_eq!(bytes, [0; 6]);
        assert_eq!(buffer.retire_after, 0);
    }
}
