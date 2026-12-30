use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EvalPane {
    Golf,
    Standard,
    FaPlus,
    HardEx,
    Column,
    MachineRecords,
    QrCode,
    GrooveStats,
    GrooveStatsEx,
    Srpg,
    Itl,
    ArrowCloud,
    Timing,
    TimingEx,
    TimingHardEx,
    TimingArrows,
    TestInput,
}

#[inline(always)]
pub(super) const fn eval_pane_default_for(show_fa_plus_pane: bool) -> EvalPane {
    if show_fa_plus_pane {
        EvalPane::FaPlus
    } else {
        EvalPane::Standard
    }
}

#[inline(always)]
pub(super) const fn eval_has_gs_pane(has_online_panes: bool, enable_groovestats: bool) -> bool {
    has_online_panes && enable_groovestats
}

#[inline(always)]
pub(super) const fn eval_has_arrowcloud_pane(
    has_online_panes: bool,
    enable_groovestats: bool,
    enable_arrowcloud: bool,
    player_linked: bool,
) -> bool {
    has_online_panes && enable_groovestats && enable_arrowcloud && player_linked
}

#[inline(always)]
pub(super) const fn eval_has_itl_pane(has_gs: bool, score_info: &ScoreInfo) -> bool {
    has_gs && score_info.itl.active
}

#[inline(always)]
pub(super) fn eval_has_srpg_pane(has_gs: bool, score_info: &ScoreInfo) -> bool {
    has_gs && deadsync_simfile::event_intro::is_srpg_event_song(&score_info.song)
}

#[inline(always)]
pub(super) fn eval_pane_cycle(
    has_hard_ex: bool,
    has_qr: bool,
    has_gs: bool,
    has_srpg: bool,
    has_itl: bool,
    has_arrowcloud: bool,
    has_test_input: bool,
    has_arrow_timing: bool,
) -> Vec<EvalPane> {
    let mut panes = Vec::with_capacity(14);
    panes.push(EvalPane::Standard);
    panes.push(EvalPane::FaPlus);
    if has_hard_ex {
        panes.push(EvalPane::HardEx);
    }
    panes.push(EvalPane::Column);
    panes.push(EvalPane::MachineRecords);
    if has_qr && has_gs {
        panes.push(EvalPane::QrCode);
    }
    if has_gs {
        panes.push(EvalPane::GrooveStats);
        panes.push(EvalPane::GrooveStatsEx);
    }
    if has_srpg {
        panes.push(EvalPane::Srpg);
    }
    if has_itl {
        panes.push(EvalPane::Itl);
    }
    if has_arrowcloud {
        panes.push(EvalPane::ArrowCloud);
    }
    panes.push(EvalPane::Timing);
    panes.push(EvalPane::TimingEx);
    if has_hard_ex {
        panes.push(EvalPane::TimingHardEx);
    }
    if has_arrow_timing {
        panes.push(EvalPane::TimingArrows);
    }
    if has_test_input {
        panes.push(EvalPane::TestInput);
    }
    panes
}

#[inline(always)]
pub(super) const fn eval_has_test_input_pane(only_dedicated_menu_buttons: bool) -> bool {
    // SL parity: ScreenEvaluation Pane6 is gated on OnlyDedicatedMenuButtons so
    // that pad arrows can't accidentally cycle panes while the player is testing
    // their inputs and get stuck on the TestInput pane.
    only_dedicated_menu_buttons
}

#[inline(always)]
pub(super) const fn eval_has_arrow_timing_pane(score_info: &ScoreInfo) -> bool {
    // The per-arrow timing pane is only meaningful on 4-panel (singles) charts,
    // where ←/↓/↑/→ map cleanly onto the four columns shown in the table.
    score_info.arrow_timing.per_column.len() == 4
}

#[cfg(test)]
pub(super) fn eval_pane_shift(
    pane: EvalPane,
    dir: i32,
    has_hard_ex: bool,
    has_qr: bool,
    has_gs: bool,
    has_srpg: bool,
    has_itl: bool,
    has_arrowcloud: bool,
) -> EvalPane {
    let panes = eval_pane_cycle(
        has_hard_ex,
        has_qr,
        has_gs,
        has_srpg,
        has_itl,
        has_arrowcloud,
        true,
        false,
    );
    eval_pane_shift_in_cycle(pane, dir, &panes)
}

#[inline(always)]
pub(super) fn eval_pane_shift_in_cycle(pane: EvalPane, dir: i32, panes: &[EvalPane]) -> EvalPane {
    let Some(cur_idx) = panes.iter().position(|&candidate| candidate == pane) else {
        return panes.first().copied().unwrap_or(EvalPane::Standard);
    };
    let step = if dir >= 0 { 1 } else { -1 };
    let next_idx = (cur_idx as i32 + step).rem_euclid(panes.len() as i32) as usize;
    panes[next_idx]
}

pub(super) fn eval_pane_skip_duplicate(
    pane: EvalPane,
    other: EvalPane,
    dir: i32,
    panes: &[EvalPane],
) -> EvalPane {
    if panes.len() <= 1 {
        return pane;
    }
    let mut next = pane;
    for _ in 0..panes.len() {
        if next != other {
            return next;
        }
        next = eval_pane_shift_in_cycle(next, dir, panes);
    }
    next
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EvalGraphPane {
    Itg,
    Ex,
    HardEx,
    Arrow,
    Quant,
    FootParity,
}

#[inline(always)]
pub(super) const fn eval_graph_default_for(show_fa_plus_pane: bool, show_hard_ex: bool) -> EvalGraphPane {
    if show_hard_ex {
        EvalGraphPane::HardEx
    } else if show_fa_plus_pane {
        EvalGraphPane::Ex
    } else {
        EvalGraphPane::Itg
    }
}

#[inline(always)]
pub(super) fn eval_graph_cycle(show_fa_plus_pane: bool, show_hard_ex: bool) -> Vec<EvalGraphPane> {
    let scoring = eval_graph_default_for(show_fa_plus_pane, show_hard_ex);
    vec![
        scoring,
        EvalGraphPane::Arrow,
        EvalGraphPane::Quant,
        EvalGraphPane::FootParity,
    ]
}

#[inline(always)]
pub(super) const fn eval_graph_pane_label(pane: EvalGraphPane) -> &'static str {
    match pane {
        EvalGraphPane::Itg | EvalGraphPane::Ex | EvalGraphPane::HardEx => "Judgment",
        EvalGraphPane::Arrow => "Column",
        EvalGraphPane::Quant => "Quantization",
        EvalGraphPane::FootParity => "Foot",
    }
}

#[inline(always)]
pub(super) fn eval_graph_shift(
    pane: EvalGraphPane,
    dir: i32,
    show_fa_plus_pane: bool,
    show_hard_ex: bool,
) -> EvalGraphPane {
    let cycle = eval_graph_cycle(show_fa_plus_pane, show_hard_ex);
    let cur_idx = cycle
        .iter()
        .position(|&candidate| candidate == pane)
        .unwrap_or(0);
    let step = if dir >= 0 { 1 } else { -1 };
    let next_idx = (cur_idx as i32 + step).rem_euclid(cycle.len() as i32) as usize;
    cycle[next_idx]
}

