use deadsync_song_lua::{
    SongLuaDrawFrame, SongLuaDrawOp, SongLuaDrawSource, SongLuaOverlayMeshVertex,
    SongLuaOverlayState,
};
use std::sync::Arc;

// The scene fixtures predate inherited colors. Their explicit draws
// have neutral parents, so verify both colors before comparing the old fields.
pub fn frame(frame: &SongLuaDrawFrame) -> impl std::fmt::Debug + '_ {
    #[allow(dead_code)]
    #[derive(Debug)]
    struct Draw {
        source: SongLuaDrawSource,
        state: SongLuaOverlayState,
        parents: Arc<[SongLuaOverlayState]>,
        camera: Option<SongLuaOverlayState>,
        vertices: Option<Arc<[SongLuaOverlayMeshVertex]>>,
    }
    #[allow(dead_code)]
    #[derive(Debug)]
    struct DrawFrame<'a> {
        second: f32,
        immediate: bool,
        owners: &'a [usize],
        owner_ends: &'a [usize],
        ops: Vec<Draw>,
    }
    DrawFrame {
        second: frame.second,
        immediate: frame.immediate,
        owners: &frame.owners,
        owner_ends: &frame.owner_ends,
        ops: frame
            .ops
            .iter()
            .map(|op| {
                let SongLuaDrawOp::Draw {
                    source,
                    state,
                    parents,
                    inherited_diffuse,
                    inherited_glow,
                    camera,
                    vertices,
                } = op
                else {
                    panic!("expected a draw, got {op:?}");
                };
                assert_eq!(inherited_diffuse, [1.0; 4]);
                assert_eq!(inherited_glow, [0.0; 4]);
                Draw {
                    source,
                    state,
                    parents,
                    camera,
                    vertices,
                }
            })
            .collect(),
    }
}
