use deadsync_config as config;
use deadsync_online::score_compat as scores;
use deadsync_profile::PlayMode;
use deadsync_profile::compat as profile;
use deadsync_simfile::course_selection::PreparedCourseCatalog;
use deadsync_simfile::runtime_cache::{get_course_cache, get_song_cache};
use deadsync_theme_simply_love::screens::{select_course, select_music};
use deadsync_theme_simply_love::views::{
    SelectCourseContextView, SelectCoursePolicyView, SelectCoursePresentationInitView,
    SelectMusicInitView,
};
use deadlib_log::warn;
use std::path::PathBuf;
use std::sync::mpsc;

#[derive(Clone)]
enum PrepareRequest {
    Music(Box<SelectMusicInitView>),
    Course,
}

pub(crate) enum PreparedState {
    Music(Box<select_music::State>),
    Course(Box<select_course::State>),
}

/// Shell-owned worker for the expensive screen preparation behind Profile Load.
#[derive(Default)]
pub(crate) struct Service {
    rx: Option<mpsc::Receiver<PreparedState>>,
    fallback: Option<PrepareRequest>,
}

impl Service {
    pub(crate) fn start(&mut self, play_mode: PlayMode, select_music: SelectMusicInitView) {
        let request = match play_mode {
            PlayMode::Regular | PlayMode::PremiumFree => {
                PrepareRequest::Music(Box::new(select_music))
            }
            PlayMode::Marathon => PrepareRequest::Course,
        };
        let (tx, rx) = mpsc::sync_channel(1);
        self.fallback = Some(request.clone());
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(prepare(request));
        });
    }

    pub(crate) fn poll(&mut self) -> Option<PreparedState> {
        let result = self.rx.as_ref()?.try_recv();
        match result {
            Ok(prepared) => {
                self.rx = None;
                self.fallback = None;
                Some(prepared)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.rx = None;
                let request = self.fallback.take()?;
                warn!("Profile Load worker disconnected; preparing synchronously.");
                Some(prepare(request))
            }
        }
    }
}

pub(crate) const fn select_course_policy_view(
    config: &config::app_config::Config,
) -> SelectCoursePolicyView {
    SelectCoursePolicyView {
        show_random_courses: config.show_random_courses,
        show_most_played_courses: config.show_most_played_courses,
        music_wheel_switch_speed: config.music_wheel_switch_speed,
        global_offset_seconds: config.global_offset_seconds,
        dedicated_three_key_nav: config.three_key_navigation && config.only_dedicated_menu_buttons,
        difficulty_color_scheme: config.difficulty_color_scheme,
    }
}

pub(crate) fn select_course_context_view(
    config: &config::app_config::Config,
) -> SelectCourseContextView {
    let session = profile::get_session_snapshot();
    SelectCourseContextView {
        policy: select_course_policy_view(config),
        play_style: session.play_style,
        player_side: session.player_side,
        joined: std::array::from_fn(|idx| {
            session.side_joined(deadsync_profile::player_side_for_index(idx))
        }),
        music_rate: session.music_rate,
    }
}

pub(crate) fn prepare_course_screen() -> select_course::State {
    let config = config::runtime::get();
    let context = select_course_context_view(&config);
    let translated_titles = config.translated_titles;
    let last_course = profile::get()
        .last_played_course(context.play_style)
        .clone();
    let song_packs = get_song_cache().clone();
    let courses = get_course_cache().clone();
    scores::prewarm_select_music_score_caches();
    let chart_type = context.play_style.chart_type();
    let chart_grades: Vec<_> = song_packs
        .iter()
        .flat_map(|pack| pack.songs.iter())
        .flat_map(|song| song.charts.iter())
        .filter(|chart| chart.chart_type.eq_ignore_ascii_case(chart_type))
        .filter_map(|chart| {
            scores::get_machine_record_local(chart.short_hash.as_str()).map(|(_, score)| {
                (
                    chart.short_hash.clone(),
                    score.grade.to_sprite_state() as u8,
                )
            })
        })
        .collect();
    let catalog = PreparedCourseCatalog::new(
        courses,
        &song_packs,
        &scores::played_chart_counts_for_machine(),
        &chart_grades,
        chart_type,
    );
    select_course::init_prepared(
        catalog,
        SelectCoursePresentationInitView {
            translated_titles,
            last_course_path: last_course.course_path.map(PathBuf::from),
            last_course_difficulty: last_course.difficulty_name,
            context,
        },
    )
}

fn prepare(request: PrepareRequest) -> PreparedState {
    match request {
        PrepareRequest::Music(init) => {
            scores::prewarm_select_music_score_caches();
            let init = crate::select_music::prepare_init_view(*init);
            PreparedState::Music(Box::new(select_music::init(init)))
        }
        PrepareRequest::Course => {
            PreparedState::Course(Box::new(prepare_course_screen()))
        }
    }
}
