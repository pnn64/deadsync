use super::*;
use std::sync::Barrier;

#[test]
fn song_video_membership_filters_static_and_matches_exact_paths() {
    let paths = [
        PathBuf::from("overlay.png"),
        PathBuf::from("movie.mp4"),
        PathBuf::from("clip.avi"),
    ];

    let desired = song_video_keys(&paths);
    assert!(!desired.spilled());
    assert!(song_video_key_is_desired("movie.mp4", &desired));
    assert!(song_video_key_is_desired("clip.avi", &desired));
    assert!(!song_video_key_is_desired("overlay.png", &desired));
    assert!(!song_video_key_is_desired("other.mp4", &desired));

    let overflow = (0..INLINE_MEDIA_KEYS + 1)
        .map(|index| PathBuf::from(format!("movie-{index}.mp4")))
        .collect::<Vec<_>>();
    let desired = song_video_keys(&overflow);
    assert!(desired.spilled());
    assert!(song_video_key_is_desired("movie-8.mp4", &desired));
}

#[test]
fn stale_media_extraction_moves_keys_and_retires_values() {
    let mut active = FxHashMap::from_iter([
        ("keep.mp4".to_owned(), 1_u64),
        ("stale-a.mp4".to_owned(), 2),
        ("stale-b.mp4".to_owned(), 3),
    ]);
    let mut retired = Vec::new();
    let mut stale = extract_stale_media(
        &mut active,
        |key, _| key.starts_with("stale"),
        |value| retired.push(value),
    );
    stale.sort();
    retired.sort_unstable();

    assert_eq!(stale.as_slice(), ["stale-a.mp4", "stale-b.mp4"]);
    assert_eq!(retired, [2, 3]);
    assert_eq!(active.len(), 1);
    assert_eq!(active.get("keep.mp4"), Some(&1));
}

struct BlockingPrep {
    value: usize,
    started: Arc<Barrier>,
    release: Arc<Barrier>,
}

fn run_blocking_prep(job: BlockingPrep) -> usize {
    job.started.wait();
    job.release.wait();
    job.value
}

fn recv_blocking_prep(worker: &MediaPrepWorker<BlockingPrep, usize>) -> usize {
    loop {
        match worker.try_recv() {
            Ok(value) => return value,
            Err(mpsc::TryRecvError::Empty) => thread::yield_now(),
            Err(mpsc::TryRecvError::Disconnected) => panic!("bounded worker disconnected"),
        }
    }
}

#[test]
fn media_prep_worker_rejects_work_beyond_its_fixed_capacity() {
    let started = Arc::new(Barrier::new(2));
    let release = Arc::new(Barrier::new(2));
    let mut worker = MediaPrepWorker::new("bounded-test", 1, 1, 1, run_blocking_prep);

    assert!(worker.workers.is_empty());
    assert!(worker.try_submit(BlockingPrep {
        value: 1,
        started: started.clone(),
        release: release.clone(),
    }));
    started.wait();
    assert!(worker.try_submit(BlockingPrep {
        value: 2,
        started: started.clone(),
        release: release.clone(),
    }));
    assert!(!worker.try_submit(BlockingPrep {
        value: 3,
        started: started.clone(),
        release: release.clone(),
    }));
    assert_eq!((worker.accepted, worker.rejected), (2, 1));

    release.wait();
    assert_eq!(recv_blocking_prep(&worker), 1);
    started.wait();
    release.wait();
    assert_eq!(recv_blocking_prep(&worker), 2);
}

#[test]
fn bg_timing_resets_segment() {
    let mut state = DynamicBackgroundState::new(
        "movie".to_owned(),
        1,
        PathBuf::from("movie.mp4"),
        None,
        -3.0,
        1.0,
    );

    sync_bg_video_timing(
        &mut state,
        BgVideoTiming {
            current_sec: 0.0,
            start_sec: Some(-3.0),
            rate: 1.0,
        },
    );
    assert_eq!(state.video_play_time(0.0), 3.0);

    sync_bg_video_timing(
        &mut state,
        BgVideoTiming {
            current_sec: 0.0,
            start_sec: Some(-1.0),
            rate: 0.5,
        },
    );
    assert_eq!(state.video_start_sec(), -1.0);
    assert_eq!(state.video_play_time(1.0), 1.0);
}

#[test]
fn absent_gameplay_background_settles_only_without_pending_state() {
    let timing = BgVideoTiming {
        current_sec: 4.0,
        start_sec: None,
        rate: 1.0,
    };
    let mut media = DynamicMedia::new();

    assert!(!media.gameplay_bg_pending());
    assert!(media.gameplay_background_settled(None, None, false, timing));

    media
        .pending_gameplay_background_preps
        .insert("old.mp4".to_owned());
    assert!(media.gameplay_bg_pending());
    assert!(!media.gameplay_background_settled(None, None, false, timing));
    media.pending_gameplay_background_preps.clear();
    assert!(!media.gameplay_bg_pending());

    media.failed_gameplay_background_key = Some("old.mp4".to_owned());
    assert!(!media.gameplay_background_settled(None, None, false, timing));
}

#[test]
fn video_tick_requires_an_active_decoder() {
    let mut media = DynamicMedia::new();
    assert!(!media.has_active_video());
    assert!(!media.has_gameplay_video());

    media.current_dynamic_background = Some(DynamicBackgroundState::new(
        "background.png".to_owned(),
        1,
        PathBuf::from("background.png"),
        None,
        0.0,
        1.0,
    ));
    assert!(!media.has_active_video());
    assert!(!media.has_gameplay_video());
}

#[test]
fn gameplay_background_settles_static_and_failed_video_posters() {
    let path = Path::new("background.png");
    let key = "background.png";
    let timing = BgVideoTiming {
        current_sec: 12.0,
        start_sec: Some(3.0),
        rate: 1.25,
    };
    let mut media = DynamicMedia::new();
    media.current_dynamic_background = Some(DynamicBackgroundState::new(
        key.to_owned(),
        1,
        path.to_path_buf(),
        None,
        0.0,
        1.0,
    ));

    assert!(media.gameplay_background_settled(Some(path), Some(key), false, timing));
    assert!(!media.gameplay_background_settled(
        Some(Path::new("next.png")),
        Some("next.png"),
        false,
        timing,
    ));
    assert!(!media.gameplay_background_settled(Some(path), Some(key), true, timing));

    media.failed_gameplay_background_key = Some(key.to_owned());
    assert!(media.gameplay_background_settled(Some(path), Some(key), true, timing));

    media
        .pending_gameplay_background_preps
        .insert(key.to_owned());
    assert!(!media.gameplay_background_settled(Some(path), Some(key), true, timing));
}

#[test]
fn settled_banner_request_skips_until_paths_or_mode_change() {
    let paths = [Path::new("p1.mp4"), Path::new("p2.webm")];
    let mut media = DynamicMedia::new();

    assert!(media.banner_sync_pending());
    assert!(media.banner_video_request.begin(&paths, true));
    media.banner_video_request.settled = true;
    assert!(!media.banner_sync_pending());
    assert!(!media.banner_video_request.begin(&paths, true));
    assert!(media.banner_video_request.begin(&paths, false));
    assert!(media.banner_sync_pending());

    let changed = [Path::new("p1.mp4"), Path::new("p3.avi")];
    media.banner_video_request.settled = true;
    assert!(media.banner_video_request.begin(&changed, false));
}

#[test]
fn banner_request_cache_is_bounded_and_ignores_static_art() {
    let videos = (0..=MAX_CACHED_BANNER_VIDEO_PATHS)
        .map(|index| PathBuf::from(format!("banner-{index}.mp4")))
        .collect::<Vec<_>>();
    let paths = videos.iter().map(PathBuf::as_path).collect::<Vec<_>>();
    let mut request = BannerVideoRequest::default();

    assert!(request.begin(&paths, true));
    assert!(!request.cacheable);
    assert!(request.paths.is_empty());

    let mixed = [Path::new("banner.png"), Path::new("banner.mp4")];
    assert!(request.begin(&mixed, true));
    assert_eq!(request.paths.as_slice(), [PathBuf::from("banner.mp4")]);
}

#[test]
fn banner_request_settles_only_after_pending_prep_finishes() {
    let path = Path::new("banner.mp4");
    let paths = [path];
    let mut media = DynamicMedia::new();
    assert!(media.banner_video_request.begin(&paths, true));
    media
        .banner_video_preps
        .insert(path.to_path_buf(), BannerVideoPrepState::pending(true));

    media.finish_banner_video_request(&paths, true);
    assert!(!media.banner_video_request.settled);

    media
        .banner_video_preps
        .insert(path.to_path_buf(), BannerVideoPrepState::failed(true));
    media.finish_banner_video_request(&paths, true);
    assert!(media.banner_video_request.settled);
}

#[test]
fn shared_dynamic_key_stays_until_last_owner_releases_it() {
    let mut assets = RenderAssets::new();
    let mut media = DynamicMedia::new();
    let key = "shared.mp4".to_string();
    let path = PathBuf::from(&key);

    assets.reserve_texture_handle(key.clone());
    media.current_dynamic_banner = Some(DynamicBannerState {
        key: Arc::from(key.as_str()),
        path: path.clone(),
    });
    media.current_dynamic_background = Some(DynamicBackgroundState::new(
        key.clone(),
        1,
        path,
        None,
        0.0,
        1.0,
    ));

    media.current_dynamic_banner = None;
    let removed = media.take_releasable_texture(&mut assets, &key);

    assert!(removed.is_none());
    assert!(assets.has_texture_key(&key));
}

#[test]
fn last_dynamic_owner_releases_texture_mapping() {
    let mut assets = RenderAssets::new();
    let mut media = DynamicMedia::new();
    let key = "banner.mp4".to_string();
    let path = PathBuf::from(&key);

    assets.reserve_texture_handle(key.clone());
    media.current_dynamic_banner = Some(DynamicBannerState {
        key: Arc::from(key.as_str()),
        path,
    });

    media.current_dynamic_banner = None;
    let removed = media.take_releasable_texture(&mut assets, &key);

    assert!(removed.is_none());
    assert!(!assets.has_texture_key(&key));
}

#[test]
fn outgoing_banner_owns_its_texture_until_expiry_even_after_reselection() {
    let mut assets = RenderAssets::new();
    let mut media = DynamicMedia::new();
    let key = Arc::<str>::from("banner.png");
    assets.reserve_texture_handle(key.to_string());
    let replaced_at = Instant::now();
    let lifetime = Duration::from_millis(500);
    media.outgoing_banners.push(OutgoingBanner {
        key: Arc::clone(&key),
        replaced_at,
        lifetime,
    });
    media.take_releasable_texture(&mut assets, &key);
    assert!(assets.has_texture_key(&key));
    let outgoing = media.outgoing_banner_views(replaced_at + lifetime / 2);
    let sample = outgoing[0].unwrap();
    assert!(Arc::ptr_eq(sample.texture, &key));
    assert_eq!(sample.elapsed_seconds, 0.25);
    assert!(media.outgoing_banner_views(replaced_at + lifetime)[0].is_none());

    media.current_dynamic_banner = Some(DynamicBannerState {
        key: Arc::clone(&key),
        path: PathBuf::from(key.as_ref()),
    });
    let previous = media.outgoing_banners.pop().unwrap();
    media.take_releasable_texture(&mut assets, &previous.key);
    assert!(assets.has_texture_key(&key));
    media.current_dynamic_banner = None;
    media.take_releasable_texture(&mut assets, &key);
    assert!(!assets.has_texture_key(&key));
}

#[test]
fn profile_avatar_counts_as_dynamic_texture_owner() {
    let mut media = DynamicMedia::new();
    let key = "avatar.png".to_string();
    media.current_profile_avatars[0] = Some((key.clone(), PathBuf::from(&key)));
    assert!(media.texture_key_in_use(&key));
}

#[test]
fn gameplay_background_pool_counts_as_dynamic_texture_owner() {
    let mut assets = RenderAssets::new();
    let mut media = DynamicMedia::new();
    let key = "queued-bg.mp4".to_string();

    assets.reserve_texture_handle(key.clone());
    let paths = [PathBuf::from(&key)];
    let stale = media
        .gameplay_background_keys
        .reconcile_paths(paths.iter(), |_| {});
    media.gameplay_background_keys.recycle_stale(stale);

    let removed = media.take_releasable_texture(&mut assets, &key);

    assert!(removed.is_none());
    assert!(assets.has_texture_key(&key));
}

#[test]
fn song_lua_video_key_counts_as_dynamic_texture_owner() {
    let mut assets = RenderAssets::new();
    let mut media = DynamicMedia::new();
    let key = "overlay.avi".to_string();

    assets.reserve_texture_handle(key.clone());
    media.failed_song_lua_video_keys.insert(key.clone());

    let removed = media.take_releasable_texture(&mut assets, &key);

    assert!(removed.is_none());
    assert!(assets.has_texture_key(&key));
}

#[test]
fn failed_banner_video_prep_saturates_until_the_request_changes() {
    let mut assets = RenderAssets::new();
    let mut media = DynamicMedia::new();
    let key = "banner.mp4".to_string();
    media
        .banner_video_preps
        .insert(PathBuf::from(&key), BannerVideoPrepState::pending(false));
    media
        .banner_video_prep
        .send_test_result(BannerVideoPrepResult::Failed {
            path: PathBuf::from(&key),
            looped: false,
            msg: "failed".to_string(),
        });

    media.drain_banner_video_preps(&mut assets, Some(Path::new(&key)), false);

    assert_eq!(
        media.banner_video_preps.get(Path::new(&key)),
        Some(&BannerVideoPrepState::failed(false))
    );
    assert!(!media.active_banner_videos.contains_key(&key));

    media.retain_banner_video_prep(None, false);
    assert!(!media.banner_video_preps.contains_key(Path::new(&key)));
}

#[test]
fn banner_completion_bursts_drain_under_a_per_frame_budget() {
    let mut assets = RenderAssets::new();
    let mut media = DynamicMedia::new();
    let paths: Vec<PathBuf> = (0..5)
        .map(|index| PathBuf::from(format!("stale-{index}.mp4")))
        .collect();
    for path in &paths {
        media
            .banner_video_preps
            .insert(path.clone(), BannerVideoPrepState::pending(false));
    }
    for path in &paths[..MAX_MEDIA_COMPLETIONS_PER_FRAME] {
        media
            .banner_video_prep
            .send_test_result(BannerVideoPrepResult::Failed {
                path: path.clone(),
                looped: false,
                msg: "stale".to_string(),
            });
    }

    media.drain_banner_video_preps(&mut assets, None, false);
    assert_eq!(media.banner_video_preps.len(), 3);

    for path in &paths[MAX_MEDIA_COMPLETIONS_PER_FRAME..MAX_MEDIA_COMPLETIONS_PER_FRAME * 2] {
        media
            .banner_video_prep
            .send_test_result(BannerVideoPrepResult::Failed {
                path: path.clone(),
                looped: false,
                msg: "stale".to_string(),
            });
    }
    media.drain_banner_video_preps(&mut assets, None, false);
    assert_eq!(media.banner_video_preps.len(), 1);

    media
        .banner_video_prep
        .send_test_result(BannerVideoPrepResult::Failed {
            path: paths[4].clone(),
            looped: false,
            msg: "stale".to_string(),
        });
    media.drain_banner_video_preps(&mut assets, None, false);
    assert!(media.banner_video_preps.is_empty());
    assert!(media.banner_video_prep.try_recv().is_err());
}

#[test]
fn stale_banner_prep_result_keeps_new_playback_request_pending() {
    let mut assets = RenderAssets::new();
    let mut media = DynamicMedia::new();
    let path = PathBuf::from("banner.mp4");
    media
        .banner_video_preps
        .insert(path.clone(), BannerVideoPrepState::pending(false));
    media
        .banner_video_prep
        .send_test_result(BannerVideoPrepResult::Failed {
            path: path.clone(),
            looped: true,
            msg: "stale failure".to_string(),
        });

    media.drain_banner_video_preps(&mut assets, Some(&path), false);

    assert_eq!(
        media.banner_video_preps.get(&path),
        Some(&BannerVideoPrepState::pending(false))
    );
}
