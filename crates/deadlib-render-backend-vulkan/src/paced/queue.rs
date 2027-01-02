//! Device-wide ordered submission completion, independent of swapchain
//! image ownership. This expands the Vulkan HAL's timeline/fence and relay
//! behavior for the single render-thread, single-queue use case.
use super::context::{CompletionApi, Context, Result};
use crate::vk;
use std::{collections::VecDeque, sync::Arc};

#[derive(Default)]
struct FencePool {
    completed: u64,
    active: VecDeque<(u64, vk::Fence)>,
    free: Vec<vk::Fence>,
}

impl FencePool {
    fn reclaim_through(&mut self, ctx: &Context, value: u64) -> Result<()> {
        // The relay makes queue submissions strictly ordered: observing a
        // later fence signal proves every earlier submission has retired.
        let mut batch = [vk::Fence::null(); 8];
        let mut count = 0usize;
        let flush_batch = |batch: &mut [vk::Fence; 8], count: &mut usize, free: &mut Vec<vk::Fence>| -> Result<()> {
            if *count == 0 {
                return Ok(());
            }
            let slice = &batch[..*count];
            let res = unsafe { ctx.device().reset_fences(slice) };
            // Retain fences for teardown even if reset fails.
            free.extend_from_slice(slice);
            *count = 0;
            res.map_err(Into::into)
        };
        while self.active.front().is_some_and(|&(n, _)| n <= value) {
            let (n, fence) = self.active.pop_front().unwrap();
            batch[count] = fence;
            count += 1;
            self.completed = n;
            if count == batch.len() {
                flush_batch(&mut batch, &mut count, &mut self.free)?;
            }
        }
        flush_batch(&mut batch, &mut count, &mut self.free)
    }

    fn poll(&mut self, ctx: &Context) -> Result<u64> {
        let mut completed = self.completed;
        for &(value, fence) in &self.active {
            // SAFETY: active fences belong to this device.
            if !unsafe { ctx.device().get_fence_status(fence)? } {
                break;
            }
            completed = value;
        }
        self.reclaim_through(ctx, completed)?;
        Ok(self.completed)
    }

    fn take(&mut self, ctx: &Context, poll_first: bool) -> Result<vk::Fence> {
        if poll_first {
            self.poll(ctx)?;
        }
        if let Some(fence) = self.free.pop() {
            Ok(fence)
        } else {
            Ok(unsafe { ctx.device().create_fence(&vk::FenceCreateInfo::default())? })
        }
    }

    fn wait(&mut self, ctx: &Context, value: u64, timeout: u64) -> Result<bool> {
        if value <= self.poll(ctx)? {
            return Ok(true);
        }
        let (_, fence) = self
            .active
            .iter()
            .find(|&&(n, _)| n == value)
            .copied()
            .ok_or("unknown submission value")?;
        match unsafe { ctx.device().wait_for_fences(&[fence], true, timeout) } {
            Ok(()) => {
                self.reclaim_through(ctx, value)?;
                Ok(true)
            }
            Err(vk::Result::TIMEOUT) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
}

#[inline(always)]
const fn relay_indices(last: u64) -> (Option<usize>, usize) {
    let next = (last & 1) as usize;
    (if last == 0 { None } else { Some(next ^ 1) }, next)
}

// Vertex shaders only consume per-slot vertex buffers (already gated by slot
// wait on acquire), immutable quad/index/cached buffers, and push constants.
// Overlapping submissions only share transfer targets, depth attachments,
// sampled textures, and offscreen color targets, so waiting at these stages
// lets front-end command parsing and vertex shading overlap prior fragment/
// color tails while preserving strict timeline/relay signal ordering.
const OVERLAP_WAIT_STAGES: vk::PipelineStageFlags = vk::PipelineStageFlags::from_raw(
    vk::PipelineStageFlags::TRANSFER.as_raw()
        | vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS.as_raw()
        | vk::PipelineStageFlags::FRAGMENT_SHADER.as_raw()
        | vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT.as_raw(),
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SubmitSyncPlan {
    wait_timeline: Option<u64>,
    relay_wait: Option<usize>,
    relay_signal: Option<usize>,
}

#[inline(always)]
const fn submit_sync_plan(has_timeline: bool, last: u64, completed: u64) -> SubmitSyncPlan {
    let in_flight = completed < last;
    if has_timeline {
        // When the previous submission is already retired on the host, the
        // host wait/query established a full dependency and no GPU wait is
        // needed. When work is still in flight (e.g. VSync or no-wait),
        // wait on the timeline semaphore directly instead of binary relays.
        SubmitSyncPlan {
            wait_timeline: if in_flight { Some(last) } else { None },
            relay_wait: None,
            relay_signal: None,
        }
    } else {
        let (relay_wait, relay_signal) = relay_indices(last);
        SubmitSyncPlan {
            wait_timeline: None,
            relay_wait,
            relay_signal: Some(relay_signal),
        }
    }
}

pub(super) struct QueueSync {
    ctx: Arc<Context>,
    relay: [vk::Semaphore; 2],
    timeline: vk::Semaphore,
    fences: FencePool,
    last: u64,
    completed_value: u64,
    poisoned: bool,
}

impl QueueSync {
    pub(super) fn new(ctx: Arc<Context>) -> Result<Self> {
        let mut queue = Self {
            ctx,
            relay: [vk::Semaphore::null(); 2],
            timeline: vk::Semaphore::null(),
            fences: FencePool::default(),
            last: 0,
            completed_value: 0,
            poisoned: false,
        };
        if queue.ctx.completion.has_timeline() {
            let mut type_info = vk::SemaphoreTypeCreateInfo::default()
                .semaphore_type(vk::SemaphoreType::TIMELINE)
                .initial_value(0);
            let info = vk::SemaphoreCreateInfo::default().push_next(&mut type_info);
            queue.timeline = unsafe { queue.ctx.device().create_semaphore(&info)? };
        } else {
            // Legacy Vulkan 1.1 fence fallback: prewarm both binary relay
            // semaphores so observing a later fence proves earlier work retired.
            for slot in &mut queue.relay {
                *slot = unsafe {
                    queue
                        .ctx
                        .device()
                        .create_semaphore(&vk::SemaphoreCreateInfo::default())?
                };
            }
        }
        Ok(queue)
    }

    pub(super) fn last(&self) -> u64 {
        self.last
    }

    /// The caller owns the command buffers and must keep them and every
    /// referenced resource alive through the returned submission value.
    /// Surface wait/signal semaphores must belong to this queue's device
    /// and follow the swapchain state machine.
    pub(super) unsafe fn submit(
        &mut self,
        commands: &[vk::CommandBuffer],
        acquire: Option<vk::Semaphore>,
        present: Option<vk::Semaphore>,
    ) -> Result<u64> {
        if self.poisoned {
            return Err("native WSI queue is poisoned".into());
        }
        let value = self
            .last
            .checked_add(1)
            .ok_or("submission counter overflow")?;
        // Refresh completion state BEFORE planning waits when work may still
        // be in flight: this skips unnecessary timeline waits whenever the
        // prior frame already retired on the GPU, avoids polling twice in
        // fence mode, and keeps completed_value fresh for non-wait modes.
        let mut polled = false;
        if self.completed_value < self.last {
            if let Err(e) = self.poll_completed() {
                self.poisoned = true;
                return Err(e);
            }
            polled = true;
        }
        let has_timeline = self.timeline != vk::Semaphore::null();
        let plan = submit_sync_plan(has_timeline, self.last, self.completed_value);
        let mut waits = [vk::Semaphore::null(); 2];
        let mut wait_values = [0u64; 2];
        let mut stages = [vk::PipelineStageFlags::TOP_OF_PIPE; 2];
        let mut nw = 0;
        if let Some(sem) = acquire {
            waits[nw] = sem;
            // Only the swapchain color attachment touches the acquired image;
            // waiting at COLOR_ATTACHMENT_OUTPUT lets transfers, offscreen AFT
            // passes, and vertex shading overlap with image acquisition.
            stages[nw] = vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT;
            nw += 1;
        }
        if let Some(wait_val) = plan.wait_timeline {
            waits[nw] = self.timeline;
            wait_values[nw] = wait_val;
            stages[nw] = OVERLAP_WAIT_STAGES;
            nw += 1;
        } else if let Some(index) = plan.relay_wait {
            waits[nw] = self.relay[index];
            stages[nw] = OVERLAP_WAIT_STAGES;
            nw += 1;
        }
        let mut signals = [vk::Semaphore::null(); 2];
        let mut values = [0u64; 2];
        let mut ns = 0;
        if let Some(sem) = present {
            signals[ns] = sem;
            ns += 1;
        }
        let fence = if has_timeline {
            signals[ns] = self.timeline;
            values[ns] = value;
            ns += 1;
            vk::Fence::null()
        } else {
            signals[ns] = self.relay[plan.relay_signal.unwrap()];
            ns += 1;
            match self.fences.take(&self.ctx, !polled) {
                Ok(f) => f,
                Err(e) => {
                    self.poisoned = true;
                    return Err(e);
                }
            }
        };
        let mut timeline = vk::TimelineSemaphoreSubmitInfo::default()
            .wait_semaphore_values(&wait_values[..nw])
            .signal_semaphore_values(&values[..ns]);
        let mut submit = vk::SubmitInfo::default()
            .wait_semaphores(&waits[..nw])
            .wait_dst_stage_mask(&stages[..nw])
            .command_buffers(commands)
            .signal_semaphores(&signals[..ns]);
        if has_timeline {
            submit = submit.push_next(&mut timeline);
        }
        // SAFETY: one render thread owns the queue. Timeline mode orders
        // overlapping submissions via the timeline counter (and omits the wait
        // once already host-retired); fence mode orders via alternating relays.
        // The WSI layer enforces acquire/present semaphore ownership.
        match unsafe {
            self.ctx
                .device()
                .queue_submit(self.ctx.queue, &[submit], fence)
        } {
            Ok(()) => {
                if fence != vk::Fence::null() {
                    self.fences.active.push_back((value, fence));
                }
                self.last = value;
                Ok(value)
            }
            Err(e) => {
                if fence != vk::Fence::null() {
                    self.fences.free.push(fence);
                }
                self.poisoned = true;
                Err(e.into())
            }
        }
    }

    pub(super) fn wait(&mut self, value: u64, timeout: u64) -> Result<bool> {
        if value == 0 {
            return Ok(true);
        }
        if value > self.last || self.poisoned {
            return Err("unknown/poisoned native WSI submission".into());
        }
        if value <= self.completed_value {
            return Ok(true);
        }
        let semaphores = [self.timeline];
        let values = [value];
        let info = vk::SemaphoreWaitInfo::default()
            .semaphores(&semaphores)
            .values(&values);
        let result = match &self.ctx.completion {
            CompletionApi::Timeline(api) => unsafe { api.wait_semaphores(&info, timeout) },
            CompletionApi::Fences => {
                let done = self.fences.wait(&self.ctx, value, timeout)?;
                if done {
                    self.completed_value = self.completed_value.max(self.fences.completed);
                }
                return Ok(done);
            }
        };
        match result {
            Ok(()) => {
                self.completed_value = self.completed_value.max(value);
                Ok(true)
            }
            Err(vk::Result::TIMEOUT) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    pub(super) fn poll_completed(&mut self) -> Result<u64> {
        let completed = match &self.ctx.completion {
            CompletionApi::Timeline(api) => {
                Ok(unsafe { api.get_semaphore_counter_value(self.timeline)? })
            }
            CompletionApi::Fences => self.fences.poll(&self.ctx),
        }?;
        self.completed_value = completed;
        Ok(completed)
    }

    pub(super) fn completed(&self) -> u64 {
        self.completed_value
    }
}

impl Drop for QueueSync {
    fn drop(&mut self) {
        unsafe {
            let device = self.ctx.device();
            let _ = device.device_wait_idle();
            for sem in self.relay {
                if sem != vk::Semaphore::null() {
                    device.destroy_semaphore(sem);
                }
            }
            if self.timeline != vk::Semaphore::null() {
                device.destroy_semaphore(self.timeline);
            }
            for (_, fence) in self.fences.active.drain(..) {
                device.destroy_fence(fence);
            }
            for fence in self.fences.free.drain(..) {
                device.destroy_fence(fence);
            }
        }
    }
}

#[test]
fn relay_waits_previous_signal_and_alternates() {
    assert_eq!(relay_indices(0), (None, 0));
    for last in 1..=100 {
        let (wait, signal) = relay_indices(last);
        assert_eq!(wait, Some(relay_indices(last - 1).1));
        assert_ne!(wait, Some(signal));
    }
}

#[test]
fn submit_sync_plan_skips_binary_relays_and_idle_waits_on_timeline() {
    // First submission on timeline: no wait, no relays.
    assert_eq!(
        submit_sync_plan(true, 0, 0),
        SubmitSyncPlan {
            wait_timeline: None,
            relay_wait: None,
            relay_signal: None,
        }
    );
    // Previous frame already host-retired: no timeline wait needed.
    assert_eq!(
        submit_sync_plan(true, 42, 42),
        SubmitSyncPlan {
            wait_timeline: None,
            relay_wait: None,
            relay_signal: None,
        }
    );
    // Earlier submission still in flight (VSync / no-wait / split-submit):
    // serialize directly on timeline counter.
    assert_eq!(
        submit_sync_plan(true, 42, 41),
        SubmitSyncPlan {
            wait_timeline: Some(42),
            relay_wait: None,
            relay_signal: None,
        }
    );
    // Legacy fence fallback retains alternating binary relays.
    assert_eq!(
        submit_sync_plan(false, 0, 0),
        SubmitSyncPlan {
            wait_timeline: None,
            relay_wait: None,
            relay_signal: Some(0),
        }
    );
    assert_eq!(
        submit_sync_plan(false, 1, 0),
        SubmitSyncPlan {
            wait_timeline: None,
            relay_wait: Some(0),
            relay_signal: Some(1),
        }
    );
    assert_eq!(
        submit_sync_plan(false, 2, 2),
        SubmitSyncPlan {
            wait_timeline: None,
            relay_wait: Some(1),
            relay_signal: Some(0),
        }
    );
}
