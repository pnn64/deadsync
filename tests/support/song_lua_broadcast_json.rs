//! Test-only bridge to the retained Serde-based reference observations.
pub fn params(
    event: &deadsync_song_lua::SongLuaLiveBroadcast,
) -> Result<Option<serde_json::Value>, String> {
    event
        .params
        .as_ref()
        .map(|value| {
            value.as_ref().map(|value| {
                serde_json::from_str(&deadlib_serialize::json::to_string(value))
                    .expect("native broadcast JSON")
            })
        })
        .map_err(Clone::clone)
}
