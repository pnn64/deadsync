//! Surface choices made by the original Vulkan-through-wgpu backend.
//! Keep the app preferences separate from Vulkan API enums so a native
//! Vulkan driver can consume the same policy without changing selection.
use crate::PresentModePolicy;

/// The reference requests the shallowest supported queue. This is not a
/// fixed image count: wgpu-core clamps it to the HAL's frame latency range.
pub const DESIRED_FRAME_LATENCY: u32 = 0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    AutoVsync,
    Fifo,
    FifoRelaxed,
    Mailbox,
    Immediate,
    AutoNoVsync,
}

#[inline(always)]
pub const fn preferred_modes(vsync: bool, policy: PresentModePolicy) -> [Mode; 3] {
    if vsync {
        [Mode::AutoVsync, Mode::Fifo, Mode::FifoRelaxed]
    } else if matches!(policy, PresentModePolicy::Immediate) {
        [Mode::Immediate, Mode::AutoNoVsync, Mode::Mailbox]
    } else {
        [Mode::Mailbox, Mode::AutoNoVsync, Mode::Immediate]
    }
}

#[inline]
pub fn choose_mode<T: Copy + PartialEq>(
    modes: &[T],
    vsync: bool,
    policy: PresentModePolicy,
    map: impl Fn(Mode) -> T,
) -> T {
    preferred_modes(vsync, policy)
        .into_iter()
        .map(map)
        .find(|p| modes.contains(p))
        .unwrap_or_else(|| modes[0])
}

#[inline]
pub fn choose_format<T: Copy + PartialEq>(
    formats: &[T],
    preferred: &[T],
    is_srgb: impl Fn(T) -> bool,
) -> T {
    for &pref in preferred {
        if formats.contains(&pref) {
            return pref;
        }
    }
    formats
        .iter()
        .copied()
        .find(|&f| !is_srgb(f))
        .unwrap_or_else(|| formats[0])
}

// The original Vulkan HAL and the independently owned native WSI use
// this same contract.
//
// wgpu-hal exposes the driver limits as maximum_frame_latency =
// (minImageCount-1)..=(maxImageCount-1); maxImageCount=0 means unlimited.
// wgpu-core clamps the requested latency; HAL adds one for minImageCount.
pub const fn native_min_image_count(min: u32, max: u32, desired: u32) -> u32 {
    let max = if max == 0 { u32::MAX } else { max };
    let minimum = min - 1;
    let maximum = max - 1;
    let latency = if desired < minimum {
        minimum
    } else if desired > maximum {
        maximum
    } else {
        desired
    };
    latency + 1
}

pub const fn native_desired_frame_latency(wayland_fullscreen: bool, resolved: Mode) -> u32 {
    if !wayland_fullscreen {
        return DESIRED_FRAME_LATENCY;
    }
    match resolved {
        // Wayland fullscreen direct scanout (DRM/KMS) holds one buffer on
        // scanout and one queued for the next page flip. Two images halve
        // Mailbox to half refresh rate and three still lock to 1x refresh;
        // four images leave two buffers to ping-pong without stalling acquire.
        Mode::Mailbox => 3,
        // Direct-scanout Immediate tearing needs a third buffer so acquire
        // does not stall waiting for the previous async flip to retire.
        Mode::Immediate => 2,
        Mode::AutoVsync | Mode::Fifo | Mode::FifoRelaxed | Mode::AutoNoVsync => {
            DESIRED_FRAME_LATENCY
        }
    }
}

pub const fn native_fifo_acquire_fence(windows: bool, resolved: Mode) -> bool {
    windows && matches!(resolved, Mode::Fifo | Mode::FifoRelaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn minimum_latency_matches_the_native_swapchain_count_contract() {
        for min in 1..=8 {
            for max in [0, min, min + 1, min + 3] {
                assert_eq!(native_min_image_count(min, max, DESIRED_FRAME_LATENCY), min);
                for request in [0, 1, 2, 3, 8, 32, u32::MAX] {
                    let max_count = if max == 0 { u32::MAX } else { max };
                    let expected = request.saturating_add(1).clamp(min, max_count);
                    assert_eq!(native_min_image_count(min, max, request), expected);
                }
            }
        }
    }
    #[test]
    fn only_windows_fifo_modes_have_acquisition_fences() {
        for mode in [
            Mode::Fifo,
            Mode::FifoRelaxed,
            Mode::Mailbox,
            Mode::Immediate,
        ] {
            assert_eq!(
                native_fifo_acquire_fence(true, mode),
                matches!(mode, Mode::Fifo | Mode::FifoRelaxed)
            );
            assert!(!native_fifo_acquire_fence(false, mode));
        }
    }
    #[test]
    fn wayland_fullscreen_latency_targets_only_uncapped_direct_scanout_modes() {
        for mode in [
            Mode::AutoVsync,
            Mode::Fifo,
            Mode::FifoRelaxed,
            Mode::Mailbox,
            Mode::Immediate,
            Mode::AutoNoVsync,
        ] {
            assert_eq!(
                native_desired_frame_latency(false, mode),
                DESIRED_FRAME_LATENCY
            );
        }
        assert_eq!(native_desired_frame_latency(true, Mode::Mailbox), 3);
        assert_eq!(native_desired_frame_latency(true, Mode::Immediate), 2);
        assert_eq!(
            native_desired_frame_latency(true, Mode::Fifo),
            DESIRED_FRAME_LATENCY
        );
        assert_eq!(
            native_desired_frame_latency(true, Mode::FifoRelaxed),
            DESIRED_FRAME_LATENCY
        );
        assert_eq!(
            native_min_image_count(2, 8, native_desired_frame_latency(true, Mode::Mailbox)),
            4
        );
        assert_eq!(
            native_min_image_count(2, 8, native_desired_frame_latency(true, Mode::Immediate)),
            3
        );
        assert_eq!(
            native_min_image_count(2, 8, native_desired_frame_latency(true, Mode::Fifo)),
            2
        );
        assert_eq!(
            native_min_image_count(2, 3, native_desired_frame_latency(true, Mode::Mailbox)),
            3
        );
    }
}
