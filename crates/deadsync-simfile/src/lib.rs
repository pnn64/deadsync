pub mod app_runtime;
pub mod artwork;
pub mod bgchanges;
pub mod bpm;
pub mod cache;
pub mod changes;
pub mod course;
pub mod course_selection;
pub mod event_intro;
mod folder;
pub mod golf;
pub mod matrix;
pub mod media;
mod partner_charts;
pub mod playlist;
pub mod runtime;
pub mod runtime_cache;
pub mod scan;
pub mod song;
pub mod fuzzy;
pub mod song_search;
pub mod song_search_index;
pub mod song_sort;
pub mod stats;
pub mod sync_offset;
pub mod tags;
pub mod timing;

#[cfg(test)]
#[path = "../../../tests/support/allocations.rs"]
#[allow(dead_code)]
mod allocations;
