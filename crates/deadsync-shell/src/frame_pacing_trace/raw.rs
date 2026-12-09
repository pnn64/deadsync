//! Uncapped, allocation-free-in-capture samples for explicit performance cases.
//! The periodic production trace keeps its existing bounded histograms.
use super::GameplayPacingPhases;
use deadlib_render_core::DrawStats;
use std::{io, io::Write, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FrameTiming {
    frame_us: u32,
    redraw_gap_us: u32,
    redraw_delivery_us: u32,
    maintenance_us: u32,
    actor_build_us: u32,
    compose_us: u32,
    asset_upload_us: u32,
    draw_us: u32,
    acquire_us: u32,
    submit_us: u32,
    present_us: u32,
    gpu_wait_us: u32,
    setup_us: u32,
    prepare_us: u32,
    upload_us: u32,
    record_us: u32,
    vertices: u32,
    submitted: u32,
    completed: u32,
    display_error_us: i32,
    present_interval_ns: u64,
    flags: u8,
    in_flight: u8,
}

impl FrameTiming {
    #[expect(
        clippy::too_many_arguments,
        reason = "capture the existing frame counters"
    )]
    pub(super) fn new(
        frame_us: u32,
        redraw_gap_us: u32,
        redraw_delivery_us: u32,
        phases: GameplayPacingPhases,
        draw_us: u32,
        draw: DrawStats,
        display_error_us: i32,
        display_catching_up: bool,
    ) -> Self {
        let present = draw.present_stats;
        Self {
            frame_us,
            redraw_gap_us,
            redraw_delivery_us,
            maintenance_us: phases.maintenance_us,
            actor_build_us: phases.actor_build_us,
            compose_us: phases.compose_us,
            asset_upload_us: phases.upload_us,
            draw_us,
            acquire_us: draw.acquire_us,
            submit_us: draw.submit_us,
            present_us: draw.present_us,
            gpu_wait_us: draw.gpu_wait_us,
            setup_us: draw.backend_setup_us,
            prepare_us: draw.backend_prepare_us,
            upload_us: draw.backend_upload_us,
            record_us: draw.backend_record_us,
            vertices: draw.vertices,
            submitted: present.submitted_present_id,
            completed: present.completed_present_id,
            display_error_us,
            present_interval_ns: present.actual_interval_ns,
            flags: u8::from(display_catching_up)
                | (u8::from(present.waited_for_image) << 1)
                | (u8::from(present.applied_back_pressure) << 2)
                | (u8::from(present.queue_idle_waited) << 3)
                | (u8::from(present.suboptimal) << 4)
                | (u8::from(draw.present_deferred) << 5),
            in_flight: present.in_flight_images,
        }
    }
}

pub(crate) fn write_frames(path: &Path, frames: &[FrameTiming]) -> io::Result<()> {
    let mut output = io::BufWriter::new(std::fs::File::create(path)?);
    writeln!(
        output,
        "frame,frame_us,redraw_gap_us,redraw_delivery_us,maintenance_us,actor_build_us,compose_us,asset_upload_us,draw_us,acquire_us,submit_us,present_us,gpu_wait_us,setup_us,prepare_us,upload_us,record_us,vertices,submitted,completed,display_error_us,present_interval_ns,flags,in_flight"
    )?;
    for (index, f) in frames.iter().enumerate() {
        writeln!(
            output,
            "{index},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            f.frame_us,
            f.redraw_gap_us,
            f.redraw_delivery_us,
            f.maintenance_us,
            f.actor_build_us,
            f.compose_us,
            f.asset_upload_us,
            f.draw_us,
            f.acquire_us,
            f.submit_us,
            f.present_us,
            f.gpu_wait_us,
            f.setup_us,
            f.prepare_us,
            f.upload_us,
            f.record_us,
            f.vertices,
            f.submitted,
            f.completed,
            f.display_error_us,
            f.present_interval_ns,
            f.flags,
            f.in_flight
        )?;
    }
    output.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_sample_preserves_large_intervals_and_present_flags() {
        let mut draw = DrawStats::default();
        draw.vertices = 128;
        draw.present_stats.submitted_present_id = 43;
        draw.present_stats.completed_present_id = 42;
        draw.present_stats.actual_interval_ns = 80_000_000;
        draw.present_stats.waited_for_image = true;
        draw.present_stats.suboptimal = true;
        draw.present_deferred = true;
        let frame = FrameTiming::new(
            81_001,
            100,
            80,
            GameplayPacingPhases::default(),
            500,
            draw,
            -2,
            true,
        );
        assert_eq!(frame.frame_us, 81_001);
        assert_eq!(frame.present_interval_ns, 80_000_000);
        assert_eq!(frame.flags, 0b110011);
        assert_eq!(frame.display_error_us, -2);
        assert_eq!(frame.vertices, 128);
        assert_eq!(frame.submitted, 43);
        assert_eq!(frame.completed, 42);
    }
}
