use deadlib_render_core::MeshVertex;
use std::{ops::Range, sync::Arc};

/// A horizontal view of retained triangle geometry. The two clipped edges
/// are already in viewport coordinates. The interior uses its source range
/// and scroll offset, so scrolling never rewrites the shared vertices.
#[derive(Default)]
pub struct MeshWindow {
    vertices: Option<Arc<Vec<MeshVertex>>>,
    range: Range<usize>,
    offset: f32,
    edges: [Option<Arc<Vec<MeshVertex>>>; 2],
}

pub struct MeshWindowSection<'a> {
    pub vertices: &'a Arc<Vec<MeshVertex>>,
    pub range: Option<Range<usize>>,
    pub offset: f32,
}

impl MeshWindow {
    pub fn new(vertices: Vec<MeshVertex>) -> Self {
        Self {
            vertices: Some(Arc::new(vertices)),
            ..Self::default()
        }
    }

    pub(crate) fn vertices_mut(&mut self) -> &mut Vec<MeshVertex> {
        Arc::make_mut(self.vertices.get_or_insert_with(Default::default))
    }

    pub fn set_view(
        &mut self,
        range: Range<usize>,
        offset: f32,
        left: impl Iterator<Item = MeshVertex>,
        right: impl Iterator<Item = MeshVertex>,
    ) {
        self.range = range;
        self.offset = offset;
        set_edge(&mut self.edges[0], left);
        set_edge(&mut self.edges[1], right);
    }

    pub(crate) fn set_view_with(
        &mut self,
        range: Range<usize>,
        offset: f32,
        fill_left: impl FnOnce(&mut Vec<MeshVertex>),
        fill_right: impl FnOnce(&mut Vec<MeshVertex>),
    ) {
        self.range = range;
        self.offset = offset;
        set_edge_with(&mut self.edges[0], fill_left);
        set_edge_with(&mut self.edges[1], fill_right);
    }

    pub fn clear_view(&mut self) {
        self.range = 0..0;
        self.edges = [None, None];
    }

    pub fn sections(&self) -> impl Iterator<Item = MeshWindowSection<'_>> {
        let edge = |index: usize| {
            self.edges[index]
                .as_ref()
                .map(|vertices| MeshWindowSection {
                    vertices,
                    range: None,
                    offset: 0.0,
                })
        };
        let interior = self
            .vertices
            .as_ref()
            .filter(|_| !self.range.is_empty())
            .map(|vertices| MeshWindowSection {
                vertices,
                range: Some(self.range.clone()),
                offset: self.offset,
            });
        [edge(0), interior, edge(1)].into_iter().flatten()
    }
}

fn set_edge(
    buffer: &mut Option<Arc<Vec<MeshVertex>>>,
    mut vertices: impl Iterator<Item = MeshVertex>,
) {
    let Some(first) = vertices.next() else {
        *buffer = None;
        return;
    };
    let edge = Arc::make_mut(buffer.get_or_insert_with(Default::default));
    edge.clear();
    edge.push(first);
    edge.extend(vertices);
}

#[inline(always)]
fn set_edge_with(
    buffer: &mut Option<Arc<Vec<MeshVertex>>>,
    fill: impl FnOnce(&mut Vec<MeshVertex>),
) {
    if let Some(arc) = buffer.as_mut() {
        let edge = Arc::make_mut(arc);
        edge.clear();
        fill(edge);
        if edge.is_empty() {
            *buffer = None;
        }
        return;
    }
    let mut temp = Vec::new();
    fill(&mut temp);
    if !temp.is_empty() {
        *buffer = Some(Arc::new(temp));
    }
}
