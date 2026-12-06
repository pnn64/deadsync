use deadlib_serialize::{
    json::{self, Encode, Writer},
    json_decode_struct, json_field,
};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SourceStamp {
    pub(crate) path: PathBuf,
    pub(crate) len: u64,
    pub(crate) modified_ns: u64,
    pub(crate) sha256: [u8; 32],
}

json_decode_struct!(impl<'de> SourceStamp, "SourceStamp", {
    path: required => "path",
    len: required => "len",
    modified_ns: required => "modified_ns",
    sha256: required => "sha256",
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AnalysisOptions {
    pub(crate) revision: u32,
    pub(crate) fingerprint_ms: u64,
    pub(crate) window_ms: u64,
    pub(crate) step_ms: u64,
    pub(crate) magic_offset_ms: u64,
    pub(crate) kernel_target: u8,
    pub(crate) kernel_type: u8,
    pub(crate) full_spectrogram: bool,
    pub(crate) confidence_percent: u8,
}

json_decode_struct!(impl<'de> AnalysisOptions, "AnalysisOptions", {
    revision: required => "revision",
    fingerprint_ms: required => "fingerprint_ms",
    window_ms: required => "window_ms",
    step_ms: required => "step_ms",
    magic_offset_ms: required => "magic_offset_ms",
    kernel_target: required => "kernel_target",
    kernel_type: required => "kernel_type",
    full_spectrogram: required => "full_spectrogram",
    confidence_percent: required => "confidence_percent",
});

impl Encode for AnalysisOptions {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("revision"), &self.revision);
            object.field_name(json_field!("fingerprint_ms"), &self.fingerprint_ms);
            object.field_name(json_field!("window_ms"), &self.window_ms);
            object.field_name(json_field!("step_ms"), &self.step_ms);
            object.field_name(json_field!("magic_offset_ms"), &self.magic_offset_ms);
            object.field_name(json_field!("kernel_target"), &self.kernel_target);
            object.field_name(json_field!("kernel_type"), &self.kernel_type);
            object.field_name(json_field!("full_spectrogram"), &self.full_spectrogram);
            object.field_name(json_field!("confidence_percent"), &self.confidence_percent);
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CachedResult {
    pub(crate) bias_ms: f64,
    pub(crate) confidence: f64,
    pub(crate) applied: bool,
}

json_decode_struct!(impl<'de> CachedResult, "CachedResult", {
    bias_ms: required => "bias_ms",
    confidence: required => "confidence",
    applied: required => "applied",
});

impl Encode for CachedResult {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("bias_ms"), &self.bias_ms);
            object.field_name(json_field!("confidence"), &self.confidence);
            object.field_name(json_field!("applied"), &self.applied);
        });
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CachedPlot {
    pub(crate) freq_rows: usize,
    pub(crate) digest_rows: usize,
    pub(crate) cols: usize,
    pub(crate) post_rows: usize,
    pub(crate) freq_domain: Vec<f64>,
    pub(crate) beat_digest: Vec<f64>,
    pub(crate) post_kernel: Vec<f64>,
    pub(crate) times_ms: Vec<f64>,
    pub(crate) convolution: Vec<f64>,
    pub(crate) edge_discard: usize,
}

json_decode_struct!(impl<'de> CachedPlot, "CachedPlot", {
    freq_rows: default => "freq_rows",
    digest_rows: default => "digest_rows",
    cols: default => "cols",
    post_rows: default => "post_rows",
    freq_domain: default => "freq_domain",
    beat_digest: default => "beat_digest",
    post_kernel: default => "post_kernel",
    times_ms: required => "times_ms",
    convolution: required => "convolution",
    edge_discard: required => "edge_discard",
});

impl Encode for CachedPlot {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| {
            object.field_name(json_field!("freq_rows"), &self.freq_rows);
            object.field_name(json_field!("digest_rows"), &self.digest_rows);
            object.field_name(json_field!("cols"), &self.cols);
            object.field_name(json_field!("post_rows"), &self.post_rows);
            object.field_name(json_field!("freq_domain"), &self.freq_domain);
            object.field_name(json_field!("beat_digest"), &self.beat_digest);
            object.field_name(json_field!("post_kernel"), &self.post_kernel);
            object.field_name(json_field!("times_ms"), &self.times_ms);
            object.field_name(json_field!("convolution"), &self.convolution);
            object.field_name(json_field!("edge_discard"), &self.edge_discard);
        });
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CachedPlotEntry {
    pub(crate) simfile_path: PathBuf,
    pub(crate) chart_ix: usize,
    pub(crate) options: AnalysisOptions,
    pub(crate) last_used_ns: u64,
    pub(crate) plot: CachedPlot,
}

json_decode_struct!(impl<'de> CachedPlotEntry, "CachedPlotEntry", {
    simfile_path: required => "simfile_path",
    chart_ix: required => "chart_ix",
    options: required => "options",
    last_used_ns: default => "last_used_ns",
    plot: required => "plot" | "curve",
});

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CacheEntry {
    pub(crate) simfile: SourceStamp,
    pub(crate) music: SourceStamp,
    pub(crate) chart_ix: usize,
    pub(crate) options: AnalysisOptions,
    pub(crate) result: CachedResult,
}

json_decode_struct!(impl<'de> CacheEntry, "CacheEntry", {
    simfile: required => "simfile",
    music: required => "music",
    chart_ix: required => "chart_ix",
    options: required => "options",
    result: required => "result",
});

#[derive(Clone, Debug)]
pub(crate) struct CacheFile {
    pub(crate) version: u32,
    pub(crate) entries: Vec<CacheEntry>,
    pub(crate) plots: Vec<CachedPlotEntry>,
    pub(crate) legacy_plot: Option<CachedPlotEntry>,
}

json_decode_struct!(impl<'de> CacheFile, "CacheFile", {
    version: required => "version",
    entries: required => "entries",
    plots: default => "plots",
    legacy_plot: default => "legacy_plot" | "plot" | "curve",
});

// The old path serializer rejected non-Unicode native paths. Retain that
// error rather than lossy-converting a cache key into a different filename.
#[inline]
fn write_path<const PRETTY: bool>(
    writer: &mut Writer<'_, PRETTY>,
    path: &Path,
) -> Result<(), &'static str> {
    writer.string(
        path.to_str()
            .ok_or("path contains invalid UTF-8 characters")?,
    );
    Ok(())
}

impl SourceStamp {
    fn write<const PRETTY: bool>(
        &self,
        writer: &mut Writer<'_, PRETTY>,
    ) -> Result<(), &'static str> {
        writer.try_object(|object| {
            object.try_field_name(json_field!("path"), |writer| write_path(writer, &self.path))?;
            object.field_name(json_field!("len"), &self.len);
            object.field_name(json_field!("modified_ns"), &self.modified_ns);
            object.field_name(json_field!("sha256"), &self.sha256);
            Ok(())
        })
    }
}

impl CacheEntry {
    fn write<const PRETTY: bool>(
        &self,
        writer: &mut Writer<'_, PRETTY>,
    ) -> Result<(), &'static str> {
        writer.try_object(|object| {
            object.try_field_name(json_field!("simfile"), |writer| self.simfile.write(writer))?;
            object.try_field_name(json_field!("music"), |writer| self.music.write(writer))?;
            object.field_name(json_field!("chart_ix"), &self.chart_ix);
            object.field_name(json_field!("options"), &self.options);
            object.field_name(json_field!("result"), &self.result);
            Ok(())
        })
    }
}

impl CachedPlotEntry {
    fn write<const PRETTY: bool>(
        &self,
        writer: &mut Writer<'_, PRETTY>,
    ) -> Result<(), &'static str> {
        writer.try_object(|object| {
            object.try_field_name(json_field!("simfile_path"), |writer| {
                write_path(writer, &self.simfile_path)
            })?;
            object.field_name(json_field!("chart_ix"), &self.chart_ix);
            object.field_name(json_field!("options"), &self.options);
            object.field_name(json_field!("last_used_ns"), &self.last_used_ns);
            object.field_name(json_field!("plot"), &self.plot);
            Ok(())
        })
    }
}

impl CacheFile {
    pub(crate) fn encode_json(&self) -> Result<String, &'static str> {
        // Cached spectrograms normally contain ~19 bytes per f64 on
        // disk. Reserve once instead of repeatedly growing a multi-MiB
        // string. Cap the estimate at the cache's 64 MiB disk limit;
        // longer representations can still grow it normally.
        let mut capacity = 128usize.saturating_add(self.entries.len().saturating_mul(1_024));
        for entry in &self.plots {
            let plot = &entry.plot;
            let values = [
                plot.freq_domain.len(),
                plot.beat_digest.len(),
                plot.post_kernel.len(),
                plot.times_ms.len(),
                plot.convolution.len(),
            ];
            capacity = capacity.saturating_add(512);
            for len in values {
                capacity = capacity.saturating_add(len.saturating_mul(20));
            }
        }
        let mut output = String::with_capacity(capacity.min(64 * 1024 * 1024));
        self.append_json(&mut output)?;
        Ok(output)
    }

    // Reuse the same allocation when oversized caches drop older plots.
    pub(crate) fn append_json(&self, output: &mut String) -> Result<(), &'static str> {
        json::try_append(output, |writer| {
            writer.try_object(|object| {
                object.field_name(json_field!("version"), &self.version);
                object.try_field_name(json_field!("entries"), |writer| {
                    writer.try_array(|array| {
                        for entry in &self.entries {
                            array.try_element(|writer| entry.write(writer))?;
                        }
                        Ok::<(), &'static str>(())
                    })
                })?;
                object.try_field_name(json_field!("plots"), |writer| {
                    writer.try_array(|array| {
                        for plot in &self.plots {
                            array.try_element(|writer| plot.write(writer))?;
                        }
                        Ok::<(), &'static str>(())
                    })
                })
                // legacy_plot is accepted on input but never serialized.
            })
        })
    }
}
