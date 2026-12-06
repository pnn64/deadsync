use crate::{media_cache, open_image_fallback, register_texture_dims};
use deadlib_assets::{AssetManager, dynamic};
use deadlib_render_core::{SamplerDesc, TextureBackend, TextureHandle};
use deadlib_video as video;
use deadsync_chart::{SongBackgroundChange, SongBackgroundChangeTarget, SongData};
use deadlib_image::RgbaImage;
use deadlib_hash::FxHashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub struct DynamicVideoState {
    pub player: video::Player,
    pub upload_handle: TextureHandle,
    pub started_at: Option<Instant>,
    pub path: PathBuf,
    pub looped: bool,
}

pub struct PreparedBannerVideo {
    pub key: String,
    pub path: PathBuf,
    pub poster: RgbaImage,
    pub player: video::Player,
    pub looped: bool,
}

pub enum BannerVideoPrepResult {
    Ready(Box<PreparedBannerVideo>),
    Failed {
        path: PathBuf,
        looped: bool,
        msg: String,
    },
}

pub struct PreparedGameplayBackground {
    pub key: String,
    pub path: PathBuf,
    pub player: video::Player,
}

pub enum GameplayBackgroundPrepResult {
    Ready(PreparedGameplayBackground),
    Failed {
        key: String,
        path: PathBuf,
        msg: String,
    },
}

pub struct PreparedSongLuaVideo {
    pub key: String,
    pub player: video::Player,
    pub poster: Result<Option<RgbaImage>, String>,
}

pub enum SongLuaVideoPrepResult {
    Ready(Box<PreparedSongLuaVideo>),
    FailedOpen { key: String, msg: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DynamicImageTextureError {
    Load(String),
    Create(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackgroundTextureError {
    OpenVideo(String),
    CreateVideo(String),
    LoadPoster(String),
    CreatePoster(String),
    OpenImage(String),
    CreateImage(String),
}

#[must_use]
pub fn cdtitle_texture_key(path: &Path) -> String {
    let path_key = path.to_string_lossy();
    format!("__cdtitle::{path_key}")
}

#[must_use]
pub fn path_texture_key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn texture_key_set<'a, I>(paths: I) -> FxHashSet<String>
where
    I: IntoIterator<Item = &'a PathBuf>,
{
    paths
        .into_iter()
        .map(|path| path_texture_key(path))
        .collect()
}

pub fn replace_texture_key_set(
    current: &mut FxHashSet<String>,
    next: FxHashSet<String>,
) -> Vec<String> {
    let stale_count = current.iter().filter(|key| !next.contains(*key)).count();
    if stale_count == 0 {
        *current = next;
        return Vec::new();
    }
    let mut stale = Vec::with_capacity(stale_count);
    stale.extend(current.extract_if(|key| !next.contains(key)));
    *current = next;
    stale
}

/// Reusable ownership boundary for texture keys that change as a set.
///
/// The current and scratch hash tables alternate roles so their bucket
/// allocations survive reconciliation. Keys retained by the next request are
/// moved between those tables without rebuilding their strings. Removed keys
/// are returned in a reusable vector that the owner can recycle after
/// destroying their textures. The owner supplies all paths for one logical
/// request from one thread; this type performs no synchronization or I/O.
/// Capacity is bounded by the largest reconciled request and destruction
/// occurs when that owner drops the reconciler.
#[derive(Default)]
pub struct TextureKeySetReconciler {
    current: FxHashSet<String>,
    scratch: FxHashSet<String>,
    stale: Vec<String>,
}

impl TextureKeySetReconciler {
    #[inline(always)]
    #[must_use]
    pub fn len(&self) -> usize {
        self.current.len()
    }

    #[inline(always)]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.current.is_empty()
    }

    #[inline(always)]
    #[must_use]
    pub fn contains(&self, key: &str) -> bool {
        self.current.contains(key)
    }

    #[inline(always)]
    #[must_use]
    pub const fn keys(&self) -> &FxHashSet<String> {
        &self.current
    }

    fn begin(&mut self, capacity: usize) {
        self.scratch.clear();
        self.scratch.reserve(capacity);
        self.stale.clear();
    }

    fn insert_path(&mut self, path: &Path) -> bool {
        let borrowed = path.to_string_lossy();
        if self.scratch.contains(borrowed.as_ref()) {
            return false;
        }
        let key = self
            .current
            .take(borrowed.as_ref())
            .unwrap_or_else(|| borrowed.into_owned());
        self.scratch.insert(key);
        true
    }

    fn finish(&mut self) -> Vec<String> {
        self.stale.extend(self.current.drain());
        std::mem::swap(&mut self.current, &mut self.scratch);
        std::mem::take(&mut self.stale)
    }

    /// Reconcile an arbitrary path set and visit each unique requested path.
    ///
    /// The returned stale keys remain unique because the source is a set. Call
    /// [`Self::recycle_stale`] after consuming them to retain the vector's
    /// allocation for the next change.
    #[must_use]
    pub fn reconcile_paths<'a, I>(
        &mut self,
        paths: I,
        mut visit_unique: impl FnMut(&'a PathBuf),
    ) -> Vec<String>
    where
        I: IntoIterator<Item = &'a PathBuf>,
    {
        let paths = paths.into_iter();
        let capacity = paths.size_hint().1.unwrap_or(paths.size_hint().0);
        self.begin(capacity);
        for path in paths {
            if self.insert_path(path) {
                visit_unique(path);
            }
        }
        self.finish()
    }

    /// Reconcile every gameplay-owned background and foreground media path.
    #[must_use]
    pub fn reconcile_gameplay_media(
        &mut self,
        song: &SongData,
        gameplay_background_changes: &[SongBackgroundChange],
    ) -> Vec<String> {
        self.begin(gameplay_media_path_capacity(
            song,
            gameplay_background_changes,
        ));
        for_each_gameplay_media_path(song, gameplay_background_changes, |path| {
            self.insert_path(path);
        });
        self.finish()
    }

    /// Return an emptied stale-key vector so its capacity can be reused.
    pub fn recycle_stale(&mut self, mut stale: Vec<String>) {
        stale.clear();
        self.stale = stale;
    }

    /// Move all current keys out during owner teardown.
    #[must_use]
    pub fn take_keys(&mut self) -> FxHashSet<String> {
        std::mem::take(&mut self.current)
    }
}

#[must_use]
pub fn dynamic_video_path_in_set(path: &Path, desired_paths: &[&Path]) -> bool {
    dynamic::is_dynamic_video_path(path)
        && desired_paths
            .iter()
            .any(|desired| path == *desired && dynamic::is_dynamic_video_path(desired))
}

fn for_each_gameplay_media_path<'a>(
    song: &'a SongData,
    gameplay_background_changes: &'a [SongBackgroundChange],
    mut visit: impl FnMut(&'a PathBuf),
) {
    if let Some(path) = song.background_path.as_ref() {
        visit(path);
    }
    for change in gameplay_background_changes {
        visit_bgchange_paths(change, &mut visit);
    }
    for change in &song.background_layer2_changes {
        visit_bgchange_paths(change, &mut visit);
    }
    for change in &song.foreground_changes {
        visit(&change.path);
    }
}

#[must_use]
fn gameplay_media_path_capacity(
    song: &SongData,
    gameplay_background_changes: &[SongBackgroundChange],
) -> usize {
    let second_files = gameplay_background_changes
        .iter()
        .chain(&song.background_layer2_changes)
        .filter(|change| change.file2.is_some())
        .count();
    1usize
        .saturating_add(gameplay_background_changes.len())
        .saturating_add(song.background_layer2_changes.len())
        .saturating_add(song.foreground_changes.len())
        .saturating_add(second_files)
}

#[must_use]
pub fn gameplay_media_paths<'a>(
    song: &'a SongData,
    gameplay_background_changes: &'a [SongBackgroundChange],
) -> Vec<&'a PathBuf> {
    let mut paths = Vec::with_capacity(gameplay_media_path_capacity(
        song,
        gameplay_background_changes,
    ));
    for_each_gameplay_media_path(song, gameplay_background_changes, |path| paths.push(path));
    paths
}

#[must_use]
pub fn gameplay_media_key_set(
    song: &SongData,
    gameplay_background_changes: &[SongBackgroundChange],
) -> FxHashSet<String> {
    let mut keys = FxHashSet::with_capacity_and_hasher(
        gameplay_media_path_capacity(song, gameplay_background_changes),
        deadlib_hash::FxBuildHasher,
    );
    for_each_gameplay_media_path(song, gameplay_background_changes, |path| {
        let key = path.to_string_lossy();
        if !keys.contains(key.as_ref()) {
            keys.insert(key.into_owned());
        }
    });
    keys
}

fn visit_bgchange_paths<'a>(change: &'a SongBackgroundChange, visit: &mut impl FnMut(&'a PathBuf)) {
    if let SongBackgroundChangeTarget::File(path) = &change.target {
        visit(path);
    }
    if let Some(path) = change.file2.as_ref() {
        visit(path);
    }
}

pub fn create_cdtitle_texture<B: TextureBackend<RgbaImage = deadlib_image::RgbaImage>>(
    assets: &mut AssetManager<B::Texture>,
    backend: &mut B,
    path: &Path,
    cache_options: dynamic::BannerCacheOptions,
) -> Result<String, DynamicImageTextureError> {
    let rgba =
        media_cache::load_cdtitle_source_rgba(path, cache_options).map_err(DynamicImageTextureError::Load)?;
    let texture = backend
        .create_texture(&rgba, SamplerDesc::default())
        .map_err(|e| DynamicImageTextureError::Create(e.to_string()))?;
    let key = cdtitle_texture_key(path);
    assets.set_texture_for_key(backend, key.clone(), texture, rgba.width(), rgba.height());
    register_texture_dims(&key, rgba.width(), rgba.height());
    Ok(key)
}

pub fn create_inserted_banner_texture<B: TextureBackend<RgbaImage = deadlib_image::RgbaImage>>(
    assets: &mut AssetManager<B::Texture>,
    backend: &mut B,
    path: &Path,
    cache_options: dynamic::BannerCacheOptions,
) -> Result<String, DynamicImageTextureError> {
    let rgba =
        media_cache::load_banner_source_rgba(path, cache_options).map_err(DynamicImageTextureError::Load)?;
    let texture = backend
        .create_texture(&rgba, SamplerDesc::default())
        .map_err(|e| DynamicImageTextureError::Create(e.to_string()))?;
    let key = path_texture_key(path);
    assets.set_texture_for_key(backend, key.clone(), texture, rgba.width(), rgba.height());
    register_texture_dims(&key, rgba.width(), rgba.height());
    Ok(key)
}

pub fn set_banner_texture_for_path<B: TextureBackend<RgbaImage = deadlib_image::RgbaImage>>(
    assets: &mut AssetManager<B::Texture>,
    backend: &mut B,
    path: &Path,
    cache_options: dynamic::BannerCacheOptions,
) -> Result<String, DynamicImageTextureError> {
    let rgba =
        media_cache::load_banner_source_rgba(path, cache_options).map_err(DynamicImageTextureError::Load)?;
    let texture = backend
        .create_texture(&rgba, SamplerDesc::default())
        .map_err(|e| DynamicImageTextureError::Create(e.to_string()))?;
    let key = path_texture_key(path);
    assets.set_texture_for_key(backend, key.clone(), texture, rgba.width(), rgba.height());
    register_texture_dims(&key, rgba.width(), rgba.height());
    Ok(key)
}

pub fn start_background_video(path: &Path) -> Result<video::Player, String> {
    video::open_player(path, true)
}

pub fn set_video_background_texture<B: TextureBackend<RgbaImage = deadlib_image::RgbaImage>>(
    assets: &mut AssetManager<B::Texture>,
    backend: &mut B,
    path: &Path,
    video_started_at_sec: f32,
    video_rate: f32,
) -> Result<(String, DynamicBackgroundState), BackgroundTextureError> {
    let video = video::open(path, true).map_err(BackgroundTextureError::OpenVideo)?;
    let texture = backend
        .create_texture(&video.poster, SamplerDesc::default())
        .map_err(|e| BackgroundTextureError::CreateVideo(e.to_string()))?;
    let key = path_texture_key(path);
    let upload_handle = assets.set_texture_for_key(
        backend,
        key.clone(),
        texture,
        video.info.width,
        video.info.height,
    );
    register_texture_dims(&key, video.info.width, video.info.height);
    let state = DynamicBackgroundState::new(
        key.clone(),
        upload_handle,
        path.to_path_buf(),
        Some(video.player),
        video_started_at_sec,
        video_rate,
    );
    Ok((key, state))
}

pub fn set_video_background_poster_texture<B: TextureBackend<RgbaImage = deadlib_image::RgbaImage>>(
    assets: &mut AssetManager<B::Texture>,
    backend: &mut B,
    path: &Path,
    video_started_at_sec: f32,
    video_rate: f32,
) -> Result<(String, DynamicBackgroundState), BackgroundTextureError> {
    let rgba = video::load_poster(path).map_err(BackgroundTextureError::LoadPoster)?;
    let texture = backend
        .create_texture(&rgba, SamplerDesc::default())
        .map_err(|e| BackgroundTextureError::CreatePoster(e.to_string()))?;
    let key = path_texture_key(path);
    let upload_handle =
        assets.set_texture_for_key(backend, key.clone(), texture, rgba.width(), rgba.height());
    register_texture_dims(&key, rgba.width(), rgba.height());
    let state = DynamicBackgroundState::new(
        key.clone(),
        upload_handle,
        path.to_path_buf(),
        None,
        video_started_at_sec,
        video_rate,
    );
    Ok((key, state))
}

pub fn set_image_background_texture<B: TextureBackend<RgbaImage = deadlib_image::RgbaImage>>(
    assets: &mut AssetManager<B::Texture>,
    backend: &mut B,
    path: &Path,
    video_started_at_sec: f32,
    video_rate: f32,
) -> Result<(String, DynamicBackgroundState), BackgroundTextureError> {
    let rgba = open_image_fallback(path)
        .map_err(|e| BackgroundTextureError::OpenImage(e.to_string()))?;
    let texture = backend
        .create_texture(&rgba, SamplerDesc::default())
        .map_err(|e| BackgroundTextureError::CreateImage(e.to_string()))?;
    let key = path_texture_key(path);
    let upload_handle =
        assets.set_texture_for_key(backend, key.clone(), texture, rgba.width(), rgba.height());
    register_texture_dims(&key, rgba.width(), rgba.height());
    let state = DynamicBackgroundState::new(
        key.clone(),
        upload_handle,
        path.to_path_buf(),
        None,
        video_started_at_sec,
        video_rate,
    );
    Ok((key, state))
}

pub struct DynamicBackgroundState {
    pub key: String,
    pub upload_handle: TextureHandle,
    pub path: PathBuf,
    pub video: Option<video::Player>,
    video_start_sec: f32,
    video_timing: dynamic::DynamicVideoTiming,
}

impl DynamicBackgroundState {
    #[must_use]
    pub const fn new(
        key: String,
        upload_handle: TextureHandle,
        path: PathBuf,
        video: Option<video::Player>,
        video_start_sec: f32,
        video_rate: f32,
    ) -> Self {
        Self {
            key,
            upload_handle,
            path,
            video,
            video_start_sec,
            video_timing: dynamic::DynamicVideoTiming::new(video_start_sec, video_rate),
        }
    }

    #[must_use]
    pub fn video_play_time(&self, gameplay_time_sec: f32) -> f32 {
        self.video_timing.play_time(gameplay_time_sec)
    }

    pub fn set_video_rate(&mut self, video_rate: f32, gameplay_time_sec: f32) {
        self.video_timing.set_rate(video_rate, gameplay_time_sec);
    }

    pub fn attach_video(&mut self, player: video::Player) {
        if let Some(old) = self.video.replace(player) {
            retire_video_player(old);
        }
    }

    pub fn reset_video(&mut self, video_start_sec: f32, video_rate: f32) {
        retire_video_player_opt(self.video.take());
        self.video_start_sec = video_start_sec;
        self.video_timing = dynamic::DynamicVideoTiming::new(video_start_sec, video_rate);
    }

    #[must_use]
    pub const fn video_rate(&self) -> f32 {
        self.video_timing.rate()
    }

    #[must_use]
    pub const fn video_start_sec(&self) -> f32 {
        self.video_start_sec
    }
}

#[must_use]
pub fn prepare_banner_video(
    key: String,
    path: PathBuf,
    looped: bool,
    cache_options: dynamic::BannerCacheOptions,
) -> BannerVideoPrepResult {
    if !cache_options.enabled {
        return match video::open(&path, looped) {
            Ok(video) => BannerVideoPrepResult::Ready(Box::new(PreparedBannerVideo {
                key,
                path,
                poster: video.poster,
                player: video.player,
                looped,
            })),
            Err(msg) => BannerVideoPrepResult::Failed { path, looped, msg },
        };
    }

    let poster = match media_cache::load_banner_source_rgba(&path, cache_options) {
        Ok(rgba) => rgba,
        Err(msg) => {
            return BannerVideoPrepResult::Failed { path, looped, msg };
        }
    };
    let player = match video::open_player(&path, looped) {
        Ok(player) => player,
        Err(msg) => {
            return BannerVideoPrepResult::Failed { path, looped, msg };
        }
    };
    BannerVideoPrepResult::Ready(Box::new(PreparedBannerVideo {
        key,
        path,
        poster,
        player,
        looped,
    }))
}

#[must_use]
pub fn prepare_gameplay_background(key: String, path: PathBuf) -> GameplayBackgroundPrepResult {
    match video::open_player(&path, true) {
        Ok(player) => {
            GameplayBackgroundPrepResult::Ready(PreparedGameplayBackground { key, path, player })
        }
        Err(msg) => GameplayBackgroundPrepResult::Failed { key, path, msg },
    }
}

pub fn prepare_song_lua_video(path: &Path, load_poster: bool) -> SongLuaVideoPrepResult {
    let key = path_texture_key(path);
    let player = match video::open_player(path, true) {
        Ok(player) => player,
        Err(msg) => return SongLuaVideoPrepResult::FailedOpen { key, msg },
    };
    let poster = if load_poster {
        video::load_poster(path).map(Some)
    } else {
        Ok(None)
    };
    SongLuaVideoPrepResult::Ready(Box::new(PreparedSongLuaVideo {
        key,
        player,
        poster,
    }))
}

pub fn retire_video_player(player: video::Player) {
    player.retire_async();
}

pub fn retire_video_player_opt(player: Option<video::Player>) {
    if let Some(player) = player {
        retire_video_player(player);
    }
}

#[must_use]
pub fn retire_dynamic_background_state(mut state: DynamicBackgroundState) -> String {
    retire_video_player_opt(state.video.take());
    state.key
}

pub fn retire_dynamic_video_state(state: DynamicVideoState) {
    retire_video_player(state.player);
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadsync_chart::{SongBackgroundChange, SongForegroundChange};
    use std::collections::HashSet;

    #[test]
    fn gameplay_media_key_set_includes_song_and_bgchange_paths() {
        let mut song = test_song();
        song.background_path = Some(PathBuf::from("base.png"));
        song.background_layer2_changes.push({
            let mut change = SongBackgroundChange::new(
                8.0,
                SongBackgroundChangeTarget::File("layer.png".into()),
            );
            change.file2 = Some("layer2.png".into());
            change
        });
        song.foreground_changes.push(SongForegroundChange {
            start_beat: 16.0,
            path: "fg.png".into(),
        });
        let mut gameplay_changes = vec![{
            let mut change =
                SongBackgroundChange::new(4.0, SongBackgroundChangeTarget::File("game.png".into()));
            change.file2 = Some("game2.png".into());
            change
        }];
        gameplay_changes.push(SongBackgroundChange::new(
            12.0,
            SongBackgroundChangeTarget::File("game.png".into()),
        ));

        let keys = gameplay_media_key_set(&song, &gameplay_changes);

        assert_eq!(keys.len(), 6);
        for expected in [
            "base.png",
            "game.png",
            "game2.png",
            "layer.png",
            "layer2.png",
            "fg.png",
        ] {
            assert!(keys.contains(expected));
        }
    }

    #[test]
    fn bg_timing_uses_neg_start() {
        let mut state = DynamicBackgroundState::new(
            "movie".to_owned(),
            1,
            PathBuf::from("movie.mp4"),
            None,
            -3.0,
            1.0,
        );

        assert_eq!(state.video_start_sec(), -3.0);
        assert_eq!(state.video_play_time(-2.0), 1.0);
        assert_eq!(state.video_play_time(0.0), 3.0);

        state.set_video_rate(2.0, 0.0);
        assert_eq!(state.video_start_sec(), -3.0);
        assert_eq!(state.video_play_time(1.0), 5.0);

        state.reset_video(-1.0, 0.5);
        assert_eq!(state.video_start_sec(), -1.0);
        assert_eq!(state.video_play_time(1.0), 1.0);
    }

    #[test]
    fn gameplay_media_paths_match_order_and_exact_capacity() {
        let mut song = test_song();
        song.background_path = Some(PathBuf::from("base.png"));
        song.foreground_changes.push(SongForegroundChange {
            start_beat: 16.0,
            path: "fg.png".into(),
        });
        let gameplay_changes = vec![{
            let mut change =
                SongBackgroundChange::new(4.0, SongBackgroundChangeTarget::File("game.png".into()));
            change.file2 = Some("mask.png".into());
            change
        }];
        let paths = gameplay_media_paths(&song, &gameplay_changes);

        let keys: Vec<_> = paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        assert_eq!(keys, vec!["base.png", "game.png", "mask.png", "fg.png"]);
        assert_eq!(paths.capacity(), paths.len());
    }

    #[test]
    fn texture_key_set_dedupes_paths() {
        let paths = [
            PathBuf::from("a.png"),
            PathBuf::from("b.png"),
            PathBuf::from("a.png"),
        ];
        let keys = texture_key_set(paths.iter());

        assert_eq!(keys.len(), 2);
        assert!(keys.contains("a.png"));
        assert!(keys.contains("b.png"));
    }

    #[test]
    fn fast_texture_key_set_matches_standard_membership() {
        let paths = [
            PathBuf::from("Pack A/Song 1/banner.png"),
            PathBuf::from("Pack B/Song 2/movie.mp4"),
            PathBuf::from("Pack A/Song 1/banner.png"),
            PathBuf::from("Pack C/Song 3/background.jpg"),
        ];
        let expected = paths
            .iter()
            .map(|path| path_texture_key(path))
            .collect::<HashSet<_>>();
        let actual = texture_key_set(paths.iter());

        assert_eq!(actual.len(), expected.len());
        assert!(expected.iter().all(|key| actual.contains(key)));
    }

    #[test]
    fn replace_texture_key_set_returns_stale_keys() {
        let mut current = ["a.png".to_string(), "b.png".to_string()]
            .into_iter()
            .collect::<FxHashSet<_>>();
        let next = ["b.png".to_string(), "c.png".to_string()]
            .into_iter()
            .collect::<FxHashSet<_>>();

        let mut stale = replace_texture_key_set(&mut current, next);
        stale.sort();

        assert_eq!(stale, ["a.png".to_string()]);
        assert!(current.contains("b.png"));
        assert!(current.contains("c.png"));
        assert!(!current.contains("a.png"));
    }

    #[test]
    fn replace_texture_key_set_returns_empty_for_same_membership() {
        let mut current = ["a.png".to_string(), "b.png".to_string()]
            .into_iter()
            .collect::<FxHashSet<_>>();
        let next = current.clone();

        let stale = replace_texture_key_set(&mut current, next);

        assert!(stale.is_empty());
        assert_eq!(current.len(), 2);
        assert!(current.contains("a.png"));
        assert!(current.contains("b.png"));
    }

    #[test]
    fn texture_key_reconciler_moves_retained_strings_and_dedupes_paths() {
        let first = [PathBuf::from("a.png"), PathBuf::from("b.png")];
        let mut keys = TextureKeySetReconciler::default();
        let stale = keys.reconcile_paths(first.iter(), |_| {});
        keys.recycle_stale(stale);
        let retained_ptr = keys.current.get("a.png").unwrap().as_ptr();

        let second = [
            PathBuf::from("a.png"),
            PathBuf::from("c.png"),
            PathBuf::from("a.png"),
        ];
        let mut visited = Vec::new();
        let mut stale = keys.reconcile_paths(second.iter(), |path| visited.push(path.clone()));

        assert_eq!(visited, [PathBuf::from("a.png"), PathBuf::from("c.png")]);
        assert_eq!(stale, ["b.png"]);
        assert_eq!(keys.current.len(), 2);
        assert_eq!(keys.current.get("a.png").unwrap().as_ptr(), retained_ptr);
        assert!(keys.current.contains("c.png"));
        stale.clear();
        keys.recycle_stale(stale);
    }

    #[test]
    fn gameplay_reconciler_matches_direct_key_set() {
        let mut song = test_song();
        song.background_path = Some(PathBuf::from("base.png"));
        song.foreground_changes.push(SongForegroundChange {
            start_beat: 16.0,
            path: "fg.png".into(),
        });
        let changes = vec![{
            let mut change =
                SongBackgroundChange::new(4.0, SongBackgroundChangeTarget::File("game.png".into()));
            change.file2 = Some("mask.png".into());
            change
        }];
        let expected = gameplay_media_key_set(&song, &changes);
        let mut actual = TextureKeySetReconciler::default();

        let stale = actual.reconcile_gameplay_media(&song, &changes);

        assert!(stale.is_empty());
        assert_eq!(actual.keys(), &expected);
    }

    #[test]
    fn texture_key_reconciler_recycles_tables_and_stale_buffer() {
        let first = (0..32)
            .map(|index| PathBuf::from(format!("first-{index:02}.png")))
            .collect::<Vec<_>>();
        let second = (16..48)
            .map(|index| PathBuf::from(format!("first-{index:02}.png")))
            .collect::<Vec<_>>();
        let mut keys = TextureKeySetReconciler::default();
        let stale = keys.reconcile_paths(first.iter(), |_| {});
        keys.recycle_stale(stale);
        let mut stale = keys.reconcile_paths(second.iter(), |_| {});
        let stale_capacity = stale.capacity();
        stale.clear();
        keys.recycle_stale(stale);
        let table_capacities = (keys.current.capacity(), keys.scratch.capacity());

        let mut stale = keys.reconcile_paths(first.iter(), |_| {});

        assert_eq!(stale.len(), 16);
        assert_eq!(stale.capacity(), stale_capacity);
        assert_eq!(
            (keys.scratch.capacity(), keys.current.capacity()),
            table_capacities
        );
        stale.clear();
        keys.recycle_stale(stale);
    }

    #[test]
    fn dynamic_video_path_in_set_requires_video_path_match() {
        let desired = [PathBuf::from("movie.mp4"), PathBuf::from("still.png")];
        let desired = desired.each_ref().map(PathBuf::as_path);

        assert!(dynamic_video_path_in_set(Path::new("movie.mp4"), &desired));
        assert!(!dynamic_video_path_in_set(Path::new("still.png"), &desired));
        assert!(!dynamic_video_path_in_set(Path::new("other.mp4"), &desired));
    }

    fn test_song() -> SongData {
        SongData {
            simfile_path: PathBuf::from("Songs/Test/test.ssc"),
            title: "Test".to_string(),
            subtitle: String::new(),
            translit_title: "Test".to_string(),
            translit_subtitle: String::new(),
            artist: String::new(),
            translit_artist: String::new(),
            genre: String::new(),
            banner_path: None,
            background_path: None,
            background_changes: Vec::new(),
            background_layer2_changes: Vec::new(),
            foreground_changes: Vec::new(),
            background_lua_changes: Vec::new(),
            foreground_lua_changes: Vec::new(),
            has_lua: false,
            cdtitle_path: None,
            music_path: None,
            display_bpm: String::new(),
            offset: 0.0,
            sample_start: None,
            sample_length: None,
            min_bpm: 0.0,
            max_bpm: 0.0,
            normalized_bpms: String::new(),
            song_timing: None,
            music_length_seconds: 0.0,
            first_second: 0.0,
            total_length_seconds: 0,
            precise_last_second_seconds: 0.0,
            precise_note_first_second_seconds: None,
            precise_note_last_second_seconds: None,
            last_second_hint: 0.0,
            charts: Vec::new(),
        }
    }
}
