pub mod audio_folder;
pub mod dynamic_media;
pub mod fonts;
pub mod gameplay_noteskin;
pub mod gameplay_presentation;
pub mod gameplay_stage;
pub mod language;
pub mod media_cache;
pub mod noteskin;
pub mod noteskin_preview;
pub mod present_dsl;
pub mod progress;
pub mod screenshot;
pub mod song_lua;
pub mod textures;

use deadlib_assets::{
    AssetManager, open_image_fallback, register_generated_texture, register_texture_dims,
    sprite_sheet_dims, texture_dims, texture_source_frame_dims_from_real,
};
use deadlib_render_core::TextureBackend;

static PATHS: std::sync::OnceLock<deadsync_config::dirs::AssetPaths> = std::sync::OnceLock::new();

/// Install asset search roots and cache destinations before loading content.
pub fn init_paths(paths: deadsync_config::dirs::AssetPaths) -> Result<(), &'static str> {
    PATHS
        .set(paths)
        .map_err(|_| "asset paths already initialized")
}

pub(crate) fn paths() -> &'static deadsync_config::dirs::AssetPaths {
    PATHS.get().expect("asset paths initialized at startup")
}

#[cfg(test)]
pub(crate) fn init_asset_paths() {
    use std::path::Path;
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let bundle = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("crate is under the workspace crates directory")
            .to_path_buf();
        let data =
            std::env::temp_dir().join(format!("deadsync-noteskin-paths-{}", std::process::id()));
        init_paths(deadsync_config::dirs::AssetPaths {
            search_roots: vec![data.clone(), bundle.clone()],
            graphic_roots: vec![bundle.join("assets/graphics")],
            texture_roots: [data.join("assets"), bundle.join("assets")],
            noteskin_roots: vec![bundle.join("assets/noteskins")],
            noteskin_pack_roots: vec![bundle.join("assets/noteskins")],
            noteskin_cache: data.join("cache/noteskins"),
            banner_cache: data.join("cache/banners"),
            cdtitle_cache: data.join("cache/cdtitles"),
        }).expect("initialize fixture asset paths");
    });
}

/// Resolve a bundled or data-overlay asset without exposing platform paths to
/// asset consumers.
#[must_use]
pub fn resolve_asset_path(path: &str) -> std::path::PathBuf {
    paths().resolve_asset_path(path)
}

/// Open an image from bundled/data-overlay assets without exposing resolution
/// paths to the presentation consumer.
pub fn open_bundled_image(path: &str) -> deadlib_image_io::ImageResult<deadlib_image::RgbaImage> {
    open_image_fallback(&resolve_asset_path(path))
}

/// Resolve the theme manifest and the game's discovered assets before passing
/// decode/upload work to the engine.
pub fn load_initial_assets<T, B>(
    assets: &mut AssetManager<B::Texture>,
    backend: &mut B,
    manifest: deadlib_assets::AssetManifest<T>,
) -> Result<(), deadlib_assets::AssetError>
where
    T: IntoIterator<Item = deadlib_assets::TextureAssetSpec>,
    B: TextureBackend<RgbaImage = deadlib_image::RgbaImage>,
{
    let jobs = textures::initial_texture_jobs(
        manifest.textures,
        paths(),
        manifest.texture_needs_repeat_sampler,
    );
    assets.load_textures(backend, jobs)?;
    for &png in manifest.embedded_pngs {
        if let Err(error) = assets.load_embedded_png(backend, png) {
            deadlib_log::warn!("Could not load bundled texture '{}': {error}", png.key);
        }
    }
    fonts::load_initial_fonts(assets, backend, manifest.fonts)
}
