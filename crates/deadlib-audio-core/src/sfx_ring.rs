use crate::{ActiveSfx, MAX_ACTIVE_SFX, QueuedSfx};
use deadlib_spsc::{Consumer, Producer, PushError, queue};

/// Realtime-side endpoint that pushes finished/rejected SFX voices off the
/// audio callback thread without freeing memory on the callback thread.
pub struct SfxRecycler {
    producer: Producer<ActiveSfx>,
}

impl SfxRecycler {
    #[inline(always)]
    pub fn recycle(&mut self, active: ActiveSfx) {
        if let Some(voice) = &active.voice {
            voice.stop();
        }
        let _ = self.producer.push(active);
    }
}

/// Sole-producer endpoint for the bounded sound-effect command queue.
///
/// Applications with multiple producer threads must serialize access outside
/// this realtime core. The audio callback never touches the producer.
pub struct SfxSender {
    producer: Producer<QueuedSfx>,
    recycled: Consumer<ActiveSfx>,
}

/// Audio-callback endpoint for the bounded sound-effect command queue.
///
/// The callback is the sole consumer. Queue storage is allocated once during
/// backend startup, lives for the output-stream session, and is destroyed only
/// after the backend stops. A miss is one bounded atomic pop; a full queue
/// rejects the newest command on the producer thread. There is no callback-time
/// allocation, lock, wait, scan, eviction, or destruction of queue storage.
pub struct SfxReceiver {
    consumer: Consumer<QueuedSfx>,
    recycler: Option<SfxRecycler>,
}

pub struct SfxDrain<'a> {
    consumer: &'a mut Consumer<QueuedSfx>,
}

impl SfxSender {
    /// Drop any finished/rejected SFX handles returned by the audio callback
    /// on the non-RT caller thread.
    #[inline(always)]
    pub fn drain_recycled(&mut self) {
        while self.recycled.pop().is_ok() {}
    }

    /// Enqueue one effect, returning it unchanged when the fixed queue is full.
    pub fn try_send(&mut self, queued: QueuedSfx) -> Result<(), QueuedSfx> {
        self.drain_recycled();
        self.producer
            .push(queued)
            .map_err(|PushError::Full(queued)| queued)
    }
}

impl SfxReceiver {
    /// Detaches the lock-free SFX recycler to attach to [`crate::RenderState`]
    /// so completed/rejected SFX voices drop off the realtime thread.
    #[inline(always)]
    pub fn take_recycler(&mut self) -> Option<SfxRecycler> {
        self.recycler.take()
    }

    /// Drain the commands available at callback entry in FIFO order.
    #[inline(always)]
    pub const fn try_iter(&mut self) -> SfxDrain<'_> {
        SfxDrain {
            consumer: &mut self.consumer,
        }
    }
}

impl Iterator for SfxDrain<'_> {
    type Item = QueuedSfx;

    #[inline(always)]
    fn next(&mut self) -> Option<Self::Item> {
        self.consumer.pop().ok()
    }
}

/// Create a fixed-capacity, session-lifetime SFX command transport.
#[must_use]
/// # Panics
///
/// Panics if the function's input or state invariants are violated.
pub fn sfx_transport(capacity: usize) -> (SfxSender, SfxReceiver) {
    assert!(capacity > 0, "SFX queue capacity must be nonzero");
    let (producer, consumer) = queue(capacity);
    let recycle_cap = capacity.saturating_add(MAX_ACTIVE_SFX).saturating_add(16);
    let (recycle_producer, recycled) = queue(recycle_cap);
    (
        SfxSender { producer, recycled },
        SfxReceiver {
            consumer,
            recycler: Some(SfxRecycler {
                producer: recycle_producer,
            }),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MixBus;
    use std::sync::Arc;

    fn queued(frame: u64) -> QueuedSfx {
        QueuedSfx {
            data: Arc::from([frame as i16]),
            bus: MixBus::new(0),
            generation: frame + 1,
            restart_slot: None,
            pan: crate::SfxPan::Center,
            target_stream_frame: frame,
            voice: None,
        }
    }

    #[test]
    fn sfx_transport_preserves_fifo_and_reuses_capacity() {
        let (mut sender, mut receiver) = sfx_transport(3);
        for frame in 0..3 {
            assert!(sender.try_send(queued(frame)).is_ok());
        }
        let rejected = sender.try_send(queued(3)).unwrap_err();
        assert_eq!(rejected.target_stream_frame, 3);

        let first: Vec<_> = receiver
            .try_iter()
            .map(|queued| queued.target_stream_frame)
            .collect();
        assert_eq!(first, [0, 1, 2]);

        assert!(sender.try_send(queued(4)).is_ok());
        assert_eq!(
            receiver
                .try_iter()
                .next()
                .map(|queued| queued.target_stream_frame),
            Some(4)
        );
        assert!(receiver.try_iter().next().is_none());
    }

    #[test]
    fn sfx_recycler_defers_arc_drop_to_sender_thread() {
        let (mut sender, mut receiver) = sfx_transport(4);
        let mut recycler = receiver.take_recycler();
        assert!(recycler.is_some());
        let data: Arc<[i16]> = Arc::from([1_000i16, -1_000]);
        let weak = Arc::downgrade(&data);
        assert!(
            sender
                .try_send(QueuedSfx {
                    data,
                    bus: MixBus::new(0),
                    generation: 1,
                    restart_slot: None,
                    pan: crate::SfxPan::Center,
                    target_stream_frame: 0,
                    voice: None,
                })
                .is_ok()
        );

        let controls = crate::MixControls::new();
        let mut active = Vec::new();
        for q in receiver.try_iter() {
            crate::mixer::push_queued_sfx_with(&mut active, q, &controls, |a| {
                if let Some(r) = recycler.as_mut() {
                    r.recycle(a);
                }
            });
        }
        let mut mix = [0.0f32; 4];
        crate::mixer::mix_active_sfx_with(&mut active, &mut mix, 0, 2, &controls, |a| {
            if let Some(r) = recycler.as_mut() {
                r.recycle(a);
            }
        });
        assert!(active.is_empty());
        // Finished voice's Arc is still owned by the recycle ring, not dropped on RT thread.
        assert_eq!(weak.strong_count(), 1);

        sender.drain_recycled();
        assert_eq!(weak.strong_count(), 0);
    }
}
