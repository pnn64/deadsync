use crate::frame_pacing_trace::GameplayPacingReport;
use crate::live_case::ExpectedRuntime;
use deadlib_serialize::{
    json::{Encode, Writer},
    json_field,
};

pub(crate) struct ResolvedCase {
    pub(crate) simfile: String,
    pub(crate) simfile_sha256: String,
    pub(crate) music: String,
    pub(crate) music_sha256: String,
    pub(crate) chart_hashes: [String; 2],
    pub(crate) chart_difficulties: [String; 2],
}

impl Encode for ResolvedCase {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("simfile"), &self.simfile);
            object.field_name(json_field!("simfile_sha256"), &self.simfile_sha256);
            object.field_name(json_field!("music"), &self.music);
            object.field_name(json_field!("music_sha256"), &self.music_sha256);
            object.field_name(json_field!("chart_hashes"), &self.chart_hashes);
            object.field_name(json_field!("chart_difficulties"), &self.chart_difficulties);
        });
    }
}

pub(crate) struct RuntimeDisplay {
    pub(crate) name: String,
    pub(crate) window_width: u32,
    pub(crate) window_height: u32,
    pub(crate) monitor_width: u32,
    pub(crate) monitor_height: u32,
    pub(crate) monitor_x: i32,
    pub(crate) monitor_y: i32,
    pub(crate) scale_factor: f64,
    pub(crate) refresh_millihertz: u32,
}

impl Encode for RuntimeDisplay {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("name"), &self.name);
            object.field_name(json_field!("window_width"), &self.window_width);
            object.field_name(json_field!("window_height"), &self.window_height);
            object.field_name(json_field!("monitor_width"), &self.monitor_width);
            object.field_name(json_field!("monitor_height"), &self.monitor_height);
            object.field_name(json_field!("monitor_x"), &self.monitor_x);
            object.field_name(json_field!("monitor_y"), &self.monitor_y);
            object.field_name(json_field!("scale_factor"), &self.scale_factor);
            object.field_name(json_field!("refresh_millihertz"), &self.refresh_millihertz);
        });
    }
}

pub(crate) struct ArtifactBuild<'a> {
    pub(crate) version: &'a str,
    pub(crate) hash: &'a str,
    pub(crate) stamp: &'a str,
    pub(crate) executable: String,
    pub(crate) executable_sha256: String,
    pub(crate) os: &'a str,
    pub(crate) arch: &'a str,
}

impl Encode for ArtifactBuild<'_> {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("version"), &self.version);
            object.field_name(json_field!("hash"), &self.hash);
            object.field_name(json_field!("stamp"), &self.stamp);
            object.field_name(json_field!("executable"), &self.executable);
            object.field_name(json_field!("executable_sha256"), &self.executable_sha256);
            object.field_name(json_field!("os"), &self.os);
            object.field_name(json_field!("arch"), &self.arch);
        });
    }
}

pub(crate) struct AudioDevice {
    pub(crate) index: usize,
    pub(crate) name: String,
    pub(crate) is_default: bool,
    pub(crate) sample_rates_hz: Vec<u32>,
}

impl Encode for AudioDevice {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("index"), &self.index);
            object.field_name(json_field!("name"), &self.name);
            object.field_name(json_field!("is_default"), &self.is_default);
            object.field_name(json_field!("sample_rates_hz"), &self.sample_rates_hz);
        });
    }
}

pub(crate) struct LiveCaseArtifact<'a> {
    pub(crate) schema: u32,
    pub(crate) case_name: &'a str,
    pub(crate) manifest: String,
    pub(crate) manifest_sha256: &'a str,
    pub(crate) data_dir: String,
    pub(crate) config: String,
    pub(crate) config_sha256: String,
    pub(crate) expected_runtime: &'a ExpectedRuntime,
    pub(crate) display: &'a RuntimeDisplay,
    pub(crate) audio_devices: Vec<AudioDevice>,
    pub(crate) build: ArtifactBuild<'a>,
    pub(crate) play_style: String,
    pub(crate) player_side: String,
    pub(crate) joined: [bool; 2],
    pub(crate) music_rate: f32,
    pub(crate) autoplay: bool,
    pub(crate) warmup_frames: u32,
    pub(crate) measured_frames: u32,
    pub(crate) resolved: &'a ResolvedCase,
    pub(crate) pacing: GameplayPacingReport,
}

impl Encode for LiveCaseArtifact<'_> {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("schema"), &self.schema);
            object.field_name(json_field!("case_name"), &self.case_name);
            object.field_name(json_field!("manifest"), &self.manifest);
            object.field_name(json_field!("manifest_sha256"), &self.manifest_sha256);
            object.field_name(json_field!("data_dir"), &self.data_dir);
            object.field_name(json_field!("config"), &self.config);
            object.field_name(json_field!("config_sha256"), &self.config_sha256);
            object.field_name(json_field!("expected_runtime"), &self.expected_runtime);
            object.field_name(json_field!("display"), &self.display);
            object.field_name(json_field!("audio_devices"), &self.audio_devices);
            object.field_name(json_field!("build"), &self.build);
            object.field_name(json_field!("play_style"), &self.play_style);
            object.field_name(json_field!("player_side"), &self.player_side);
            object.field_name(json_field!("joined"), &self.joined);
            object.field_name(json_field!("music_rate"), &self.music_rate);
            object.field_name(json_field!("autoplay"), &self.autoplay);
            object.field_name(json_field!("warmup_frames"), &self.warmup_frames);
            object.field_name(json_field!("measured_frames"), &self.measured_frames);
            object.field_name(json_field!("resolved"), &self.resolved);
            object.field_name(json_field!("pacing"), &self.pacing);
        });
    }
}
