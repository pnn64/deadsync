use super::*;

#[cfg(test)]
#[inline(always)]
pub(super) fn submit_footer_gs_label() -> Arc<str> {
    submit_footer_gs_label_for(SimplyLoveGrooveStatsService::GrooveStats)
}

#[inline(always)]
pub(super) fn submit_footer_gs_label_for(service: SimplyLoveGrooveStatsService) -> Arc<str> {
    if service == SimplyLoveGrooveStatsService::BoogieStats {
        tr("SubmitStatus", "BSLabel")
    } else {
        tr("SubmitStatus", "GSLabel")
    }
}

#[inline(always)]
pub(super) const fn active_groovestats_service_name(service: SimplyLoveGrooveStatsService) -> &'static str {
    match service {
        SimplyLoveGrooveStatsService::GrooveStats => "GrooveStats",
        SimplyLoveGrooveStatsService::BoogieStats => "BoogieStats",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SubmitFooterStatus {
    Submitting,
    Submitted,
    /// Request timed out (HTTP 408/504 or transport timeout).
    /// `retry_in_secs` is the time until the next retry is allowed/scheduled.
    /// `is_auto_retry` is true while the auto-retry budget remains and the
    /// tick driver will fire the retry automatically; false once the budget
    /// is exhausted (in which case the same gate degrades to a manual F5
    /// cooldown).
    TimedOut {
        retry_in_secs: Option<u32>,
        is_auto_retry: bool,
    },
    /// Network/transport failure unrelated to a server response. No
    /// auto-retry; `retry_in_secs` is the manual-F5 cooldown remaining.
    NetworkError {
        retry_in_secs: Option<u32>,
    },
    /// Server returned a 5xx response. No auto-retry; HTTP code shown to user.
    /// `retry_in_secs` is the manual-F5 cooldown remaining.
    ServerError {
        http_status: u16,
        retry_in_secs: Option<u32>,
    },
    /// Terminal rejection — resubmitting will not change the outcome.
    Rejected {
        reason: score_data::RejectReason,
    },
}

#[inline(always)]
pub(super) const fn footer_status_from_groovestats(
    status: score_data::GrooveStatsSubmitUiStatus,
    next_retry_remaining_secs: Option<u32>,
    next_retry_is_auto: bool,
) -> SubmitFooterStatus {
    match status {
        score_data::GrooveStatsSubmitUiStatus::Submitting => SubmitFooterStatus::Submitting,
        score_data::GrooveStatsSubmitUiStatus::Submitted => SubmitFooterStatus::Submitted,
        score_data::GrooveStatsSubmitUiStatus::TimedOut => SubmitFooterStatus::TimedOut {
            retry_in_secs: next_retry_remaining_secs,
            is_auto_retry: next_retry_is_auto,
        },
        score_data::GrooveStatsSubmitUiStatus::NetworkError => SubmitFooterStatus::NetworkError {
            retry_in_secs: next_retry_remaining_secs,
        },
        score_data::GrooveStatsSubmitUiStatus::ServerError { http_status } => {
            SubmitFooterStatus::ServerError {
                http_status,
                retry_in_secs: next_retry_remaining_secs,
            }
        }
        score_data::GrooveStatsSubmitUiStatus::Rejected { reason } => {
            SubmitFooterStatus::Rejected { reason }
        }
    }
}

#[inline(always)]
pub(super) const fn footer_status_from_arrowcloud(
    status: score_data::ArrowCloudSubmitUiStatus,
    next_retry_remaining_secs: Option<u32>,
    next_retry_is_auto: bool,
) -> SubmitFooterStatus {
    match status {
        score_data::ArrowCloudSubmitUiStatus::Submitting => SubmitFooterStatus::Submitting,
        score_data::ArrowCloudSubmitUiStatus::Submitted => SubmitFooterStatus::Submitted,
        score_data::ArrowCloudSubmitUiStatus::TimedOut => SubmitFooterStatus::TimedOut {
            retry_in_secs: next_retry_remaining_secs,
            is_auto_retry: next_retry_is_auto,
        },
        score_data::ArrowCloudSubmitUiStatus::NetworkError => SubmitFooterStatus::NetworkError {
            retry_in_secs: next_retry_remaining_secs,
        },
        score_data::ArrowCloudSubmitUiStatus::ServerError { http_status } => {
            SubmitFooterStatus::ServerError {
                http_status,
                retry_in_secs: next_retry_remaining_secs,
            }
        }
        score_data::ArrowCloudSubmitUiStatus::Rejected { reason } => {
            SubmitFooterStatus::Rejected { reason }
        }
    }
}

/// One per-backend cell in the condensed submit footer.
///
/// Rendering: each cell becomes a bracketed text run like `[GS ⧗ 4s Timeout]`.
/// Every icon is emitted as a sprite actor inserted between retained bracket
/// text fragments; spinner and hourglass sprites advance at render time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CellIcon {
    Spinner,
    Hourglass,
    Check,
    Refresh,
    Rejected,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SubmitFooterCell {
    pub(super) icon: CellIcon,
    pub(super) prefix: Arc<str>,
    pub(super) suffix: Arc<str>,
}

impl SubmitFooterCell {
    pub(super) fn new(
        backend_label: Arc<str>,
        icon: CellIcon,
        countdown_secs: Option<u32>,
        reason: Option<Arc<str>>,
    ) -> Self {
        let prefix: Arc<str> = format!("[{backend_label} ").into();
        let mut suffix = String::with_capacity(16);
        if matches!(icon, CellIcon::Refresh) {
            suffix.push(' ');
            suffix.push_str(SUBMIT_FOOTER_F5_LABEL);
        }
        if let Some(n) = countdown_secs {
            suffix.push(' ');
            suffix.push_str(&n.to_string());
            suffix.push('s');
        }
        if let Some(reason) = reason {
            suffix.push(' ');
            suffix.push_str(&reason);
        }
        suffix.push(']');
        Self {
            icon,
            prefix,
            suffix: suffix.into(),
        }
    }

    /// Returns retained text fragments surrounding the icon sprite.
    #[inline(always)]
    pub(super) const fn sprite_render_parts(&self) -> (&Arc<str>, &Arc<str>) {
        (&self.prefix, &self.suffix)
    }

    /// Texture key for the cell's icon sprite.
    pub(super) const fn sprite_texture_key(&self) -> &'static str {
        match self.icon {
            CellIcon::Spinner => SUBMIT_FOOTER_SPINNER_TEXTURE,
            CellIcon::Hourglass => SUBMIT_FOOTER_HOURGLASS_TEXTURE,
            CellIcon::Check => SUBMIT_FOOTER_CHECK_TEXTURE,
            CellIcon::Refresh => SUBMIT_FOOTER_REFRESH_TEXTURE,
            CellIcon::Rejected => SUBMIT_FOOTER_REJECTED_TEXTURE,
        }
    }

    /// Whether the icon is a multi-frame animation. Static (single-frame)
    /// sprites should always use frame 0.
    pub(super) const fn icon_is_animated(&self) -> bool {
        matches!(self.icon, CellIcon::Spinner | CellIcon::Hourglass)
    }

    /// Semantic tint for the icon sprite. Cells render the surrounding
    /// bracket text in white; only the icon itself is tinted, using colors
    /// drawn from the gameplay judgment palette so the eye reads them the
    /// same way it reads judgments.
    pub(super) const fn sprite_tint(&self) -> [f32; 4] {
        match self.icon {
            CellIcon::Check => SUBMIT_FOOTER_TINT_OK,
            CellIcon::Hourglass => SUBMIT_FOOTER_TINT_AUTO_RETRY,
            CellIcon::Refresh => SUBMIT_FOOTER_TINT_MANUAL_RETRY,
            CellIcon::Rejected => SUBMIT_FOOTER_TINT_ERROR,
            CellIcon::Spinner => SUBMIT_FOOTER_TINT_NEUTRAL,
        }
    }

    /// Per-icon vertical scale factor relative to `SUBMIT_FOOTER_SPRITE_PX`.
    /// Used to fine-tune optical sizing — the hourglass silhouette is taller
    /// than it is wide so we shave a few % off the height to keep it from
    /// dominating the line.
    pub(super) const fn sprite_scale_y(&self) -> f32 {
        match self.icon {
            CellIcon::Hourglass => 0.90,
            _ => 1.0,
        }
    }
}

/// Pick icon/countdown/reason for any retryable status (`TimedOut`, `NetworkError`,
/// `ServerError`). Behavior:
/// - `None` (no retry armed) or `Some(0)` for non-auto status → manual F5 ready
/// - `Some(0)` while auto-retry budget remains → spinner (request fires this tick)
/// - `Some(n > 0)` → hourglass with countdown
pub(super) fn cell_for_retryable(
    retry_in_secs: Option<u32>,
    is_auto_retry: bool,
    reason: Arc<str>,
) -> (CellIcon, Option<u32>, Option<Arc<str>>) {
    match retry_in_secs {
        Some(0) if is_auto_retry => (CellIcon::Spinner, None, None),
        None | Some(0) => (CellIcon::Refresh, None, Some(reason)),
        Some(n) => (CellIcon::Hourglass, Some(n), Some(reason)),
    }
}

pub(super) fn submit_footer_cell(backend_label: Arc<str>, status: SubmitFooterStatus) -> SubmitFooterCell {
    let (icon, countdown_secs, reason) = match status {
        SubmitFooterStatus::Submitting => (CellIcon::Spinner, None, None),
        SubmitFooterStatus::Submitted => (CellIcon::Check, None, None),
        SubmitFooterStatus::TimedOut {
            retry_in_secs,
            is_auto_retry,
        } => cell_for_retryable(retry_in_secs, is_auto_retry, tr("SubmitStatus", "TimedOut")),
        SubmitFooterStatus::NetworkError { retry_in_secs } => {
            cell_for_retryable(retry_in_secs, false, tr("SubmitStatus", "NetworkError"))
        }
        SubmitFooterStatus::ServerError {
            http_status,
            retry_in_secs,
        } => cell_for_retryable(
            retry_in_secs,
            false,
            tr_fmt(
                "SubmitStatus",
                "ServerError",
                &[("code", &http_status.to_string())],
            ),
        ),
        SubmitFooterStatus::Rejected { reason } => {
            (CellIcon::Rejected, None, Some(Arc::from(reason.label())))
        }
    };
    SubmitFooterCell::new(backend_label, icon, countdown_secs, reason)
}

pub(super) fn measure_text_width(asset_manager: &dyn AssetView, font_key: &str, text: &str, zoom: f32) -> f32 {
    let mut out_w = 1.0_f32;
    asset_manager.with_fonts(|all_fonts| {
        asset_manager.with_font(font_key, |measure_font| {
            let mut w = font::measure_line_width_logical(measure_font, text, all_fonts) as f32;
            if !w.is_finite() || w <= 0.0 {
                w = 1.0;
            }
            out_w = w * zoom;
        });
    });
    out_w
}

pub(super) fn measure_footer_text_width(asset_manager: &dyn AssetView, text: &str, zoom: f32) -> f32 {
    measure_text_width(asset_manager, "miso", text, zoom)
}

pub(super) fn fill_submit_footer_cells(
    cells: &mut Vec<SubmitFooterCell>,
    service: SimplyLoveGrooveStatsService,
    expected_groovestats_submit: bool,
    expected_arrowcloud_submit: bool,
    groovestats_status: Option<score_data::GrooveStatsSubmitUiStatus>,
    arrowcloud_status: Option<score_data::ArrowCloudSubmitUiStatus>,
    groovestats_next_retry_remaining_secs: Option<u32>,
    arrowcloud_next_retry_remaining_secs: Option<u32>,
    groovestats_next_retry_is_auto: bool,
    arrowcloud_next_retry_is_auto: bool,
) {
    cells.clear();
    if cells.capacity() < 2 {
        cells.reserve(2);
    }
    if expected_groovestats_submit {
        let status = groovestats_status
            .map(|s| {
                footer_status_from_groovestats(
                    s,
                    groovestats_next_retry_remaining_secs,
                    groovestats_next_retry_is_auto,
                )
            })
            .unwrap_or(SubmitFooterStatus::Submitting);
        cells.push(submit_footer_cell(
            submit_footer_gs_label_for(service),
            status,
        ));
    }
    if expected_arrowcloud_submit {
        let status = arrowcloud_status
            .map(|s| {
                footer_status_from_arrowcloud(
                    s,
                    arrowcloud_next_retry_remaining_secs,
                    arrowcloud_next_retry_is_auto,
                )
            })
            .unwrap_or(SubmitFooterStatus::Submitting);
        cells.push(submit_footer_cell(tr("SubmitStatus", "ACLabel"), status));
    }
}

#[cfg(test)]
pub(super) fn submit_footer_lines(
    expected_groovestats_submit: bool,
    expected_arrowcloud_submit: bool,
    groovestats_status: Option<score_data::GrooveStatsSubmitUiStatus>,
    arrowcloud_status: Option<score_data::ArrowCloudSubmitUiStatus>,
    groovestats_next_retry_remaining_secs: Option<u32>,
    arrowcloud_next_retry_remaining_secs: Option<u32>,
    groovestats_next_retry_is_auto: bool,
    arrowcloud_next_retry_is_auto: bool,
) -> Vec<SubmitFooterCell> {
    let mut cells = Vec::with_capacity(2);
    fill_submit_footer_cells(
        &mut cells,
        SimplyLoveGrooveStatsService::GrooveStats,
        expected_groovestats_submit,
        expected_arrowcloud_submit,
        groovestats_status,
        arrowcloud_status,
        groovestats_next_retry_remaining_secs,
        arrowcloud_next_retry_remaining_secs,
        groovestats_next_retry_is_auto,
        arrowcloud_next_retry_is_auto,
    );
    cells
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct SubmitSource {
    pub(super) service: SimplyLoveGrooveStatsService,
    pub(super) machine_font: deadsync_config::theme::MachineFont,
    pub(super) expected_gs: bool,
    pub(super) expected_ac: bool,
    pub(super) gs_status: Option<score_data::GrooveStatsSubmitUiStatus>,
    pub(super) ac_status: Option<score_data::ArrowCloudSubmitUiStatus>,
    pub(super) record_banner: Option<score_data::GrooveStatsSubmitRecordBanner>,
    pub(super) gs_retry_secs: Option<u32>,
    pub(super) ac_retry_secs: Option<u32>,
    pub(super) gs_retry_auto: bool,
    pub(super) ac_retry_auto: bool,
}

/// Game-thread-owned submission presentation retained for one player.
///
/// Its cell vector is permanently capped at the two supported backends and
/// allocated before first use. Submission transitions, visible retry-second
/// changes, service changes, and locale revisions rebuild it in place; actor
/// frames only borrow its shared text. There is no eviction or background
/// work, and teardown releases the strings and bounded vector on the game
/// thread. `generation` exposes rebuilds to the layout cache and tests.
#[derive(Clone, Debug)]
pub(super) struct SubmitPresentation {
    pub(super) source: Option<SubmitSource>,
    pub(super) i18n_revision: u64,
    pub(super) generation: u64,
    pub(super) record_text: Option<Arc<str>>,
    pub(super) record_font: Option<&'static str>,
    pub(super) cells: Vec<SubmitFooterCell>,
}

impl Default for SubmitPresentation {
    fn default() -> Self {
        Self {
            source: None,
            i18n_revision: u64::MAX,
            generation: 0,
            record_text: None,
            record_font: None,
            cells: Vec::with_capacity(2),
        }
    }
}

impl SubmitPresentation {
    pub(super) fn sync(&mut self, source: SubmitSource) -> bool {
        let revision = crate::i18n::revision();
        if self.source == Some(source) && self.i18n_revision == revision {
            return false;
        }

        self.record_text = source.record_banner.map(submit_record_text);
        self.record_font = self
            .record_text
            .as_ref()
            .map(|text| machine_font_key_for_text(source.machine_font, FontRole::Header, text));
        fill_submit_footer_cells(
            &mut self.cells,
            source.service,
            source.expected_gs,
            source.expected_ac,
            source.gs_status,
            source.ac_status,
            source.gs_retry_secs,
            source.ac_retry_secs,
            source.gs_retry_auto,
            source.ac_retry_auto,
        );
        self.source = Some(source);
        // Translation lookup can initialize the test bundle and advance the
        // observable revision, so record it after every localized field loads.
        self.i18n_revision = crate::i18n::revision();
        self.generation = self.generation.wrapping_add(1);
        true
    }
}

pub(super) enum SubmitFrag {
    Text {
        text: Arc<str>,
        width: f32,
    },
    Sprite {
        texture_key: &'static str,
        animated: bool,
        tint: [f32; 4],
        scale_y: f32,
    },
}

pub(super) struct SubmitLayout {
    pub(super) record_width: f32,
    pub(super) footer_width: f32,
    pub(super) frags: Vec<SubmitFrag>,
}

pub(super) fn build_submit_layout(
    asset_manager: &dyn AssetView,
    presentation: &SubmitPresentation,
) -> SubmitLayout {
    let record_width = presentation
        .record_text
        .as_ref()
        .zip(presentation.record_font)
        .map_or(0.0, |(text, font)| {
            measure_text_width(asset_manager, font, text, AUTO_SUBMIT_RECORD_TEXT_ZOOM)
        });
    let frag_capacity = presentation.cells.len().saturating_mul(4).saturating_sub(1);
    let mut frags = Vec::with_capacity(frag_capacity);
    let separator = (presentation.cells.len() > 1).then(|| Arc::<str>::from(" "));
    let separator_width = separator.as_ref().map_or(0.0, |text| {
        measure_footer_text_width(asset_manager, text, SUBMIT_FOOTER_TEXT_ZOOM)
    });

    for (index, cell) in presentation.cells.iter().enumerate() {
        if index > 0 {
            frags.push(SubmitFrag::Text {
                text: Arc::clone(separator.as_ref().expect("two cells have a separator")),
                width: separator_width,
            });
        }
        let (prefix, suffix) = cell.sprite_render_parts();
        frags.push(SubmitFrag::Text {
            text: Arc::clone(prefix),
            width: measure_footer_text_width(asset_manager, prefix, SUBMIT_FOOTER_TEXT_ZOOM),
        });
        frags.push(SubmitFrag::Sprite {
            texture_key: cell.sprite_texture_key(),
            animated: cell.icon_is_animated(),
            tint: cell.sprite_tint(),
            scale_y: cell.sprite_scale_y(),
        });
        frags.push(SubmitFrag::Text {
            text: Arc::clone(suffix),
            width: measure_footer_text_width(asset_manager, suffix, SUBMIT_FOOTER_TEXT_ZOOM),
        });
    }
    let footer_width = frags
        .iter()
        .map(|frag| match frag {
            SubmitFrag::Text { width, .. } => *width,
            SubmitFrag::Sprite { .. } => SUBMIT_FOOTER_SPRITE_PX,
        })
        .sum();
    SubmitLayout {
        record_width,
        footer_width,
        frags,
    }
}

