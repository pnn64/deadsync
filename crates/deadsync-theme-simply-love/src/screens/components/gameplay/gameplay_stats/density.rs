use super::*;

// A 240-second graph sampled no faster than every 0.25 seconds retains at most
// 961 visible points. Compact before the 63-point stale prefix can overflow the
// 1,024-point gameplay reservation.
pub(super) const DENSITY_LIFE_COMPACT_THRESHOLD: usize = 63;
pub(super) const DENSITY_LIFE_LINE_WIDTH: f32 = 2.0;

pub(super) fn density_life_edge_feather(
    pixel_width: u32,
    pixel_height: u32,
    logical_width: f32,
    logical_height: f32,
) -> f32 {
    if pixel_width == 0
        || pixel_height == 0
        || !logical_width.is_finite()
        || !logical_height.is_finite()
        || logical_width <= 0.0
        || logical_height <= 0.0
    {
        return 0.5;
    }
    let pixel_scale = f32::midpoint(
        pixel_width as f32 / logical_width,
        pixel_height as f32 / logical_height,
    );
    pixel_scale.recip() * 0.5
}

pub(super) fn clip_density_life_points_impl(
    points: &mut Vec<[f32; 2]>,
    offset: f32,
    compact_threshold: usize,
) -> usize {
    let first_visible = points.partition_point(|p| p[0] < offset);
    if first_visible == 0 {
        return 0;
    }
    if first_visible >= points.len() {
        points.clear();
        return 0;
    }

    let a = points[first_visible - 1];
    let b = points[first_visible];
    let dx = (b[0] - a[0]).max(0.000_001_f32);
    let t = ((offset - a[0]) / dx).clamp(0.0_f32, 1.0_f32);
    points[first_visible - 1] = [offset, (b[1] - a[1]).mul_add(t, a[1])];
    let stale = first_visible - 1;
    if stale < compact_threshold.max(1) {
        return 0;
    }

    points.drain(0..stale);
    points.len()
}

pub(super) fn clip_density_life_points(points: &mut Vec<[f32; 2]>, offset: f32) {
    clip_density_life_points_impl(points, offset, DENSITY_LIFE_COMPACT_THRESHOLD);
}


pub(super) fn refresh_density_graph_meshes_for_player(
    game: &mut GameplayCoreState,
    render: &mut DensityGraphRenderState,
    player_idx: usize,
) {
    let graph = game.density_graph_view();
    let num_players = game.num_players();
    let graph_w = graph.graph_w;
    let graph_h = graph.graph_h;
    let scaled_width = graph.scaled_width;
    if player_idx >= num_players
        || graph_w <= 0.0_f32
        || graph_h <= 0.0_f32
        || scaled_width <= 0.0_f32
    {
        render.histogram[player_idx] = None;
        render.life_mesh[player_idx] = Default::default();
        render.life_mesh_offset[player_idx] = 0.0;
        game.set_density_graph_life_dirty(player_idx, false);
        return;
    }

    let offset = (graph.u0 * scaled_width).clamp(0.0_f32, scaled_width);
    if let Some(histogram) = &mut render.histogram[player_idx] {
        histogram.scroll_to(offset);
    }

    let prev_offset = render.life_mesh_offset[player_idx];
    let new_sample = game.density_graph_life_dirty(player_idx);
    if offset == prev_offset && !new_sample {
        return;
    }

    render.life_mesh_offset[player_idx] = offset;
    game.set_density_graph_life_dirty(player_idx, false);
    let mut compacted = false;
    if offset > prev_offset
        && let Some(points) = game.density_graph_life_points_mut(player_idx)
    {
        let count = points.len();
        clip_density_life_points(points, offset);
        compacted = points.len() != count;
    }
    let Some(points) = game.density_graph_life_points(player_idx) else {
        return;
    };
    let change = if compacted || offset < prev_offset {
        LinePointChange::Reset
    } else if new_sample {
        LinePointChange::Tail
    } else {
        LinePointChange::Unchanged
    };
    let (pixel_width, pixel_height) = current_window_px();
    let edge_feather =
        density_life_edge_feather(pixel_width, pixel_height, screen_width(), screen_height());
    render.life_mesh[player_idx].update(
        points,
        offset,
        graph_w,
        DENSITY_LIFE_LINE_WIDTH,
        edge_feather,
        [1.0; 4],
        change,
    );
}

pub(crate) fn refresh_density_graph_meshes(
    game: &mut GameplayCoreState,
    render: &mut DensityGraphRenderState,
) {
    for player_idx in 0..game.num_players() {
        refresh_density_graph_meshes_for_player(game, render, player_idx);
    }
}

pub(super) fn push_density_graph_at(
    actors: &mut Vec<Actor>,
    state: &impl GameplayScreenView,
    player_idx: usize,
    x0: f32,
    y0: f32,
) {
    if player_idx >= state.num_players() {
        return;
    }

    const BG_RGB: [f32; 3] = [
        30.0 / 255.0, // 0x1E
        40.0 / 255.0, // 0x28
        47.0 / 255.0, // 0x2F
    ];

    let graph = state.gameplay.density_graph_view();
    let graph_w = graph.graph_w;
    let graph_h = graph.graph_h;
    if graph_w <= 0.0_f32 || graph_h <= 0.0_f32 {
        return;
    }

    let bg_alpha = if state.profiles()[player_idx].transparent_density_graph_bg {
        0.5
    } else {
        1.0
    };

    actors.push(act!(quad:
        align(0.0, 0.0): xy(x0, y0):
        zoomto(graph_w, graph_h):
        diffuse(BG_RGB[0], BG_RGB[1], BG_RGB[2], bg_alpha):
        z(59)
    ));

    let render = &state.presentation().density_graph;
    if let Some(histogram) = &render.histogram[player_idx] {
        push_density_mesh(
            actors,
            &histogram.mesh,
            [DENSITY_LIFE_LINE_WIDTH.mul_add(0.5, x0), y0],
            [graph_w, graph_h],
            60,
        );
    }
    push_density_mesh(
        actors,
        &render.life_mesh[player_idx].mesh,
        [x0, y0],
        [graph_w, graph_h],
        61,
    );
}

pub(super) fn push_density_mesh(
    actors: &mut Vec<Actor>,
    mesh: &MeshWindow,
    [x, y]: [f32; 2],
    [width, height]: [f32; 2],
    z: i16,
) {
    for section in mesh.sections() {
        actors.push(Actor::ReusableMesh {
            align: [0.0, 0.0],
            offset: [x - section.offset, y],
            size: [SizeSpec::Px(width), SizeSpec::Px(height)],
            tint: [1.0; 4],
            vertices: Arc::clone(section.vertices),
            vertex_range: section.range,
            vertex_color_encoding: Default::default(),
            visible: true,
            blend: BlendMode::Alpha,
            z,
        });
    }
}

