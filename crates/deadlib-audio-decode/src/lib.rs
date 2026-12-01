//! Audio codecs, packet seeking, channel mapping, and resampling primitives.

pub mod flac;
pub mod mp3;
mod ogg;
pub mod ogg_vorbis;
pub mod opus;
#[cfg(target_arch = "x86_64")]
mod pcm;
mod probe_context;
pub mod resample;
pub mod wav;

pub use probe_context::init_probe_log_scope;
use std::path::Path;

/// Source timeline choices applied consistently to decoding, duration and seeks.
/// Frame positions count emitted PCM frames, including any requested silence.
/// Defaults trim MP3 delay/padding and omit metadata silence. Other formats
/// retain their existing decoding behavior.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DecodeOptions {
    /// Remove MP3 encoder delay and trailing padding when metadata provides them.
    pub mp3_gapless: bool,
    /// Emit one silent MPEG frame for an MP3 `Info` metadata header. `Xing`
    /// headers are always omitted. This is independent of gapless trimming.
    pub mp3_info_silence: bool,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self {
            mp3_gapless: true,
            mp3_info_silence: false,
        }
    }
}

pub struct OpenFile {
    pub reader: Reader,
    pub channels: usize,
    pub sample_rate_hz: u32,
    pub frames_total_hint: Option<u64>,
}

pub enum Reader {
    Flac(flac::Reader),
    Mp3(mp3::Reader),
    Ogg(ogg_vorbis::Reader),
    Opus(opus::Reader),
    Wav(wav::Reader),
}

impl Reader {
    /// Attempt a whole-file load using an exact split at the original rate.
    pub fn try_load_parallel(&self, options: DecodeOptions) -> Option<std::sync::Arc<[i16]>> {
        match self {
            Self::Mp3(reader) => reader.try_load_parallel(options),
            Self::Ogg(reader) => reader.try_load_parallel(),
            _ => None,
        }
    }

    pub fn read_dec_packet_into(
        &mut self,
        out: &mut Vec<i16>,
    ) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
        match self {
            Self::Flac(reader) => reader.read_dec_packet_into(out),
            Self::Mp3(reader) => reader.read_dec_packet_into(out),
            Self::Ogg(reader) => reader.read_dec_packet_into(out),
            Self::Opus(reader) => reader.read_dec_packet_into(out),
            Self::Wav(reader) => reader.read_dec_packet_into(out),
        }
    }

    /// Decode music playback PCM and return the packet's retained source frame.
    /// `None` means EOF and clears `out`. Across damaged Vorbis pages, playback
    /// skips the unavailable overlap and resumes only at a verified source time;
    /// an ambiguously timed terminal tail is declined. No silence is inserted.
    /// Other formats retain their ordinary packet and cursor behavior.
    ///
    /// Use one read method consistently between opens or successful seeks.
    /// After a returned packet, `current_frame` is its source end; ordinary
    /// `read_dec_packet_into` continues to count emitted PCM after recovery.
    /// At EOF, a forward `current_frame` jump reports a declined terminal tail.
    pub fn read_playback_packet_into(
        &mut self,
        out: &mut Vec<i16>,
    ) -> Result<Option<u64>, Box<dyn std::error::Error + Send + Sync>> {
        if let Self::Ogg(reader) = self {
            reader.read_playback_packet_into(out)
        } else {
            let start = self.current_frame();
            self.read_dec_packet_into(out)
                .map(|read| read.then_some(start))
        }
    }

    /// Seek to a position measured in decoded source frames.
    ///
    /// Opus can reset its predictive state and decode earlier packets as preroll.
    /// Its PCM can differ from uninterrupted decoding at the same frame.
    pub fn seek_frame(
        &mut self,
        frame: u64,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        match self {
            Self::Flac(reader) => reader.seek_frame(frame),
            Self::Mp3(reader) => reader.seek_frame(frame),
            Self::Ogg(reader) => reader.seek_frame(frame),
            Self::Opus(reader) => reader.seek_frame(frame),
            Self::Wav(reader) => reader.seek_frame(frame),
        }
    }

    /// Seek before an audible target to retain up to `preroll` overlap frames.
    /// Vorbis recovery validates the audible target as well as the earlier
    /// starting position. Query `current_frame` after success for a forward clamp.
    /// See [`Self::seek_frame`] for Opus PCM behavior after seeking.
    pub fn seek_frame_with_preroll(
        &mut self,
        target: u64,
        preroll: u64,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        match self {
            Self::Ogg(reader) => reader.seek_frame_with_preroll(target, preroll),
            _ => self.seek_frame(target.saturating_sub(preroll)),
        }
    }

    #[must_use]
    pub const fn current_frame(&self) -> u64 {
        match self {
            Self::Flac(reader) => reader.current_frame(),
            Self::Mp3(reader) => reader.current_frame(),
            Self::Ogg(reader) => reader.current_frame(),
            Self::Opus(reader) => reader.current_frame(),
            Self::Wav(reader) => reader.current_frame(),
        }
    }
}

#[inline(always)]
pub fn open_file(
    path: &Path,
    options: DecodeOptions,
) -> Result<OpenFile, Box<dyn std::error::Error + Send + Sync>> {
    if flac::path_is_flac(path) {
        let opened = flac::open_file(path)?;
        return Ok(OpenFile {
            reader: Reader::Flac(opened.reader),
            channels: opened.channels,
            sample_rate_hz: opened.sample_rate_hz,
            frames_total_hint: opened.frames_total_hint,
        });
    }
    if mp3::path_is_mp3(path) {
        let opened = mp3::open_file(path, options)?;
        return Ok(OpenFile {
            reader: Reader::Mp3(opened.reader),
            channels: opened.channels,
            sample_rate_hz: opened.sample_rate_hz,
            frames_total_hint: opened.frames_total_hint,
        });
    }
    if wav::path_is_wav(path) {
        let opened = wav::open_file(path)?;
        return Ok(OpenFile {
            reader: Reader::Wav(opened.reader),
            channels: opened.channels,
            sample_rate_hz: opened.sample_rate_hz,
            frames_total_hint: opened.frames_total_hint,
        });
    }
    if opus::path_is_opus(path) {
        let opened = opus::open_file(path)?;
        return Ok(OpenFile {
            reader: Reader::Opus(opened.reader),
            channels: opened.channels,
            sample_rate_hz: opened.sample_rate_hz,
            frames_total_hint: opened.frames_total_hint,
        });
    }
    if ogg::path_is_ogg(path) {
        let (codec, file) = ogg::probe(std::fs::File::open(path)?)?;
        match codec {
            Some(ogg::Codec::Flac) => {
                if let Ok(opened) = flac::open_file_from(path, file) {
                    return Ok(OpenFile {
                        reader: Reader::Flac(opened.reader),
                        channels: opened.channels,
                        sample_rate_hz: opened.sample_rate_hz,
                        frames_total_hint: opened.frames_total_hint,
                    });
                }
            }
            Some(ogg::Codec::Opus) => {
                if let Ok(opened) = opus::open_file_from(path, file) {
                    return Ok(OpenFile {
                        reader: Reader::Opus(opened.reader),
                        channels: opened.channels,
                        sample_rate_hz: opened.sample_rate_hz,
                        frames_total_hint: opened.frames_total_hint,
                    });
                }
            }
            Some(ogg::Codec::Vorbis) => {
                let opened = ogg_vorbis::open_file_from(path, file)?;
                return Ok(OpenFile {
                    reader: Reader::Ogg(opened.reader),
                    channels: opened.channels,
                    sample_rate_hz: opened.sample_rate_hz,
                    frames_total_hint: opened.frames_total_hint,
                });
            }
            None => {
                drop(file);
                if let Ok(opened) = opus::open_file(path) {
                    return Ok(OpenFile {
                        reader: Reader::Opus(opened.reader),
                        channels: opened.channels,
                        sample_rate_hz: opened.sample_rate_hz,
                        frames_total_hint: opened.frames_total_hint,
                    });
                }
            }
        }
        // A signature does not establish a playable track. Preserve Vorbis
        // recovery when an earlier foreign stream has an unusable codec header.
        let opened = ogg_vorbis::open_file(path)?;
        return Ok(OpenFile {
            reader: Reader::Ogg(opened.reader),
            channels: opened.channels,
            sample_rate_hz: opened.sample_rate_hz,
            frames_total_hint: opened.frames_total_hint,
        });
    }
    Err(format!("unsupported audio format for '{}'", path.display()).into())
}

#[inline(always)]
pub fn file_length_seconds(path: &Path, options: DecodeOptions) -> Result<f32, String> {
    if flac::path_is_flac(path) {
        return flac::file_length_seconds(path);
    }
    if mp3::path_is_mp3(path) {
        return mp3::file_length_seconds(path, options);
    }
    if wav::path_is_wav(path) {
        return wav::file_length_seconds(path);
    }
    if opus::path_is_opus(path) {
        return opus::file_length_seconds(path);
    }
    if ogg::path_is_ogg(path) {
        let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
        let (codec, file) = ogg::probe(file).map_err(|error| error.to_string())?;
        return match codec {
            Some(ogg::Codec::Flac) => flac::probe_file_length_seconds(path, file).or_else(|_| {
                let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
                ogg_vorbis::file_length_seconds(path, file)
            }),
            Some(ogg::Codec::Vorbis) => ogg_vorbis::file_length_seconds(path, file),
            Some(ogg::Codec::Opus) | None => match opus::probe_file_length_seconds(file) {
                Ok(seconds) => Ok(seconds),
                Err(file) => ogg_vorbis::file_length_seconds(path, file),
            },
        };
    }
    Err(format!("unsupported audio format for '{}'", path.display()))
}

#[inline(always)]
pub fn snap_start_forward_to_packet(path: &Path, start_sec: f64) -> Result<Option<f64>, String> {
    if ogg::path_is_ogg(path) {
        if !start_sec.is_finite() || start_sec <= 0.0 {
            return Ok(None);
        }
        let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
        let (codec, file) = ogg::probe(file).map_err(|error| error.to_string())?;
        // Follow the same playable track as opening. Otherwise an ignored
        // Vorbis stream after selected FLAC/Opus could supply its preview cut.
        match codec {
            Some(ogg::Codec::Flac) => {
                if flac::open_file_from(path, file).is_ok() {
                    return Ok(None);
                }
            }
            Some(ogg::Codec::Opus) => {
                if opus::open_file_from(path, file).is_ok() {
                    return Ok(None);
                }
            }
            Some(ogg::Codec::Vorbis) => {
                return ogg_vorbis::snap_start_forward_to_packet_from(path, start_sec, file);
            }
            None => {
                drop(file);
                if opus::open_file(path).is_ok() {
                    return Ok(None);
                }
            }
        }
        return ogg_vorbis::snap_start_forward_to_packet(path, start_sec);
    }
    Ok(None)
}
