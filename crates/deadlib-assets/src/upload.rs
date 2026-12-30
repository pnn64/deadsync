use deadlib_render_core::{SamplerDesc, TextureHandle, Yuv420Image};
use deadlib_image::RgbaImage;
use deadlib_hash::FxHashMap;
use std::{
    collections::hash_map::Entry,
    sync::{Arc, mpsc::SyncSender},
};

#[derive(Clone, Copy)]
pub struct TextureUploadBudget {
    pub max_uploads: usize,
    pub max_bytes: usize,
}

pub struct PendingTextureUpload {
    image: Option<UploadImage>,
    recycle_tx: Option<SyncSender<Vec<u8>>>,
    pub sampler: SamplerDesc,
    pub source_size: Option<[u32; 2]>,
    pub bytes: usize,
}

enum UploadImage {
    Shared(Arc<RgbaImage>),
    Owned(RgbaImage),
    RecyclableYuv420(Yuv420Image),
}

impl UploadImage {
    fn as_image(&self) -> TextureUploadImage<'_> {
        match self {
            Self::Shared(image) => TextureUploadImage::Rgba(image),
            Self::Owned(image) => TextureUploadImage::Rgba(image),
            Self::RecyclableYuv420(image) => TextureUploadImage::Yuv420(image),
        }
    }
}

#[derive(Clone, Copy)]
pub enum TextureUploadImage<'a> {
    Rgba(&'a RgbaImage),
    Yuv420(&'a Yuv420Image),
}

impl TextureUploadImage<'_> {
    #[inline(always)]
    #[must_use]
    pub fn width(self) -> u32 {
        match self {
            Self::Rgba(image) => image.width(),
            Self::Yuv420(image) => image.width(),
        }
    }

    #[inline(always)]
    #[must_use]
    pub fn height(self) -> u32 {
        match self {
            Self::Rgba(image) => image.height(),
            Self::Yuv420(image) => image.height(),
        }
    }

    #[inline(always)]
    #[must_use]
    pub fn byte_len(self) -> usize {
        match self {
            Self::Rgba(image) => image.as_raw().len(),
            Self::Yuv420(image) => image.as_raw().len(),
        }
    }
}

impl PendingTextureUpload {
    #[inline(always)]
    /// # Panics
    ///
    /// Panics if an internal state invariant is violated.
    pub fn image(&self) -> TextureUploadImage<'_> {
        self.image
            .as_ref()
            .map(UploadImage::as_image)
            .expect("pending texture upload image must be present")
    }
}

impl Drop for PendingTextureUpload {
    fn drop(&mut self) {
        let (Some(image), Some(recycle_tx)) = (self.image.take(), self.recycle_tx.take()) else {
            return;
        };
        let raw = match image {
            UploadImage::Owned(image) => image.into_raw(),
            UploadImage::RecyclableYuv420(image) => image.into_raw(),
            UploadImage::Shared(_) => return,
        };
        let _ = recycle_tx.try_send(raw);
    }
}

// Keep FIFO links with the uploads so cancelling a texture leaves no stale
// work for the next frame, even when the same handle is immediately reused.
struct QueuedUpload {
    upload: PendingTextureUpload,
    prev: Option<TextureHandle>,
    next: Option<TextureHandle>,
}

#[derive(Default)]
pub struct TextureUploadQueue {
    first: Option<TextureHandle>,
    last: Option<TextureHandle>,
    entries: FxHashMap<TextureHandle, QueuedUpload>,
    queued_bytes: usize,
}

impl TextureUploadQueue {
    #[inline(always)]
    #[must_use]
    pub fn contains(&self, handle: TextureHandle) -> bool {
        self.entries.contains_key(&handle)
    }

    #[inline(always)]
    pub(crate) fn dimensions(&self, handle: TextureHandle) -> Option<(u32, u32)> {
        let image = self.entries.get(&handle)?.upload.image();
        Some((image.width(), image.height()))
    }

    pub fn push(&mut self, handle: TextureHandle, image: Arc<RgbaImage>, sampler: SamplerDesc) {
        self.push_inner(handle, UploadImage::Shared(image), sampler, None, None);
    }

    /// Queue prepared pixels and the original dimensions from the same revision.
    pub fn push_prepared(
        &mut self,
        handle: TextureHandle,
        image: Arc<RgbaImage>,
        sampler: SamplerDesc,
        source_size: [u32; 2],
    ) {
        self.push_inner(
            handle,
            UploadImage::Shared(image),
            sampler,
            None,
            Some(source_size),
        );
    }

    /// Queues uniquely owned pixels without allocating a shared ownership handle.
    pub fn push_owned(&mut self, handle: TextureHandle, image: RgbaImage, sampler: SamplerDesc) {
        self.push_inner(handle, UploadImage::Owned(image), sampler, None, None);
    }

    pub fn push_recyclable(
        &mut self,
        handle: TextureHandle,
        image: RgbaImage,
        sampler: SamplerDesc,
        recycle_tx: SyncSender<Vec<u8>>,
    ) {
        self.push_inner(
            handle,
            UploadImage::Owned(image),
            sampler,
            Some(recycle_tx),
            None,
        );
    }

    pub fn push_recyclable_yuv420(
        &mut self,
        handle: TextureHandle,
        image: Yuv420Image,
        sampler: SamplerDesc,
        recycle_tx: SyncSender<Vec<u8>>,
    ) {
        self.push_inner(
            handle,
            UploadImage::RecyclableYuv420(image),
            sampler,
            Some(recycle_tx),
            None,
        );
    }

    #[inline(always)]
    fn push_inner(
        &mut self,
        handle: TextureHandle,
        image: UploadImage,
        sampler: SamplerDesc,
        recycle_tx: Option<SyncSender<Vec<u8>>>,
        source_size: Option<[u32; 2]>,
    ) {
        let bytes = image.as_image().byte_len();
        let upload = PendingTextureUpload {
            image: Some(image),
            recycle_tx,
            sampler,
            source_size,
            bytes,
        };
        match self.entries.entry(handle) {
            Entry::Occupied(mut entry) => {
                let old = std::mem::replace(&mut entry.get_mut().upload, upload);
                self.queued_bytes = self.queued_bytes.saturating_sub(old.bytes);
            }
            Entry::Vacant(entry) => {
                entry.insert(QueuedUpload {
                    upload,
                    prev: self.last,
                    next: None,
                });
                if let Some(last) = self.last {
                    self.entries.get_mut(&last).unwrap().next = Some(handle);
                } else {
                    self.first = Some(handle);
                }
                self.last = Some(handle);
            }
        }
        self.queued_bytes = self.queued_bytes.saturating_add(bytes);
    }

    pub fn remove(&mut self, handle: TextureHandle) {
        if let Some(old) = self.entries.remove(&handle) {
            if let Some(prev) = old.prev {
                self.entries.get_mut(&prev).unwrap().next = old.next;
            } else {
                self.first = old.next;
            }
            if let Some(next) = old.next {
                self.entries.get_mut(&next).unwrap().prev = old.prev;
            } else {
                self.last = old.prev;
            }
            self.queued_bytes = self.queued_bytes.saturating_sub(old.upload.bytes);
        }
    }

    #[inline]
    pub fn pop_next(
        &mut self,
        budget: TextureUploadBudget,
        drained_uploads: usize,
        drained_bytes: usize,
    ) -> Option<(TextureHandle, PendingTextureUpload)> {
        let handle = self.first?;
        if drained_uploads >= budget.max_uploads {
            return None;
        }
        let Entry::Occupied(entry) = self.entries.entry(handle) else {
            unreachable!("first texture upload must be queued");
        };
        // One oversized upload must be allowed to make progress.
        let bytes = entry.get().upload.bytes;
        let allow_first = drained_uploads == 0 && budget.max_bytes > 0;
        if !allow_first && drained_bytes.saturating_add(bytes) > budget.max_bytes {
            return None;
        }
        let queued = entry.remove();
        self.first = queued.next;
        if let Some(next) = self.first {
            self.entries.get_mut(&next).unwrap().prev = None;
        } else {
            self.last = None;
        }
        self.queued_bytes = self.queued_bytes.saturating_sub(bytes);
        Some((handle, queued.upload))
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    const fn queued_bytes(&self) -> usize {
        self.queued_bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepared_upload_replacement_keeps_source_dimensions_with_latest_pixels() {
        let mut queue = TextureUploadQueue::default();
        queue.push_prepared(7, Arc::new(RgbaImage::new(8, 8)), SamplerDesc::default(), [4, 2]);
        queue.push_prepared(7, Arc::new(RgbaImage::new(16, 8)), SamplerDesc::default(), [3, 2]);
        let (handle, upload) = queue.pop_next(TextureUploadBudget {
            max_uploads: 1, max_bytes: 16 * 8 * 4,
        }, 0, 0).expect("latest prepared upload");
        assert_eq!(handle, 7);
        assert_eq!((upload.image().width(), upload.image().height()), (16, 8));
        assert_eq!(upload.source_size, Some([3, 2]));
        assert_eq!(upload.bytes, 16 * 8 * 4);
        assert!(queue.pop_next(TextureUploadBudget {
            max_uploads: 1, max_bytes: 4096,
        }, 0, 0).is_none());
        queue.push_owned(7, RgbaImage::new(2, 2), SamplerDesc::default());
        let (_, ordinary) = queue.pop_next(TextureUploadBudget {
            max_uploads: 1, max_bytes: 4096,
        }, 0, 0).expect("ordinary replacement");
        assert_eq!(ordinary.source_size, None);
    }


    use std::sync::mpsc::sync_channel;

    fn blank_rgba(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_pixel(width, height, deadlib_image::Rgba([0, 0, 0, 0]))
    }

    #[test]
    fn cancelled_uploads_unlink_and_requeued_handles_go_to_the_back() {
        let mut queue = TextureUploadQueue::default();
        for handle in 1..=5 {
            queue.push_owned(handle, blank_rgba(1, 1), SamplerDesc::default());
        }
        for handle in [3, 5, 1, 1] {
            queue.remove(handle);
        }
        for _ in 0..1024 {
            queue.push_owned(1, blank_rgba(1, 1), SamplerDesc::default());
            queue.remove(1);
        }
        queue.push_owned(3, blank_rgba(1, 1), SamplerDesc::default());
        assert_eq!(queue.queued_bytes(), 12);
        let budget = TextureUploadBudget { max_uploads: 1, max_bytes: 4 };
        for expected in [2, 4, 3] {
            assert_eq!(queue.pop_next(budget, 0, 0).unwrap().0, expected);
        }
        assert_eq!(queue.queued_bytes(), 0);
        assert!(queue.first.is_none() && queue.last.is_none());
    }

    #[test]
    fn replaces_existing_key_without_dup_order() {
        let mut queue = TextureUploadQueue::default();
        queue.push(7, Arc::new(blank_rgba(1, 1)), SamplerDesc::default());
        queue.push(7, Arc::new(blank_rgba(2, 2)), SamplerDesc::default());
        queue.push(11, Arc::new(blank_rgba(1, 1)), SamplerDesc::default());

        assert_eq!(queue.len(), 2);
        assert!(queue.contains(7));
        assert!(queue.contains(11));
        assert!(!queue.contains(99));
        assert_eq!(queue.queued_bytes(), (2 * 2 * 4 + 4) as usize);

        let budget = TextureUploadBudget {
            max_uploads: 4,
            max_bytes: 64,
        };
        let (first_handle, first) = queue.pop_next(budget, 0, 0).unwrap();
        assert_eq!(first_handle, 7);
        assert_eq!(first.bytes, (2 * 2 * 4) as usize);

        let (second_handle, second) = queue.pop_next(budget, 1, first.bytes).unwrap();
        assert_eq!(second_handle, 11);
        assert_eq!(second.bytes, 4);
        assert!(!queue.contains(7));
        assert!(!queue.contains(11));
        assert!(
            queue
                .pop_next(budget, 2, first.bytes + second.bytes)
                .is_none()
        );
    }

    #[test]
    fn queued_dimensions_follow_the_latest_replacement() {
        let mut queue = TextureUploadQueue::default();
        queue.push(7, Arc::new(blank_rgba(2, 2)), SamplerDesc::default());
        assert_eq!(queue.dimensions(7), Some((2, 2)));

        queue.push(7, Arc::new(blank_rgba(4, 3)), SamplerDesc::default());
        assert_eq!(queue.dimensions(7), Some((4, 3)));
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn replaced_recyclable_upload_returns_its_pixel_buffer() {
        let mut queue = TextureUploadQueue::default();
        let (recycle_tx, recycle_rx) = sync_channel(1);
        let image = RgbaImage::from_raw(1, 1, vec![1, 2, 3, 4]).unwrap();
        queue.push_recyclable(7, image, SamplerDesc::default(), recycle_tx);

        queue.push(7, Arc::new(blank_rgba(1, 1)), SamplerDesc::default());

        assert_eq!(recycle_rx.try_recv().unwrap(), vec![1, 2, 3, 4]);
    }

    #[test]
    fn allows_one_oversize_upload_then_stops_at_budget() {
        let mut queue = TextureUploadQueue::default();
        queue.push(7, Arc::new(blank_rgba(3, 1)), SamplerDesc::default());
        queue.push(11, Arc::new(blank_rgba(1, 1)), SamplerDesc::default());

        let budget = TextureUploadBudget {
            max_uploads: 1,
            max_bytes: 8,
        };
        let (first_handle, first) = queue.pop_next(budget, 0, 0).unwrap();
        assert_eq!(first_handle, 7);
        assert_eq!(first.bytes, 12);
        assert!(queue.pop_next(budget, 1, first.bytes).is_none());
        assert!(queue.contains(11));
    }

    #[test]
    fn budget_rejection_preserves_front_for_the_next_drain() {
        let mut queue = TextureUploadQueue::default();
        queue.push(7, Arc::new(blank_rgba(2, 2)), SamplerDesc::default());
        queue.push(11, Arc::new(blank_rgba(1, 1)), SamplerDesc::default());

        let blocked = TextureUploadBudget {
            max_uploads: 1,
            max_bytes: 64,
        };
        assert!(queue.pop_next(blocked, 1, 0).is_none());
        assert_eq!(queue.len(), 2);
        assert_eq!(queue.queued_bytes(), 20);

        let (handle, upload) = queue.pop_next(blocked, 0, 0).unwrap();
        assert_eq!(handle, 7);
        assert_eq!(upload.bytes, 16);
    }

    #[test]
    fn video_upload_retains_numeric_handle() {
        let mut queue = TextureUploadQueue::default();
        queue.push(42, Arc::new(blank_rgba(1, 1)), SamplerDesc::default());
        let (queued, _) = queue
            .pop_next(
                TextureUploadBudget {
                    max_uploads: 1,
                    max_bytes: 4,
                },
                0,
                0,
            )
            .unwrap();
        assert_eq!(queued, 42);
    }
}
