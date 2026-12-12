//! Opt-in, bounded presentation-engine feedback. No GPU/host/display clock
//! is silently substituted for another; missing stage timestamps stay missing.
use crate::{
    Error, Result, check,
    context::{Device, Instance},
    dispatch,
    host_clock::HostClock,
    scanout::{CalibrationOutcome, DisplayClockCalibration, DisplayStage},
    vk::*,
};
use std::ffi::CStr;

const QUEUE_CAPACITY: u32 = 128;
const QUERY_BATCH: usize = 32;
const STAGES: usize = 4;
const STAGE_MASK: u32 = VK_PRESENT_STAGE_QUEUE_OPERATIONS_END_BIT_EXT
    | VK_PRESENT_STAGE_REQUEST_DEQUEUED_BIT_EXT
    | VK_PRESENT_STAGE_IMAGE_FIRST_PIXEL_OUT_BIT_EXT
    | VK_PRESENT_STAGE_IMAGE_FIRST_PIXEL_VISIBLE_BIT_EXT;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FeedbackBackend {
    #[default]
    Unavailable,
    PresentTimingExt,
    DisplayTimingGoogle,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimeDomain {
    #[default]
    Unknown,
    QueryPerformanceCounter,
    Monotonic,
    MonotonicRaw,
    SwapchainLocal,
    PresentStageLocal,
    GoogleMonotonic,
    Other(i32),
}
impl TimeDomain {
    fn from_vk(raw: VkTimeDomainKHR) -> Self {
        match raw {
            VK_TIME_DOMAIN_QUERY_PERFORMANCE_COUNTER_KHR => Self::QueryPerformanceCounter,
            VK_TIME_DOMAIN_CLOCK_MONOTONIC_KHR => Self::Monotonic,
            VK_TIME_DOMAIN_CLOCK_MONOTONIC_RAW_KHR => Self::MonotonicRaw,
            VK_TIME_DOMAIN_SWAPCHAIN_LOCAL_EXT => Self::SwapchainLocal,
            VK_TIME_DOMAIN_PRESENT_STAGE_LOCAL_EXT => Self::PresentStageLocal,
            n => Self::Other(n),
        }
    }
    /// Within a feedback record, stage-local timestamps may have different
    /// epochs. Do not subtract timestamps for different stages in that case.
    pub fn shared_stage_clock(self) -> bool {
        matches!(
            self,
            Self::QueryPerformanceCounter
                | Self::Monotonic
                | Self::MonotonicRaw
                | Self::SwapchainLocal
        )
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PresentationFeedback {
    pub id: u64,
    pub swapchain_generation: u64,
    pub domain: TimeDomain,
    pub domain_id: u64,
    /// Driver-provided target, not an observation of display.
    pub target_ns: u64,
    /// Zero means absent/unknown. All nonzero timestamps are in nanoseconds
    /// in the indicated clock domain; Rust Instant has a different origin.
    pub queue_end_ns: u64,
    pub request_dequeued_ns: u64,
    pub first_pixel_out_ns: u64,
    pub first_pixel_visible_ns: u64,
    /// Legacy GOOGLE timestamp; not identified as a specific EXT stage.
    pub google_actual_ns: u64,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct FeedbackStatus {
    pub backend: FeedbackBackend,
    pub collecting: bool,
    pub supported_stages: u32,
    pub relative_duration_ns: u64,
    pub scheduled: u64,
    pub schedule_skipped: u64,
    pub refresh_duration_ns: u64,
    /// u64::MAX means variable refresh; zero means not reported.
    pub refresh_interval_ns: u64,
    pub requested: u64,
    pub received: u64,
    /// Present requests intentionally left uninstrumented when the fixed
    /// results queue is full (or its time domain is unavailable).
    pub skipped: u64,
    /// This includes outstanding/unreported records, not dropped frames.
    pub unreported: u64,
}

impl FeedbackStatus {
    pub fn supports_stage(self, stage: DisplayStage) -> bool {
        self.supported_stages & stage.raw() != 0
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ExtTimingFns {
    size: PFN_vkSetSwapchainPresentTimingQueueSizeEXT,
    domains: PFN_vkGetSwapchainTimeDomainPropertiesEXT,
    properties: PFN_vkGetSwapchainTimingPropertiesEXT,
    past: PFN_vkGetPastPresentationTimingEXT,
    relative: bool,
    calibrated: Option<PFN_vkGetCalibratedTimestampsKHR>,
    calibration_domains: u32,
}
#[derive(Clone, Copy)]
pub(crate) struct GoogleTimingFns {
    refresh: PFN_vkGetRefreshCycleDurationGOOGLE,
    past: PFN_vkGetPastPresentationTimingGOOGLE,
}
#[derive(Clone, Copy, Default)]
pub(crate) enum TimingDispatch {
    #[default]
    None,
    Ext(ExtTimingFns),
    Google(GoogleTimingFns),
}
unsafe fn load<F: Copy>(
    get: PFN_vkGetDeviceProcAddr,
    device: VkDevice,
    name: &CStr,
    label: &'static str,
) -> Result<F> {
    unsafe { dispatch::function(get(device, name.as_ptr()), label) }
}
impl ExtTimingFns {
    pub(crate) unsafe fn load(
        get: PFN_vkGetDeviceProcAddr,
        d: VkDevice,
        relative: bool,
        calibration_domains: u32,
    ) -> Result<Self> {
        Ok(Self {
            size: unsafe {
                load(
                    get,
                    d,
                    c"vkSetSwapchainPresentTimingQueueSizeEXT",
                    "vkSetSwapchainPresentTimingQueueSizeEXT",
                )?
            },
            domains: unsafe {
                load(
                    get,
                    d,
                    c"vkGetSwapchainTimeDomainPropertiesEXT",
                    "vkGetSwapchainTimeDomainPropertiesEXT",
                )?
            },
            properties: unsafe {
                load(
                    get,
                    d,
                    c"vkGetSwapchainTimingPropertiesEXT",
                    "vkGetSwapchainTimingPropertiesEXT",
                )?
            },
            past: unsafe {
                load(
                    get,
                    d,
                    c"vkGetPastPresentationTimingEXT",
                    "vkGetPastPresentationTimingEXT",
                )?
            },
            relative,
            calibrated: if calibration_domains != 0 {
                Some(unsafe {
                    load(
                        get,
                        d,
                        c"vkGetCalibratedTimestampsKHR",
                        "vkGetCalibratedTimestampsKHR",
                    )?
                })
            } else {
                None
            },
            calibration_domains,
        })
    }
}
impl GoogleTimingFns {
    pub(crate) unsafe fn load(get: PFN_vkGetDeviceProcAddr, d: VkDevice) -> Result<Self> {
        Ok(Self {
            refresh: unsafe {
                load(
                    get,
                    d,
                    c"vkGetRefreshCycleDurationGOOGLE",
                    "vkGetRefreshCycleDurationGOOGLE",
                )?
            },
            past: unsafe {
                load(
                    get,
                    d,
                    c"vkGetPastPresentationTimingGOOGLE",
                    "vkGetPastPresentationTimingGOOGLE",
                )?
            },
        })
    }
}
// Compact capability mask, initialized from the physical-device query.
pub(crate) fn calibration_domain_bit(domain: VkTimeDomainKHR) -> u32 {
    match domain {
        VK_TIME_DOMAIN_QUERY_PERFORMANCE_COUNTER_KHR => 1,
        VK_TIME_DOMAIN_CLOCK_MONOTONIC_KHR => 2,
        VK_TIME_DOMAIN_CLOCK_MONOTONIC_RAW_KHR => 4,
        VK_TIME_DOMAIN_PRESENT_STAGE_LOCAL_EXT => 8,
        VK_TIME_DOMAIN_SWAPCHAIN_LOCAL_EXT => 16,
        _ => 0,
    }
}
#[derive(Clone, Copy)]
struct Domain {
    raw: VkTimeDomainKHR,
    id: u64,
}
fn choose_domain(domains: &[VkTimeDomainKHR], ids: &[u64]) -> Option<Domain> {
    // Prefer a shared host domain, then the swapchain clock, then the
    // stage-local fallback guaranteed by EXT_present_timing.
    let preference = [
        VK_TIME_DOMAIN_QUERY_PERFORMANCE_COUNTER_KHR,
        VK_TIME_DOMAIN_CLOCK_MONOTONIC_KHR,
        VK_TIME_DOMAIN_CLOCK_MONOTONIC_RAW_KHR,
        VK_TIME_DOMAIN_SWAPCHAIN_LOCAL_EXT,
        VK_TIME_DOMAIN_PRESENT_STAGE_LOCAL_EXT,
    ];
    preference.into_iter().find_map(|raw| {
        domains
            .iter()
            .position(|&v| v == raw)
            .map(|i| Domain { raw, id: ids[i] })
    })
}
fn feedback_mask(stages: u32, pending: u64, domain_available: bool) -> u32 {
    if pending < u64::from(QUEUE_CAPACITY) && domain_available {
        stages
    } else {
        0
    }
}

#[derive(Default)]
pub(crate) struct SwapTiming {
    status: FeedbackStatus,
    domain: Option<Domain>,
    domains_counter: Option<u64>,
    properties_counter: Option<u64>,
    latest_id: u64,
}
impl SwapTiming {
    /// A separate object for every swapchain: timing queue storage belongs to
    /// that swapchain and old time-domain identifiers cannot be reused.
    pub(crate) fn plan(
        device: &Device,
        instance: &Instance,
        relative_ns: u64,
        tracking: bool,
        mode: VkPresentModeKHR,
    ) -> Result<Self> {
        let mut status = FeedbackStatus::default();
        match device.timing {
            TimingDispatch::Ext(f) => {
                if let Some(caps) = instance.timing_caps(device.physical)? {
                    status.backend = FeedbackBackend::PresentTimingExt;
                    status.collecting = tracking;
                    status.supported_stages = caps.presentStageQueries & STAGE_MASK;
                    if relative_ns != 0 {
                        if mode != VK_PRESENT_MODE_FIFO_KHR
                            || !f.relative
                            || caps.presentAtRelativeTimeSupported == 0
                        {
                            return Err(Error::Unavailable(
                                "relative present duration on FIFO surface",
                            ));
                        }
                        status.relative_duration_ns = relative_ns;
                    }
                }
            }
            TimingDispatch::Google(_) => {
                status.backend = FeedbackBackend::DisplayTimingGoogle;
                status.collecting = tracking;
            }
            TimingDispatch::None => {}
        }
        if relative_ns != 0 && status.relative_duration_ns == 0 {
            return Err(Error::Unavailable(
                "VK_EXT_present_timing relative scheduling",
            ));
        }
        Ok(Self {
            status,
            ..Self::default()
        })
    }
    pub(crate) fn flags(&self) -> u32 {
        if self.status.backend == FeedbackBackend::PresentTimingExt {
            VK_SWAPCHAIN_CREATE_PRESENT_TIMING_BIT_EXT | VK_SWAPCHAIN_CREATE_PRESENT_ID_2_BIT_KHR
        } else {
            0
        }
    }
    pub(crate) fn initialize(&mut self, device: &Device, swap: VkSwapchainKHR) -> Result<()> {
        if !self.status.collecting {
            return Ok(());
        }
        match (self.status.backend, device.timing) {
            (FeedbackBackend::PresentTimingExt, TimingDispatch::Ext(f)) => {
                check(
                    unsafe { (f.size)(device.raw, swap, QUEUE_CAPACITY) },
                    "allocate bounded presentation timing queue",
                )?;
                self.refresh_domains(f, device.raw, swap)?;
                self.refresh_properties(f, device.raw, swap)?;
                if self.status.relative_duration_ns != 0 && self.domain.is_none() {
                    return Err(Error::Unavailable("presentation timing clock domain"));
                }
            }
            (FeedbackBackend::DisplayTimingGoogle, TimingDispatch::Google(f)) => {
                let mut props = VkRefreshCycleDurationGOOGLE::default();
                check(
                    unsafe { (f.refresh)(device.raw, swap, &mut props) },
                    "vkGetRefreshCycleDurationGOOGLE",
                )?;
                self.status.refresh_duration_ns = props.refreshDuration;
                self.status.refresh_interval_ns = props.refreshDuration;
            }
            _ => {}
        }
        Ok(())
    }
    fn refresh_domains(
        &mut self,
        f: ExtTimingFns,
        device: VkDevice,
        swap: VkSwapchainKHR,
    ) -> Result<()> {
        // Small fixed local arrays. If an implementation offers more domains,
        // the guaranteed stage-local one is typically among these; a missing
        // usable domain disables sampling rather than risking an invalid ID.
        let mut domains = [0; 32];
        let mut ids = [0; 32];
        let mut counter = 0;
        let mut properties = VkSwapchainTimeDomainPropertiesEXT {
            timeDomainCount: domains.len() as u32,
            pTimeDomains: domains.as_mut_ptr(),
            pTimeDomainIds: ids.as_mut_ptr(),
            ..VkSwapchainTimeDomainPropertiesEXT::new()
        };
        let code = unsafe { (f.domains)(device, swap, &mut properties, &mut counter) };
        if !matches!(code, VK_SUCCESS | VK_INCOMPLETE) {
            check(code, "vkGetSwapchainTimeDomainPropertiesEXT")?;
        }
        let n = (properties.timeDomainCount as usize).min(domains.len());
        self.domain = choose_domain(&domains[..n], &ids[..n]);
        self.domains_counter = Some(counter);
        Ok(())
    }
    fn refresh_properties(
        &mut self,
        f: ExtTimingFns,
        device: VkDevice,
        swap: VkSwapchainKHR,
    ) -> Result<()> {
        let mut counter = 0;
        let mut props = VkSwapchainTimingPropertiesEXT::new();
        let code = unsafe { (f.properties)(device, swap, &mut props, &mut counter) };
        if code == VK_NOT_READY {
            return Ok(());
        }
        check(code, "vkGetSwapchainTimingPropertiesEXT")?;
        self.status.refresh_duration_ns = props.refreshDuration;
        self.status.refresh_interval_ns = props.refreshInterval;
        self.properties_counter = Some(counter);
        Ok(())
    }
    /// Explicit driver call outside the draw path. Calibrate only an
    /// advertised swapchain/stage-local clock, whose units are specified as
    /// nanoseconds. The host side uses the native audio/input clock.
    pub(crate) fn calibrate(
        &self,
        device: &Device,
        swap: VkSwapchainKHR,
        generation: u64,
        clock: HostClock,
        stage: DisplayStage,
    ) -> Result<CalibrationOutcome> {
        use CalibrationOutcome::{Ready, Unavailable};
        if !self.status.collecting || swap == 0 {
            return Ok(Unavailable("display timing not collecting"));
        }
        let TimingDispatch::Ext(f) = device.timing else {
            return Ok(Unavailable("modern timing extension not enabled"));
        };
        let Some(calibrated) = f.calibrated else {
            return Ok(Unavailable(
                "calibration entrypoint/capabilities unavailable",
            ));
        };
        let Some(domain) = self.domain else {
            return Ok(Unavailable("presentation time domain unavailable"));
        };
        if self.status.supported_stages & stage.raw() == 0 {
            return Ok(Unavailable("presentation stage unsupported"));
        }
        if f.calibration_domains & calibration_domain_bit(clock.domain()) == 0 {
            return Ok(Unavailable("native host clock is not calibratable"));
        }
        if !matches!(
            domain.raw,
            VK_TIME_DOMAIN_PRESENT_STAGE_LOCAL_EXT | VK_TIME_DOMAIN_SWAPCHAIN_LOCAL_EXT
        ) {
            return Ok(Unavailable(
                "selected display domain is not a verified local nanosecond clock",
            ));
        }
        if f.calibration_domains & calibration_domain_bit(domain.raw) == 0 {
            return Ok(Unavailable("selected display domain is not calibratable"));
        }
        let local = VkSwapchainCalibratedTimestampInfoEXT {
            swapchain: swap,
            presentStage: if domain.raw == VK_TIME_DOMAIN_PRESENT_STAGE_LOCAL_EXT {
                stage.raw()
            } else {
                0
            },
            timeDomainId: domain.id,
            ..VkSwapchainCalibratedTimestampInfoEXT::new()
        };
        let query = [
            VkCalibratedTimestampInfoKHR {
                timeDomain: clock.domain(),
                ..VkCalibratedTimestampInfoKHR::new()
            },
            VkCalibratedTimestampInfoKHR {
                timeDomain: domain.raw,
                pNext: (&local as *const VkSwapchainCalibratedTimestampInfoEXT).cast(),
                ..VkCalibratedTimestampInfoKHR::new()
            },
        ];
        let Some(before) = clock.now_ns() else {
            return Ok(Unavailable("native host read failed"));
        };
        let mut timestamps = [0u64; 2];
        let mut deviation = 0;
        check(
            unsafe {
                calibrated(
                    device.raw,
                    2,
                    query.as_ptr(),
                    timestamps.as_mut_ptr(),
                    &mut deviation,
                )
            },
            "vkGetCalibratedTimestampsKHR",
        )?;
        let Some(after) = clock.now_ns() else {
            return Ok(Unavailable("native host read failed"));
        };
        let Some(host_ns) = clock.convert(timestamps[0]) else {
            return Ok(Unavailable("invalid native host timestamp units"));
        };
        if timestamps[1] == 0 || host_ns == 0 || deviation == 0 {
            return Ok(Unavailable(
                "driver returned an absent calibration timestamp",
            ));
        }
        // The native host sample must be compatible with the surrounding
        // native host reads; this detects a mismatched epoch or tick unit.
        if after < before
            || host_ns < before.saturating_sub(deviation)
            || host_ns > after.saturating_add(deviation)
        {
            return Ok(Unavailable(
                "calibrated host timestamp failed native-clock sanity check",
            ));
        }
        Ok(Ready(DisplayClockCalibration {
            swapchain_generation: generation,
            domain: TimeDomain::from_vk(domain.raw),
            domain_id: domain.id,
            stage,
            display_ns: timestamps[1],
            host_ns,
            max_deviation_ns: deviation,
            host_resolution_ns: clock.resolution_ns(),
            sampled_at_host_ns: after,
        }))
    }
    pub(crate) fn status(&self) -> FeedbackStatus {
        self.status
    }

    /// Do not wait or poll for feedback inside presentation. A full diagnostic
    /// results queue suppresses another *measurement*, never another frame.
    #[inline]
    pub(crate) fn present(
        &mut self,
        device: &Device,
        info: &VkPresentInfoKHR,
        id: u64,
    ) -> VkResult {
        let f = device.f.vkQueuePresentKHR;
        let queue = device.present_queue;
        if !self.status.collecting {
            return unsafe { f(queue, info) };
        }
        match self.status.backend {
            FeedbackBackend::Unavailable => unsafe { f(queue, info) },
            FeedbackBackend::PresentTimingExt => {
                let stages = feedback_mask(
                    self.status.supported_stages,
                    self.status.unreported,
                    self.domain.is_some(),
                );
                let target = self.status.relative_duration_ns;
                let Some(domain) = self.domain.filter(|_| stages != 0 || target != 0) else {
                    self.status.skipped += 1;
                    self.status.schedule_skipped += u64::from(target != 0);
                    return unsafe { f(queue, info) };
                };
                let timing = VkPresentTimingInfoEXT {
                    flags: if target != 0 {
                        VK_PRESENT_TIMING_INFO_PRESENT_AT_RELATIVE_TIME_BIT_EXT
                    } else {
                        0
                    },
                    targetTime: target,
                    timeDomainId: domain.id,
                    presentStageQueries: stages,
                    targetTimeDomainPresentStage: if target != 0
                        && domain.raw == VK_TIME_DOMAIN_PRESENT_STAGE_LOCAL_EXT
                    {
                        highest_stage(self.status.supported_stages)
                    } else {
                        0
                    },
                    ..VkPresentTimingInfoEXT::new()
                };
                let timing_info = VkPresentTimingsInfoEXT {
                    swapchainCount: 1,
                    pTimingInfos: &timing,
                    ..VkPresentTimingsInfoEXT::new()
                };
                let id_info = VkPresentId2KHR {
                    pNext: (&timing_info as *const VkPresentTimingsInfoEXT).cast(),
                    swapchainCount: 1,
                    pPresentIds: &id,
                    ..VkPresentId2KHR::new()
                };
                let present = VkPresentInfoKHR {
                    pNext: (&id_info as *const VkPresentId2KHR).cast(),
                    ..*info
                };
                let result = unsafe { f(queue, &present) };
                if matches!(result, VK_SUCCESS | VK_SUBOPTIMAL_KHR) {
                    if stages != 0 {
                        self.status.requested += 1;
                        self.status.unreported += 1;
                    } else {
                        self.status.skipped += 1;
                    }
                    self.status.scheduled += u64::from(target != 0);
                    self.latest_id = id;
                }
                result
            }
            FeedbackBackend::DisplayTimingGoogle => {
                let time = VkPresentTimeGOOGLE {
                    presentID: id as u32,
                    desiredPresentTime: 0,
                };
                let timings = VkPresentTimesInfoGOOGLE {
                    swapchainCount: 1,
                    pTimes: &time,
                    ..VkPresentTimesInfoGOOGLE::new()
                };
                let present = VkPresentInfoKHR {
                    pNext: (&timings as *const VkPresentTimesInfoGOOGLE).cast(),
                    ..*info
                };
                let result = unsafe { f(queue, &present) };
                if matches!(result, VK_SUCCESS | VK_SUBOPTIMAL_KHR) {
                    self.latest_id = id;
                    self.status.requested += 1;
                    self.status.unreported += 1;
                }
                result
            }
        }
    }
    pub(crate) fn poll(
        &mut self,
        device: &Device,
        swap: VkSwapchainKHR,
        output: &mut [PresentationFeedback],
    ) -> Result<usize> {
        let n = output.len().min(QUERY_BATCH);
        if n == 0 || swap == 0 || !self.status.collecting {
            return Ok(0);
        }
        match (self.status.backend, device.timing) {
            (FeedbackBackend::PresentTimingExt, TimingDispatch::Ext(f)) => {
                self.poll_ext(f, device.raw, swap, &mut output[..n])
            }
            (FeedbackBackend::DisplayTimingGoogle, TimingDispatch::Google(f)) => {
                let mut count = n as u32;
                let mut raw = [VkPastPresentationTimingGOOGLE::default(); QUERY_BATCH];
                let result = unsafe { (f.past)(device.raw, swap, &mut count, raw.as_mut_ptr()) };
                if !matches!(result, VK_SUCCESS | VK_INCOMPLETE) {
                    check(result, "vkGetPastPresentationTimingGOOGLE")?;
                }
                let count = (count as usize).min(n);
                for (dst, src) in output.iter_mut().zip(&raw[..count]) {
                    *dst = PresentationFeedback {
                        id: expand_id(src.presentID, self.latest_id),
                        domain: TimeDomain::GoogleMonotonic,
                        target_ns: src.desiredPresentTime,
                        google_actual_ns: src.actualPresentTime,
                        ..PresentationFeedback::default()
                    };
                }
                self.status.received += count as u64;
                self.status.unreported = self.status.unreported.saturating_sub(count as u64);
                Ok(count)
            }
            _ => Ok(0),
        }
    }
    fn poll_ext(
        &mut self,
        f: ExtTimingFns,
        device: VkDevice,
        swap: VkSwapchainKHR,
        output: &mut [PresentationFeedback],
    ) -> Result<usize> {
        if self.domain.is_none() {
            self.refresh_domains(f, device, swap)?;
        }
        if self.status.unreported == 0 {
            if self.properties_counter.is_none() {
                self.refresh_properties(f, device, swap)?;
            }
            return Ok(0);
        }
        let mut stages = [[VkPresentStageTimeEXT::default(); STAGES]; QUERY_BATCH];
        let mut records = [VkPastPresentationTimingEXT::new(); QUERY_BATCH];
        for (record, stage) in records.iter_mut().zip(stages.iter_mut()).take(output.len()) {
            record.presentStageCount = STAGES as u32;
            record.pPresentStages = stage.as_mut_ptr();
        }
        let query = VkPastPresentationTimingInfoEXT {
            swapchain: swap,
            ..VkPastPresentationTimingInfoEXT::new()
        };
        let mut props = VkPastPresentationTimingPropertiesEXT {
            presentationTimingCount: output.len() as u32,
            pPresentationTimings: records.as_mut_ptr(),
            ..VkPastPresentationTimingPropertiesEXT::new()
        };
        let result = unsafe { (f.past)(device, &query, &mut props) };
        if !matches!(result, VK_SUCCESS | VK_INCOMPLETE) {
            check(result, "vkGetPastPresentationTimingEXT")?;
        }
        let count = (props.presentationTimingCount as usize).min(output.len());
        let mut complete = 0;
        for (record, stage) in records.iter().zip(&stages).take(count) {
            if record.reportComplete == 0 {
                continue;
            }
            let mut feedback = PresentationFeedback {
                id: record.presentId,
                domain: TimeDomain::from_vk(record.timeDomain),
                domain_id: record.timeDomainId,
                target_ns: record.targetTime,
                ..PresentationFeedback::default()
            };
            for stamp in stage
                .iter()
                .take((record.presentStageCount as usize).min(STAGES))
            {
                match stamp.stage {
                    VK_PRESENT_STAGE_QUEUE_OPERATIONS_END_BIT_EXT => {
                        feedback.queue_end_ns = stamp.time
                    }
                    VK_PRESENT_STAGE_REQUEST_DEQUEUED_BIT_EXT => {
                        feedback.request_dequeued_ns = stamp.time
                    }
                    VK_PRESENT_STAGE_IMAGE_FIRST_PIXEL_OUT_BIT_EXT => {
                        feedback.first_pixel_out_ns = stamp.time
                    }
                    VK_PRESENT_STAGE_IMAGE_FIRST_PIXEL_VISIBLE_BIT_EXT => {
                        feedback.first_pixel_visible_ns = stamp.time
                    }
                    _ => {}
                }
            }
            output[complete] = feedback;
            complete += 1;
        }
        self.status.received += complete as u64;
        self.status.unreported = self.status.unreported.saturating_sub(complete as u64);
        if self.domains_counter != Some(props.timeDomainsCounter) {
            self.refresh_domains(f, device, swap)?;
        }
        if self.properties_counter != Some(props.timingPropertiesCounter) {
            self.refresh_properties(f, device, swap)?;
        }
        Ok(complete)
    }
}
fn highest_stage(stages: u32) -> u32 {
    if stages == 0 {
        0
    } else {
        1 << (31 - stages.leading_zeros())
    }
}
fn expand_id(id: u32, latest: u64) -> u64 {
    let base = (latest & !u64::from(u32::MAX)) | u64::from(id);
    if base > latest {
        base.wrapping_sub(1u64 << 32)
    } else {
        base
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feedback_capacity_never_blocks_present() {
        assert_eq!(feedback_mask(5, 127, true), 5);
        assert_eq!(feedback_mask(5, 128, true), 0);
        assert_eq!(feedback_mask(5, 0, false), 0);
    }
    #[test]
    fn clock_selection_and_legacy_wrap() {
        let d = choose_domain(
            &[
                VK_TIME_DOMAIN_PRESENT_STAGE_LOCAL_EXT,
                VK_TIME_DOMAIN_QUERY_PERFORMANCE_COUNTER_KHR,
            ],
            &[17, 31],
        )
        .unwrap();
        assert_eq!(d.id, 31);
        assert_ne!(d.raw, VK_TIME_DOMAIN_PRESENT_STAGE_LOCAL_EXT);
        assert!(!TimeDomain::PresentStageLocal.shared_stage_clock());
        assert_eq!(expand_id(u32::MAX, (1u64 << 32) + 3), u64::from(u32::MAX));
        assert_eq!(expand_id(2, (1u64 << 32) + 3), (1u64 << 32) + 2);
        assert_eq!(highest_stage(5), 4);
    }
}
