use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct SongOffsetSyncChange {
    pub simfile_path: PathBuf,
    pub delta_seconds: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SongOffsetSaveStatus {
    Saved,
    SkippedReadOnly,
    WriteFailed(String),
    CacheRefreshFailed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct SongOffsetSaveOutcome {
    pub simfile_path: PathBuf,
    pub delta_seconds: f32,
    pub changed_tags: usize,
    pub status: SongOffsetSaveStatus,
}

impl SongOffsetSaveOutcome {
    #[must_use]
    pub const fn was_written(&self) -> bool {
        matches!(
            self.status,
            SongOffsetSaveStatus::Saved | SongOffsetSaveStatus::CacheRefreshFailed(_)
        )
    }

    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        matches!(
            self.status,
            SongOffsetSaveStatus::SkippedReadOnly | SongOffsetSaveStatus::WriteFailed(_)
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SongOffsetSaveSummary {
    pub saved_files: usize,
    pub skipped_read_only: usize,
    pub failed_files: usize,
    pub cache_refresh_failures: usize,
    pub changed_tags_total: usize,
    pub first_saved_path: Option<PathBuf>,
    pub first_skipped_path: Option<PathBuf>,
    pub first_failure_path: Option<PathBuf>,
    pub first_failure_error: Option<String>,
    pub outcomes: Vec<SongOffsetSaveOutcome>,
}

#[inline(always)]
#[must_use]
pub fn quantize_sync_offset_seconds(v: f32) -> f32 {
    (v / 0.001_f32).round() * 0.001_f32
}

#[inline(always)]
#[must_use]
pub fn sync_offset_delta_seconds(start: f32, new: f32) -> Option<f32> {
    let delta = quantize_sync_offset_seconds(new) - quantize_sync_offset_seconds(start);
    (delta.abs() >= 0.000_1_f32).then_some(delta)
}

#[inline(always)]
#[must_use]
pub fn sync_offset_target_seconds(start: f32, new: f32) -> Option<f32> {
    sync_offset_delta_seconds(start, new).map(|_| quantize_sync_offset_seconds(new))
}

#[inline(always)]
#[must_use]
pub fn sync_change_line(label: &str, start: f32, new: f32) -> Option<String> {
    let start_q = quantize_sync_offset_seconds(start);
    let new_q = quantize_sync_offset_seconds(new);
    let delta_q = sync_offset_delta_seconds(start, new)?;
    let direction = if delta_q > 0.0 { "earlier" } else { "later" };
    Some(format!(
        "{label} from {start_q:+.3} to {new_q:+.3} (notes {direction})"
    ))
}

#[inline(always)]
#[must_use]
pub fn sync_offset_changed(start: f32, new: f32) -> bool {
    sync_offset_target_seconds(start, new).is_some()
}

#[inline(always)]
#[must_use]
pub fn sync_offset_saveable_changed(start: f32, new: f32, writable: bool) -> bool {
    sync_offset_changed(start, new) && writable
}

#[inline(always)]
#[must_use]
pub fn gameplay_sync_offset_saveable_changed(
    initial_global_offset_seconds: f32,
    global_offset_seconds: f32,
    initial_song_offset_seconds: f32,
    song_offset_seconds: f32,
    song_writable: bool,
) -> bool {
    sync_offset_changed(initial_global_offset_seconds, global_offset_seconds)
        || sync_offset_saveable_changed(
            initial_song_offset_seconds,
            song_offset_seconds,
            song_writable,
        )
}

pub struct GameplaySyncPromptText<'a> {
    pub song_title: &'a str,
    pub song_writable: bool,
    pub initial_global_offset_seconds: f32,
    pub global_offset_seconds: f32,
    pub initial_song_offset_seconds: f32,
    pub song_offset_seconds: f32,
}

#[must_use]
pub fn gameplay_sync_prompt_text(input: GameplaySyncPromptText<'_>) -> String {
    let mut text = String::with_capacity(320);

    if let Some(line) = sync_change_line(
        "Global Offset",
        input.initial_global_offset_seconds,
        input.global_offset_seconds,
    ) {
        text.push_str(&line);
        text.push_str("\n\n");
    }

    if let Some(line) = sync_change_line(
        "Song offset",
        input.initial_song_offset_seconds,
        input.song_offset_seconds,
    ) {
        if input.song_writable {
            text.push_str("You have changed the timing of\n");
            text.push_str(input.song_title);
            text.push_str(":\n\n");
            text.push_str(&line);
            text.push_str("\n\n");
        } else {
            text.push_str("Song offset changes for\n");
            text.push_str(input.song_title);
            text.push_str("\nwill be discarded because the song folder is read-only.\n\n");
        }
    }

    text.push_str("Would you like to save these changes?\n");
    text.push_str("Choosing NO will discard your changes.");
    text
}

#[inline(always)]
#[must_use]
pub fn format_offset_tag_value(value: f32) -> String {
    format!("{:.3}", normalized_offset_tag_value(value))
}

fn normalized_offset_tag_value(value: f32) -> f32 {
    let mut v = quantize_sync_offset_seconds(value);
    if v.abs() < 0.000_5_f32 {
        v = 0.0;
    }
    v
}

pub fn rewrite_simfile_offset_tags(
    simfile_bytes: &[u8],
    delta: f32,
) -> Result<(Vec<u8>, usize), String> {
    const TAG: &[u8] = b"#OFFSET:";
    let len = simfile_bytes.len();
    let mut out: Vec<u8> = Vec::with_capacity(len.saturating_add(64));
    let mut changed = 0usize;
    let mut cursor = 0usize;
    let mut i = 0usize;

    while i + TAG.len() <= len {
        let Some(relative) = deadlib_text::bytes::find(b'#', &simfile_bytes[i..]) else {
            break;
        };
        i += relative;
        if len - i < TAG.len() {
            break;
        }
        if simfile_bytes[i..i + TAG.len()].eq_ignore_ascii_case(TAG) {
            out.extend_from_slice(&simfile_bytes[cursor..i + TAG.len()]);
            let mut value_start = i + TAG.len();
            while value_start < len
                && simfile_bytes[value_start].is_ascii_whitespace()
                && simfile_bytes[value_start] != b';'
            {
                value_start += 1;
            }
            out.extend_from_slice(&simfile_bytes[i + TAG.len()..value_start]);

            let Some(relative_end) = deadlib_text::bytes::find(b';', &simfile_bytes[value_start..]) else {
                return Err("Malformed #OFFSET tag: missing ';' terminator".to_string());
            };
            let value_end = value_start + relative_end;

            let raw = &simfile_bytes[value_start..value_end];
            let Some(trim_start) = raw.iter().position(|b| !b.is_ascii_whitespace()) else {
                return Err("Malformed #OFFSET tag: empty value".to_string());
            };
            let Some(trim_end_inclusive) = raw.iter().rposition(|b| !b.is_ascii_whitespace())
            else {
                return Err("Malformed #OFFSET tag: empty value".to_string());
            };
            let trim_end = trim_end_inclusive + 1;
            let value_bytes = &raw[trim_start..trim_end];
            let value_str = std::str::from_utf8(value_bytes)
                .map_err(|_| "Malformed #OFFSET tag: value is not valid UTF-8".to_string())?;
            let parsed_value = value_str
                .parse::<f32>()
                .map_err(|_| format!("Malformed #OFFSET tag value: '{value_str}'"))?;
            let new_value = parsed_value + delta;

            out.extend_from_slice(&raw[..trim_start]);
            write!(out, "{:.3}", normalized_offset_tag_value(new_value))
                .expect("writing to a Vec cannot fail");
            out.extend_from_slice(&raw[trim_end..]);
            out.push(b';');

            changed = changed.saturating_add(1);
            i = value_end.saturating_add(1);
            cursor = i;
            continue;
        }
        i += 1;
    }

    out.extend_from_slice(&simfile_bytes[cursor..]);
    Ok((out, changed))
}

/// [`rewrite_simfile_offset_tags`] for a simfile that may have no `#OFFSET` at
/// all. A missing offset is an offset of zero, so such a file is given one --
/// `delta` itself, at the very top, past any byte-order mark and ahead of
/// every chart, in the file's own line endings. Returns the new text and how
/// many tags were changed or added.
pub fn shift_simfile_offsets(simfile_bytes: &[u8], delta: f32) -> Result<(Vec<u8>, usize), String> {
    let (rewritten, changed) = rewrite_simfile_offset_tags(simfile_bytes, delta)?;
    if changed > 0 {
        return Ok((rewritten, changed));
    }
    let bom = if simfile_bytes.starts_with(b"\xEF\xBB\xBF") {
        3
    } else {
        0
    };
    let newline = if simfile_bytes.windows(2).any(|pair| pair == b"\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let tag = format!("#OFFSET:{};{newline}", format_offset_tag_value(delta));
    let mut out = Vec::with_capacity(simfile_bytes.len() + tag.len());
    out.extend_from_slice(&simfile_bytes[..bom]);
    out.extend_from_slice(tag.as_bytes());
    out.extend_from_slice(&simfile_bytes[bom..]);
    Ok((out, 1))
}

#[inline(always)]
#[must_use]
pub fn simfile_backup_path(simfile_path: &Path) -> PathBuf {
    let mut backup = OsString::from(simfile_path.as_os_str());
    backup.push(".old");
    PathBuf::from(backup)
}

pub fn save_song_offset_delta_to_simfile(simfile_path: &Path, delta: f32) -> Result<usize, String> {
    let simfile_bytes = std::fs::read(simfile_path)
        .map_err(|e| format!("Failed to read simfile '{}': {e}", simfile_path.display()))?;
    let (rewritten, changed_tags) = shift_simfile_offsets(&simfile_bytes, delta)?;

    let backup_path = simfile_backup_path(simfile_path);
    std::fs::copy(simfile_path, &backup_path).map_err(|e| {
        format!(
            "Failed to create backup '{}': {e}",
            backup_path.to_string_lossy()
        )
    })?;
    std::fs::write(simfile_path, rewritten)
        .map_err(|e| format!("Failed to write simfile '{}': {e}", simfile_path.display()))?;
    Ok(changed_tags)
}

pub fn save_song_offset_changes<W, A>(
    changes: &[SongOffsetSyncChange],
    mut is_writable: W,
    mut after_save: A,
) -> SongOffsetSaveSummary
where
    W: FnMut(&Path) -> bool,
    A: FnMut(&Path) -> Result<(), String>,
{
    let mut summary = SongOffsetSaveSummary::default();

    for change in changes {
        if change.delta_seconds.abs() < 0.000_001_f32 {
            continue;
        }
        let path = change.simfile_path.as_path();
        if !is_writable(path) {
            summary.skipped_read_only = summary.skipped_read_only.saturating_add(1);
            if summary.first_skipped_path.is_none() {
                summary.first_skipped_path = Some(path.to_path_buf());
            }
            summary.outcomes.push(SongOffsetSaveOutcome {
                simfile_path: path.to_path_buf(),
                delta_seconds: change.delta_seconds,
                changed_tags: 0,
                status: SongOffsetSaveStatus::SkippedReadOnly,
            });
            continue;
        }

        let changed_tags = match save_song_offset_delta_to_simfile(path, change.delta_seconds) {
            Ok(changed_tags) => changed_tags,
            Err(error) => {
                summary.failed_files = summary.failed_files.saturating_add(1);
                record_first_failure(&mut summary, path, error.clone());
                summary.outcomes.push(SongOffsetSaveOutcome {
                    simfile_path: path.to_path_buf(),
                    delta_seconds: change.delta_seconds,
                    changed_tags: 0,
                    status: SongOffsetSaveStatus::WriteFailed(error),
                });
                continue;
            }
        };
        summary.changed_tags_total = summary.changed_tags_total.saturating_add(changed_tags);
        summary.saved_files = summary.saved_files.saturating_add(1);
        if summary.first_saved_path.is_none() {
            summary.first_saved_path = Some(path.to_path_buf());
        }
        let status = if let Err(error) = after_save(path) {
            summary.cache_refresh_failures = summary.cache_refresh_failures.saturating_add(1);
            record_first_failure(&mut summary, path, error.clone());
            SongOffsetSaveStatus::CacheRefreshFailed(error)
        } else {
            SongOffsetSaveStatus::Saved
        };
        summary.outcomes.push(SongOffsetSaveOutcome {
            simfile_path: path.to_path_buf(),
            delta_seconds: change.delta_seconds,
            changed_tags,
            status,
        });
    }

    summary
}

fn record_first_failure(summary: &mut SongOffsetSaveSummary, path: &Path, error: String) {
    if summary.first_failure_error.is_none() {
        summary.first_failure_path = Some(path.to_path_buf());
        summary.first_failure_error = Some(error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_ID: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn sync_offset_change_uses_millisecond_quantization() {
        assert_eq!(sync_offset_delta_seconds(-0.0421, -0.0424), None);
        assert_eq!(sync_change_line("Global Offset", -0.0421, -0.0424), None);

        let delta = sync_offset_delta_seconds(-0.0424, -0.0426).expect("changed by one ms");
        assert!((delta + 0.001).abs() < f32::EPSILON);
        assert_eq!(sync_offset_target_seconds(-0.0424, -0.0426), Some(-0.043));
        assert_eq!(
            sync_change_line("Global Offset", -0.0424, -0.0426).as_deref(),
            Some("Global Offset from -0.042 to -0.043 (notes later)")
        );
    }

    #[test]
    fn gameplay_sync_offset_saveable_change_ignores_readonly_song_only_edits() {
        assert!(!gameplay_sync_offset_saveable_changed(
            0.0, 0.0, -0.042, -0.043, false,
        ));
        assert!(gameplay_sync_offset_saveable_changed(
            0.0, 0.001, -0.042, -0.043, false,
        ));
        assert!(gameplay_sync_offset_saveable_changed(
            0.0, 0.0, -0.042, -0.043, true,
        ));
    }

    #[test]
    fn gameplay_sync_prompt_text_reports_writable_changes() {
        let text = gameplay_sync_prompt_text(GameplaySyncPromptText {
            song_title: "Test Song",
            song_writable: true,
            initial_global_offset_seconds: 0.0,
            global_offset_seconds: 0.001,
            initial_song_offset_seconds: -0.042,
            song_offset_seconds: -0.043,
        });

        assert!(text.contains("Global Offset from +0.000 to +0.001"));
        assert!(text.contains("You have changed the timing of\nTest Song"));
        assert!(text.contains("Song offset from -0.042 to -0.043"));
        assert!(text.contains("Would you like to save these changes?"));
    }

    #[test]
    fn gameplay_sync_prompt_text_marks_readonly_song_changes_discarded() {
        let text = gameplay_sync_prompt_text(GameplaySyncPromptText {
            song_title: "Read Only Song",
            song_writable: false,
            initial_global_offset_seconds: 0.0,
            global_offset_seconds: 0.0,
            initial_song_offset_seconds: -0.042,
            song_offset_seconds: -0.043,
        });

        assert!(text.contains("Song offset changes for\nRead Only Song"));
        assert!(text.contains("will be discarded because the song folder is read-only"));
    }

    #[test]
    fn rewrite_simfile_offset_tags_updates_all_tags() {
        let input = b"#TITLE:test;\n#OFFSET: -0.0424 ;\n#NOTES:\n#offset:0.100;\n";
        let (out, changed) = rewrite_simfile_offset_tags(input, -0.001).expect("rewrite");

        assert_eq!(changed, 2);
        let out = std::str::from_utf8(&out).expect("utf8");
        assert!(out.contains("#OFFSET: -0.043 ;"));
        assert!(out.contains("#offset:0.099;"));
    }

    /// A simfile with no `#OFFSET` is at zero: shifting it gives it one.
    #[test]
    fn shifting_a_simfile_without_an_offset_gives_it_one() {
        assert_eq!(
            shift_simfile_offsets(b"#TITLE:Song;\n#BPMS:0=120;\n", -0.009).unwrap(),
            (b"#OFFSET:-0.009;\n#TITLE:Song;\n#BPMS:0=120;\n".to_vec(), 1)
        );
        assert_eq!(
            shift_simfile_offsets(b"\xEF\xBB\xBF#TITLE:Song;\r\n", 0.02).unwrap(),
            (
                b"\xEF\xBB\xBF#OFFSET:0.020;\r\n#TITLE:Song;\r\n".to_vec(),
                1
            )
        );
        assert_eq!(
            shift_simfile_offsets(b"#OFFSET:0.100;", -0.009).unwrap(),
            (b"#OFFSET:0.091;".to_vec(), 1),
            "an offset that is there is moved, not added to"
        );
    }

    #[test]
    fn rewrite_simfile_offset_tags_rejects_missing_terminator() {
        let err = rewrite_simfile_offset_tags(b"#OFFSET:0.000", 0.001).expect_err("error");
        assert!(err.contains("missing ';'"));
    }

    #[test]
    fn save_song_offset_changes_tracks_skips_and_writes() {
        let id = TEST_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "deadsync_sync_offset_test_{}_{}",
            std::process::id(),
            id
        ));
        std::fs::create_dir_all(&root).expect("create temp dir");
        let writable = root.join("writable.ssc");
        let read_only = root.join("read_only.ssc");
        let invalid = root.join("invalid.ssc");
        let after_failure = root.join("after_failure.ssc");
        std::fs::write(&writable, b"#TITLE:test;\n#OFFSET:0.100;\n").expect("write simfile");
        std::fs::write(&read_only, b"#TITLE:test;\n#OFFSET:0.200;\n").expect("write simfile");
        std::fs::write(&invalid, b"#TITLE:bad offset;\n#OFFSET:abc;\n")
            .expect("write invalid simfile");
        std::fs::write(&after_failure, b"#TITLE:test;\n#OFFSET:0.300;\n")
            .expect("write simfile after failure");

        let changes = vec![
            SongOffsetSyncChange {
                simfile_path: writable.clone(),
                delta_seconds: 0.001,
            },
            SongOffsetSyncChange {
                simfile_path: read_only.clone(),
                delta_seconds: 0.001,
            },
            SongOffsetSyncChange {
                simfile_path: invalid.clone(),
                delta_seconds: 0.001,
            },
            SongOffsetSyncChange {
                simfile_path: after_failure.clone(),
                delta_seconds: 0.001,
            },
            SongOffsetSyncChange {
                simfile_path: writable.clone(),
                delta_seconds: 0.000_000_1,
            },
        ];
        let mut reloaded = Vec::new();
        let summary = save_song_offset_changes(
            &changes,
            |path| path != read_only.as_path(),
            |path| {
                reloaded.push(path.to_path_buf());
                Ok(())
            },
        );

        assert_eq!(summary.saved_files, 2);
        assert_eq!(summary.skipped_read_only, 1);
        assert_eq!(summary.failed_files, 1);
        assert_eq!(summary.cache_refresh_failures, 0);
        assert_eq!(summary.changed_tags_total, 2);
        assert_eq!(
            summary.first_saved_path.as_deref(),
            Some(writable.as_path())
        );
        assert_eq!(
            summary.first_skipped_path.as_deref(),
            Some(read_only.as_path())
        );
        assert_eq!(
            summary.first_failure_path.as_deref(),
            Some(invalid.as_path())
        );
        assert!(
            summary
                .first_failure_error
                .as_deref()
                .is_some_and(|error| error.contains("Malformed #OFFSET tag value"))
        );
        assert_eq!(summary.outcomes.len(), 4);
        assert!(matches!(
            summary.outcomes.as_slice(),
            [
                SongOffsetSaveOutcome {
                    status: SongOffsetSaveStatus::Saved,
                    ..
                },
                SongOffsetSaveOutcome {
                    status: SongOffsetSaveStatus::SkippedReadOnly,
                    ..
                },
                SongOffsetSaveOutcome {
                    status: SongOffsetSaveStatus::WriteFailed(_),
                    ..
                },
                SongOffsetSaveOutcome {
                    status: SongOffsetSaveStatus::Saved,
                    ..
                },
            ]
        ));
        assert!(summary.outcomes[0].was_written());
        assert!(summary.outcomes[1].is_retryable());
        assert!(summary.outcomes[2].is_retryable());
        assert_eq!(reloaded, vec![writable.clone(), after_failure.clone()]);
        let rewritten = std::fs::read_to_string(&writable).expect("read rewritten");
        assert!(rewritten.contains("#OFFSET:0.101;"));
        let rewritten = std::fs::read_to_string(&after_failure).expect("read rewritten");
        assert!(rewritten.contains("#OFFSET:0.301;"));

        let _ = std::fs::remove_file(root.join("writable.ssc.old"));
        let _ = std::fs::remove_file(root.join("after_failure.ssc.old"));
        let _ = std::fs::remove_file(writable);
        let _ = std::fs::remove_file(read_only);
        let _ = std::fs::remove_file(invalid);
        let _ = std::fs::remove_file(after_failure);
        let _ = std::fs::remove_dir(root);
    }

    #[test]
    fn save_song_offset_changes_continues_after_cache_refresh_failure() {
        let id = TEST_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "deadsync_sync_offset_cache_test_{}_{}",
            std::process::id(),
            id
        ));
        std::fs::create_dir_all(&root).expect("create temp dir");
        let first = root.join("first.ssc");
        let second = root.join("second.ssc");
        std::fs::write(&first, b"#OFFSET:0.100;\n").expect("write first simfile");
        std::fs::write(&second, b"#OFFSET:0.200;\n").expect("write second simfile");

        let changes = [
            SongOffsetSyncChange {
                simfile_path: first.clone(),
                delta_seconds: 0.001,
            },
            SongOffsetSyncChange {
                simfile_path: second.clone(),
                delta_seconds: 0.001,
            },
        ];
        let mut reload_attempts = Vec::new();
        let summary = save_song_offset_changes(
            &changes,
            |_| true,
            |path| {
                reload_attempts.push(path.to_path_buf());
                if path == first.as_path() {
                    Err("test cache refresh failure".to_string())
                } else {
                    Ok(())
                }
            },
        );

        assert_eq!(summary.saved_files, 2);
        assert_eq!(summary.failed_files, 0);
        assert_eq!(summary.cache_refresh_failures, 1);
        assert_eq!(summary.first_failure_path.as_deref(), Some(first.as_path()));
        assert!(matches!(
            summary.outcomes.as_slice(),
            [
                SongOffsetSaveOutcome {
                    status: SongOffsetSaveStatus::CacheRefreshFailed(_),
                    ..
                },
                SongOffsetSaveOutcome {
                    status: SongOffsetSaveStatus::Saved,
                    ..
                },
            ]
        ));
        assert!(summary.outcomes[0].was_written());
        assert!(!summary.outcomes[0].is_retryable());
        assert_eq!(reload_attempts, vec![first.clone(), second.clone()]);
        assert!(
            std::fs::read_to_string(&second)
                .expect("read second simfile")
                .contains("#OFFSET:0.201;")
        );

        let _ = std::fs::remove_file(root.join("first.ssc.old"));
        let _ = std::fs::remove_file(root.join("second.ssc.old"));
        let _ = std::fs::remove_file(first);
        let _ = std::fs::remove_file(second);
        let _ = std::fs::remove_dir(root);
    }
}
