use deadlib_serialize::{
    json::{Encode, ObjectWriter, Writer},
    json_field,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PhaseTail {
    pub(crate) p50: u32,
    pub(crate) p95: u32,
    pub(crate) p99: u32,
    pub(crate) worst: u32,
}

impl PhaseTail {
    fn write_fields<const PRETTY: bool>(&self, object: &mut ObjectWriter<'_, '_, PRETTY>) {
        object.field_name(json_field!("p50_us"), &self.p50);
        object.field_name(json_field!("p95_us"), &self.p95);
        object.field_name(json_field!("p99_us"), &self.p99);
        object.field_name(json_field!("worst_us"), &self.worst);
    }
}

impl Encode for PhaseTail {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| self.write_fields(object));
    }
}

#[derive(Debug)]
pub(crate) struct NamedPhaseTail {
    pub(crate) phase: &'static str,
    pub(crate) tail: PhaseTail,
}

impl Encode for NamedPhaseTail {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("phase"), &self.phase);
            self.tail.write_fields(object);
        });
    }
}

#[derive(Debug)]
pub(crate) struct StorageSlotReport {
    pub(crate) name: String,
    pub(crate) high_capacity: u32,
    pub(crate) growth_events: u32,
}

impl Encode for StorageSlotReport {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("name"), &self.name);
            object.field_name(json_field!("high_capacity"), &self.high_capacity);
            object.field_name(json_field!("growth_events"), &self.growth_events);
        });
    }
}

#[derive(Debug)]
pub(crate) struct GameplayPacingReport {
    pub(crate) frames: u32,
    pub(crate) chain_frames: u32,
    pub(crate) other_frames: u32,
    pub(crate) frame_avg_us: f64,
    pub(crate) frame_max_us: u32,
    pub(crate) redraw_late_avg_us: f64,
    pub(crate) redraw_late_max_us: u32,
    pub(crate) redraw_delivery_avg_us: f64,
    pub(crate) redraw_delivery_max_us: u32,
    pub(crate) redraw_delivery_over_1ms: u32,
    pub(crate) redraw_delivery_over_2ms: u32,
    pub(crate) draw_avg_us: f64,
    pub(crate) draw_max_us: u32,
    pub(crate) present_avg_us: f64,
    pub(crate) present_max_us: u32,
    pub(crate) present_over_1ms: u32,
    pub(crate) present_over_3ms: u32,
    pub(crate) present_deferred_frames: u32,
    pub(crate) sort_fallback_frames: u32,
    pub(crate) sprite_gather_frames: u32,
    pub(crate) sprites_gathered: u64,
    pub(crate) sprite_runs_before: u64,
    pub(crate) sprite_runs_after: u64,
    pub(crate) tail_capped_samples: u32,
    pub(crate) phase_tails: Vec<NamedPhaseTail>,
    pub(crate) total_growth_events: u32,
    pub(crate) storage: Vec<StorageSlotReport>,
    pub(crate) display_error_last_us: i32,
    pub(crate) display_error_abs_avg_us: f64,
    pub(crate) display_error_abs_max_us: u32,
    pub(crate) display_catching_up_frames: u32,
    pub(crate) present_mode: String,
    pub(crate) present_display_clock: String,
    pub(crate) present_host_clock: String,
    pub(crate) present_host_mapped_frames: u32,
    pub(crate) present_inflight_avg: f64,
    pub(crate) present_inflight_max: u8,
    pub(crate) present_image_wait_frames: u32,
    pub(crate) present_back_pressure_frames: u32,
    pub(crate) present_queue_idle_frames: u32,
    pub(crate) present_suboptimal_frames: u32,
    pub(crate) present_refresh_ns: u64,
    pub(crate) present_interval_avg_ns: f64,
    pub(crate) present_interval_max_ns: u64,
    pub(crate) present_margin_avg_ns: f64,
    pub(crate) present_margin_max_ns: u64,
    pub(crate) present_calibration_error_avg_ns: f64,
    pub(crate) present_calibration_error_max_ns: u64,
    pub(crate) audio_backend: String,
    pub(crate) audio_requested_output_mode: String,
    pub(crate) audio_fallback_from_native: bool,
    pub(crate) audio_clock: String,
    pub(crate) audio_timing_quality: String,
    pub(crate) audio_sample_rate_hz: u32,
    pub(crate) audio_device_period_ns: u64,
    pub(crate) audio_stream_latency_ns: u64,
    pub(crate) audio_buffer_frames: u32,
    pub(crate) audio_padding_frames: u32,
    pub(crate) audio_queued_frames: u32,
    pub(crate) audio_estimated_output_delay_ns: u64,
    pub(crate) audio_sanity_failures: u64,
    pub(crate) audio_clock_fallbacks: u64,
    pub(crate) audio_underruns: u64,
}

impl Encode for GameplayPacingReport {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("frames"), &self.frames);
            object.field_name(json_field!("chain_frames"), &self.chain_frames);
            object.field_name(json_field!("other_frames"), &self.other_frames);
            object.field_name(json_field!("frame_avg_us"), &self.frame_avg_us);
            object.field_name(json_field!("frame_max_us"), &self.frame_max_us);
            object.field_name(json_field!("redraw_late_avg_us"), &self.redraw_late_avg_us);
            object.field_name(json_field!("redraw_late_max_us"), &self.redraw_late_max_us);
            object.field_name(
                json_field!("redraw_delivery_avg_us"),
                &self.redraw_delivery_avg_us,
            );
            object.field_name(
                json_field!("redraw_delivery_max_us"),
                &self.redraw_delivery_max_us,
            );
            object.field_name(
                json_field!("redraw_delivery_over_1ms"),
                &self.redraw_delivery_over_1ms,
            );
            object.field_name(
                json_field!("redraw_delivery_over_2ms"),
                &self.redraw_delivery_over_2ms,
            );
            object.field_name(json_field!("draw_avg_us"), &self.draw_avg_us);
            object.field_name(json_field!("draw_max_us"), &self.draw_max_us);
            object.field_name(json_field!("present_avg_us"), &self.present_avg_us);
            object.field_name(json_field!("present_max_us"), &self.present_max_us);
            object.field_name(json_field!("present_over_1ms"), &self.present_over_1ms);
            object.field_name(json_field!("present_over_3ms"), &self.present_over_3ms);
            object.field_name(
                json_field!("present_deferred_frames"),
                &self.present_deferred_frames,
            );
            object.field_name(
                json_field!("sort_fallback_frames"),
                &self.sort_fallback_frames,
            );
            object.field_name(
                json_field!("sprite_gather_frames"),
                &self.sprite_gather_frames,
            );
            object.field_name(json_field!("sprites_gathered"), &self.sprites_gathered);
            object.field_name(json_field!("sprite_runs_before"), &self.sprite_runs_before);
            object.field_name(json_field!("sprite_runs_after"), &self.sprite_runs_after);
            object.field_name(
                json_field!("tail_capped_samples"),
                &self.tail_capped_samples,
            );
            object.field_name(json_field!("phase_tails"), &self.phase_tails);
            object.field_name(
                json_field!("total_growth_events"),
                &self.total_growth_events,
            );
            object.field_name(json_field!("storage"), &self.storage);
            object.field_name(
                json_field!("display_error_last_us"),
                &self.display_error_last_us,
            );
            object.field_name(
                json_field!("display_error_abs_avg_us"),
                &self.display_error_abs_avg_us,
            );
            object.field_name(
                json_field!("display_error_abs_max_us"),
                &self.display_error_abs_max_us,
            );
            object.field_name(
                json_field!("display_catching_up_frames"),
                &self.display_catching_up_frames,
            );
            object.field_name(json_field!("present_mode"), &self.present_mode);
            object.field_name(
                json_field!("present_display_clock"),
                &self.present_display_clock,
            );
            object.field_name(json_field!("present_host_clock"), &self.present_host_clock);
            object.field_name(
                json_field!("present_host_mapped_frames"),
                &self.present_host_mapped_frames,
            );
            object.field_name(
                json_field!("present_inflight_avg"),
                &self.present_inflight_avg,
            );
            object.field_name(
                json_field!("present_inflight_max"),
                &self.present_inflight_max,
            );
            object.field_name(
                json_field!("present_image_wait_frames"),
                &self.present_image_wait_frames,
            );
            object.field_name(
                json_field!("present_back_pressure_frames"),
                &self.present_back_pressure_frames,
            );
            object.field_name(
                json_field!("present_queue_idle_frames"),
                &self.present_queue_idle_frames,
            );
            object.field_name(
                json_field!("present_suboptimal_frames"),
                &self.present_suboptimal_frames,
            );
            object.field_name(json_field!("present_refresh_ns"), &self.present_refresh_ns);
            object.field_name(
                json_field!("present_interval_avg_ns"),
                &self.present_interval_avg_ns,
            );
            object.field_name(
                json_field!("present_interval_max_ns"),
                &self.present_interval_max_ns,
            );
            object.field_name(
                json_field!("present_margin_avg_ns"),
                &self.present_margin_avg_ns,
            );
            object.field_name(
                json_field!("present_margin_max_ns"),
                &self.present_margin_max_ns,
            );
            object.field_name(
                json_field!("present_calibration_error_avg_ns"),
                &self.present_calibration_error_avg_ns,
            );
            object.field_name(
                json_field!("present_calibration_error_max_ns"),
                &self.present_calibration_error_max_ns,
            );
            object.field_name(json_field!("audio_backend"), &self.audio_backend);
            object.field_name(
                json_field!("audio_requested_output_mode"),
                &self.audio_requested_output_mode,
            );
            object.field_name(
                json_field!("audio_fallback_from_native"),
                &self.audio_fallback_from_native,
            );
            object.field_name(json_field!("audio_clock"), &self.audio_clock);
            object.field_name(
                json_field!("audio_timing_quality"),
                &self.audio_timing_quality,
            );
            object.field_name(
                json_field!("audio_sample_rate_hz"),
                &self.audio_sample_rate_hz,
            );
            object.field_name(
                json_field!("audio_device_period_ns"),
                &self.audio_device_period_ns,
            );
            object.field_name(
                json_field!("audio_stream_latency_ns"),
                &self.audio_stream_latency_ns,
            );
            object.field_name(
                json_field!("audio_buffer_frames"),
                &self.audio_buffer_frames,
            );
            object.field_name(
                json_field!("audio_padding_frames"),
                &self.audio_padding_frames,
            );
            object.field_name(
                json_field!("audio_queued_frames"),
                &self.audio_queued_frames,
            );
            object.field_name(
                json_field!("audio_estimated_output_delay_ns"),
                &self.audio_estimated_output_delay_ns,
            );
            object.field_name(
                json_field!("audio_sanity_failures"),
                &self.audio_sanity_failures,
            );
            object.field_name(
                json_field!("audio_clock_fallbacks"),
                &self.audio_clock_fallbacks,
            );
            object.field_name(json_field!("audio_underruns"), &self.audio_underruns);
        });
    }
}
