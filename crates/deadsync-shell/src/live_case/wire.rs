use deadlib_serialize::{
    json::{Encode, Writer},
    json_decode_struct, json_field,
};
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct ExpectedRuntime {
    pub renderer: String,
    pub vsync: bool,
    pub max_fps: u16,
    pub present_mode: String,
    /// Optional queue wait override for an uncapped Vulkan performance case.
    pub vulkan_wait_after_present: Option<bool>,
    pub display_mode: String,
    pub display_monitor: usize,
    pub display_name: String,
    pub display_width: u32,
    pub display_height: u32,
    pub display_refresh_millihertz: u32,
    pub audio_device_index: Option<u16>,
    pub audio_output_mode: String,
    pub audio_sample_rate_hz: Option<u32>,
    pub audio_backend: String,
    pub audio_fallback_from_native: bool,
}

json_decode_struct!(deny_unknown impl<'de> ExpectedRuntime, "ExpectedRuntime", {
    renderer: required => "renderer",
    vsync: required => "vsync",
    max_fps: required => "max_fps",
    present_mode: required => "present_mode",
    vulkan_wait_after_present: optional => "vulkan_wait_after_present",
    display_mode: required => "display_mode",
    display_monitor: required => "display_monitor",
    display_name: required => "display_name",
    display_width: required => "display_width",
    display_height: required => "display_height",
    display_refresh_millihertz: required => "display_refresh_millihertz",
    audio_device_index: optional => "audio_device_index",
    audio_output_mode: required => "audio_output_mode",
    audio_sample_rate_hz: optional => "audio_sample_rate_hz",
    audio_backend: required => "audio_backend",
    audio_fallback_from_native: required => "audio_fallback_from_native",
});

impl Encode for ExpectedRuntime {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("renderer"), &self.renderer);
            object.field_name(json_field!("vsync"), &self.vsync);
            object.field_name(json_field!("max_fps"), &self.max_fps);
            object.field_name(json_field!("present_mode"), &self.present_mode);
            if let Some(wait) = self.vulkan_wait_after_present {
                object.field_name(json_field!("vulkan_wait_after_present"), &wait);
            }
            object.field_name(json_field!("display_mode"), &self.display_mode);
            object.field_name(json_field!("display_monitor"), &self.display_monitor);
            object.field_name(json_field!("display_name"), &self.display_name);
            object.field_name(json_field!("display_width"), &self.display_width);
            object.field_name(json_field!("display_height"), &self.display_height);
            object.field_name(
                json_field!("display_refresh_millihertz"),
                &self.display_refresh_millihertz,
            );
            object.field_name(json_field!("audio_device_index"), &self.audio_device_index);
            object.field_name(json_field!("audio_output_mode"), &self.audio_output_mode);
            object.field_name(
                json_field!("audio_sample_rate_hz"),
                &self.audio_sample_rate_hz,
            );
            object.field_name(json_field!("audio_backend"), &self.audio_backend);
            object.field_name(
                json_field!("audio_fallback_from_native"),
                &self.audio_fallback_from_native,
            );
        });
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Manifest {
    pub(crate) schema: u32,
    pub(crate) name: String,
    pub(crate) data_dir: PathBuf,
    pub(crate) artifact_dir: PathBuf,
    pub(crate) config_sha256: String,
    pub(crate) simfile: PathBuf,
    pub(crate) simfile_sha256: String,
    pub(crate) music_sha256: String,
    pub(crate) play_style: String,
    pub(crate) player_side: String,
    pub(crate) joined: [bool; 2],
    pub(crate) chart_difficulties: [String; 2],
    pub(crate) chart_hashes: [String; 2],
    pub(crate) music_rate: f32,
    pub(crate) autoplay: bool,
    pub(crate) warmup_frames: u32,
    pub(crate) measured_frames: u32,
    pub(crate) expected_runtime: ExpectedRuntime,
}

json_decode_struct!(deny_unknown impl<'de> Manifest, "Manifest", {
    schema: required => "schema",
    name: required => "name",
    data_dir: required => "data_dir",
    artifact_dir: required => "artifact_dir",
    config_sha256: required => "config_sha256",
    simfile: required => "simfile",
    simfile_sha256: required => "simfile_sha256",
    music_sha256: required => "music_sha256",
    play_style: required => "play_style",
    player_side: required => "player_side",
    joined: required => "joined",
    chart_difficulties: required => "chart_difficulties",
    chart_hashes: required => "chart_hashes",
    music_rate: required => "music_rate",
    autoplay: required => "autoplay",
    warmup_frames: required => "warmup_frames",
    measured_frames: required => "measured_frames",
    expected_runtime: required => "expected_runtime",
});
