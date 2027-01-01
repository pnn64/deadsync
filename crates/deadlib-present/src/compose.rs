use crate::actors::{self, SizeSpec};
use crate::{anim, font, space};
use deadlib_render_core as renderer;
use deadlib_render_core::{BlendMode, RenderFrame};
use deadlib_math::{Mat4 as Matrix4, Vec2 as Vector2, Vec3 as Vector3, Vec4 as Vector4};
use deadlib_collection::SmallVec;
use space::Metrics;
use std::cell::{Cell, OnceCell};
use std::collections::{HashMap, hash_map::Entry};
use std::hash::{BuildHasher, DefaultHasher, Hash, Hasher};
use std::num::NonZeroU32;
use std::ops::Deref;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

/* ======================= RENDERER SCREEN BUILDER ======================= */

const MAX_RECYCLED_TEXT_MESH_VERTEX_BUFFERS: usize = 512;
const MAX_RETAINED_FRAME_ENTRIES: usize = 64;

fn reserve_vec_headroom<T>(values: &mut Vec<T>, floor: usize) {
    let target = floor.saturating_mul(2);
    values.reserve(target.saturating_sub(values.len()));
}

fn reserve_map_headroom<K: Eq + Hash, V, S: BuildHasher>(
    values: &mut HashMap<K, V, S>,
    floor: usize,
) {
    let target = floor.saturating_mul(2);
    values.reserve(target.saturating_sub(values.len()));
}

/// Detached draw used while editing geometry.
/// Live frame composition stays in `FrameBuilder`'s typed arrays.
#[repr(C)]
#[derive(Clone)]
struct EditableDraw {
    texture_handle: renderer::TextureHandle,
    order: u32,
    z: i16,
    blend: BlendMode,
    camera: u8,
    object_type: EditablePayload,
}

/// Compact sortable header pointing at a typed composition payload.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DrawItem {
    texture_handle: renderer::TextureHandle,
    order: u32,
    payload_index: u32,
    z: i16,
    blend: BlendMode,
    camera: u8,
    kind: DrawKind,
    vertex_color_encoding: actors::VertexColorEncoding,
    // Sprite shadow tint semantics survive conversion to mesh geometry.
    sprite_shadow: bool,
}

impl DrawItem {
    #[inline(always)]
    const fn sort_key(self) -> (i16, u32) {
        (self.z, self.order)
    }

    #[cfg(test)]
    const fn synthetic(z: i16, order: u32, payload_index: u32) -> Self {
        Self {
            texture_handle: payload_index as renderer::TextureHandle,
            order,
            payload_index,
            z,
            blend: BlendMode::Alpha,
            camera: 0,
            kind: DrawKind::Sprite,
            vertex_color_encoding: actors::VertexColorEncoding::Float,
            sprite_shadow: true,
        }
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DrawKind {
    Sprite,
    Mesh,
    TexturedMesh,
}

#[derive(Clone)]
struct MeshPayload {
    transform: Matrix4,
    tint: [f32; 4],
    vertices: MeshVertices,
}

#[derive(Clone)]
enum PayloadVertices {
    Shared(Arc<[renderer::TexturedMeshVertex]>),
    Reusable(Arc<Vec<renderer::TexturedMeshVertex>>),
    Transient(Vec<renderer::TexturedMeshVertex>),
    Arena { id: actors::ActorMeshId, len: u32 },
    /// Shares the immutable geometry of an earlier non-lent payload in
    /// `FrameBuilder::textured_meshes` (used for text/mesh shadows so they skip
    /// cloning an `Arc` that `finish_frame` immediately deduplicates).
    SameAs { payload_index: u32, len: u32 },
    /// Geometry already moved into `RenderFrame::tmesh_geometries[geometry]`
    /// when a `SameAs` shadow visited this payload first during `finish_frame`.
    /// `shared_ptr` stores the non-zero pointer identity for `TMeshGeomKey::Shared`
    /// when `cache_key == INVALID_TMESH_CACHE_KEY`, or `0` otherwise.
    Emitted {
        geometry: u32,
        len: u32,
        shared_ptr: u64,
    },
}

// On 64-bit targets all six variants fit in the 24-byte vertex layout
// using Vec's capacity niche. Keep that fast path in finish_frame.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(
    std::mem::size_of::<PayloadVertices>()
        == std::mem::size_of::<renderer::TexturedMeshVertices>()
);
// A 32-bit Vec shrinks to 12 bytes, while Emitted still has a u64 identity.
// The conversion matches variants explicitly. Keep the same size budget.
#[cfg(target_pointer_width = "32")]
const _: () = assert!(std::mem::size_of::<PayloadVertices>() <= 24);

impl PayloadVertices {
    #[inline(always)]
    fn from_render(vertices: renderer::TexturedMeshVertices) -> Self {
        match vertices {
            renderer::TexturedMeshVertices::Shared(vertices) => Self::Shared(vertices),
            renderer::TexturedMeshVertices::Reusable(vertices) => Self::Reusable(vertices),
            renderer::TexturedMeshVertices::Transient(vertices) => Self::Transient(vertices),
        }
    }

    #[inline(always)]
    fn is_empty(&self) -> bool {
        match self {
            Self::Shared(vertices) => vertices.is_empty(),
            Self::Reusable(vertices) => vertices.is_empty(),
            Self::Transient(vertices) => vertices.is_empty(),
            Self::Arena { len, .. } | Self::SameAs { len, .. } | Self::Emitted { len, .. } => {
                *len == 0
            }
        }
    }

    #[inline(always)]
    fn as_slice<'a>(
        &'a self,
        actor_meshes: Option<&'a [Arc<[renderer::TexturedMeshVertex]>]>,
    ) -> &'a [renderer::TexturedMeshVertex] {
        match self {
            Self::Shared(vertices) => vertices.as_ref(),
            Self::Reusable(vertices) => vertices.as_slice(),
            Self::Transient(vertices) => vertices.as_slice(),
            Self::Arena { id, .. } => actor_meshes
                .and_then(|meshes| meshes.get(id.0 as usize))
                .map_or(&[], |vertices| vertices.as_ref()),
            Self::SameAs { .. } | Self::Emitted { .. } => {
                debug_assert!(false, "SameAs/Emitted cannot be read as raw slice");
                &[]
            }
        }
    }
}

#[derive(Clone)]
struct TexturedMeshPayload {
    instance: renderer::TexturedMeshInstanceRaw,
    vertices: PayloadVertices,
    geom_cache_key: renderer::TMeshCacheKey,
    depth_test: bool,
    depth_write: bool,
    depth_test_on_fail: bool,
    clear_depth: bool,
    clear_depth_after: bool,
    sampler: Option<renderer::MeshSampler>,
}

/// Compiles one composition leaf twice: for processors with hardware fused
/// multiply-add, and for the rest.
///
/// The baseline x86 targets turn every `f32::mul_add` into a library call. Both
/// versions round correctly, so they emit the same bits. `$name` picks one at
/// runtime; the bodies stay out of line, which keeps the recursive actor walk's
/// stack frame small. The fused version also copies with the wider AVX moves.
macro_rules! fma_leaf {
    (
        $(#[$meta:meta])*
        fn $name:ident = $core:ident $(<$t:ident>)? ($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)?
    ) => {
        $(#[$meta])*
        #[inline(always)]
        #[allow(
            unsafe_code,
            clippy::too_many_arguments,
            reason = "runtime FMA detection guards the specialized call"
        )]
        fn $name $(<$t: TextureContext + ?Sized>)? ($($arg: $ty),*) $(-> $ret)? {
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            {
                #[target_feature(enable = "fma")]
                #[allow(
                    unsafe_code,
                    clippy::too_many_arguments,
                    reason = "entered only after runtime FMA detection"
                )]
                unsafe fn fused $(<$t: TextureContext + ?Sized>)? ($($arg: $ty),*) $(-> $ret)? {
                    $core($($arg),*)
                }
                if std::arch::is_x86_feature_detected!("fma") {
                    // SAFETY: runtime detection checks CPU and OS support for FMA.
                    return unsafe { fused($($arg),*) };
                }
            }
            #[inline(never)]
            #[allow(clippy::too_many_arguments)]
            fn portable $(<$t: TextureContext + ?Sized>)? ($($arg: $ty),*) $(-> $ret)? {
                $core($($arg),*)
            }
            portable($($arg),*)
        }
    };
}

/// Pass-internal leaf whose FMA dispatch has already been hoisted once at pass
/// entry, avoiding per-actor feature checks and SSE/AVX transitions while
/// preserving out-of-line stack frame isolation.
macro_rules! fma_pass_leaf {
    (
        $(#[$meta:meta])*
        fn $name:ident = $core:ident $(<$t:ident>)? ($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)?
    ) => {
        $(#[$meta])*
        #[inline(always)]
        #[allow(
            unsafe_code,
            clippy::too_many_arguments,
            reason = "FMA dispatch is hoisted once per composition pass"
        )]
        fn $name <$($t: TextureContext + ?Sized,)? const FMA: bool> ($($arg: $ty),*) $(-> $ret)? {
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            if FMA {
                #[inline(never)]
                #[target_feature(enable = "fma")]
                #[allow(
                    unsafe_code,
                    clippy::too_many_arguments,
                    reason = "caller entered the pass after runtime FMA detection"
                )]
                unsafe fn fused $(<$t: TextureContext + ?Sized>)? ($($arg: $ty),*) $(-> $ret)? {
                    $core($($arg),*)
                }
                // SAFETY: `FMA` is true only inside the FMA pass after runtime detection.
                return unsafe { fused($($arg),*) };
            }
            #[inline(never)]
            #[allow(clippy::too_many_arguments)]
            fn portable $(<$t: TextureContext + ?Sized>)? ($($arg: $ty),*) $(-> $ret)? {
                $core($($arg),*)
            }
            portable($($arg),*)
        }
    };
}

/// `value as f32`, with nothing left over in the rest of the register.
///
/// The AVX conversion keeps the other lanes of an old register. The compiler
/// knows that they are unused and still computes with all four, and a small
/// integer left there is a denormal float: some processors then take over a
/// hundred cycles for one addition. Writing zeros to those lanes in the source
/// has no effect, because the optimizer removes them again.
#[inline(always)]
fn whole_f32(value: i32) -> f32 {
    #[cfg(all(target_arch = "x86_64", not(miri)))]
    #[allow(
        unsafe_code,
        reason = "an empty assembly block hides the register from the optimizer"
    )]
    {
        use std::arch::{asm, x86_64};
        // SAFETY: every x86_64 processor has SSE, and the block does nothing.
        unsafe {
            let mut lanes = x86_64::_mm_cvtsi32_ss(x86_64::_mm_setzero_ps(), value);
            asm!("/* {0} */", inout(xmm_reg) lanes, options(pure, nomem, nostack, preserves_flags));
            x86_64::_mm_cvtss_f32(lanes)
        }
    }
    #[cfg(not(all(target_arch = "x86_64", not(miri))))]
    {
        value as f32
    }
}

#[derive(Default)]
struct FrameBuilder {
    items: Vec<DrawItem>,
    meshes: Vec<Option<MeshPayload>>,
    textured_meshes: Vec<Option<TexturedMeshPayload>>,
    /// Payloads that kept fragments lend to this frame. See `LENT_PAYLOAD`.
    lent_meshes: Vec<Arc<Vec<TexturedMeshPayload>>>,
    has_encoded_vertex_colors: bool,
    has_same_as: bool,
}

/// Marks the `payload_index` of a textured mesh that a kept fragment lends to
/// the frame. The bits below it name the fragment, and the lowest 16 its
/// payload. A frame reads lent payloads in place: they hold over 200 bytes and
/// a reference count each.
const LENT_PAYLOAD: u32 = 1 << 31;
const LENT_PAYLOAD_BITS: u32 = 16;
const MAX_LENT_PAYLOADS: usize = 1 << LENT_PAYLOAD_BITS;
const MAX_LENT_FRAGMENTS: usize = 1 << (31 - LENT_PAYLOAD_BITS);

/// The fragment and the payload that a lent `payload_index` names.
#[inline(always)]
const fn lent_payload(payload_index: u32) -> Option<(usize, usize)> {
    if payload_index & LENT_PAYLOAD == 0 {
        return None;
    }
    let fragment = (payload_index & !LENT_PAYLOAD) >> LENT_PAYLOAD_BITS;
    let payload = payload_index & (MAX_LENT_PAYLOADS as u32 - 1);
    Some((fragment as usize, payload as usize))
}

impl FrameBuilder {
    #[inline(always)]
    const fn len(&self) -> usize {
        self.items.len()
    }

    fn clear(&mut self) {
        self.items.clear();
        self.meshes.clear();
        self.textured_meshes.clear();
        self.lent_meshes.clear();
        self.has_encoded_vertex_colors = false;
        self.has_same_as = false;
    }

    fn clear_recycling(&mut self, recycled_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>) {
        // Recycle any unconsumed `Transient` vertex buffers in place without
        // moving 224-byte `Option<TexturedMeshPayload>` entries out via `drain`.
        for slot in &mut self.textured_meshes {
            if let Some(payload) = slot
                && let PayloadVertices::Transient(vertices) = &mut payload.vertices
                && vertices.capacity() > 0
                && recycled_vertices.len() < MAX_RECYCLED_TEXT_MESH_VERTEX_BUFFERS
            {
                let mut taken = std::mem::take(vertices);
                taken.clear();
                recycled_vertices.push(taken);
            }
        }
        self.textured_meshes.clear();
        self.items.clear();
        self.meshes.clear();
        self.lent_meshes.clear();
        self.has_encoded_vertex_colors = false;
        self.has_same_as = false;
    }

    /// Replaces any `PayloadVertices::SameAs` references in `start..` with
    /// owned clones before a pass (clipping, masking, or vertex-color packing)
    /// may mutate or take the referenced source payload in place.
    fn materialize_same_as_in_range(&mut self, start: usize) {
        if !self.has_same_as {
            return;
        }
        for index in start..self.items.len() {
            let item = self.items[index];
            if item.kind != DrawKind::TexturedMesh || lent_payload(item.payload_index).is_some() {
                continue;
            }
            let same_as = match &self.textured_mesh(item.payload_index).vertices {
                PayloadVertices::SameAs { payload_index, .. } => Some(*payload_index),
                _ => None,
            };
            if let Some(source_index) = same_as {
                let cloned = match &self.textured_mesh(source_index).vertices {
                    PayloadVertices::Shared(v) => PayloadVertices::Shared(Arc::clone(v)),
                    PayloadVertices::Reusable(v) => PayloadVertices::Reusable(Arc::clone(v)),
                    PayloadVertices::Transient(v) => PayloadVertices::Transient(v.clone()),
                    PayloadVertices::Arena { id, len } => {
                        PayloadVertices::Arena { id: *id, len: *len }
                    }
                    PayloadVertices::SameAs { .. } | PayloadVertices::Emitted { .. } => {
                        debug_assert!(false, "SameAs must reference an unemitted payload");
                        PayloadVertices::Transient(Vec::new())
                    }
                };
                self.textured_meshes[item.payload_index as usize]
                    .as_mut()
                    .expect("draw item references live textured-mesh payload")
                    .vertices = cloned;
            }
        }
    }

    fn reserve(&mut self, additional: usize) {
        self.items.reserve(additional);
    }

    /// Appends the mesh payloads of a kept fragment. Returns how far they moved.
    #[inline(always)]
    fn append_retained_meshes(&mut self, cached: &CachedRetainedFrame) -> [u32; 2] {
        self.has_encoded_vertex_colors |= cached.has_encoded_vertex_colors;
        let mesh_start = saturating_u32(self.meshes.len());
        if !cached.meshes.is_empty() {
            self.meshes.extend(cached.meshes.iter().cloned().map(Some));
        }
        let textured_mesh_start = cached
            .textured_meshes
            .as_ref()
            .map_or(0, |payloads| self.lend_textured_meshes(payloads));
        [mesh_start, textured_mesh_start]
    }

    /// Makes the payloads of a kept fragment available to this frame. Returns
    /// what to add to their indices.
    #[inline(always)]
    fn lend_textured_meshes(&mut self, source: &Arc<Vec<TexturedMeshPayload>>) -> u32 {
        if source.len() <= MAX_LENT_PAYLOADS && self.lent_meshes.len() < MAX_LENT_FRAGMENTS {
            let fragment = self.lent_meshes.len() as u32;
            self.lent_meshes.push(Arc::clone(source));
            return LENT_PAYLOAD | fragment << LENT_PAYLOAD_BITS;
        }
        let start = saturating_u32(self.textured_meshes.len());
        self.textured_meshes
            .extend(source.iter().cloned().map(Some));
        start
    }

    /// The payload of a textured-mesh draw.
    #[inline(always)]
    fn textured_mesh(&self, payload_index: u32) -> &TexturedMeshPayload {
        match lent_payload(payload_index) {
            Some((fragment, payload)) => &self.lent_meshes[fragment][payload],
            None => self.textured_meshes[payload_index as usize]
                .as_ref()
                .expect("draw item references live textured-mesh payload"),
        }
    }

    /// Resolves `PayloadVertices::SameAs` to its owning payload's vertices.
    #[inline(always)]
    fn resolved_vertices<'a>(&'a self, vertices: &'a PayloadVertices) -> &'a PayloadVertices {
        match vertices {
            &PayloadVertices::SameAs { payload_index, .. } => {
                &self.textured_mesh(payload_index).vertices
            }
            other => other,
        }
    }

    /// Gives draw `index` a payload of its own if a kept fragment lent it one.
    fn own_textured_mesh(&mut self, index: usize) -> &mut TexturedMeshPayload {
        let payload_index = self.items[index].payload_index;
        if lent_payload(payload_index).is_some() {
            let payload = self.textured_mesh(payload_index).clone();
            self.items[index].payload_index = saturating_u32(self.textured_meshes.len());
            self.textured_meshes.push(Some(payload));
        }
        self.textured_meshes[self.items[index].payload_index as usize]
            .as_mut()
            .expect("draw item references live textured-mesh payload")
    }

    /// Appends kept draws. `shift` is the distance that the payloads of each
    /// `DrawKind` moved, modulo 2^32.
    #[inline(always)]
    fn append_retained_items(
        &mut self,
        items: &[DrawItem],
        shift: [u32; 3],
        camera: u8,
        order_counter: &mut u32,
    ) {
        let item_start = self.items.len();
        self.items.extend_from_slice(items);
        for item in &mut self.items[item_start..] {
            item.payload_index = item.payload_index.wrapping_add(shift[item.kind as usize]);
            item.order = *order_counter;
            item.camera = camera;
            *order_counter = order_counter.saturating_add(1);
        }
    }

    fn truncate(&mut self, len: usize) {
        self.items.truncate(len);
    }

    fn swap(&mut self, left: usize, right: usize) {
        self.items.swap(left, right);
    }

    fn encode_vertex_colors(&mut self, start: usize, encoding: actors::VertexColorEncoding) {
        if encoding == actors::VertexColorEncoding::Float {
            return;
        }
        self.has_encoded_vertex_colors = true;
        for item in &mut self.items[start..] {
            item.vertex_color_encoding = encoding;
        }
    }

    #[inline(always)]
    fn push_sprite(
        &mut self,
        texture_handle: renderer::TextureHandle,
        order: u32,
        z: i16,
        blend: BlendMode,
        camera: u8,
        instance_index: u32,
    ) {
        self.items.push(DrawItem {
            texture_handle,
            order,
            payload_index: instance_index,
            z,
            blend,
            camera,
            kind: DrawKind::Sprite,
            vertex_color_encoding: actors::VertexColorEncoding::Float,
            sprite_shadow: true,
        });
    }

    #[inline(always)]
    fn push_mesh(
        &mut self,
        texture_handle: renderer::TextureHandle,
        order: u32,
        z: i16,
        blend: BlendMode,
        camera: u8,
        payload: MeshPayload,
    ) {
        let payload_index = saturating_u32(self.meshes.len());
        self.meshes.push(Some(payload));
        self.items.push(DrawItem {
            texture_handle,
            order,
            payload_index,
            z,
            blend,
            camera,
            kind: DrawKind::Mesh,
            vertex_color_encoding: actors::VertexColorEncoding::Float,
            sprite_shadow: false,
        });
    }

    #[inline(always)]
    fn push_textured_mesh(
        &mut self,
        texture_handle: renderer::TextureHandle,
        order: u32,
        z: i16,
        blend: BlendMode,
        camera: u8,
        payload: TexturedMeshPayload,
    ) {
        let payload_index = saturating_u32(self.textured_meshes.len());
        self.textured_meshes.push(Some(payload));
        self.items.push(DrawItem {
            texture_handle,
            order,
            payload_index,
            z,
            blend,
            camera,
            kind: DrawKind::TexturedMesh,
            vertex_color_encoding: actors::VertexColorEncoding::Float,
            sprite_shadow: false,
        });
    }

    #[cfg(test)]
    #[inline(always)]
    fn push(&mut self, object: EditableDraw) {
        let EditableDraw {
            texture_handle,
            order,
            z,
            blend,
            camera,
            object_type,
        } = object;
        match object_type {
            EditablePayload::Sprite(instance_index) => {
                self.push_sprite(texture_handle, order, z, blend, camera, instance_index);
            }
            EditablePayload::Mesh {
                transform,
                tint,
                vertices,
            } => self.push_mesh(
                texture_handle,
                order,
                z,
                blend,
                camera,
                MeshPayload {
                    transform,
                    tint,
                    vertices,
                },
            ),
            EditablePayload::TexturedMesh {
                instance,
                vertices,
                geom_cache_key,
                depth_test,
                depth_write,
                depth_test_on_fail,
                clear_depth,
                clear_depth_after,
                sampler,
            } => self.push_textured_mesh(
                texture_handle,
                order,
                z,
                blend,
                camera,
                TexturedMeshPayload {
                    instance,
                    vertices: PayloadVertices::from_render(vertices),
                    geom_cache_key,
                    depth_test,
                    depth_write,
                    depth_test_on_fail,
                    clear_depth,
                    clear_depth_after,
                    sampler,
                },
            ),
        }
    }

    fn take_object(&mut self, index: usize) -> EditableDraw {
        let item = self.items[index];
        EditableDraw {
            texture_handle: item.texture_handle,
            order: item.order,
            z: item.z,
            blend: item.blend,
            camera: item.camera,
            object_type: self.take_payload(item),
        }
    }

    fn replace_object(&mut self, index: usize, object: EditableDraw) {
        let EditableDraw {
            texture_handle,
            order,
            z,
            blend,
            camera,
            object_type,
        } = object;
        // Clipping takes the old payload before replacing it. Reuse that slot
        // when the kind is unchanged, including across nested clipping passes.
        let old = self.items[index];
        let (kind, payload_index) = match object_type {
            EditablePayload::Sprite(index) => (DrawKind::Sprite, index),
            EditablePayload::Mesh {
                transform,
                tint,
                vertices,
            } => {
                let slot = if old.kind == DrawKind::Mesh {
                    debug_assert!(self.meshes[old.payload_index as usize].is_none());
                    old.payload_index
                } else {
                    let slot = saturating_u32(self.meshes.len());
                    self.meshes.push(None);
                    slot
                };
                self.meshes[slot as usize] = Some(MeshPayload {
                    transform,
                    tint,
                    vertices,
                });
                (DrawKind::Mesh, slot)
            }
            EditablePayload::TexturedMesh {
                instance,
                vertices,
                geom_cache_key,
                depth_test,
                depth_write,
                depth_test_on_fail,
                clear_depth,
                clear_depth_after,
                sampler,
            } => {
                let slot = if old.kind == DrawKind::TexturedMesh
                    && lent_payload(old.payload_index).is_none()
                {
                    debug_assert!(self.textured_meshes[old.payload_index as usize].is_none());
                    old.payload_index
                } else {
                    let slot = saturating_u32(self.textured_meshes.len());
                    self.textured_meshes.push(None);
                    slot
                };
                self.textured_meshes[slot as usize] = Some(TexturedMeshPayload {
                    instance,
                    vertices: PayloadVertices::from_render(vertices),
                    geom_cache_key,
                    depth_test,
                    depth_write,
                    depth_test_on_fail,
                    clear_depth,
                    clear_depth_after,
                    sampler,
                });
                (DrawKind::TexturedMesh, slot)
            }
        };
        self.items[index] = DrawItem {
            texture_handle,
            order,
            z,
            blend,
            camera,
            kind,
            payload_index,
            vertex_color_encoding: old.vertex_color_encoding,
            sprite_shadow: old.sprite_shadow,
        };
    }

    fn take_payload(&mut self, item: DrawItem) -> EditablePayload {
        match item.kind {
            DrawKind::Sprite => EditablePayload::Sprite(item.payload_index),
            DrawKind::Mesh => {
                let payload = self.meshes[item.payload_index as usize]
                    .take()
                    .expect("draw item references live mesh payload");
                EditablePayload::Mesh {
                    transform: payload.transform,
                    tint: payload.tint,
                    vertices: payload.vertices,
                }
            }
            DrawKind::TexturedMesh => {
                let payload = if lent_payload(item.payload_index).is_some() {
                    self.textured_mesh(item.payload_index).clone()
                } else {
                    self.textured_meshes[item.payload_index as usize]
                        .take()
                        .expect("draw item references live textured-mesh payload")
                };
                let vertices = match payload.vertices {
                    PayloadVertices::Shared(v) => renderer::TexturedMeshVertices::Shared(v),
                    PayloadVertices::Reusable(v) => renderer::TexturedMeshVertices::Reusable(v),
                    PayloadVertices::Transient(v) => renderer::TexturedMeshVertices::Transient(v),
                    PayloadVertices::SameAs { payload_index, .. } => {
                        match &self.textured_mesh(payload_index).vertices {
                            PayloadVertices::Shared(v) => {
                                renderer::TexturedMeshVertices::Shared(Arc::clone(v))
                            }
                            PayloadVertices::Reusable(v) => {
                                renderer::TexturedMeshVertices::Reusable(Arc::clone(v))
                            }
                            PayloadVertices::Transient(v) => clone_transient_vertices(v),
                            PayloadVertices::Arena { .. }
                            | PayloadVertices::SameAs { .. }
                            | PayloadVertices::Emitted { .. } => {
                                debug_assert!(false, "unexpected nested SameAs/Arena in clip path");
                                renderer::TexturedMeshVertices::Transient(Vec::new())
                            }
                        }
                    }
                    PayloadVertices::Arena { .. } | PayloadVertices::Emitted { .. } => {
                        debug_assert!(false, "arena/emitted mesh payload cannot enter clip path");
                        renderer::TexturedMeshVertices::Transient(Vec::new())
                    }
                };
                EditablePayload::TexturedMesh {
                    instance: payload.instance,
                    vertices,
                    geom_cache_key: payload.geom_cache_key,
                    depth_test: payload.depth_test,
                    depth_write: payload.depth_write,
                    depth_test_on_fail: payload.depth_test_on_fail,
                    clear_depth: payload.clear_depth,
                    clear_depth_after: payload.clear_depth_after,
                    sampler: payload.sampler,
                }
            }
        }
    }
}

#[derive(Clone)]
enum EditablePayload {
    Sprite(u32),
    Mesh {
        transform: Matrix4,
        tint: [f32; 4],
        vertices: MeshVertices,
    },
    TexturedMesh {
        instance: renderer::TexturedMeshInstanceRaw,
        vertices: renderer::TexturedMeshVertices,
        geom_cache_key: renderer::TMeshCacheKey,
        depth_test: bool,
        depth_write: bool,
        depth_test_on_fail: bool,
        clear_depth: bool,
        clear_depth_after: bool,
        sampler: Option<renderer::MeshSampler>,
    },
}

#[derive(Clone)]
enum MeshVertices {
    Shared(Arc<[renderer::MeshVertex]>),
    Reusable(Arc<Vec<renderer::MeshVertex>>),
    ReusableRange(Arc<Vec<renderer::MeshVertex>>, std::ops::Range<usize>),
}

impl AsRef<[renderer::MeshVertex]> for MeshVertices {
    #[inline(always)]
    fn as_ref(&self) -> &[renderer::MeshVertex] {
        match self {
            Self::Shared(vertices) => vertices.as_ref(),
            Self::Reusable(vertices) => vertices.as_slice(),
            Self::ReusableRange(vertices, range) => vertices.get(range.clone()).unwrap_or(&[]),
        }
    }
}

impl Deref for MeshVertices {
    type Target = [renderer::MeshVertex];

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.as_ref()
    }
}

pub use crate::texture::{NullTextureContext, TextureContext, TextureMeta};

const NULL_TEXTURE_CONTEXT: NullTextureContext = NullTextureContext;

#[inline(always)]
#[must_use]
pub fn build_screen(
    actors: &[actors::Actor],
    clear_color: [f32; 4],
    m: &Metrics,
    fonts: &font::FontMap,
    total_elapsed: f32,
) -> RenderFrame {
    build_screen_with_texture_context(
        actors,
        clear_color,
        m,
        fonts,
        total_elapsed,
        &NULL_TEXTURE_CONTEXT,
    )
}

#[inline(always)]
pub fn build_screen_with_texture_context<T: TextureContext + ?Sized>(
    actors: &[actors::Actor],
    clear_color: [f32; 4],
    m: &Metrics,
    fonts: &font::FontMap,
    total_elapsed: f32,
    texture_ctx: &T,
) -> RenderFrame {
    let mut text_cache = TextLayoutCache::default();
    build_screen_cached_with_texture_context(
        actors,
        clear_color,
        m,
        fonts,
        total_elapsed,
        &mut text_cache,
        texture_ctx,
    )
}

#[inline(always)]
pub fn build_screen_cached(
    actors: &[actors::Actor],
    clear_color: [f32; 4],
    m: &Metrics,
    fonts: &font::FontMap,
    total_elapsed: f32,
    text_cache: &mut TextLayoutCache,
) -> RenderFrame {
    build_screen_cached_with_texture_context(
        actors,
        clear_color,
        m,
        fonts,
        total_elapsed,
        text_cache,
        &NULL_TEXTURE_CONTEXT,
    )
}

#[inline(always)]
pub fn build_screen_cached_with_texture_context<T: TextureContext + ?Sized>(
    actors: &[actors::Actor],
    clear_color: [f32; 4],
    m: &Metrics,
    fonts: &font::FontMap,
    total_elapsed: f32,
    text_cache: &mut TextLayoutCache,
    texture_ctx: &T,
) -> RenderFrame {
    let mut scratch = ComposeScratch::default();
    build_screen_cached_with_scratch_and_texture_context(
        actors,
        clear_color,
        m,
        fonts,
        total_elapsed,
        text_cache,
        &mut scratch,
        texture_ctx,
    )
}

#[inline(always)]
pub fn build_screen_cached_with_scratch(
    actors: &[actors::Actor],
    clear_color: [f32; 4],
    m: &Metrics,
    fonts: &font::FontMap,
    total_elapsed: f32,
    text_cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
) -> RenderFrame {
    build_screen_cached_with_scratch_and_texture_context(
        actors,
        clear_color,
        m,
        fonts,
        total_elapsed,
        text_cache,
        scratch,
        &NULL_TEXTURE_CONTEXT,
    )
}

#[inline(always)]
pub fn build_screen_cached_with_scratch_and_texture_context<T: TextureContext + ?Sized>(
    actors: &[actors::Actor],
    clear_color: [f32; 4],
    m: &Metrics,
    fonts: &font::FontMap,
    total_elapsed: f32,
    text_cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    texture_ctx: &T,
) -> RenderFrame {
    build_screen_cached_with_scratch_and_texture_context_impl(
        actors,
        clear_color,
        m,
        fonts,
        total_elapsed,
        text_cache,
        scratch,
        texture_ctx,
        None,
    )
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
pub fn build_screen_cached_with_scratch_and_texture_context_and_actor_resources<
    T: TextureContext + ?Sized,
>(
    actors: &[actors::Actor],
    clear_color: [f32; 4],
    m: &Metrics,
    fonts: &font::FontMap,
    total_elapsed: f32,
    text_cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    texture_ctx: &T,
    actor_resources: &actors::ActorResourceArena,
) -> RenderFrame {
    build_screen_cached_with_scratch_and_texture_context_impl(
        actors,
        clear_color,
        m,
        fonts,
        total_elapsed,
        text_cache,
        scratch,
        texture_ctx,
        Some(actor_resources),
    )
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
/// Composes ordered borrowed actor slices as one continuous actor stream.
/// Camera scopes and painter order may cross slice boundaries.
pub fn build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources<
    T: TextureContext + ?Sized,
>(
    actor_segments: &[ActorSegment<'_>],
    clear_color: [f32; 4],
    m: &Metrics,
    fonts: &font::FontMap,
    total_elapsed: f32,
    text_cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    texture_ctx: &T,
    actor_resources: &actors::ActorResourceArena,
) -> RenderFrame {
    build_passes(
        actor_segments.iter().copied(),
        &[],
        clear_color,
        m,
        fonts,
        total_elapsed,
        text_cache,
        scratch,
        texture_ctx,
        Some(actor_resources),
    )
}

/// A borrowed actor slice plus an optional already-resolved draw tail, with
/// presentation metadata applied to both during composition. Camera matrices
/// stay with their retained owner and are borrowed for the composition call.
#[derive(Clone, Copy, Debug)]
pub struct ActorSegment<'a> {
    source: ActorSegmentSource<'a>,
    cameras: [Option<&'a Matrix4>; 3],
    projection_prefix: Option<&'a Matrix4>,
    z_shift: i16,
    blend: Option<BlendMode>,
    placement: ActorSegmentPlacement,
}

const IDENTITY_TINT: [f32; 4] = [1.0; 4];

#[derive(Clone, Copy, Debug)]
enum ActorSegmentSource<'a> {
    Actors {
        actors: &'a [actors::Actor],
        draws: &'a [actors::FlatDraw],
        tint: &'a [f32; 4],
    },
    Flat {
        draws: &'a [actors::FlatDraw],
        tail: &'a [actors::FlatDraw],
        tint: &'a [f32; 4],
    },
    StyledFlat {
        draws: &'a [actors::FlatDraw],
        tail: &'a [actors::FlatDraw],
        style: &'a FlatProxyStyle,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct FlatTintStack {
    stages: [[f32; 4]; 3],
    len: u8,
}

impl FlatTintStack {
    const fn pair(source: [f32; 4], proxy: [f32; 4]) -> Self {
        Self {
            stages: [source, proxy, [1.0; 4]],
            len: 2,
        }
    }

    fn push(&mut self, tint: [f32; 4]) {
        let index = usize::from(self.len);
        assert!(index < self.stages.len(), "flat proxy tint stack overflow");
        self.stages[index] = tint;
        self.len += 1;
    }

    #[inline(always)]
    fn apply(self, color: [f32; 4]) -> [f32; 4] {
        match self.len {
            0 => color,
            1 => mul_rgba(color, self.stages[0]),
            2 => mul_rgba(mul_rgba(color, self.stages[0]), self.stages[1]),
            3 => mul_rgba(
                mul_rgba(mul_rgba(color, self.stages[0]), self.stages[1]),
                self.stages[2],
            ),
            _ => unreachable!("fixed flat proxy tint domain"),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct ActorSegmentCamera<'a> {
    root: &'a Matrix4,
    suffix: &'a Matrix4,
}

#[derive(Clone, Copy, Debug)]
enum ActorSegmentPlacement {
    None,
    Offset([f32; 2]),
    XFold(ActorXFold),
    XFoldOffset(ActorXFold, [f32; 2]),
    FlatOffset([f32; 2]),
}

/// Folds actor X offsets around a fixed pivot during composition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActorXFold {
    pivot_x: f32,
    scale_x: f32,
}

/// Fixed presentation state for a direct flat proxy.
///
/// Source, proxy, and optional enclosing tints remain separate so composition
/// preserves their original f32 order. The optional source X fold is applied
/// before proxy placement. Both operations remain bounded without rebuilding
/// per-draw Actor values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatProxyStyle {
    tints: FlatTintStack,
    x_fold: Option<ActorXFold>,
}

impl FlatProxyStyle {
    /// Creates the fixed source/proxy stages and optional source-space fold.
    #[must_use]
    pub const fn new(
        source_tint: [f32; 4],
        proxy_tint: [f32; 4],
        x_fold: Option<ActorXFold>,
    ) -> Self {
        Self {
            tints: FlatTintStack::pair(source_tint, proxy_tint),
            x_fold,
        }
    }

    /// Appends the one supported enclosing tint stage.
    ///
    /// # Panics
    ///
    /// Panics if an enclosing stage was already appended.
    pub fn push_enclosing_tint(&mut self, tint: [f32; 4]) {
        assert_eq!(
            self.tints.len, 2,
            "flat proxy already has an enclosing tint"
        );
        self.tints.push(tint);
    }
}

impl ActorXFold {
    #[must_use]
    pub const fn new(pivot_x: f32, scale_x: f32) -> Self {
        Self { pivot_x, scale_x }
    }

    #[inline(always)]
    fn offset(self, mut offset: [f32; 2]) -> [f32; 2] {
        offset[0] = (offset[0] - self.pivot_x).mul_add(self.scale_x, self.pivot_x);
        offset
    }

    #[inline(always)]
    fn text_scale(self, mut scale: [f32; 2]) -> [f32; 2] {
        scale[0] *= self.scale_x;
        scale
    }
}

impl<'a> ActorSegment<'a> {
    /// Applies a clip-space parent transform to every camera in this fragment.
    #[inline]
    #[must_use]
    pub fn with_projection(mut self, prefix: &'a Matrix4) -> Self {
        self.projection_prefix = (*prefix != Matrix4::IDENTITY).then_some(prefix);
        self
    }

    /// Translates this fragment, including its flat draw tail, without cloning actors.
    #[inline]
    #[must_use]
    pub fn with_offset(mut self, offset: [f32; 2]) -> Self {
        if offset == [0.0; 2] {
            return self;
        }
        let add = |a: [f32; 2]| [a[0] + offset[0], a[1] + offset[1]];
        self.placement = match self.placement {
            ActorSegmentPlacement::None => ActorSegmentPlacement::Offset(offset),
            ActorSegmentPlacement::Offset(prior) => ActorSegmentPlacement::Offset(add(prior)),
            ActorSegmentPlacement::XFold(fold) => ActorSegmentPlacement::XFoldOffset(fold, offset),
            ActorSegmentPlacement::XFoldOffset(fold, prior) => {
                ActorSegmentPlacement::XFoldOffset(fold, add(prior))
            }
            ActorSegmentPlacement::FlatOffset(prior) => {
                ActorSegmentPlacement::FlatOffset(add(prior))
            }
        };
        self
    }

    #[inline]
    #[must_use]
    pub const fn new(actors: &'a [actors::Actor]) -> Self {
        Self {
            source: ActorSegmentSource::Actors {
                actors,
                draws: &[],
                tint: &IDENTITY_TINT,
            },
            cameras: [None; 3],
            projection_prefix: None,
            z_shift: 0,
            blend: None,
            placement: ActorSegmentPlacement::None,
        }
    }

    #[inline]
    #[must_use]
    pub const fn shifted(actors: &'a [actors::Actor], z_shift: i16) -> Self {
        Self {
            source: ActorSegmentSource::Actors {
                actors,
                draws: &[],
                tint: &IDENTITY_TINT,
            },
            cameras: [None; 3],
            projection_prefix: None,
            z_shift,
            blend: None,
            placement: ActorSegmentPlacement::None,
        }
    }

    #[must_use]
    pub const fn folded(actors: &'a [actors::Actor], z_shift: i16, x_fold: ActorXFold) -> Self {
        Self {
            source: ActorSegmentSource::Actors {
                actors,
                draws: &[],
                tint: &IDENTITY_TINT,
            },
            cameras: [None; 3],
            projection_prefix: None,
            z_shift,
            blend: None,
            placement: ActorSegmentPlacement::XFold(x_fold),
        }
    }

    #[must_use]
    pub const fn transformed(
        actors: &'a [actors::Actor],
        z_shift: i16,
        tint: &'a [f32; 4],
        blend: Option<BlendMode>,
        root_camera: &'a Matrix4,
        camera_suffix: &'a Matrix4,
        x_fold: Option<ActorXFold>,
    ) -> Self {
        Self {
            source: ActorSegmentSource::Actors {
                actors,
                draws: &[],
                tint,
            },
            cameras: [Some(root_camera), Some(camera_suffix), None],
            projection_prefix: None,
            z_shift,
            blend,
            placement: match x_fold {
                Some(x_fold) => ActorSegmentPlacement::XFold(x_fold),
                None => ActorSegmentPlacement::None,
            },
        }
    }

    /// Appends an already-resolved flat draw tail after this actor slice. The
    /// optional camera is the final view-projection matrix for those draws;
    /// actor camera scopes must be closed before the tail begins.
    #[inline]
    #[must_use]
    pub const fn with_flat_draws(
        mut self,
        draws: &'a [actors::FlatDraw],
        camera: Option<&'a Matrix4>,
    ) -> Self {
        self.source = match self.source {
            ActorSegmentSource::Actors { actors, tint, .. } => ActorSegmentSource::Actors {
                actors,
                draws,
                tint,
            },
            source @ (ActorSegmentSource::Flat { .. } | ActorSegmentSource::StyledFlat { .. }) => {
                source
            }
        };
        self.cameras[2] = camera;
        self
    }

    /// Borrows a source-ordered draw fragment through ActorProxy-compatible
    /// frame placement. Child Z values are replaced by the proxy layer,
    /// matching a normalized `SharedFrame` without rebuilding wide Actor values.
    #[must_use]
    pub const fn flat_proxy(
        draws: &'a [actors::FlatDraw],
        offset: [f32; 2],
        z: i16,
        tint: &'a [f32; 4],
        blend: BlendMode,
    ) -> Self {
        Self::flat_proxy_with_camera(draws, offset, z, tint, blend, None)
    }

    /// Borrows a source-ordered draw fragment through ActorProxy-compatible
    /// frame placement and an optional already-resolved camera scope.
    #[must_use]
    pub const fn flat_proxy_with_camera(
        draws: &'a [actors::FlatDraw],
        offset: [f32; 2],
        z: i16,
        tint: &'a [f32; 4],
        blend: BlendMode,
        camera: Option<&'a Matrix4>,
    ) -> Self {
        Self::flat_proxy_with_cameras(draws, offset, z, tint, blend, None, camera)
    }

    /// Borrows an ActorProxy-compatible draw fragment while preserving an
    /// enclosing camera registration before the optional source camera. The
    /// source camera controls the draws when present; otherwise the enclosing
    /// camera does. This matches a one-source nested camera scope without
    /// rebuilding camera actors.
    #[must_use]
    pub const fn flat_proxy_with_cameras(
        draws: &'a [actors::FlatDraw],
        offset: [f32; 2],
        z: i16,
        tint: &'a [f32; 4],
        blend: BlendMode,
        enclosing_camera: Option<&'a Matrix4>,
        source_camera: Option<&'a Matrix4>,
    ) -> Self {
        Self {
            source: ActorSegmentSource::Flat {
                draws,
                tail: &[],
                tint,
            },
            cameras: [enclosing_camera, source_camera, None],
            projection_prefix: None,
            z_shift: z,
            blend: Some(blend),
            placement: ActorSegmentPlacement::FlatOffset(offset),
        }
    }

    /// Borrows an ActorProxy-compatible fragment while applying retained
    /// source/proxy/AFT tints in their original floating-point order.
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub const fn flat_proxy_styled_with_cameras(
        draws: &'a [actors::FlatDraw],
        offset: [f32; 2],
        z: i16,
        proxy_style: &'a FlatProxyStyle,
        blend: BlendMode,
        enclosing_camera: Option<&'a Matrix4>,
        source_camera: Option<&'a Matrix4>,
    ) -> Self {
        Self {
            source: ActorSegmentSource::StyledFlat {
                draws,
                tail: &[],
                style: proxy_style,
            },
            cameras: [enclosing_camera, source_camera, None],
            projection_prefix: None,
            z_shift: z,
            blend: Some(blend),
            placement: ActorSegmentPlacement::FlatOffset(offset),
        }
    }

    /// Borrows two camera-delimited `ActorProxy` source runs through one shared
    /// enclosing camera scope. Each run retains independent local-Z
    /// normalization while the enclosing matrix is registered only once.
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub const fn flat_proxy_pair(
        draws: &'a [actors::FlatDraw],
        tail_draws: &'a [actors::FlatDraw],
        offset: [f32; 2],
        z: i16,
        tint: &'a [f32; 4],
        blend: BlendMode,
        enclosing_camera: Option<&'a Matrix4>,
        cameras: [Option<&'a Matrix4>; 2],
    ) -> Self {
        Self {
            source: ActorSegmentSource::Flat {
                draws,
                tail: tail_draws,
                tint,
            },
            cameras: [enclosing_camera, cameras[0], cameras[1]],
            projection_prefix: None,
            z_shift: z,
            blend: Some(blend),
            placement: ActorSegmentPlacement::FlatOffset(offset),
        }
    }

    /// Borrows two camera-delimited proxy runs while applying the same bounded
    /// source/proxy/AFT tint sequence to both.
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub const fn flat_proxy_pair_styled(
        draws: &'a [actors::FlatDraw],
        tail_draws: &'a [actors::FlatDraw],
        offset: [f32; 2],
        z: i16,
        proxy_style: &'a FlatProxyStyle,
        blend: BlendMode,
        enclosing_camera: Option<&'a Matrix4>,
        cameras: [Option<&'a Matrix4>; 2],
    ) -> Self {
        Self {
            source: ActorSegmentSource::StyledFlat {
                draws,
                tail: tail_draws,
                style: proxy_style,
            },
            cameras: [enclosing_camera, cameras[0], cameras[1]],
            projection_prefix: None,
            z_shift: z,
            blend: Some(blend),
            placement: ActorSegmentPlacement::FlatOffset(offset),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_screen_cached_with_scratch_and_texture_context_impl<T: TextureContext + ?Sized>(
    actors: &[actors::Actor],
    clear_color: [f32; 4],
    m: &Metrics,
    fonts: &font::FontMap,
    total_elapsed: f32,
    text_cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    texture_ctx: &T,
    actor_resources: Option<&actors::ActorResourceArena>,
) -> RenderFrame {
    build_passes(
        std::iter::once(ActorSegment::new(actors)),
        &[],
        clear_color,
        m,
        fonts,
        total_elapsed,
        text_cache,
        scratch,
        texture_ctx,
        actor_resources,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "composition receives explicit frame resources and retained scratch"
)]
/// Composes main actors and explicit offscreen passes in dependency order.
///
/// Targets execute in slice order before the main pass. Each target has its own
/// coordinate system; main placement and camera scopes do not affect captures.
/// The repeatable main iterator is cloned to size reusable composition storage.
pub fn build_passes<'a, T, I>(
    actor_segments: I,
    render_targets: &[actors::RenderTarget],
    clear_color: [f32; 4],
    m: &Metrics,
    fonts: &font::FontMap,
    total_elapsed: f32,
    text_cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    texture_ctx: &T,
    actor_resources: Option<&actors::ActorResourceArena>,
) -> RenderFrame
where
    T: TextureContext + ?Sized,
    I: Clone + Iterator<Item = ActorSegment<'a>>,
{
    let mut render = build_single_pass_cached_with_scratch_and_texture_context_impl(
        actor_segments,
        clear_color,
        m,
        fonts,
        total_elapsed,
        text_cache,
        scratch,
        texture_ctx,
        actor_resources,
        true,
    );

    let mut target_frames = std::mem::take(&mut scratch.render_target_frames);
    target_frames.clear();
    for target in render_targets {
        let index = target_frames.len();
        if index == scratch.render_target_scratches.len() {
            scratch
                .render_target_scratches
                .push(ComposeScratch::default());
        }
        let width = target.size[0].max(1);
        let height = target.size[1].max(1);
        let metrics = Metrics::centered(target.logical_size[0], target.logical_size[1]);
        let target_scratch = &mut scratch.render_target_scratches[index];
        let target_render = build_single_pass_cached_with_scratch_and_texture_context_impl(
            std::iter::once(ActorSegment::new(&target.children)),
            [0.0, 0.0, 0.0, 0.0],
            &metrics,
            fonts,
            total_elapsed,
            text_cache,
            target_scratch,
            texture_ctx,
            actor_resources,
            false,
        );
        debug_assert!(target_render.render_targets.is_empty());
        target_frames.push(renderer::RenderTargetFrame {
            texture_handle: target.texture_handle,
            width,
            height,
            viewport: [
                target.viewport[0].clamp(1, width),
                target.viewport[1].clamp(1, height),
            ],
            float_color: target.float_color,
            alpha: target.alpha,
            depth: target.depth,
            preserve: target.preserve,
            cameras: target_render.cameras,
            sprite_instances: target_render.sprite_instances,
            mesh_vertices: target_render.mesh_vertices,
            tmesh_instances: target_render.tmesh_instances,
            tmesh_geometries: target_render.tmesh_geometries,
            ops: target_render.ops,
        });
    }
    render.render_targets = target_frames;
    render
}

#[allow(
    unsafe_code,
    clippy::too_many_arguments,
    reason = "runtime FMA detection hoisted once per composition pass"
)]
fn build_single_pass_cached_with_scratch_and_texture_context_impl<'a, T, I>(
    actor_segments: I,
    clear_color: [f32; 4],
    m: &Metrics,
    fonts: &font::FontMap,
    total_elapsed: f32,
    text_cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    texture_ctx: &T,
    actor_resources: Option<&actors::ActorResourceArena>,
    apply_centering: bool,
) -> RenderFrame
where
    T: TextureContext + ?Sized,
    I: Clone + Iterator<Item = ActorSegment<'a>>,
{
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        #[target_feature(enable = "fma")]
        #[allow(
            unsafe_code,
            clippy::too_many_arguments,
            reason = "entered only after runtime FMA detection"
        )]
        unsafe fn build_single_pass_fma<'a, T, I>(
            actor_segments: I,
            clear_color: [f32; 4],
            m: &Metrics,
            fonts: &font::FontMap,
            total_elapsed: f32,
            text_cache: &mut TextLayoutCache,
            scratch: &mut ComposeScratch,
            texture_ctx: &T,
            actor_resources: Option<&actors::ActorResourceArena>,
            apply_centering: bool,
        ) -> RenderFrame
        where
            T: TextureContext + ?Sized,
            I: Clone + Iterator<Item = ActorSegment<'a>>,
        {
            build_single_pass_core::<true, T, I>(
                actor_segments,
                clear_color,
                m,
                fonts,
                total_elapsed,
                text_cache,
                scratch,
                texture_ctx,
                actor_resources,
                apply_centering,
            )
        }
        if std::arch::is_x86_feature_detected!("fma") {
            // SAFETY: runtime detection checks CPU and OS support for FMA (which implies AVX).
            return unsafe {
                build_single_pass_fma(
                    actor_segments,
                    clear_color,
                    m,
                    fonts,
                    total_elapsed,
                    text_cache,
                    scratch,
                    texture_ctx,
                    actor_resources,
                    apply_centering,
                )
            };
        }
    }
    build_single_pass_core::<false, T, I>(
        actor_segments,
        clear_color,
        m,
        fonts,
        total_elapsed,
        text_cache,
        scratch,
        texture_ctx,
        actor_resources,
        apply_centering,
    )
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn build_single_pass_core<'a, const FMA: bool, T, I>(
    actor_segments: I,
    clear_color: [f32; 4],
    m: &Metrics,
    fonts: &font::FontMap,
    total_elapsed: f32,
    text_cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    texture_ctx: &T,
    actor_resources: Option<&actors::ActorResourceArena>,
    apply_centering: bool,
) -> RenderFrame
where
    T: TextureContext + ?Sized,
    I: Clone + Iterator<Item = ActorSegment<'a>>,
{
    // Hold one immutable arena borrow for the whole composition pass. Resolving
    // an actor ID is then a bounds-checked slice access, not a RefCell borrow.
    let actor_textures = actor_resources.map(actors::ActorResourceArena::texture_keys);
    let actor_meshes = actor_resources.map(actors::ActorResourceArena::mesh_geometries);
    let mut builder = std::mem::take(&mut scratch.frame_builder);
    builder.clear();
    scratch.retained_frames.begin_pass();
    let object_capacity = actor_segments
        .clone()
        .fold(0usize, |count, segment| match segment.source {
            ActorSegmentSource::Actors { actors, draws, .. } => count
                .saturating_add(actors.len())
                .saturating_add(draws.len()),
            ActorSegmentSource::Flat { draws, tail, .. }
            | ActorSegmentSource::StyledFlat { draws, tail, .. } => {
                count.saturating_add(draws.len()).saturating_add(tail.len())
            }
        })
        .saturating_mul(4)
        .max(64);
    if builder.items.capacity() < object_capacity {
        builder.reserve(object_capacity);
    }
    debug_assert!(builder.items.capacity() >= object_capacity);
    let mut sprite_instances = std::mem::take(&mut scratch.sprite_instances);
    sprite_instances.clear();
    if sprite_instances.capacity() < object_capacity {
        sprite_instances.reserve(object_capacity - sprite_instances.len());
    }
    debug_assert!(sprite_instances.capacity() >= object_capacity);
    let mut cameras = std::mem::take(&mut scratch.cameras);
    cameras.clear();
    if cameras.capacity() < 4 {
        cameras.reserve(4 - cameras.len());
    }
    debug_assert!(cameras.capacity() >= 4);
    let mut texture_cache = std::mem::take(&mut scratch.texture_cache);
    texture_cache.begin_frame(texture_ctx);
    cameras.push(m.projection());
    let mut order_counter: u32 = 0;
    let mut masks = std::mem::take(&mut scratch.masks);
    masks.clear();
    if masks.capacity() < 8 {
        masks.reserve(8 - masks.len());
    }
    debug_assert!(masks.capacity() >= 8);

    let root_rect = SmRect {
        x: 0.0,
        y: 0.0,
        w: m.right - m.left,
        h: m.top - m.bottom,
    };
    let camera: u8 = 0;

    let mut sequence = ActorSequenceState::new(camera);
    let mut pass = ComposePass {
        m,
        fonts,
        scratch: &mut *scratch,
        cameras: &mut cameras,
        masks: &mut masks,
        order_counter: &mut order_counter,
        out: &mut builder,
        sprite_instances: &mut sprite_instances,
        text_cache,
        texture_cache: &mut texture_cache,
        texture_ctx,
        actor_textures: actor_textures.as_deref(),
        actor_meshes: actor_meshes.as_deref(),
        total_elapsed,
        last_font: None,
    };
    for segment in actor_segments {
        let base_camera = sequence.base_camera;
        if let Some(prefix) = segment.projection_prefix {
            sequence.base_camera = sequence.camera_id(*prefix * pass.cameras[0], pass.cameras);
        }
        if sequence.camera_stack.is_empty() {
            sequence.active_camera = sequence.base_camera;
        }
        let offset = match segment.placement {
            ActorSegmentPlacement::Offset(offset)
            | ActorSegmentPlacement::XFoldOffset(_, offset) => offset,
            _ => [0.0; 2],
        };
        let (actors, tint) = match segment.source {
            ActorSegmentSource::Actors { actors, tint, .. } => (actors, *tint),
            ActorSegmentSource::Flat { .. } | ActorSegmentSource::StyledFlat { .. } => {
                (&[][..], IDENTITY_TINT)
            }
        };
        let segment_camera = match (segment.cameras[0], segment.cameras[1]) {
            (Some(root), Some(suffix))
                if matches!(segment.source, ActorSegmentSource::Actors { .. }) =>
            {
                Some(ActorSegmentCamera { root, suffix })
            }
            _ => None,
        };
        build_actor_sequence_pass::<T, FMA>(
            &mut pass,
            actors,
            segment_camera.as_ref(),
            &mut sequence,
            ActorPlace {
                parent: SmRect {
                    x: root_rect.x + offset[0],
                    y: root_rect.y + offset[1],
                    ..root_rect
                },
                base_z: segment.z_shift,
                camera: 0,
                style: ComposeStyle {
                    tint,
                    blend: segment.blend,
                },
                x_fold: match segment.placement {
                    ActorSegmentPlacement::XFold(x_fold)
                    | ActorSegmentPlacement::XFoldOffset(x_fold, _) => Some(x_fold),
                    ActorSegmentPlacement::None
                    | ActorSegmentPlacement::Offset(_)
                    | ActorSegmentPlacement::FlatOffset(_) => None,
                },
                camera_prefix: segment.projection_prefix,
            },
        );
        let has_flat_draws = match segment.source {
            ActorSegmentSource::Actors { draws, .. } => !draws.is_empty(),
            ActorSegmentSource::Flat { draws, tail, .. }
            | ActorSegmentSource::StyledFlat { draws, tail, .. } => {
                !draws.is_empty() || !tail.is_empty()
            }
        };
        debug_assert!(
            !has_flat_draws || sequence.camera_stack.is_empty(),
            "flat draws cannot begin inside an actor camera scope"
        );
        build_flat_draws_pass::<T, FMA>(&mut pass, &segment, root_rect, &mut sequence);
        sequence.base_camera = base_camera;
    }

    pack_draw_vertex_colors(
        &mut builder,
        &mut sprite_instances,
        &mut scratch.recycled_text_mesh_vertices,
        actor_meshes.as_deref(),
    );
    let needs_draw_order = !builder
        .items
        .windows(2)
        .all(|pair| pair[0].sort_key() <= pair[1].sort_key());
    if needs_draw_order {
        let sort_started = scratch.collect_frame_stats.then(Instant::now);
        let used_prepared = scratch.draw_layer_order.apply(&mut builder.items);
        if !used_prepared {
            sort_composed_draw_items_vec(&mut builder.items, scratch);
        }
        if let Some(started) = sort_started {
            scratch.frame_stats.sort_us = elapsed_us_since(started);
            scratch.frame_stats.sort_fallback = !used_prepared;
        }
    }
    scratch.masks = masks;
    scratch.texture_cache = texture_cache;

    // Overscan adjustment (CenterImage): post-multiply a centering matrix onto
    // every camera in clip space. This single global point
    // covers the base camera, any custom pushed cameras, and screenshots, and is
    // applied live without rebuilding projections.
    if apply_centering && let Some(centering) = space::current_centering_matrix() {
        for cam in &mut cameras {
            *cam = centering * *cam;
        }
    }

    let mut mesh_vertices = std::mem::take(&mut scratch.mesh_vertices);
    let mut tmesh_instances = std::mem::take(&mut scratch.tmesh_instances);
    let mut tmesh_geometries = std::mem::take(&mut scratch.tmesh_geometries);
    let mut ops = std::mem::take(&mut scratch.ops);
    mesh_vertices.clear();
    tmesh_instances.clear();
    tmesh_geometries.clear();
    ops.clear();
    scratch.geometry_index.clear();
    // Reordering can fragment sprite runs. Count the gather plan while
    // finalizing so the hot path never rescans the completed operation list.
    let gather_plan = finish_frame_core::<FMA>(
        needs_draw_order,
        &mut builder,
        actor_meshes.as_deref(),
        &mut scratch.recycled_geometries,
        &mut scratch.recycled_text_mesh_vertices,
        &mut mesh_vertices,
        &mut tmesh_instances,
        &mut tmesh_geometries,
        &mut ops,
        &mut scratch.geometry_index,
    );
    if needs_draw_order {
        let gather = if sprite_gather_is_profitable(gather_plan) {
            let mut sorted_sprite_instances = std::mem::take(&mut scratch.sorted_sprite_instances);
            gather_finalized_sprites_core(
                &mut ops,
                &mut sprite_instances,
                &mut sorted_sprite_instances,
                gather_plan,
            );
            scratch.sorted_sprite_instances = sorted_sprite_instances;
            gather_plan
        } else {
            SpriteGatherStats {
                sprites: 0,
                runs_before: gather_plan.runs_before,
                runs_after: gather_plan.runs_before,
            }
        };
        if scratch.collect_frame_stats {
            scratch.frame_stats.sprite_gathered = gather.sprites;
            scratch.frame_stats.sprite_runs_before = gather.runs_before;
            scratch.frame_stats.sprite_runs_after = gather.runs_after;
        }
    }
    scratch.frame_builder = builder;

    RenderFrame {
        clear_color,
        render_targets: Vec::new(),
        cameras,
        sprite_instances,
        mesh_vertices,
        tmesh_instances,
        tmesh_geometries,
        ops,
    }
}

#[derive(Default)]
pub struct ComposeScratch {
    frame_builder: FrameBuilder,
    sprite_instances: Vec<renderer::SpriteInstanceRaw>,
    sorted_sprite_instances: Vec<renderer::SpriteInstanceRaw>,
    mesh_vertices: Vec<renderer::MeshVertex>,
    tmesh_instances: Vec<renderer::TexturedMeshInstanceRaw>,
    tmesh_geometries: Vec<renderer::TexturedMeshGeometry>,
    ops: Vec<renderer::DrawOp>,
    render_target_frames: Vec<renderer::RenderTargetFrame>,
    render_target_scratches: Vec<Self>,
    geometry_index: FrameGeometryIndex,
    cameras: Vec<Matrix4>,
    masks: Vec<WorldRect>,
    draw_layer_order: DrawLayerOrder,
    z_counts: Vec<usize>,
    z_perm: Vec<usize>,
    sparse_z_keys: Vec<usize>,
    sparse_z_bucket_by_key: Vec<u8>,
    texture_cache: TextureLookupCache,
    transient_text_mesh_builders: Vec<TextMeshBatchBuilder>,
    text_attr_scratch: TextAttrScratch,
    recycled_text_mesh_vertices: Vec<Vec<renderer::TexturedMeshVertex>>,
    /// `Shared` and `RetainedFrame`-owned `Reusable` textured-mesh buffers handed
    /// back by `recycle_frame` so the immediately following frame can move
    /// matching geometries back into `RenderFrame::tmesh_geometries` without
    /// atomic refcount traffic. Unused entries are cleared at the end of
    /// `finish_frame`, and `reusable` entries are cleared before any retained
    /// frame rebuilds.
    recycled_geometries: RecycledGeometryPool,
    retained_frames: RetainedFrameCache,
    collect_frame_stats: bool,
    frame_stats: ComposeFrameStats,
}

pub const COMPOSE_STORAGE_SLOTS: usize = 22;
pub const COMPOSE_STORAGE_NAMES: [&str; COMPOSE_STORAGE_SLOTS] = [
    "draw_items",
    "mesh_payloads",
    "tmesh_payloads",
    "sprite_inst",
    "sprite_sort",
    "mesh_vertices",
    "tmesh_inst",
    "tmesh_geoms",
    "draw_ops",
    "tmesh_geom_map",
    "cameras",
    "masks",
    "z_counts",
    "z_perm",
    "sparse_z_keys",
    "sparse_z_buckets",
    "texture_lookups",
    "text_builders",
    "text_recycle",
    "text_vertices",
    "retained_frames",
    "text_attributes",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ComposeStorageStats {
    pub capacities: [u32; COMPOSE_STORAGE_SLOTS],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ComposeFrameStats {
    pub sort_us: u32,
    /// The general sorter was needed for this frame.
    pub sort_fallback: bool,
    pub sprite_gathered: u32,
    pub sprite_runs_before: u32,
    pub sprite_runs_after: u32,
}

impl ComposeScratch {
    /// Reserves the permutation/count storage needed when a known group can
    /// expand into distinct draw items after the representative warmup frame.
    pub fn prewarm_draw_sort(&mut self, draw_count: usize) {
        if self.z_counts.capacity() < draw_count {
            self.z_counts
                .reserve(draw_count.saturating_sub(self.z_counts.len()));
        }
        if self.z_perm.capacity() < draw_count {
            self.z_perm
                .reserve(draw_count.saturating_sub(self.z_perm.len()));
        }
    }

    /// Retains one representative working-set of spare capacity after a screen
    /// has composed its transition frame and prewarmed its dynamic text paths.
    ///
    /// The caller owns the lifetime boundary. This idempotently grows the maps
    /// and vectors to the bounded working-set floor plus one set of headroom;
    /// repeated screen entries perform no further allocation unless a larger
    /// floor is requested. It performs no per-frame work and never shrinks or
    /// evicts storage.
    pub fn retain_working_set_headroom(
        &mut self,
        draw_floor: usize,
        sorted_sprite_floor: usize,
        textured_mesh_floor: usize,
        lookup_floor: usize,
    ) {
        reserve_vec_headroom(&mut self.frame_builder.items, draw_floor);
        let ordered_capacity = self.frame_builder.items.capacity().min(MAX_PREPARED_LAYER_ITEMS);
        let ordered_items = &mut self.draw_layer_order.ordered_items;
        ordered_items.reserve_exact(ordered_capacity.saturating_sub(ordered_items.len()));
        reserve_vec_headroom(&mut self.frame_builder.textured_meshes, textured_mesh_floor);
        self.recycled_geometries.reserve_headroom(textured_mesh_floor);
        reserve_vec_headroom(&mut self.sprite_instances, draw_floor);
        reserve_vec_headroom(&mut self.sorted_sprite_instances, sorted_sprite_floor);
        reserve_vec_headroom(&mut self.sparse_z_keys, lookup_floor);
        reserve_map_headroom(&mut self.texture_cache.entries, lookup_floor);
    }

    /// Enables or disables low-overhead timing for the next composition pass.
    #[inline(always)]
    pub fn begin_frame_stats(&mut self, enabled: bool) {
        self.collect_frame_stats = enabled;
        self.frame_stats = ComposeFrameStats::default();
    }

    #[inline(always)]
    #[must_use]
    pub const fn frame_stats(&self) -> ComposeFrameStats {
        self.frame_stats
    }

    pub fn recycle_frame(&mut self, render: &mut RenderFrame) {
        let mut targets = std::mem::take(&mut render.render_targets);
        for (index, target) in targets.drain(..).enumerate() {
            let Some(target_scratch) = self.render_target_scratches.get_mut(index) else {
                continue;
            };
            target_scratch.recycle_target_frame(target);
        }
        self.render_target_frames = targets;
        let mut geometries = std::mem::take(&mut render.tmesh_geometries);
        self.recycled_geometries
            .recycle_from(&mut geometries, &mut self.recycled_text_mesh_vertices);
        self.tmesh_geometries = geometries;
        // These buffers contain plain values and are cleared before the next
        // composition pass.
        self.sprite_instances = std::mem::take(&mut render.sprite_instances);
        self.mesh_vertices = std::mem::take(&mut render.mesh_vertices);
        self.tmesh_instances = std::mem::take(&mut render.tmesh_instances);
        self.ops = std::mem::take(&mut render.ops);
        self.cameras = std::mem::take(&mut render.cameras);
    }

    fn recycle_target_frame(&mut self, mut target: renderer::RenderTargetFrame) {
        let mut geometries = std::mem::take(&mut target.tmesh_geometries);
        self.recycled_geometries
            .recycle_from(&mut geometries, &mut self.recycled_text_mesh_vertices);
        self.tmesh_geometries = geometries;
        self.sprite_instances = target.sprite_instances;
        self.mesh_vertices = target.mesh_vertices;
        self.tmesh_instances = target.tmesh_instances;
        self.ops = target.ops;
        self.cameras = target.cameras;
    }

    /// Starts a new song-lifetime retained presentation working set.
    pub fn clear_retained_frames(&mut self) {
        self.retained_frames.clear();
        self.recycled_geometries.clear_all();
        for target in &mut self.render_target_scratches {
            target.clear_retained_frames();
        }
    }

    #[must_use]
    pub fn retained_frame_stats(&self) -> RetainedFrameCacheStats {
        let mut stats = self.retained_frames.stats;
        stats.entries = saturating_u32(self.retained_frames.entries.len());
        stats
    }

    pub fn reset_retained_frame_stats(&mut self) {
        self.retained_frames.stats = RetainedFrameCacheStats::default();
    }

    /// Returns retained CPU buffer capacities for opt-in frame diagnostics.
    ///
    /// The nested text-vertex total is linear in a hard-capped set of 512
    /// buffers, so callers should sample this only when diagnostics are active.
    #[must_use]
    pub fn storage_stats(&self) -> ComposeStorageStats {
        let text_vertex_capacity = self
            .recycled_text_mesh_vertices
            .iter()
            .fold(0usize, |sum, vertices| {
                sum.saturating_add(vertices.capacity())
            });
        let attr_capacity = [
            &self.text_attr_scratch.start_order,
            &self.text_attr_scratch.active,
        ]
        .into_iter()
        .filter(|indices| indices.spilled())
        .fold(0usize, |sum, indices| {
            sum.saturating_add(indices.capacity())
        });
        ComposeStorageStats {
            capacities: [
                saturating_u32(
                    self.frame_builder.items.capacity()
                        .saturating_add(self.draw_layer_order.ordered_items.capacity()),
                ),
                saturating_u32(self.frame_builder.meshes.capacity()),
                saturating_u32(self.frame_builder.textured_meshes.capacity()),
                saturating_u32(self.sprite_instances.capacity()),
                saturating_u32(self.sorted_sprite_instances.capacity()),
                saturating_u32(self.mesh_vertices.capacity()),
                saturating_u32(self.tmesh_instances.capacity()),
                saturating_u32(self.tmesh_geometries.capacity()),
                saturating_u32(self.ops.capacity()),
                saturating_u32(self.geometry_index.entries.capacity()),
                saturating_u32(self.cameras.capacity()),
                saturating_u32(self.masks.capacity()),
                saturating_u32(self.z_counts.capacity()),
                saturating_u32(self.z_perm.capacity()),
                saturating_u32(self.sparse_z_keys.capacity()),
                saturating_u32(self.sparse_z_bucket_by_key.capacity()),
                saturating_u32(self.texture_cache.entries.capacity()),
                saturating_u32(self.transient_text_mesh_builders.capacity()),
                saturating_u32(self.recycled_text_mesh_vertices.capacity()),
                saturating_u32(text_vertex_capacity),
                saturating_u32(self.retained_frames.entries.capacity()),
                saturating_u32(attr_capacity),
            ],
        }
    }

    #[inline(always)]
    const fn transient_text_mesh_scratch(
        &mut self,
    ) -> (
        &mut Vec<TextMeshBatchBuilder>,
        &mut Vec<Vec<renderer::TexturedMeshVertex>>,
        &mut TextAttrScratch,
    ) {
        (
            &mut self.transient_text_mesh_builders,
            &mut self.recycled_text_mesh_vertices,
            &mut self.text_attr_scratch,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RetainedFrameCacheStats {
    pub hits: u32,
    pub misses: u32,
    pub saturated: u32,
    pub entries: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct RetainedFrameKey {
    frame_id: u64,
    parent: [u32; 4],
    metrics: [u32; 4],
    tint: [u32; 4],
    base_z: i16,
    blend: u8,
}

#[derive(Default)]
struct CachedRetainedFrame {
    /// Fragment revision and texture generation this output was composed from.
    /// Constant for a fragment that never changes.
    stamp: (u64, u64),
    items: Vec<DrawItem>,
    meshes: Vec<MeshPayload>,
    /// Lent to every frame that draws this output. Absent without textured meshes.
    textured_meshes: Option<Arc<Vec<TexturedMeshPayload>>>,
    has_encoded_vertex_colors: bool,
    sprite_instances: Vec<renderer::SpriteInstanceRaw>,
    /// Own copies of vertices that live in rotating or recycled buffers.
    vertices: Vec<Arc<Vec<renderer::TexturedMeshVertex>>>,
    /// Where the moving children go, in drawing order.
    gaps: Vec<RetainedFrameGap>,
}

struct RetainedFrameSlot {
    key: RetainedFrameKey,
    /// The last composition pass that drew this output. Stored outside
    /// `CachedRetainedFrame` so taking `cached` while composing moving children
    /// never makes the active slot appear stale to eviction.
    used: u64,
    cached: CachedRetainedFrame,
}

/// The place of one moving child among the kept draws and sprites.
#[derive(Clone, Copy)]
struct RetainedFrameGap {
    child: u32,
    items: u32,
    sprites: u32,
}

/// What one moving child composed: the lengths of the draw and sprite lists
/// before and after it.
#[derive(Clone, Copy)]
struct MovingOutput {
    child: u32,
    start: [usize; 2],
    end: [usize; 2],
}

/// Precomposed actor fragments owned by the frame loop's compose scratch.
///
/// Owner/thread model: the game/render frame loop is the sole owner and caller.
/// Lifetime: until gameplay prewarm clears it for the next song. Capacity: 64
/// placement variants. Warmup: gameplay's transition prewarm composes every
/// retained fragment once. A hit copies typed payloads and compact items and
/// does not traverse actors or query text layout; only moving children are
/// composed again. A miss composes once and inserts if capacity remains. A live
/// fragment that was refilled, or whose textures may have changed, composes once
/// and replaces its entry in place, reusing the entry's buffers. When the cache
/// is full, a fragment that misses twice within the last 64 misses takes over
/// the entry and buffers of one that the previous pass did not draw; placements
/// that change on every frame are never inserted. Counters are exposed through
/// `retained_frame_stats`. Hit cost is linear only in the fragment's final draw
/// count; misses are bounded by the child count supplied by the screen.
struct RetainedFrameCache {
    /// Dense slot table (bounded by `MAX_RETAINED_FRAME_ENTRIES`).
    entries: Vec<RetainedFrameSlot>,
    /// Fallback key -> slot index map when `visit_order` does not match.
    index: HashMap<RetainedFrameKey, u8, deadlib_hash::FxBuildHasher>,
    /// Predicted slot index for the `i`-th retained frame lookup in a pass.
    visit_order: Vec<u8>,
    visit_cursor: usize,
    stats: RetainedFrameCacheStats,
    /// Composition passes so far.
    pass: u64,
    /// Hashes of the last fragments that found the cache full.
    turned_away: [u64; MAX_RETAINED_FRAME_ENTRIES],
    next_turned_away: usize,
    /// Reused while a fragment with moving children is composed.
    moving: Vec<MovingOutput>,
}

impl Default for RetainedFrameCache {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            index: HashMap::default(),
            visit_order: Vec::new(),
            visit_cursor: 0,
            stats: RetainedFrameCacheStats::default(),
            pass: 0,
            turned_away: [0; MAX_RETAINED_FRAME_ENTRIES],
            next_turned_away: 0,
            moving: Vec::new(),
        }
    }
}

impl RetainedFrameCache {
    #[inline(always)]
    fn begin_pass(&mut self) {
        self.pass += 1;
        self.visit_cursor = 0;
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.index.clear();
        self.visit_order.clear();
        self.visit_cursor = 0;
        self.stats = RetainedFrameCacheStats::default();
    }

    #[inline(always)]
    fn record_visit(&mut self, visit_pos: usize, slot: u8) {
        if visit_pos < self.visit_order.len() {
            self.visit_order[visit_pos] = slot;
        } else if visit_pos == self.visit_order.len()
            && self.visit_order.len() < MAX_RETAINED_FRAME_ENTRIES * 2
        {
            self.visit_order.push(slot);
        }
    }

    /// Look up `key`, checking the previous pass's visit order before probing
    /// the hash index.
    #[inline(always)]
    fn lookup_slot(&mut self, key: &RetainedFrameKey) -> (usize, Option<usize>) {
        let visit_pos = self.visit_cursor;
        self.visit_cursor = self.visit_cursor.saturating_add(1);
        if let Some(&slot) = self.visit_order.get(visit_pos)
            && let Some(entry) = self.entries.get(usize::from(slot))
            && entry.key == *key
        {
            return (visit_pos, Some(usize::from(slot)));
        }
        let found = self.index.get(key).copied().map(usize::from);
        if let Some(slot) = found {
            self.record_visit(visit_pos, slot as u8);
        }
        (visit_pos, found)
    }

    /// Chooses an entry to reuse in place when the cache is full.
    #[inline(never)]
    fn choose_eviction_slot(
        &mut self,
        key: &RetainedFrameKey,
        stamp: (u64, u64),
    ) -> Option<usize> {
        let hash = self.index.hasher().hash_one((key, stamp));
        if !self.turned_away.contains(&hash) {
            self.turned_away[self.next_turned_away] = hash;
            self.next_turned_away = (self.next_turned_away + 1) % MAX_RETAINED_FRAME_ENTRIES;
            return None;
        }
        let (slot_idx, _) = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.used + 1 < self.pass)
            .min_by_key(|(_, slot)| slot.used)?;
        Some(slot_idx)
    }

    fn remove_slot(&mut self, slot_idx: usize) {
        let removed = self.entries.swap_remove(slot_idx);
        self.index.remove(&removed.key);
        if let Some(moved) = self.entries.get(slot_idx) {
            self.index.insert(moved.key, slot_idx as u8);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum TMeshGeomKey {
    Cached(renderer::TMeshCacheKey),
    /// The address of the vertices.
    Shared(u64),
}

const FRAME_TMESH_GEOMS_MAX: usize = 128;

/// Finds the textured geometries that a frame already has.
///
/// Composition runs on one thread, which clears the index for every pass. A
/// frame looks up each text once, so this stays far below a general map: at
/// most half of the slots are taken, and clearing them is one small fill. The
/// entries are allocated once at their limit. Geometry past the limit is not
/// shared.
struct FrameGeometryIndex {
    /// One more than the entry that a slot leads to, or zero for a free slot.
    slots: [u8; 256],
    entries: Vec<(TMeshGeomKey, u32)>,
}

const _: () = assert!(FRAME_TMESH_GEOMS_MAX * 2 <= 256);

impl Default for FrameGeometryIndex {
    fn default() -> Self {
        Self {
            slots: [0; 256],
            entries: Vec::new(),
        }
    }
}

impl FrameGeometryIndex {
    fn clear(&mut self) {
        self.slots.fill(0);
        self.entries.clear();
    }

    /// The geometry known under `identity`. Otherwise notes that it is `geometry`.
    /// Returns `(existing, inserted_into_index)`.
    #[inline(always)]
    fn find_or_add_tracked(&mut self, identity: TMeshGeomKey, geometry: u32) -> (Option<u32>, bool) {
        let (TMeshGeomKey::Cached(bits) | TMeshGeomKey::Shared(bits)) = identity;
        let mut slot = (bits.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as u8;
        while self.slots[usize::from(slot)] != 0 {
            let entry = self.entries[usize::from(self.slots[usize::from(slot)]) - 1];
            if entry.0 == identity {
                return (Some(entry.1), false);
            }
            slot = slot.wrapping_add(1);
        }
        let known = self.entries.len();
        if known < FRAME_TMESH_GEOMS_MAX {
            if known == self.entries.capacity() {
                self.entries.reserve_exact(FRAME_TMESH_GEOMS_MAX - known);
            }
            self.entries.push((identity, geometry));
            self.slots[usize::from(slot)] = known as u8 + 1;
            return (None, true);
        }
        (None, false)
    }

    #[cfg(test)]
    #[inline(always)]
    fn find_or_add(&mut self, identity: TMeshGeomKey, geometry: u32) -> Option<u32> {
        self.find_or_add_tracked(identity, geometry).0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SpriteGatherStats {
    sprites: u32,
    runs_before: u32,
    runs_after: u32,
}

#[cfg(test)]
fma_leaf! {
    fn gather_finalized_sprites = gather_finalized_sprites_core(
        ops: &mut Vec<renderer::DrawOp>,
        sprite_instances: &mut Vec<renderer::SpriteInstanceRaw>,
        sorted: &mut Vec<renderer::SpriteInstanceRaw>,
        plan: SpriteGatherStats,
    )
}

/// Runs up to this length are copied in place, without a call to `memcpy`.
const SHORT_SPRITE_RUN: usize = 4;

#[inline(always)]
fn gather_finalized_sprites_core(
    ops: &mut Vec<renderer::DrawOp>,
    sprite_instances: &mut Vec<renderer::SpriteInstanceRaw>,
    sorted: &mut Vec<renderer::SpriteInstanceRaw>,
    plan: SpriteGatherStats,
) {
    sorted.clear();
    let sprite_count = plan.sprites as usize;
    if sorted.capacity() < sprite_count {
        sorted.reserve(sprite_count);
    }

    let mut write = 0usize;
    for read in 0..ops.len() {
        let mut op = ops[read];
        if let renderer::DrawOp::Sprite(ref mut run) = op {
            let start = run.instance_start as usize;
            let end = start.saturating_add(run.instance_count as usize);
            let new_start = saturating_u32(sorted.len());
            let instances = sprite_instances
                .get(start..end)
                .expect("sprite draw range references live instances");
            if instances.len() <= SHORT_SPRITE_RUN {
                for instance in instances {
                    push_copy(sorted, instance);
                }
            } else {
                sorted.extend_from_slice(instances);
            }
            run.instance_start = new_start;

            if write > 0
                && let renderer::DrawOp::Sprite(previous) = &mut ops[write - 1]
                && sprite_runs_are_compatible(*previous, *run)
            {
                previous.instance_count =
                    previous.instance_count.saturating_add(run.instance_count);
                continue;
            }
        }
        ops[write] = op;
        write += 1;
    }
    ops.truncate(write);
    debug_assert_eq!(sorted.len(), sprite_count);
    std::mem::swap(sprite_instances, sorted);
}

const MIN_GATHER_SAVED_RUNS: u32 = 8;
const GATHER_SAVED_RUN_RATIO: u32 = 4;

#[inline(always)]
const fn sprite_gather_is_profitable(stats: SpriteGatherStats) -> bool {
    let saved = stats.runs_before.saturating_sub(stats.runs_after);
    saved >= MIN_GATHER_SAVED_RUNS && saved.saturating_mul(GATHER_SAVED_RUN_RATIO) >= stats.sprites
}

#[inline(always)]
fn sprite_runs_are_compatible(previous: renderer::SpriteRun, current: renderer::SpriteRun) -> bool {
    previous.blend == current.blend
        && previous.texture_handle == current.texture_handle
        && previous.camera == current.camera
}

#[cold]
#[inline(never)]
fn clone_transient_vertices(
    vertices: &[renderer::TexturedMeshVertex],
) -> renderer::TexturedMeshVertices {
    renderer::TexturedMeshVertices::Transient(vertices.to_vec())
}

const MAX_RECYCLED_SHARED_GEOMETRIES: usize = 256;

#[derive(Default)]
struct RecycledGeometryPool {
    shared: Vec<Option<Arc<[renderer::TexturedMeshVertex]>>>,
    reusable: Vec<Option<Arc<Vec<renderer::TexturedMeshVertex>>>>,
    retained_reusable_mask: [u64; 4],
}

impl RecycledGeometryPool {
    fn reserve_headroom(&mut self, textured_mesh_floor: usize) {
        let floor = textured_mesh_floor.min(MAX_RECYCLED_SHARED_GEOMETRIES);
        reserve_vec_headroom(&mut self.shared, floor);
        reserve_vec_headroom(&mut self.reusable, floor);
    }

    fn clear_reusable(&mut self) {
        self.reusable.clear();
    }

    fn clear_all(&mut self) {
        self.shared.clear();
        self.reusable.clear();
        self.retained_reusable_mask = [0; 4];
    }

    #[inline(always)]
    fn mark_retained_reusable(&mut self, geometry: u32) {
        let idx = geometry as usize;
        if idx < MAX_RECYCLED_SHARED_GEOMETRIES {
            self.retained_reusable_mask[idx >> 6] |= 1u64 << (idx & 63);
        }
    }

    #[inline(always)]
    fn is_retained_reusable(&self, idx: usize) -> bool {
        idx < MAX_RECYCLED_SHARED_GEOMETRIES
            && ((self.retained_reusable_mask[idx >> 6] >> (idx & 63)) & 1) != 0
    }

    fn recycle_from(
        &mut self,
        geometries: &mut Vec<renderer::TexturedMeshGeometry>,
        recycled_text_mesh_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
    ) {
        self.shared.clear();
        self.reusable.clear();
        for (idx, geometry) in geometries.drain(..).enumerate() {
            match geometry.vertices {
                renderer::TexturedMeshVertices::Shared(vertices) => {
                    if self.shared.len() < MAX_RECYCLED_SHARED_GEOMETRIES {
                        self.shared.push(Some(vertices));
                    }
                }
                renderer::TexturedMeshVertices::Transient(mut vertices) => {
                    if recycled_text_mesh_vertices.len() < MAX_RECYCLED_TEXT_MESH_VERTEX_BUFFERS {
                        vertices.clear();
                        recycled_text_mesh_vertices.push(vertices);
                    }
                }
                renderer::TexturedMeshVertices::Reusable(vertices) => {
                    // Only retain `RetainedFrame`-owned `Reusable` buffers (which
                    // hold 1 ref in `own_vertices`, 1 in `textured_meshes`, and 1
                    // here -> strong_count >= 3). Caller-owned buffers like
                    // `PreparedTextMeshes` and `HoldMeshScratch` drop immediately
                    // so `Arc::get_mut` sees unique ownership.
                    if self.is_retained_reusable(idx)
                        && self.reusable.len() < MAX_RECYCLED_SHARED_GEOMETRIES
                        && Arc::strong_count(&vertices) >= 3
                    {
                        self.reusable.push(Some(vertices));
                    }
                }
            }
        }
        self.retained_reusable_mask = [0; 4];
    }
}

#[inline(always)]
fn take_recycled_arc<T: ?Sized>(
    recycled: &mut [Option<Arc<T>>],
    cursor: &mut usize,
    target: &Arc<T>,
) -> Option<Arc<T>> {
    let len = recycled.len();
    let start = *cursor;
    if start < len
        && let Some(arc) = &recycled[start]
        && Arc::ptr_eq(arc, target)
    {
        *cursor = start + 1;
        return recycled[start].take();
    }
    for i in start.saturating_add(1)..len {
        if let Some(arc) = &recycled[i]
            && Arc::ptr_eq(arc, target)
        {
            *cursor = i + 1;
            return recycled[i].take();
        }
    }
    for i in 0..start.min(len) {
        if let Some(arc) = &recycled[i]
            && Arc::ptr_eq(arc, target)
        {
            return recycled[i].take();
        }
    }
    None
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn push_cloned_payload_vertices(
    vertices: &PayloadVertices,
    cache_key: renderer::TMeshCacheKey,
    next_geometry: u32,
    from_lent: bool,
    actor_meshes: Option<&[Arc<[renderer::TexturedMeshVertex]>]>,
    recycled: &mut RecycledGeometryPool,
    shared_cursor: &mut usize,
    reusable_cursor: &mut usize,
    geometries: &mut Vec<renderer::TexturedMeshGeometry>,
) {
    match vertices {
        PayloadVertices::Shared(arc) => {
            let shared = take_recycled_arc(&mut recycled.shared, shared_cursor, arc)
                .unwrap_or_else(|| Arc::clone(arc));
            geometries.push(renderer::TexturedMeshGeometry {
                vertices: renderer::TexturedMeshVertices::Shared(shared),
                cache_key,
            });
        }
        PayloadVertices::Reusable(arc) => {
            let reusable = if from_lent {
                recycled.mark_retained_reusable(next_geometry);
                take_recycled_arc(&mut recycled.reusable, reusable_cursor, arc)
                    .unwrap_or_else(|| Arc::clone(arc))
            } else {
                Arc::clone(arc)
            };
            geometries.push(renderer::TexturedMeshGeometry {
                vertices: renderer::TexturedMeshVertices::Reusable(reusable),
                cache_key,
            });
        }
        PayloadVertices::Transient(vertices) => {
            geometries.push(renderer::TexturedMeshGeometry {
                vertices: clone_transient_vertices(vertices),
                cache_key,
            });
        }
        PayloadVertices::Arena { id, .. } => {
            if let Some(arc) = actor_meshes.and_then(|meshes| meshes.get(id.0 as usize)) {
                let shared = take_recycled_arc(&mut recycled.shared, shared_cursor, arc)
                    .unwrap_or_else(|| Arc::clone(arc));
                geometries.push(renderer::TexturedMeshGeometry {
                    vertices: renderer::TexturedMeshVertices::Shared(shared),
                    cache_key,
                });
            } else {
                geometries.push(renderer::TexturedMeshGeometry {
                    vertices: renderer::TexturedMeshVertices::Transient(Vec::new()),
                    cache_key,
                });
            }
        }
        PayloadVertices::SameAs { .. } | PayloadVertices::Emitted { .. } => {
            debug_assert!(false, "unexpected SameAs/Emitted in push_cloned_payload_vertices");
            geometries.push(renderer::TexturedMeshGeometry {
                vertices: renderer::TexturedMeshVertices::Transient(Vec::new()),
                cache_key,
            });
        }
    }
}

/// Out-of-line geometry materializer called only on the first draw of each
/// distinct `TexturedMeshGeometry` in a frame. Keeping this out of line keeps
/// `finish_frame::fused` small and free of register spilling.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn push_tmesh_geometry_from_builder(
    builder: &mut FrameBuilder,
    mut payload_index: u32,
    cache_key: renderer::TMeshCacheKey,
    next_geometry: u32,
    identity: Option<TMeshGeomKey>,
    can_move_same_as: bool,
    actor_meshes: Option<&[Arc<[renderer::TexturedMeshVertex]>]>,
    recycled: &mut RecycledGeometryPool,
    shared_cursor: &mut usize,
    reusable_cursor: &mut usize,
    geometries: &mut Vec<renderer::TexturedMeshGeometry>,
) {
    let mut same_as_len = 0u32;
    if lent_payload(payload_index).is_none()
        && let PayloadVertices::SameAs {
            payload_index: source_index,
            len,
        } = builder.textured_mesh(payload_index).vertices
    {
        if !can_move_same_as {
            let source = &builder.textured_mesh(source_index).vertices;
            push_cloned_payload_vertices(
                source,
                cache_key,
                next_geometry,
                lent_payload(source_index).is_some(),
                actor_meshes,
                recycled,
                shared_cursor,
                reusable_cursor,
                geometries,
            );
            return;
        }
        payload_index = source_index;
        same_as_len = len;
    }

    if let Some((fragment, payload)) = lent_payload(payload_index) {
        push_cloned_payload_vertices(
            &builder.lent_meshes[fragment][payload].vertices,
            cache_key,
            next_geometry,
            true,
            actor_meshes,
            recycled,
            shared_cursor,
            reusable_cursor,
            geometries,
        );
        return;
    }

    let payload = builder.textured_meshes[payload_index as usize]
        .as_mut()
        .expect("draw item references live textured-mesh payload");
    if matches!(
        payload.vertices,
        PayloadVertices::Arena { .. }
            | PayloadVertices::SameAs { .. }
            | PayloadVertices::Emitted { .. }
    ) {
        push_cloned_payload_vertices(
            &payload.vertices,
            cache_key,
            next_geometry,
            false,
            actor_meshes,
            recycled,
            shared_cursor,
            reusable_cursor,
            geometries,
        );
        return;
    }

    let replacement = if same_as_len != 0 {
        let shared_ptr = match identity {
            Some(TMeshGeomKey::Shared(ptr)) => ptr,
            _ => 0,
        };
        PayloadVertices::Emitted {
            geometry: next_geometry,
            len: same_as_len,
            shared_ptr,
        }
    } else {
        PayloadVertices::Transient(Vec::new())
    };
    let vertices = match std::mem::replace(&mut payload.vertices, replacement) {
        PayloadVertices::Shared(arc) => renderer::TexturedMeshVertices::Shared(arc),
        PayloadVertices::Reusable(arc) => renderer::TexturedMeshVertices::Reusable(arc),
        PayloadVertices::Transient(vec) => renderer::TexturedMeshVertices::Transient(vec),
        _ => unreachable!("checked owned Render-equivalent variant above"),
    };
    geometries.push(renderer::TexturedMeshGeometry {
        vertices,
        cache_key,
    });
}

#[inline(always)]
#[cfg(test)]
#[allow(
    unsafe_code,
    clippy::too_many_arguments,
    reason = "runtime FMA detection guards the specialized AVX/FMA call"
)]
fn finish_frame(
    track_sprite_runs: bool,
    builder: &mut FrameBuilder,
    actor_meshes: Option<&[Arc<[renderer::TexturedMeshVertex]>]>,
    recycled_geometries: &mut RecycledGeometryPool,
    recycled_text_mesh_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
    mesh_vertices: &mut Vec<renderer::MeshVertex>,
    tmesh_instances: &mut Vec<renderer::TexturedMeshInstanceRaw>,
    tmesh_geometries: &mut Vec<renderer::TexturedMeshGeometry>,
    ops: &mut Vec<renderer::DrawOp>,
    geometry_index: &mut FrameGeometryIndex,
) -> SpriteGatherStats {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        #[target_feature(enable = "fma")]
        #[allow(
            unsafe_code,
            clippy::too_many_arguments,
            reason = "entered only after runtime FMA detection"
        )]
        unsafe fn fused(
            track_sprite_runs: bool,
            builder: &mut FrameBuilder,
            actor_meshes: Option<&[Arc<[renderer::TexturedMeshVertex]>]>,
            recycled_geometries: &mut RecycledGeometryPool,
            recycled_text_mesh_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
            mesh_vertices: &mut Vec<renderer::MeshVertex>,
            tmesh_instances: &mut Vec<renderer::TexturedMeshInstanceRaw>,
            tmesh_geometries: &mut Vec<renderer::TexturedMeshGeometry>,
            ops: &mut Vec<renderer::DrawOp>,
            geometry_index: &mut FrameGeometryIndex,
        ) -> SpriteGatherStats {
            finish_frame_core::<true>(
                track_sprite_runs,
                builder,
                actor_meshes,
                recycled_geometries,
                recycled_text_mesh_vertices,
                mesh_vertices,
                tmesh_instances,
                tmesh_geometries,
                ops,
                geometry_index,
            )
        }
        if std::arch::is_x86_feature_detected!("fma") {
            // SAFETY: runtime detection checks CPU and OS support for FMA (which implies AVX).
            return unsafe {
                fused(
                    track_sprite_runs,
                    builder,
                    actor_meshes,
                    recycled_geometries,
                    recycled_text_mesh_vertices,
                    mesh_vertices,
                    tmesh_instances,
                    tmesh_geometries,
                    ops,
                    geometry_index,
                )
            };
        }
    }
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn portable(
        track_sprite_runs: bool,
        builder: &mut FrameBuilder,
        actor_meshes: Option<&[Arc<[renderer::TexturedMeshVertex]>]>,
        recycled_geometries: &mut RecycledGeometryPool,
        recycled_text_mesh_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
        mesh_vertices: &mut Vec<renderer::MeshVertex>,
        tmesh_instances: &mut Vec<renderer::TexturedMeshInstanceRaw>,
        tmesh_geometries: &mut Vec<renderer::TexturedMeshGeometry>,
        ops: &mut Vec<renderer::DrawOp>,
        geometry_index: &mut FrameGeometryIndex,
    ) -> SpriteGatherStats {
        finish_frame_core::<false>(
            track_sprite_runs,
            builder,
            actor_meshes,
            recycled_geometries,
            recycled_text_mesh_vertices,
            mesh_vertices,
            tmesh_instances,
            tmesh_geometries,
            ops,
            geometry_index,
        )
    }
    portable(
        track_sprite_runs,
        builder,
        actor_meshes,
        recycled_geometries,
        recycled_text_mesh_vertices,
        mesh_vertices,
        tmesh_instances,
        tmesh_geometries,
        ops,
        geometry_index,
    )
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn finish_frame_core<const USE_AVX: bool>(
    track_sprite_runs: bool,
    builder: &mut FrameBuilder,
    actor_meshes: Option<&[Arc<[renderer::TexturedMeshVertex]>]>,
    recycled_geometries: &mut RecycledGeometryPool,
    recycled_text_mesh_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
    mesh_vertices: &mut Vec<renderer::MeshVertex>,
    tmesh_instances: &mut Vec<renderer::TexturedMeshInstanceRaw>,
    tmesh_geometries: &mut Vec<renderer::TexturedMeshGeometry>,
    ops: &mut Vec<renderer::DrawOp>,
    geometry_index: &mut FrameGeometryIndex,
) -> SpriteGatherStats {
    if ops.capacity() < builder.items.len() {
        ops.reserve(builder.items.len());
    }
    if tmesh_instances.capacity() < builder.textured_meshes.len() {
        tmesh_instances.reserve(builder.textured_meshes.len());
    }
    recycled_geometries.retained_reusable_mask = [0; 4];
    let mut sprite_stats = SpriteGatherStats::default();
    let mut previous_sprite = None;
    let mut cursor = 0usize;
    let mut shared_cursor = 0usize;
    let mut reusable_cursor = 0usize;
    // Isolated models request depth resets around themselves. Every backend
    // starts a pass with cleared depth, and only depth-tested runs read or write
    // it, so a request resolves to one reset before the next depth-tested run,
    // emitted only when an earlier depth-tested run may have written depth.
    let mut pending_clear = false;
    let mut depth_written = false;
    while cursor < builder.items.len() {
        // Borrow `DrawItem` in place rather than copying its 24 bytes onto the
        // stack and immediately reloading sub-fields (store-to-load forwarding stall).
        let item = &builder.items[cursor];
        let kind = item.kind;
        let texture_handle = item.texture_handle;
        let payload_index = item.payload_index;
        let item_z = item.z;
        let blend = item.blend;
        let camera = item.camera;
        let vertex_color_encoding = item.vertex_color_encoding;
        match kind {
            DrawKind::Sprite => {
                let instance_start = payload_index;
                if texture_handle == renderer::INVALID_TEXTURE_HANDLE {
                    cursor += 1;
                    continue;
                }
                let mut instance_count = 1u32;
                while let Some(next) = builder.items.get(cursor + instance_count as usize) {
                    if next.texture_handle != texture_handle
                        || next.blend != blend
                        || next.camera != camera
                        || next.kind != DrawKind::Sprite
                        || next.payload_index != instance_start.saturating_add(instance_count)
                    {
                        break;
                    }
                    instance_count = instance_count.saturating_add(1);
                }
                let run = renderer::SpriteRun {
                    instance_start,
                    instance_count,
                    blend,
                    texture_handle,
                    camera,
                };
                if track_sprite_runs {
                    sprite_stats.sprites = sprite_stats.sprites.saturating_add(instance_count);
                    sprite_stats.runs_before = sprite_stats.runs_before.saturating_add(1);
                    sprite_stats.runs_after =
                        sprite_stats
                            .runs_after
                            .saturating_add(u32::from(previous_sprite.is_none_or(|previous| {
                                !sprite_runs_are_compatible(previous, run)
                            })));
                    previous_sprite = Some(run);
                }
                ops.push(renderer::DrawOp::Sprite(run));
                cursor = cursor.saturating_add(instance_count as usize);
            }
            DrawKind::Mesh => {
                // The final builder.clear() releases all copied mesh sources.
                let payload = builder.meshes[payload_index as usize]
                    .as_ref()
                    .expect("draw item references live mesh payload");
                if payload.vertices.is_empty() {
                    cursor += 1;
                    continue;
                }
                let vertex_start = saturating_u32(mesh_vertices.len());
                let transform = payload.transform;
                append_mesh_vertices::<USE_AVX>(
                    mesh_vertices,
                    &transform,
                    payload.tint,
                    vertex_color_encoding,
                    payload.vertices.as_ref(),
                );
                let mut object_count = 1usize;
                while let Some(next) = builder.items.get(cursor + object_count) {
                    // A layer boundary restarts triangle assembly if the preceding
                    // mesh run ends with one or two unused vertices.
                    if next.z != item_z
                        || next.blend != blend
                        || next.camera != camera
                        || next.kind != DrawKind::Mesh
                    {
                        break;
                    }
                    // Followers are never revisited; `builder.clear()` drops them.
                    let Some(payload) = builder.meshes[next.payload_index as usize]
                        .as_ref()
                        .filter(|payload| !payload.vertices.is_empty())
                    else {
                        break;
                    };
                    append_mesh_vertices::<USE_AVX>(
                        mesh_vertices,
                        &payload.transform,
                        payload.tint,
                        next.vertex_color_encoding,
                        payload.vertices.as_ref(),
                    );
                    object_count += 1;
                }
                ops.push(renderer::DrawOp::Mesh(renderer::MeshRun {
                    vertex_start,
                    vertex_count: saturating_u32(mesh_vertices.len()).saturating_sub(vertex_start),
                    blend,
                    camera,
                }));
                if track_sprite_runs {
                    previous_sprite = None;
                }
                cursor += object_count;
            }
            DrawKind::TexturedMesh => {
                // The instance is copied straight from its payload into the frame.
                let payload = builder.textured_mesh(payload_index);
                let &TexturedMeshPayload {
                    ref instance,
                    ref vertices,
                    geom_cache_key,
                    depth_test,
                    depth_write,
                    depth_test_on_fail,
                    clear_depth,
                    clear_depth_after,
                    sampler,
                } = payload;
                pending_clear |= clear_depth;
                if vertices.is_empty() || texture_handle == renderer::INVALID_TEXTURE_HANDLE {
                    pending_clear |= clear_depth_after;
                    cursor += 1;
                    continue;
                }
                let clear_depth = if depth_test || depth_write {
                    let clear = std::mem::take(&mut pending_clear) && depth_written;
                    depth_written |= depth_write;
                    clear
                } else {
                    false
                };
                let mut clear_depth_after = clear_depth_after;
                let identity = tmesh_identity(builder, vertices, geom_cache_key, actor_meshes);
                let additive_texture = instance.additive_texture;
                let instance_start = saturating_u32(tmesh_instances.len());
                push_copy(tmesh_instances, instance);
                let geometry = if let &PayloadVertices::Emitted { geometry, .. } =
                    builder.resolved_vertices(vertices)
                {
                    geometry
                } else {
                    let next_geometry = saturating_u32(tmesh_geometries.len());
                    let (existing, inserted) = match identity {
                        Some(identity) => {
                            geometry_index.find_or_add_tracked(identity, next_geometry)
                        }
                        None => (None, false),
                    };
                    if let Some(known) = existing {
                        known
                    } else {
                        push_tmesh_geometry_from_builder(
                            builder,
                            payload_index,
                            geom_cache_key,
                            next_geometry,
                            identity,
                            inserted,
                            actor_meshes,
                            recycled_geometries,
                            &mut shared_cursor,
                            &mut reusable_cursor,
                            tmesh_geometries,
                        );
                        next_geometry
                    }
                };
                let mut object_count = 1usize;
                while !clear_depth_after
                    && identity.is_some()
                    && let Some(next) = builder.items.get(cursor + object_count)
                {
                    if next.texture_handle != texture_handle
                        || next.blend != blend
                        || next.camera != camera
                        || next.kind != DrawKind::TexturedMesh
                    {
                        break;
                    }
                    // Followers are never revisited; `builder.clear()` drops them.
                    let payload = builder.textured_mesh(next.payload_index);
                    if payload.clear_depth
                        || payload.instance.additive_texture != additive_texture
                        || payload.depth_test != depth_test
                        || payload.depth_write != depth_write
                        || payload.depth_test_on_fail != depth_test_on_fail
                        || payload.sampler != sampler
                        || tmesh_identity(
                            builder,
                            &payload.vertices,
                            payload.geom_cache_key,
                            actor_meshes,
                        ) != identity
                    {
                        break;
                    }
                    clear_depth_after = payload.clear_depth_after;
                    push_copy(tmesh_instances, &payload.instance);
                    object_count += 1;
                }
                ops.push(renderer::DrawOp::TexturedMesh(renderer::TexturedMeshRun {
                    additive_texture,
                    geometry,
                    instance_start,
                    instance_count: saturating_u32(tmesh_instances.len())
                        .saturating_sub(instance_start),
                    blend,
                    texture_handle,
                    camera,
                    depth_test,
                    depth_write,
                    depth_test_on_fail,
                    clear_depth,
                    sampler,
                }));
                pending_clear |= clear_depth_after;
                if track_sprite_runs {
                    previous_sprite = None;
                }
                cursor += object_count;
            }
        }
    }
    builder.clear_recycling(recycled_text_mesh_vertices);
    recycled_geometries.shared.clear();
    recycled_geometries.reusable.clear();
    sprite_stats
}

/// `Vec::push` passes a large value through the stack, and reading it back there
/// waits for the stores of the first copy. This copies straight into the vector.
#[inline(always)]
fn push_copy<T: Copy>(out: &mut Vec<T>, value: &T) {
    out.extend_from_slice(std::slice::from_ref(value));
}

#[cfg(test)]
#[inline(always)]
fn push_tmesh_geometry(
    vertices: impl FnOnce() -> renderer::TexturedMeshVertices,
    cache_key: renderer::TMeshCacheKey,
    identity: Option<TMeshGeomKey>,
    geometries: &mut Vec<renderer::TexturedMeshGeometry>,
    index: &mut FrameGeometryIndex,
) -> u32 {
    let geometry = saturating_u32(geometries.len());
    if let Some(identity) = identity
        && let Some(known) = index.find_or_add(identity, geometry)
    {
        return known;
    }
    geometries.push(renderer::TexturedMeshGeometry {
        vertices: vertices(),
        cache_key,
    });
    geometry
}

#[inline(always)]
fn tmesh_identity(
    builder: &FrameBuilder,
    vertices: &PayloadVertices,
    cache_key: renderer::TMeshCacheKey,
    actor_meshes: Option<&[Arc<[renderer::TexturedMeshVertex]>]>,
) -> Option<TMeshGeomKey> {
    if cache_key != renderer::INVALID_TMESH_CACHE_KEY {
        return Some(TMeshGeomKey::Cached(cache_key));
    }
    match builder.resolved_vertices(vertices) {
        PayloadVertices::Shared(vertices) => Some(TMeshGeomKey::Shared(vertices.as_ptr() as u64)),
        PayloadVertices::Reusable(vertices) => Some(TMeshGeomKey::Shared(vertices.as_ptr() as u64)),
        PayloadVertices::Transient(_) => None,
        PayloadVertices::Arena { id, .. } => actor_meshes
            .and_then(|meshes| meshes.get(id.0 as usize))
            .map(|vertices| TMeshGeomKey::Shared(vertices.as_ptr() as u64)),
        PayloadVertices::SameAs { .. } => None,
        PayloadVertices::Emitted { shared_ptr, .. } => {
            (*shared_ptr != 0).then_some(TMeshGeomKey::Shared(*shared_ptr))
        }
    }
}

/// AVX1 kernel translating 4 `MeshVertex` (96 bytes = 3 × 256-bit vectors) per
/// iteration: `pos = [x + tx, ty - y]`, leaving every `color` lane bit-exact
/// via `vblendps`.
#[cfg(all(target_arch = "x86_64", not(miri)))]
#[target_feature(enable = "avx")]
#[allow(
    unsafe_code,
    reason = "AVX1 4-vertex translate kernel for MeshVertex, entered only under FMA/AVX dispatch"
)]
unsafe fn append_mesh_vertices_translate_avx(
    out: &mut Vec<renderer::MeshVertex>,
    vertices: &[renderer::MeshVertex],
    tx: f32,
    ty: f32,
) {
    use std::arch::x86_64::{
        _mm256_add_ps, _mm256_blend_ps, _mm256_loadu_ps, _mm256_setr_ps, _mm256_storeu_ps,
        _mm256_xor_ps,
    };
    const _: () = {
        assert!(std::mem::size_of::<renderer::MeshVertex>() == 24);
        assert!(std::mem::align_of::<renderer::MeshVertex>() == 4);
        assert!(std::mem::offset_of!(renderer::MeshVertex, pos) == 0);
        assert!(std::mem::offset_of!(renderer::MeshVertex, color) == 8);
    };

    let count = vertices.len();
    out.reserve(count);
    let old_len = out.len();
    let dst_base = unsafe { out.as_mut_ptr().add(old_len) };
    let src_base = vertices.as_ptr();

    let sign = f32::from_bits(0x8000_0000);
    // Four 24-byte MeshVertex records = 24 f32s packed across three 8-lane YMMs:
    //   v0: [x0, y0, r0, g0,  b0, a0, x1, y1]
    //   v1: [r1, g1, b1, a1,  x2, y2, r2, g2]
    //   v2: [b2, a2, x3, y3,  r3, g3, b3, a3]
    let xor0 = _mm256_setr_ps(0.0, sign, 0.0, 0.0, 0.0, 0.0, 0.0, sign);
    let add0 = _mm256_setr_ps(tx, ty, 0.0, 0.0, 0.0, 0.0, tx, ty);
    let xor1 = _mm256_setr_ps(0.0, 0.0, 0.0, 0.0, 0.0, sign, 0.0, 0.0);
    let add1 = _mm256_setr_ps(0.0, 0.0, 0.0, 0.0, tx, ty, 0.0, 0.0);
    let xor2 = _mm256_setr_ps(0.0, 0.0, 0.0, sign, 0.0, 0.0, 0.0, 0.0);
    let add2 = _mm256_setr_ps(0.0, 0.0, tx, ty, 0.0, 0.0, 0.0, 0.0);

    let chunks = count / 4;
    let mut src_f32 = src_base.cast::<f32>();
    let mut dst_f32 = dst_base.cast::<f32>();
    for _ in 0..chunks {
        // SAFETY: `chunks * 4 <= count`, `src_f32` reads 24 f32s (4 vertices)
        // and `dst_f32` writes 24 f32s within reserved spare capacity.
        unsafe {
            let v0 = _mm256_loadu_ps(src_f32);
            let v1 = _mm256_loadu_ps(src_f32.add(8));
            let v2 = _mm256_loadu_ps(src_f32.add(16));
            let t0 = _mm256_add_ps(_mm256_xor_ps(v0, xor0), add0);
            let t1 = _mm256_add_ps(_mm256_xor_ps(v1, xor1), add1);
            let t2 = _mm256_add_ps(_mm256_xor_ps(v2, xor2), add2);
            _mm256_storeu_ps(dst_f32, _mm256_blend_ps(v0, t0, 0b1100_0011));
            _mm256_storeu_ps(dst_f32.add(8), _mm256_blend_ps(v1, t1, 0b0011_0000));
            _mm256_storeu_ps(dst_f32.add(16), _mm256_blend_ps(v2, t2, 0b0000_1100));
            src_f32 = src_f32.add(24);
            dst_f32 = dst_f32.add(24);
        }
    }
    let done = chunks * 4;
    for i in done..count {
        // SAFETY: `i < count` and `dst_base` has room for `count` vertices.
        unsafe {
            let v = *src_base.add(i);
            dst_base.add(i).write(renderer::MeshVertex {
                pos: [v.pos[0] + tx, ty - v.pos[1]],
                color: v.color,
            });
        }
    }
    // SAFETY: all `count` vertices in `old_len..old_len + count` were initialized.
    unsafe {
        out.set_len(old_len + count);
    }
}

#[inline(always)]
fn append_mesh_vertices<const USE_AVX: bool>(
    out: &mut Vec<renderer::MeshVertex>,
    transform: &Matrix4,
    tint: [f32; 4],
    encoding: actors::VertexColorEncoding,
    vertices: &[renderer::MeshVertex],
) {
    if transform.x_axis == Vector4::X
        && transform.y_axis == -Vector4::Y
        && transform.z_axis == Vector4::Z
        && transform.w_axis.z == 0.0
        && transform.w_axis.w == 1.0
        && tint == [1.0; 4]
        && encoding == actors::VertexColorEncoding::Float
    {
        let translate_x = transform.w_axis.x;
        let translate_y = transform.w_axis.y;
        #[cfg(all(target_arch = "x86_64", not(miri)))]
        #[allow(
            unsafe_code,
            reason = "USE_AVX is true only inside finish_frame::fused after runtime FMA/AVX detection"
        )]
        if USE_AVX {
            // SAFETY: caller verified FMA (and thus AVX) support at runtime.
            unsafe {
                append_mesh_vertices_translate_avx(out, vertices, translate_x, translate_y);
            }
            return;
        }
        out.extend(vertices.iter().map(move |vertex| renderer::MeshVertex {
            pos: [vertex.pos[0] + translate_x, translate_y - vertex.pos[1]],
            color: vertex.color,
        }));
        return;
    }

    let transform = *transform;
    out.extend(vertices.iter().map(move |vertex| {
        let pos = transform * Vector4::new(vertex.pos[0], vertex.pos[1], 0.0, 1.0);
        renderer::MeshVertex {
            pos: [pos.x, pos.y],
            color: match encoding {
                actors::VertexColorEncoding::Float => mul_rgba(vertex.color, tint),
                actors::VertexColorEncoding::RageVColor => {
                    rage_vertex_color(mul_rgba(vertex.color, tint))
                }
                actors::VertexColorEncoding::RageMultiVertex => {
                    rage_multi_vertex_color(vertex.color, tint)
                }
            },
        }
    }));
}

const MAX_PREPARED_LAYER_RUNS: usize = 128;
const MAX_PREPARED_LAYER_ITEMS: usize = 4096;

/// A pass usually emits the same sequence of layer runs even as draw counts
/// vary. Keep their submission order and refresh only the live run boundaries.
#[derive(Default)]
struct DrawLayerOrder {
    source_layers: Vec<i16>,
    ordered_runs: Vec<usize>,
    ordered_items: Vec<DrawItem>,
}

impl DrawLayerOrder {
    #[allow(
        unsafe_code,
        reason = "copies disjoint initialized DrawItem runs into reserved spare capacity"
    )]
    fn apply(&mut self, items: &mut Vec<DrawItem>) -> bool {
        if !(32..=MAX_PREPARED_LAYER_ITEMS).contains(&items.len()) {
            return false;
        }
        let mut layers = [0i16; MAX_PREPARED_LAYER_RUNS];
        let mut ends = [0usize; MAX_PREPARED_LAYER_RUNS + 1];
        let mut count = 0usize;
        let mut run_z = items[0].z;
        let mut prev_order = items[0].order;
        for (index, item) in items.iter().enumerate().skip(1) {
            if item.z == run_z && prev_order <= item.order {
                prev_order = item.order;
                continue;
            }
            // Consecutive runs of the same layer signal an order inversion.
            if count == layers.len() || (count != 0 && layers[count - 1] == run_z) {
                return false;
            }
            layers[count] = run_z;
            ends[count + 1] = index;
            count += 1;
            run_z = item.z;
            prev_order = item.order;
        }
        if count == layers.len() || (count != 0 && layers[count - 1] == run_z) {
            return false;
        }
        layers[count] = run_z;
        ends[count + 1] = items.len();
        count += 1;

        if self.source_layers != layers[..count] {
            self.source_layers.clear();
            self.source_layers.extend_from_slice(&layers[..count]);
            self.ordered_runs.clear();
            self.ordered_runs.extend(0..count);
            self.ordered_runs
                .sort_unstable_by_key(|&run| (layers[run], run));
            return false;
        }

        const MAX_SWAP_CAPACITY: usize = MAX_PREPARED_LAYER_ITEMS * 4;
        let desired_capacity = if items.capacity() <= MAX_SWAP_CAPACITY {
            items.capacity()
        } else {
            items.len()
        };
        self.ordered_items.clear();
        if self.ordered_items.capacity() < desired_capacity {
            self.ordered_items.reserve(desired_capacity);
        }
        let spare = self.ordered_items.spare_capacity_mut();
        let mut written = 0usize;
        let mut prev_key = (i16::MIN, 0u32);
        let mut has_prev = false;
        for &run in &self.ordered_runs {
            let slice = &items[ends[run]..ends[run + 1]];
            // Separate runs of one layer can still interleave their order
            // values, for example when an actor appends a shadow.
            if has_prev && prev_key > slice[0].sort_key() {
                return false;
            }
            // SAFETY: `spare` holds at least `items.len()` elements, the run
            // slices form a disjoint partition of `items`, and `DrawItem: Copy`.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    slice.as_ptr(),
                    spare.as_mut_ptr().add(written).cast::<DrawItem>(),
                    slice.len(),
                );
            }
            written += slice.len();
            prev_key = slice[slice.len() - 1].sort_key();
            has_prev = true;
        }
        // SAFETY: `written == items.len()` elements were initialized above.
        unsafe {
            self.ordered_items.set_len(written);
        }
        // Preserve emitter headroom if a scene prewarmed a larger buffer.
        if self.ordered_items.capacity() < items.capacity() {
            items.copy_from_slice(&self.ordered_items);
        } else {
            std::mem::swap(items, &mut self.ordered_items);
        }
        self.ordered_items.clear();
        true
    }
}

// Discover, count, and validate the usual small layer set in one pass.
fn collect_composed_sparse_counts(objects: &[DrawItem], scratch: &mut ComposeScratch) -> SparseSortPlan {
    begin_sparse_z_collection(scratch);
    scratch.z_counts.clear();
    scratch.z_perm.clear();
    let mut last_encoded_z = usize::MAX;
    let mut last_bucket = 0usize;
    for object in objects.iter() {
        let encoded_z = (i32::from(object.z) - i32::from(i16::MIN)) as usize;
        let bucket = if encoded_z == last_encoded_z {
            last_bucket
        } else {
            let bucket = scratch.sparse_z_bucket_by_key[encoded_z];
            if bucket == MISSING_Z_BUCKET {
                if scratch.sparse_z_keys.len() == MAX_SPARSE_Z_BUCKETS {
                    return SparseSortPlan::TooManyBuckets;
                }
                let bucket = scratch.sparse_z_keys.len();
                scratch.sparse_z_bucket_by_key[encoded_z] = bucket as u8;
                scratch.sparse_z_keys.push(encoded_z);
                scratch.z_counts.push(1);
                scratch.z_perm.push(object.order as usize);
                last_encoded_z = encoded_z;
                last_bucket = bucket;
                continue;
            }
            last_encoded_z = encoded_z;
            last_bucket = bucket as usize;
            last_bucket
        };
        if scratch.z_perm[bucket] > object.order as usize {
            // An inversion within a layer already rules out bucket sorting.
            return SparseSortPlan::OrderInverted;
        }
        scratch.z_perm[bucket] = object.order as usize;
        scratch.z_counts[bucket] += 1;
    }

    scratch.sparse_z_keys.sort_unstable();
    for (sorted_bucket, &encoded_z) in scratch.sparse_z_keys.iter().enumerate() {
        let insertion_bucket = scratch.sparse_z_bucket_by_key[encoded_z] as usize;
        scratch.z_perm[sorted_bucket] = scratch.z_counts[insertion_bucket];
        scratch.sparse_z_bucket_by_key[encoded_z] = sorted_bucket as u8;
    }
    std::mem::swap(&mut scratch.z_counts, &mut scratch.z_perm);
    SparseSortPlan::Bucketed
}

enum SparseSortPlan {
    Bucketed,
    TooManyBuckets,
    OrderInverted,
}

#[cfg(test)]
fn sort_composed_draw_items(objects: &mut [DrawItem], scratch: &mut ComposeScratch) {
    if objects.len() < 2 {
        return;
    }
    match collect_composed_sparse_counts(objects, scratch) {
        SparseSortPlan::Bucketed => sort_draw_items_from_sparse_counts(objects, scratch),
        SparseSortPlan::TooManyBuckets => sort_draw_items(objects, scratch),
        SparseSortPlan::OrderInverted => {
            objects.sort_unstable_by_key(|object| (object.z, object.order));
        }
    }
}

fn sort_composed_draw_items_vec(objects: &mut Vec<DrawItem>, scratch: &mut ComposeScratch) {
    if objects.len() < 2 {
        return;
    }
    match collect_composed_sparse_counts(objects, scratch) {
        SparseSortPlan::Bucketed => sort_draw_items_vec_from_sparse_counts(objects, scratch),
        SparseSortPlan::TooManyBuckets => sort_draw_items(objects, scratch),
        SparseSortPlan::OrderInverted => {
            objects.sort_unstable_by_key(|object| (object.z, object.order));
        }
    }
}

fn sort_draw_items(objects: &mut [DrawItem], scratch: &mut ComposeScratch) {
    if objects.len() < 2 {
        return;
    }

    let mut min_z = objects[0].z;
    let mut max_z = min_z;
    // Composition already checked full (z, order) sortedness. Only Z ordering
    // is needed here to choose between comparison and bucket sorting.
    let mut sorted_by_z = true;
    let mut prev_z = min_z;
    for object in &objects[1..] {
        sorted_by_z &= prev_z <= object.z;
        min_z = min_z.min(object.z);
        max_z = max_z.max(object.z);
        prev_z = object.z;
    }
    if sorted_by_z {
        objects.sort_unstable_by_key(|object| (object.z, object.order));
        return;
    }

    let range = (i32::from(max_z) - i32::from(min_z) + 1) as usize;
    let dense_range_limit = objects.len().saturating_mul(8).max(256);
    if range > dense_range_limit {
        sort_draw_items_sparse_buckets(objects, scratch);
        return;
    }

    scratch.z_counts.clear();
    scratch.z_counts.resize(range, 0);
    scratch.z_perm.resize(range, 0);

    let min_z_i = i32::from(min_z);
    let mut buckets_ordered = true;
    for object in objects.iter() {
        let bucket = (i32::from(object.z) - min_z_i) as usize;
        let bucket_seen = scratch.z_counts[bucket] != 0;
        let previous_order = &mut scratch.z_perm[bucket];
        let order = object.order as usize;
        buckets_ordered &= !bucket_seen || *previous_order <= order;
        *previous_order = order;
        scratch.z_counts[bucket] += 1;
    }
    if !buckets_ordered {
        objects.sort_unstable_by_key(|object| (object.z, object.order));
        return;
    }

    let mut next = 0usize;
    for count in &mut scratch.z_counts {
        let bucket_len = *count;
        *count = next;
        next += bucket_len;
    }

    scratch.z_perm.clear();
    scratch.z_perm.extend(objects.iter().map(|object| {
        let bucket = (i32::from(object.z) - min_z_i) as usize;
        let new_index = scratch.z_counts[bucket];
        scratch.z_counts[bucket] = new_index + 1;
        new_index
    }));

    for start in 0..objects.len() {
        while scratch.z_perm[start] != start {
            let next = scratch.z_perm[start];
            objects.swap(start, next);
            scratch.z_perm.swap(start, next);
        }
    }

    debug_assert!(
        objects
            .windows(2)
            .all(|pair| (pair[0].z, pair[0].order) <= (pair[1].z, pair[1].order))
    );
}

/// Sparse render lists usually span a wide numeric z range but use only a
/// handful of distinct layers. Sort those compact layer keys, then perform a
/// stable bucket permutation so the comparatively large render objects move
/// only during the final ordering pass.
fn sort_draw_items_sparse_buckets(objects: &mut [DrawItem], scratch: &mut ComposeScratch) {
    if collect_sparse_z_buckets(objects, scratch) {
        sort_draw_items_in_sparse_buckets(objects, scratch);
    } else {
        objects.sort_unstable_by_key(|object| (object.z, object.order));
    }
}

const MAX_SPARSE_Z_BUCKETS: usize = 64;
const Z_KEY_COUNT: usize = u16::MAX as usize + 1;
const MISSING_Z_BUCKET: u8 = u8::MAX;

fn begin_sparse_z_collection(scratch: &mut ComposeScratch) {
    if scratch.sparse_z_bucket_by_key.len() != Z_KEY_COUNT {
        scratch
            .sparse_z_bucket_by_key
            .resize(Z_KEY_COUNT, MISSING_Z_BUCKET);
    }
    for &encoded_z in &scratch.sparse_z_keys {
        scratch.sparse_z_bucket_by_key[encoded_z] = MISSING_Z_BUCKET;
    }
    scratch.sparse_z_keys.clear();
}

fn collect_sparse_z_buckets(objects: &[DrawItem], scratch: &mut ComposeScratch) -> bool {
    begin_sparse_z_collection(scratch);
    for object in objects.iter() {
        let encoded_z = (i32::from(object.z) - i32::from(i16::MIN)) as usize;
        if scratch.sparse_z_bucket_by_key[encoded_z] == MISSING_Z_BUCKET {
            if scratch.sparse_z_keys.len() == MAX_SPARSE_Z_BUCKETS {
                return false;
            }
            scratch.sparse_z_bucket_by_key[encoded_z] = 0;
            scratch.sparse_z_keys.push(encoded_z);
        }
    }
    scratch.sparse_z_keys.sort_unstable();
    for (bucket, &encoded_z) in scratch.sparse_z_keys.iter().enumerate() {
        scratch.sparse_z_bucket_by_key[encoded_z] = bucket as u8;
    }
    true
}

fn sort_draw_items_in_sparse_buckets(objects: &mut [DrawItem], scratch: &mut ComposeScratch) {
    let bucket_count = scratch.sparse_z_keys.len();
    scratch.z_counts.clear();
    scratch.z_counts.resize(bucket_count, 0);
    scratch.z_perm.resize(bucket_count, 0);
    let mut buckets_ordered = true;
    for object in objects.iter() {
        let encoded_z = (i32::from(object.z) - i32::from(i16::MIN)) as usize;
        let bucket = scratch.sparse_z_bucket_by_key[encoded_z] as usize;
        let bucket_seen = scratch.z_counts[bucket] != 0;
        let previous_order = &mut scratch.z_perm[bucket];
        let order = object.order as usize;
        buckets_ordered &= !bucket_seen || *previous_order <= order;
        *previous_order = order;
        scratch.z_counts[bucket] += 1;
    }
    if !buckets_ordered {
        objects.sort_unstable_by_key(|object| (object.z, object.order));
        return;
    }

    sort_draw_items_from_sparse_counts(objects, scratch);
}

#[allow(
    unsafe_code,
    reason = "single-pass counting-sort scatter writes every slot once before set_len"
)]
fn scatter_draw_items_from_sparse_counts(objects: &[DrawItem], scratch: &mut ComposeScratch) {
    let mut next = 0usize;
    for count in &mut scratch.z_counts {
        let bucket_len = *count;
        *count = next;
        next += bucket_len;
    }
    debug_assert_eq!(next, objects.len());

    let out = &mut scratch.draw_layer_order.ordered_items;
    out.clear();
    out.reserve(objects.len());
    let spare = out.spare_capacity_mut();
    let mut last_encoded_z = usize::MAX;
    let mut last_bucket = 0usize;
    for &object in objects {
        let encoded_z = (i32::from(object.z) - i32::from(i16::MIN)) as usize;
        let bucket = if encoded_z == last_encoded_z {
            last_bucket
        } else {
            last_encoded_z = encoded_z;
            last_bucket = scratch.sparse_z_bucket_by_key[encoded_z] as usize;
            last_bucket
        };
        let dst = scratch.z_counts[bucket];
        scratch.z_counts[bucket] = dst + 1;
        spare[dst].write(object);
    }
    // SAFETY: `z_counts` was populated by counting every element of `objects`,
    // prefix-summed to partition `0..objects.len()`, and incremented once per
    // element, so every slot in `0..objects.len()` was initialized exactly once.
    unsafe { out.set_len(objects.len()) };
}

fn sort_draw_items_from_sparse_counts(objects: &mut [DrawItem], scratch: &mut ComposeScratch) {
    scatter_draw_items_from_sparse_counts(objects, scratch);
    objects.copy_from_slice(&scratch.draw_layer_order.ordered_items);
    scratch.draw_layer_order.ordered_items.clear();

    debug_assert!(
        objects
            .windows(2)
            .all(|pair| (pair[0].z, pair[0].order) <= (pair[1].z, pair[1].order))
    );
}

fn sort_draw_items_vec_from_sparse_counts(
    objects: &mut Vec<DrawItem>,
    scratch: &mut ComposeScratch,
) {
    scatter_draw_items_from_sparse_counts(objects, scratch);
    let ordered = &mut scratch.draw_layer_order.ordered_items;
    if ordered.capacity() < objects.capacity() {
        objects.copy_from_slice(ordered);
    } else {
        std::mem::swap(objects, ordered);
    }
    ordered.clear();

    debug_assert!(
        objects
            .windows(2)
            .all(|pair| (pair[0].z, pair[0].order) <= (pair[1].z, pair[1].order))
    );
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct TextPageId(NonZeroU32);

impl TextPageId {
    #[inline(always)]
    fn from_index(index: usize) -> Self {
        let one_based =
            u32::try_from(index.saturating_add(1)).expect("text layout exceeded the page ID range");
        Self(NonZeroU32::new(one_based).expect("text page IDs are one-based"))
    }

    #[inline(always)]
    const fn index(self) -> usize {
        self.0.get() as usize - 1
    }
}

/// One layout-owned texture page and its single-threaded registry lookup cache.
///
/// The entry lives and is destroyed with the text layout. Layout construction
/// bounds capacity to its unique pages, and normal prewarm populates handles.
/// A miss or generation change performs one registry lookup and overwrites the
/// old value in constant time; there is no eviction or frame-dependent scan.
/// Registry lookup instrumentation remains owned by `TextureContext`. Worst-case
/// compose work is one lookup per visible page after a registry generation bump.
struct CachedTextPage {
    key: Arc<str>,
    handle: Cell<renderer::TextureHandle>,
    generation_stamp: Cell<u64>,
}

impl CachedTextPage {
    const fn new(key: Arc<str>) -> Self {
        Self {
            key,
            handle: Cell::new(renderer::INVALID_TEXTURE_HANDLE),
            generation_stamp: Cell::new(0),
        }
    }

    #[inline(always)]
    fn texture_handle<T: TextureContext + ?Sized>(
        &self,
        generation: u64,
        texture_ctx: &T,
    ) -> renderer::TextureHandle {
        // Zero is the uncached stamp. At the single wrapping generation value,
        // deliberately query every time instead of risking a false initial hit.
        let stamp = generation.wrapping_add(1);
        if stamp != 0 && self.generation_stamp.get() == stamp {
            return self.handle.get();
        }
        let handle = texture_ctx.texture_handle(self.key.as_ref());
        self.handle.set(handle);
        self.generation_stamp.set(stamp);
        handle
    }
}

type TextPageBuilder = Vec<CachedTextPage>;

#[inline(always)]
fn intern_text_page(pages: &mut TextPageBuilder, key: &Arc<str>) -> TextPageId {
    if let Some(index) = pages
        .iter()
        .position(|page| Arc::ptr_eq(&page.key, key) || page.key.as_ref() == key.as_ref())
    {
        return TextPageId::from_index(index);
    }
    let id = TextPageId::from_index(pages.len());
    pages.push(CachedTextPage::new(Arc::clone(key)));
    id
}

#[derive(Clone, Copy)]
struct CachedGlyph {
    texture_page: TextPageId,
    stroke_page: Option<TextPageId>,
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    size: [f32; 2],
    offset: [f32; 2],
    advance_i32: i32,
    char_index: usize,
    draw_quad: bool,
}

#[derive(Clone)]
struct CachedLine {
    width_i32: i32,
    glyph_start: usize,
    glyph_len: usize,
}

#[derive(Clone)]
struct CachedTextMeshBatch {
    texture_page: TextPageId,
    geom_cache_key: renderer::TMeshCacheKey,
    vertices: Arc<[renderer::TexturedMeshVertex]>,
}

struct PreparedTextMeshBatch {
    texture_page: TextPageId,
    geom_cache_key: renderer::TMeshCacheKey,
    vertices: Arc<Vec<renderer::TexturedMeshVertex>>,
}

struct PreparedTextMeshBank {
    fill: Vec<PreparedTextMeshBatch>,
    stroke: Vec<PreparedTextMeshBatch>,
    fill_len: usize,
    stroke_len: usize,
}

impl PreparedTextMeshBank {
    fn new(fill_pages: &[TextPageId], stroke_pages: &[TextPageId], vertex_capacity: usize) -> Self {
        let batches = |pages: &[TextPageId]| {
            pages
                .iter()
                .map(|&texture_page| PreparedTextMeshBatch {
                    texture_page,
                    geom_cache_key: renderer::INVALID_TMESH_CACHE_KEY,
                    vertices: Arc::new(Vec::with_capacity(vertex_capacity)),
                })
                .collect()
        };
        Self {
            fill: batches(fill_pages),
            stroke: batches(stroke_pages),
            fill_len: 0,
            stroke_len: 0,
        }
    }

    #[inline(always)]
    fn is_free(&mut self) -> bool {
        self.fill
            .iter_mut()
            .chain(&mut self.stroke)
            .all(|batch| Arc::get_mut(&mut batch.vertices).is_some())
    }

    fn rebuild(
        &mut self,
        font_height: i32,
        line_spacing: i32,
        max_logical_width_i: i32,
        lines: &[CachedLine],
        glyphs: &[CachedGlyph],
        align: actors::TextAlign,
        layout_seed: u64,
    ) {
        rebuild_prepared_text_mesh_batches(
            &mut self.fill,
            &mut self.fill_len,
            font_height,
            line_spacing,
            max_logical_width_i,
            lines,
            glyphs,
            align,
            false,
        );
        rebuild_prepared_text_mesh_batches(
            &mut self.stroke,
            &mut self.stroke_len,
            font_height,
            line_spacing,
            max_logical_width_i,
            lines,
            glyphs,
            align,
            true,
        );
        for batch in &mut self.fill[..self.fill_len] {
            batch.geom_cache_key = if layout_seed == 0 {
                renderer::INVALID_TMESH_CACHE_KEY
            } else {
                text_batch_cache_key(layout_seed, batch.texture_page, false, align)
            };
        }
        for batch in &mut self.stroke[..self.stroke_len] {
            batch.geom_cache_key = if layout_seed == 0 {
                renderer::INVALID_TMESH_CACHE_KEY
            } else {
                text_batch_cache_key(layout_seed, batch.texture_page, true, align)
            };
        }
    }
}

struct PreparedTextMeshes {
    align: actors::TextAlign,
    banks: [PreparedTextMeshBank; 2],
    current: Option<usize>,
}

impl PreparedTextMeshes {
    fn new<'a, I>(glyphs: I, glyph_capacity: usize, align: actors::TextAlign) -> Self
    where
        I: Iterator<Item = &'a CachedGlyph>,
    {
        let mut fill_pages = Vec::with_capacity(glyph_capacity);
        let mut stroke_pages = Vec::with_capacity(glyph_capacity);
        for glyph in glyphs {
            if glyph.draw_quad && !fill_pages.contains(&glyph.texture_page) {
                fill_pages.push(glyph.texture_page);
            }
            if let Some(page) = glyph.stroke_page
                && !stroke_pages.contains(&page)
            {
                stroke_pages.push(page);
            }
        }
        Self {
            align,
            banks: std::array::from_fn(|_| {
                PreparedTextMeshBank::new(
                    &fill_pages,
                    &stroke_pages,
                    glyph_capacity.saturating_mul(6),
                )
            }),
            current: None,
        }
    }

    fn rebuild(
        &mut self,
        font_height: i32,
        line_spacing: i32,
        max_logical_width_i: i32,
        lines: &[CachedLine],
        glyphs: &[CachedGlyph],
        layout_seed: u64,
    ) -> bool {
        self.rebuild_aligned(
            font_height,
            line_spacing,
            max_logical_width_i,
            lines,
            glyphs,
            self.align,
            layout_seed,
        )
    }

    fn rebuild_aligned(
        &mut self,
        font_height: i32,
        line_spacing: i32,
        max_logical_width_i: i32,
        lines: &[CachedLine],
        glyphs: &[CachedGlyph],
        align: actors::TextAlign,
        layout_seed: u64,
    ) -> bool {
        let bank_count = self.banks.len();
        let first = self.current.map_or(0, |current| (current + 1) % bank_count);
        let mut bank_index = None;
        for offset in 0..bank_count {
            let index = (first + offset) % bank_count;
            if self.banks[index].is_free() {
                bank_index = Some(index);
                break;
            }
        }
        let Some(bank_index) = bank_index else {
            self.current = None;
            return false;
        };
        self.banks[bank_index].rebuild(
            font_height,
            line_spacing,
            max_logical_width_i,
            lines,
            glyphs,
            align,
            layout_seed,
        );
        self.align = align;
        self.current = Some(bank_index);
        true
    }

    fn batches(&self, align: actors::TextAlign, stroke: bool) -> Option<&[PreparedTextMeshBatch]> {
        if align != self.align {
            return None;
        }
        let bank = &self.banks[self.current?];
        Some(if stroke {
            &bank.stroke[..bank.stroke_len]
        } else {
            &bank.fill[..bank.fill_len]
        })
    }
}

#[derive(Default)]
struct CachedTextMeshVariants {
    by_align: [OnceCell<Box<[CachedTextMeshBatch]>>; 3],
}

impl CachedTextMeshVariants {
    #[inline(always)]
    const fn index(align: actors::TextAlign) -> usize {
        match align {
            actors::TextAlign::Left => 0,
            actors::TextAlign::Center => 1,
            actors::TextAlign::Right => 2,
        }
    }

    #[inline(always)]
    fn get_or_init<F>(&self, align: actors::TextAlign, init: F) -> &[CachedTextMeshBatch]
    where
        F: FnOnce(actors::TextAlign) -> Vec<CachedTextMeshBatch>,
    {
        self.by_align[Self::index(align)]
            .get_or_init(|| init(align).into_boxed_slice())
            .as_ref()
    }

    #[cfg(test)]
    #[inline(always)]
    fn is_built(&self, align: actors::TextAlign) -> bool {
        self.by_align[Self::index(align)].get().is_some()
    }
}

struct CachedTextLayout {
    layout_seed: u64,
    font_height: i32,
    line_spacing: i32,
    max_logical_width_i: i32,
    texture_pages: Vec<CachedTextPage>,
    lines: Vec<CachedLine>,
    glyphs: Vec<CachedGlyph>,
    fill_batches: CachedTextMeshVariants,
    stroke_batches: CachedTextMeshVariants,
}

impl CachedTextLayout {
    fn empty() -> Self {
        Self {
            layout_seed: 0,
            font_height: 0,
            line_spacing: 0,
            max_logical_width_i: 0,
            texture_pages: Vec::new(),
            lines: Vec::new(),
            glyphs: Vec::new(),
            fill_batches: CachedTextMeshVariants::default(),
            stroke_batches: CachedTextMeshVariants::default(),
        }
    }

    fn frame_inline_scratch() -> Self {
        Self {
            layout_seed: 0,
            font_height: 0,
            line_spacing: 0,
            max_logical_width_i: 0,
            texture_pages: Vec::with_capacity(2),
            lines: Vec::with_capacity(1),
            glyphs: Vec::with_capacity(actors::InlineText::CAPACITY),
            fill_batches: CachedTextMeshVariants::default(),
            stroke_batches: CachedTextMeshVariants::default(),
        }
    }

    fn clear_frame_inline_scratch(&mut self) {
        self.layout_seed = 0;
        self.font_height = 0;
        self.line_spacing = 0;
        self.max_logical_width_i = 0;
        self.texture_pages.clear();
        self.lines.clear();
        self.glyphs.clear();
        self.fill_batches = CachedTextMeshVariants::default();
        self.stroke_batches = CachedTextMeshVariants::default();
    }

    #[inline(always)]
    fn texture_page(&self, id: TextPageId) -> &CachedTextPage {
        self.texture_pages
            .get(id.index())
            .expect("cached text page ID belongs to its layout")
    }

    #[inline(always)]
    fn fill_batches(&self, align: actors::TextAlign) -> &[CachedTextMeshBatch] {
        self.fill_batches.get_or_init(align, |align| {
            build_text_mesh_batches_for_align(
                self.layout_seed,
                self.font_height,
                self.line_spacing,
                self.max_logical_width_i,
                &self.lines,
                &self.glyphs,
                align,
                false,
            )
        })
    }

    #[inline(always)]
    fn stroke_batches(&self, align: actors::TextAlign) -> &[CachedTextMeshBatch] {
        self.stroke_batches.get_or_init(align, |align| {
            build_text_mesh_batches_for_align(
                self.layout_seed,
                self.font_height,
                self.line_spacing,
                self.max_logical_width_i,
                &self.lines,
                &self.glyphs,
                align,
                true,
            )
        })
    }
}

type WordGlyphs = SmallVec<[CachedGlyph; 16]>;
type ClipPolygon = SmallVec<[ClipVertex; 8]>;

const MISSING_BYTE_INDEX: u8 = u8::MAX;

struct ByteIndex {
    slots: [u8; 256],
}

impl ByteIndex {
    const fn new() -> Self {
        Self {
            slots: [MISSING_BYTE_INDEX; 256],
        }
    }

    #[inline(always)]
    fn get(&self, byte: u8) -> Option<usize> {
        let index = self.slots[usize::from(byte)];
        (index != MISSING_BYTE_INDEX).then_some(usize::from(index))
    }

    #[inline(always)]
    fn insert(&mut self, byte: u8, index: usize) {
        debug_assert!(index < usize::from(MISSING_BYTE_INDEX));
        self.slots[usize::from(byte)] = index as u8;
    }

    fn clear(&mut self) {
        self.slots.fill(MISSING_BYTE_INDEX);
    }
}

struct TextLayoutPlacement {
    sx: f32,
    sy: f32,
    block_center_x: f32,
    block_center_y: f32,
}

struct OwnedLayoutEntry {
    layout_index: usize,
}

struct SharedLayoutEntry {
    layout: TextLayoutKey,
    _owner: Arc<str>,
    layout_index: usize,
}

type TextLayoutHasher = deadlib_hash::FxBuildHasher;
/// Keyed by the bytes of the text, so that a lookup need not check inline text.
type OwnedLayoutMap = HashMap<Box<[u8]>, OwnedLayoutEntry, TextLayoutHasher>;
type SharedAliasEntries = SmallVec<[SharedLayoutEntry; 1]>;
type SharedAliasMap = HashMap<usize, SharedAliasEntries, TextLayoutHasher>;

#[derive(Clone, Copy)]
struct TextureCacheEntry {
    fingerprint: u64,
    validated_frame: u64,
    dims: Option<TextureMeta>,
    sheet: Option<(u32, u32)>,
    handle: Option<renderer::TextureHandle>,
}

impl TextureCacheEntry {
    const fn new(fingerprint: u64, validated_frame: u64) -> Self {
        Self {
            fingerprint,
            validated_frame,
            dims: None,
            sheet: None,
            handle: None,
        }
    }

    #[inline(always)]
    fn dims<T: TextureContext + ?Sized>(
        &mut self,
        texture_ctx: &T,
        key: &str,
    ) -> Option<TextureMeta> {
        if self.dims.is_none() {
            self.dims = texture_ctx.texture_dims(key);
        }
        self.dims
    }

    #[inline(always)]
    fn sheet<T: TextureContext + ?Sized>(&mut self, texture_ctx: &T, key: &str) -> (u32, u32) {
        *self
            .sheet
            .get_or_insert_with(|| texture_ctx.sprite_sheet_dims(key))
    }

    #[inline(always)]
    fn handle<T: TextureContext + ?Sized>(
        &mut self,
        texture_ctx: &T,
        key: &str,
    ) -> renderer::TextureHandle {
        *self
            .handle
            .get_or_insert_with(|| texture_ctx.texture_handle(key))
    }
}

type TextureLookupMap = HashMap<usize, TextureCacheEntry, TextLayoutHasher>;

/// Main-thread pointer cache owned by one [`ComposeScratch`].
///
/// The cache lives for the screen/session scratch lifetime and is pre-sized at
/// the transition boundary by `retain_working_set_headroom`. One entry combines
/// dimensions, sheet dimensions, and the render handle so a key is fingerprinted
/// at most once per frame. Registry-generation changes clear all entries; there
/// is no live-frame pruning or scan. Misses call only the supplied in-memory
/// `TextureContext`, destruction happens with the scratch owner, and capacity is
/// exposed through `ComposeStorageStats`. Worst-case per-key frame work is one
/// string fingerprint, one map lookup per requested field, and three context
/// lookups on a completely cold entry.
#[derive(Default)]
struct TextureLookupCache {
    generation: u64,
    frame: u64,
    white_handle: Option<renderer::TextureHandle>,
    entries: TextureLookupMap,
}

const STATIC_VALIDATED_FRAME: u64 = u64::MAX;

impl TextureLookupCache {
    fn begin_frame<T: TextureContext + ?Sized>(&mut self, texture_ctx: &T) {
        self.frame = self.frame.wrapping_add(1);
        if self.frame == 0 || self.frame == STATIC_VALIDATED_FRAME {
            self.clear_entries();
            self.frame = 1;
        }
        let generation = texture_ctx.texture_registry_generation();
        if self.generation == generation {
            return;
        }
        self.generation = generation;
        self.clear_entries();
    }

    fn clear_entries(&mut self) {
        self.entries.clear();
        self.white_handle = None;
    }

    #[inline(always)]
    fn white_handle<T: TextureContext + ?Sized>(&mut self, texture_ctx: &T) -> renderer::TextureHandle {
        *self
            .white_handle
            .get_or_insert_with(|| texture_ctx.texture_handle("__white"))
    }

    #[inline(always)]
    fn ptr_cache_key(key_ptr: *const str) -> usize {
        key_ptr as *const () as usize
    }

    #[inline(always)]
    fn key_fingerprint(key: &str) -> u64 {
        let mut hasher = deadlib_hash::FxHasher::default();
        key.hash(&mut hasher);
        hasher.finish()
    }

    #[inline(always)]
    fn validated_entry(&mut self, key_ptr: usize, key: &str) -> &mut TextureCacheEntry {
        // The actor tree and cached font storage stay alive for the whole compose
        // call, so a key address validated in this frame cannot change contents.
        // Revalidate on the next frame to protect against allocator address reuse.
        match self.entries.entry(key_ptr) {
            Entry::Occupied(mut occupied) => {
                if occupied.get().validated_frame != self.frame {
                    let fingerprint = Self::key_fingerprint(key);
                    let entry = occupied.get_mut();
                    if entry.fingerprint == fingerprint {
                        entry.validated_frame = self.frame;
                    } else {
                        *entry = TextureCacheEntry::new(fingerprint, self.frame);
                    }
                }
                occupied.into_mut()
            }
            Entry::Vacant(vacant) => vacant.insert(TextureCacheEntry::new(
                Self::key_fingerprint(key),
                self.frame,
            )),
        }
    }

    /// `&'static str` texture keys live for the entire process and can never be
    /// freed or have their address reused by the allocator, so once cached for
    /// the current registry generation they never need per-frame string hashing.
    #[inline(always)]
    fn validated_entry_static(&mut self, key_ptr: usize, key: &str) -> &mut TextureCacheEntry {
        match self.entries.entry(key_ptr) {
            Entry::Occupied(mut occupied) => {
                if occupied.get().validated_frame != STATIC_VALIDATED_FRAME {
                    let fingerprint = Self::key_fingerprint(key);
                    let entry = occupied.get_mut();
                    if entry.fingerprint == fingerprint {
                        entry.validated_frame = STATIC_VALIDATED_FRAME;
                    } else {
                        *entry = TextureCacheEntry::new(fingerprint, STATIC_VALIDATED_FRAME);
                    }
                }
                occupied.into_mut()
            }
            Entry::Vacant(vacant) => vacant.insert(TextureCacheEntry::new(
                Self::key_fingerprint(key),
                STATIC_VALIDATED_FRAME,
            )),
        }
    }

    #[inline(always)]
    fn entry(&mut self, key: &str) -> &mut TextureCacheEntry {
        self.validated_entry(Self::ptr_cache_key(str_ptr(key)), key)
    }

    #[inline(always)]
    fn entry_static(&mut self, key: &str) -> &mut TextureCacheEntry {
        self.validated_entry_static(Self::ptr_cache_key(str_ptr(key)), key)
    }
}

/// One draw's texture cache entry, looked up on first use and then reused for
/// the draw's dimensions, sprite sheet, and render handle.
struct TextureLookup<'c, T: TextureContext + ?Sized> {
    cache: Option<&'c mut TextureLookupCache>,
    entry: Option<&'c mut TextureCacheEntry>,
    texture_ctx: &'c T,
    key: &'c str,
    is_static: bool,
}

impl<'c, T: TextureContext + ?Sized> TextureLookup<'c, T> {
    #[inline(always)]
    const fn new(cache: &'c mut TextureLookupCache, texture_ctx: &'c T, key: &'c str) -> Self {
        Self::new_with_static(cache, texture_ctx, key, false)
    }

    #[inline(always)]
    const fn new_with_static(
        cache: &'c mut TextureLookupCache,
        texture_ctx: &'c T,
        key: &'c str,
        is_static: bool,
    ) -> Self {
        Self {
            cache: Some(cache),
            entry: None,
            texture_ctx,
            key,
            is_static,
        }
    }

    #[inline(always)]
    fn entry(&mut self) -> &mut TextureCacheEntry {
        if let Some(cache) = self.cache.take() {
            self.entry = Some(if self.is_static {
                cache.entry_static(self.key)
            } else {
                cache.entry(self.key)
            });
        }
        self.entry
            .as_mut()
            .expect("the first use resolves the entry")
    }

    #[inline(always)]
    fn dims(&mut self) -> Option<TextureMeta> {
        let (texture_ctx, key) = (self.texture_ctx, self.key);
        self.entry().dims(texture_ctx, key)
    }

    #[inline(always)]
    fn sheet(&mut self) -> (u32, u32) {
        let (texture_ctx, key) = (self.texture_ctx, self.key);
        self.entry().sheet(texture_ctx, key)
    }

    #[inline(always)]
    fn handle(&mut self) -> renderer::TextureHandle {
        let (texture_ctx, key) = (self.texture_ctx, self.key);
        self.entry().handle(texture_ctx, key)
    }

    #[inline(always)]
    fn white_handle(&mut self) -> renderer::TextureHandle {
        if let Some(cache) = self.cache.as_deref_mut() {
            return cache.white_handle(self.texture_ctx);
        }
        self.handle()
    }
}

#[inline(always)]
const fn str_ptr(key: &str) -> *const str {
    key as *const str
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct TextLayoutKey {
    font_key: u64,
    line_spacing: i32,
    wrap_width_pixels: i32,
}

struct FrameInlineLayoutSlot {
    layout: CachedTextLayout,
    meshes: Option<PreparedTextMeshes>,
    cache_prepared_meshes: bool,
    prepared_key: Option<TextLayoutKey>,
    glyphs: Vec<Option<CachedGlyph>>,
    glyph_indices: ByteIndex,
    key: Option<(TextLayoutKey, actors::InlineText)>,
}

struct DynamicTextLayoutSlot {
    key: TextLayoutKey,
    text: Arc<actors::DynamicText>,
    layout: Box<CachedTextLayout>,
}

impl FrameInlineLayoutSlot {
    fn new() -> Self {
        Self {
            layout: CachedTextLayout::frame_inline_scratch(),
            meshes: None,
            cache_prepared_meshes: false,
            prepared_key: None,
            glyphs: Vec::new(),
            glyph_indices: ByteIndex::new(),
            key: None,
        }
    }

    fn prepare(
        &mut self,
        key: TextLayoutKey,
        font: &font::Font,
        fonts: &font::FontMap,
        glyph_domain: actors::InlineText,
        align: actors::TextAlign,
        cache_prepared_meshes: bool,
    ) {
        self.clear();
        self.layout.font_height = font.height;
        self.layout.line_spacing = key.line_spacing;
        self.glyphs.reserve(glyph_domain.as_str().len());
        for (char_index, byte) in glyph_domain.as_str().bytes().enumerate() {
            if self.glyph_indices.get(byte).is_some() {
                continue;
            }
            let glyph = font::find_glyph(font, char::from(byte), fonts)
                .map(|glyph| cached_glyph(&mut self.layout.texture_pages, glyph, char_index, true));
            self.glyph_indices.insert(byte, self.glyphs.len());
            self.glyphs.push(glyph);
        }
        self.meshes = Some(PreparedTextMeshes::new(
            self.glyphs.iter().flatten(),
            actors::InlineText::CAPACITY,
            align,
        ));
        self.cache_prepared_meshes = cache_prepared_meshes;
        self.prepared_key = Some(key);
    }

    fn rebuild_prepared(
        &mut self,
        key: TextLayoutKey,
        text: actors::InlineText,
        align: actors::TextAlign,
    ) -> bool {
        if self.prepared_key != Some(key) {
            return false;
        }
        self.layout.lines.clear();
        self.layout.glyphs.clear();
        self.layout.max_logical_width_i = 0;
        self.layout.layout_seed = 0;
        self.layout.fill_batches = CachedTextMeshVariants::default();
        self.layout.stroke_batches = CachedTextMeshVariants::default();
        let mut width_i32 = 0i32;
        for (char_index, byte) in text.as_str().bytes().enumerate() {
            let Some(glyph_index) = self.glyph_indices.get(byte) else {
                return false;
            };
            let Some(mut glyph) = self.glyphs[glyph_index] else {
                continue;
            };
            glyph.char_index = char_index;
            width_i32 += glyph.advance_i32;
            self.layout.glyphs.push(glyph);
        }
        push_cached_line(
            &mut self.layout.lines,
            &mut self.layout.max_logical_width_i,
            width_i32,
            0,
            self.layout.glyphs.len(),
        );
        let mesh_seed = if self.cache_prepared_meshes {
            text_layout_mesh_seed(key, text.as_str())
        } else {
            0
        };
        let prepared = self.meshes.as_mut().is_some_and(|meshes| {
            meshes.rebuild_aligned(
                self.layout.font_height,
                self.layout.line_spacing,
                self.layout.max_logical_width_i,
                &self.layout.lines,
                &self.layout.glyphs,
                align,
                mesh_seed,
            )
        });
        self.layout.layout_seed = if prepared || self.cache_prepared_meshes {
            mesh_seed
        } else {
            text_layout_mesh_seed(key, text.as_str())
        };
        self.key = Some((key, text));
        true
    }

    fn ensure_mesh_align(
        &mut self,
        key: TextLayoutKey,
        text: actors::InlineText,
        align: actors::TextAlign,
    ) {
        let needs_rebuild = self
            .meshes
            .as_ref()
            .is_some_and(|meshes| meshes.batches(align, false).is_none());
        if !needs_rebuild {
            return;
        }
        let mesh_seed = if self.cache_prepared_meshes {
            text_layout_mesh_seed(key, text.as_str())
        } else {
            0
        };
        let prepared = self.meshes.as_mut().is_some_and(|meshes| {
            meshes.rebuild_aligned(
                self.layout.font_height,
                self.layout.line_spacing,
                self.layout.max_logical_width_i,
                &self.layout.lines,
                &self.layout.glyphs,
                align,
                mesh_seed,
            )
        });
        self.layout.layout_seed = if prepared || self.cache_prepared_meshes {
            mesh_seed
        } else {
            text_layout_mesh_seed(key, text.as_str())
        };
    }

    fn disable_prepared(&mut self) {
        self.meshes = None;
        self.cache_prepared_meshes = false;
        self.prepared_key = None;
        self.glyphs.clear();
        self.glyph_indices.clear();
    }

    fn clear(&mut self) {
        self.layout.clear_frame_inline_scratch();
        self.meshes = None;
        self.prepared_key = None;
        self.glyphs.clear();
        self.glyph_indices.clear();
        self.key = None;
    }
}

struct PreparedU32LayoutSlot {
    layout: CachedTextLayout,
    meshes: Option<PreparedTextMeshes>,
    key: Option<TextLayoutKey>,
    value: Option<actors::InlineU32Text>,
    digits: [Option<CachedGlyph>; 10],
}

impl PreparedU32LayoutSlot {
    fn new() -> Self {
        Self {
            layout: CachedTextLayout::frame_inline_scratch(),
            meshes: None,
            key: None,
            value: None,
            digits: [None; 10],
        }
    }

    fn prepare(
        &mut self,
        key: TextLayoutKey,
        font: &font::Font,
        fonts: &font::FontMap,
        align: actors::TextAlign,
    ) {
        self.layout.clear_frame_inline_scratch();
        self.layout.font_height = font.height;
        self.layout.line_spacing = key.line_spacing;
        for (digit, slot) in self.digits.iter_mut().enumerate() {
            let ch = char::from(b'0' + digit as u8);
            *slot = font::find_glyph(font, ch, fonts)
                .map(|glyph| cached_glyph(&mut self.layout.texture_pages, glyph, digit, true));
        }
        self.meshes = Some(PreparedTextMeshes::new(
            self.digits.iter().flatten(),
            actors::InlineU32Text::CAPACITY,
            align,
        ));
        self.key = Some(key);
        self.value = None;
    }

    fn rebuild(&mut self, key: TextLayoutKey, text: actors::InlineU32Text) {
        self.layout.lines.clear();
        self.layout.glyphs.clear();
        self.layout.max_logical_width_i = 0;
        self.layout.layout_seed = 0;
        self.layout.fill_batches = CachedTextMeshVariants::default();
        self.layout.stroke_batches = CachedTextMeshVariants::default();
        let mut width_i32 = 0i32;
        for (char_index, byte) in text.as_str().bytes().enumerate() {
            let digit = usize::from(byte - b'0');
            let Some(mut glyph) = self.digits[digit] else {
                continue;
            };
            glyph.char_index = char_index;
            width_i32 += glyph.advance_i32;
            self.layout.glyphs.push(glyph);
        }
        push_cached_line(
            &mut self.layout.lines,
            &mut self.layout.max_logical_width_i,
            width_i32,
            0,
            self.layout.glyphs.len(),
        );
        let prepared = self.meshes.as_mut().is_some_and(|meshes| {
            meshes.rebuild(
                self.layout.font_height,
                self.layout.line_spacing,
                self.layout.max_logical_width_i,
                &self.layout.lines,
                &self.layout.glyphs,
                0,
            )
        });
        if !prepared {
            self.layout.layout_seed = text_layout_mesh_seed(key, text.as_str());
        }
        self.value = Some(text);
    }

    fn clear(&mut self) {
        self.layout.clear_frame_inline_scratch();
        self.meshes = None;
        self.key = None;
        self.value = None;
        self.digits = [None; 10];
    }
}

struct PrewarmedU16Domain {
    key: Option<TextLayoutKey>,
    layouts: Vec<CachedTextLayout>,
}

impl PrewarmedU16Domain {
    const fn new() -> Self {
        Self {
            key: None,
            layouts: Vec::new(),
        }
    }

    fn clear(&mut self) {
        self.key = None;
        self.layouts.clear();
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TextLayoutFrameStats {
    pub owned_hits: u32,
    pub shared_hits: u32,
    pub misses: u32,
    pub built_lines: u32,
    pub built_glyphs: u32,
    pub owned_entries: u32,
    pub shared_aliases: u32,
}

/// Persistent bitmap-text layout storage owned by one presentation caller.
///
/// The cache is single-threaded (`&mut self`) and lives for whatever scope its
/// owner chooses, such as separate UI and gameplay lifetimes.
/// Callers prewarm before a live interval, then either freeze exactly or allow a
/// bounded late reserve. A retained miss builds once, while overflow builds an
/// uncached result without eviction, scans, or destructor cascades. `clear()` or
/// dropping the owner destroys entries outside the live interval. Optional
/// per-frame hit/miss and built-glyph counters are exposed through
/// `begin_frame_stats`/`frame_stats`. Worst-case work is one full layout build per
/// uncached text actor in a frame; cache maintenance itself is constant-time.
/// Frame-inline slots are single-threaded, screen/song-lifetime storage whose
/// capacity and glyph domain are fixed by boundary prewarm. Each prepared slot
/// retains resolved glyph records, one short layout, and two preallocated mesh
/// banks. Stable values hit without hashing, font lookup, or geometry work;
/// changes copy at most 14 glyphs into a bank not owned by rendering. Unprepared
/// slot IDs and out-of-domain text use the bounded transient fallback. If both
/// banks are still render-owned, that fallback also preserves the prior frames.
/// Clear/drop destruction happens at a transition, and existing hit/miss and
/// built-glyph counters include slot activity. Prepared-u32 slots use the same
/// bank model with ten decimal glyph records. Prepared geometry is dynamic and
/// never enters the per-value GPU cache. Prewarmed-u16 domains are bounded dense
/// lookup tables populated at a transition; live hits are one bounds check and
/// never hash, allocate, evict, or rebuild.
struct OwnedLayoutBucket {
    key: TextLayoutKey,
    /// Direct lookup for single-byte ASCII strings (such as segmented score
    /// counter digits `"0".."9"` and `"."`). Stored as `layout_index + 1` (`0` = empty).
    ascii_single: [u32; 128],
    entries: OwnedLayoutMap,
}

impl OwnedLayoutBucket {
    fn new(key: TextLayoutKey) -> Self {
        Self {
            key,
            ascii_single: [0; 128],
            entries: HashMap::default(),
        }
    }

    #[inline(always)]
    fn get(&self, text: &[u8]) -> Option<usize> {
        if text.len() == 1 && text[0] < 128 {
            let slot = self.ascii_single[usize::from(text[0])];
            return (slot != 0).then(|| (slot - 1) as usize);
        }
        self.entries.get(text).map(|entry| entry.layout_index)
    }
}

pub struct TextLayoutCache {
    // Keep arena growth moving pointers instead of large layouts with initialized OnceCells.
    #[allow(clippy::vec_box)]
    layouts: Vec<Box<CachedTextLayout>>,
    owned_buckets: Vec<OwnedLayoutBucket>,
    // Each bucket includes an ASCII table. Avoid walking all those tables
    // on every change of font, spacing or wrap width.
    bucket_indices: HashMap<TextLayoutKey, usize, TextLayoutHasher>,
    last_owned_bucket: usize,
    shared_aliases: SharedAliasMap,
    entry_count: usize,
    alias_count: usize,
    max_entries: usize,
    max_aliases: usize,
    frame_stats: Option<TextLayoutFrameStats>,
    uncached_layout: Option<Box<CachedTextLayout>>,
    frame_inline_slots: Vec<FrameInlineLayoutSlot>,
    frame_inline_fallback: FrameInlineLayoutSlot,
    dynamic_slots: [Option<DynamicTextLayoutSlot>; 8],
    prepared_u32_slots: Vec<PreparedU32LayoutSlot>,
    prewarmed_u16_domains: Vec<PrewarmedU16Domain>,
}

struct ResolvedTextLayout<'a> {
    layout: &'a CachedTextLayout,
    prepared_meshes: Option<&'a PreparedTextMeshes>,
}

impl<'a> ResolvedTextLayout<'a> {
    #[inline(always)]
    const fn cached(layout: &'a CachedTextLayout) -> Self {
        Self {
            layout,
            prepared_meshes: None,
        }
    }
}

impl std::ops::Deref for ResolvedTextLayout<'_> {
    type Target = CachedTextLayout;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        self.layout
    }
}

impl Default for TextLayoutCache {
    fn default() -> Self {
        Self::new(4096)
    }
}

impl TextLayoutCache {
    #[must_use]
    pub fn new(max_entries: usize) -> Self {
        let max_entries = max_entries.max(1);
        Self {
            layouts: Vec::new(),
            owned_buckets: Vec::new(),
            bucket_indices: HashMap::default(),
            last_owned_bucket: 0,
            shared_aliases: HashMap::default(),
            entry_count: 0,
            alias_count: 0,
            max_entries,
            max_aliases: max_entries,
            frame_stats: None,
            uncached_layout: None,
            frame_inline_slots: vec![FrameInlineLayoutSlot::new()],
            frame_inline_fallback: FrameInlineLayoutSlot::new(),
            dynamic_slots: std::array::from_fn(|_| None),
            prepared_u32_slots: Vec::new(),
            prewarmed_u16_domains: Vec::new(),
        }
    }

    pub fn configure(&mut self, max_entries: usize) {
        self.max_entries = max_entries.max(1);
        self.max_aliases = self.max_entries;
    }

    /// Freeze the cache at its current size so future misses saturate instead of
    /// growing during a live frame.
    pub fn lock_growth(&mut self) {
        self.max_entries = self.entry_count.max(1);
        self.max_aliases = self.alias_count;
    }

    /// Freeze the prewarmed working set while retaining a bounded number of
    /// later owned texts and shared-text aliases. Layout and top-level alias
    /// storage are reserved now so the ordinary one-layout-per-pointer miss does
    /// not grow either collection. Once either late allowance is full, that
    /// class saturates without scanning or pruning.
    pub fn lock_growth_with_reserve(&mut self, additional_entries: usize) {
        self.max_entries = self
            .entry_count
            .saturating_add(additional_entries)
            .min(self.max_entries)
            .max(1);
        self.max_aliases = self
            .alias_count
            .saturating_add(additional_entries)
            .min(self.max_aliases);
        let additional_layouts = self
            .max_entries
            .saturating_sub(self.entry_count)
            .saturating_add(self.max_aliases.saturating_sub(self.alias_count));
        self.layouts.reserve(additional_layouts);
        self.bucket_indices
            .reserve(self.max_entries.saturating_sub(self.entry_count));
        self.shared_aliases
            .reserve(self.max_aliases.saturating_sub(self.alias_count));
    }

    pub fn clear(&mut self) {
        self.layouts.clear();
        self.owned_buckets.clear();
        self.bucket_indices.clear();
        self.last_owned_bucket = 0;
        self.shared_aliases.clear();
        self.entry_count = 0;
        self.alias_count = 0;
        self.frame_stats = None;
        self.uncached_layout = None;
        for slot in &mut self.frame_inline_slots {
            slot.clear();
        }
        self.frame_inline_fallback.clear();
        self.dynamic_slots.fill_with(|| None);
        for slot in &mut self.prepared_u32_slots {
            slot.clear();
        }
        for domain in &mut self.prewarmed_u16_domains {
            domain.clear();
        }
    }

    /// Reset optional per-frame instrumentation. Disable it on ordinary frames
    /// so cache hits do not pay for diagnostic counter updates.
    #[inline(always)]
    pub fn begin_frame_stats(&mut self, enabled: bool) {
        self.frame_stats = enabled.then(TextLayoutFrameStats::default);
    }

    #[inline(always)]
    pub fn frame_stats(&self) -> TextLayoutFrameStats {
        let Some(frame_stats) = self.frame_stats else {
            return TextLayoutFrameStats::default();
        };
        TextLayoutFrameStats {
            owned_entries: saturating_u32(
                self.entry_count.saturating_add(
                    self.prewarmed_u16_domains
                        .iter()
                        .map(|domain| domain.layouts.len())
                        .sum(),
                ),
            ),
            shared_aliases: saturating_u32(self.alias_count),
            ..frame_stats
        }
    }

    #[cfg(test)]
    fn owned_layout(&self, key: TextLayoutKey, text: &str) -> Option<&CachedTextLayout> {
        let bucket = &self.owned_buckets[*self.bucket_indices.get(&key)?];
        let layout_index = bucket.get(text.as_bytes())?;
        Some(self.layouts.get(layout_index)?.as_ref())
    }

    #[inline(always)]
    fn uncached_layout_ref(&self) -> &CachedTextLayout {
        self.uncached_layout
            .as_deref()
            .expect("uncached text layout inserted")
    }

    #[inline(always)]
    const fn record_layout_build(&mut self, layout: &CachedTextLayout) {
        let Some(frame_stats) = self.frame_stats.as_mut() else {
            return;
        };
        frame_stats.misses = frame_stats.misses.saturating_add(1);
        frame_stats.built_lines = frame_stats
            .built_lines
            .saturating_add(saturating_u32(layout.lines.len()));
        frame_stats.built_glyphs = frame_stats
            .built_glyphs
            .saturating_add(saturating_u32(layout.glyphs.len()));
    }

    fn insert_owned_layout(
        &mut self,
        key: TextLayoutKey,
        text: &str,
        layout: Box<CachedTextLayout>,
    ) -> Option<usize> {
        if self.entry_count >= self.max_entries {
            self.uncached_layout = Some(layout);
            return None;
        }
        let layout_index = self.layouts.len();
        let bucket_index = *self.bucket_indices.entry(key).or_insert_with(|| {
            let idx = self.owned_buckets.len();
            self.owned_buckets.push(OwnedLayoutBucket::new(key));
            idx
        });
        self.last_owned_bucket = bucket_index;
        let bucket = &mut self.owned_buckets[bucket_index];
        let bytes = text.as_bytes();
        let is_new = if bytes.len() == 1
            && bytes[0] < 128
            && let Ok(encoded) = u32::try_from(layout_index.saturating_add(1))
        {
            let slot = &mut bucket.ascii_single[usize::from(bytes[0])];
            let was_empty = *slot == 0;
            *slot = encoded;
            was_empty
        } else {
            bucket
                .entries
                .insert(bytes.into(), OwnedLayoutEntry { layout_index })
                .is_none()
        };
        debug_assert!(is_new);
        self.entry_count += usize::from(is_new);
        self.layouts.push(layout);
        Some(layout_index)
    }

    fn insert_shared_layout(
        &mut self,
        key: TextLayoutKey,
        text_key: usize,
        text: Arc<str>,
        layout: Box<CachedTextLayout>,
    ) -> Option<usize> {
        if self.alias_count >= self.max_aliases {
            self.uncached_layout = Some(layout);
            return None;
        }
        let layout_index = self.layouts.len();
        let replaced = self.insert_shared_alias(key, text_key, text, layout_index);
        debug_assert!(replaced.is_none());
        self.alias_count += usize::from(replaced.is_none());
        self.layouts.push(layout);
        Some(layout_index)
    }

    fn insert_shared_alias(
        &mut self,
        key: TextLayoutKey,
        text_key: usize,
        text: Arc<str>,
        layout_index: usize,
    ) -> Option<SharedLayoutEntry> {
        let entries = self.shared_aliases.entry(text_key).or_default();
        let new_entry = SharedLayoutEntry {
            layout: key,
            _owner: text,
            layout_index,
        };
        if let Some(entry) = entries.iter_mut().find(|entry| entry.layout == key) {
            return Some(std::mem::replace(entry, new_entry));
        }
        entries.push(new_entry);
        None
    }

    pub fn prewarm_text(
        &mut self,
        fonts: &font::FontMap,
        font_name: &'static str,
        text: &str,
        wrap_width_pixels: Option<i32>,
    ) {
        let Some(font) = fonts.get(font_name) else {
            return;
        };
        let key = TextLayoutKey {
            font_key: font_chain_key(font, fonts),
            line_spacing: font.line_spacing,
            wrap_width_pixels: wrap_width_pixels.unwrap_or(-1),
        };
        let _ = self.get_or_build_owned(key, font, fonts, text);
    }

    /// Prewarm both the layout and fill mesh batches for a known alignment so
    /// first-use rendering performs zero lazy batch allocations.
    pub fn prewarm_text_aligned(
        &mut self,
        fonts: &font::FontMap,
        font_name: &'static str,
        text: &str,
        wrap_width_pixels: Option<i32>,
        align: actors::TextAlign,
    ) {
        let Some(font) = fonts.get(font_name) else {
            return;
        };
        let key = TextLayoutKey {
            font_key: font_chain_key(font, fonts),
            line_spacing: font.line_spacing,
            wrap_width_pixels: wrap_width_pixels.unwrap_or(-1),
        };
        let layout = self.get_or_build_owned(key, font, fonts, text);
        let _ = layout.fill_batches(align);
    }

    /// Prepares a dense decimal layout domain and its fill geometry. Live actors
    /// carrying the same domain ID index this table directly by `u16` value.
    pub fn prewarm_u16_domain(
        &mut self,
        fonts: &font::FontMap,
        font_name: &'static str,
        domain: u8,
        max_value: u16,
        wrap_width_pixels: Option<i32>,
        align: actors::TextAlign,
    ) {
        let Some(font) = fonts.get(font_name) else {
            return;
        };
        let key = TextLayoutKey {
            font_key: font_chain_key(font, fonts),
            line_spacing: font.line_spacing,
            wrap_width_pixels: wrap_width_pixels.unwrap_or(-1),
        };
        let domain_index = usize::from(domain);
        if self.prewarmed_u16_domains.len() <= domain_index {
            self.prewarmed_u16_domains
                .resize_with(domain_index + 1, PrewarmedU16Domain::new);
        }
        let mut layouts = std::mem::take(&mut self.prewarmed_u16_domains[domain_index].layouts);
        layouts.clear();
        let layout_count = usize::from(max_value) + 1;
        if layouts.capacity() < layout_count {
            layouts.reserve_exact(layout_count.saturating_sub(layouts.len()));
        }
        let mut built_lines = 0usize;
        let mut built_glyphs = 0usize;
        for value in 0..=max_value {
            let text = actors::InlineU16Text::new(value);
            let layout = build_cached_text_layout(
                font,
                fonts,
                text.as_str(),
                key.line_spacing,
                key.wrap_width_pixels,
                text_layout_mesh_seed(key, text.as_str()),
            );
            let _ = layout.fill_batches(align);
            built_lines = built_lines.saturating_add(layout.lines.len());
            built_glyphs = built_glyphs.saturating_add(layout.glyphs.len());
            layouts.push(layout);
        }
        let slot = &mut self.prewarmed_u16_domains[domain_index];
        slot.key = Some(key);
        slot.layouts = layouts;
        if let Some(stats) = self.frame_stats.as_mut() {
            stats.misses = stats.misses.saturating_add(saturating_u32(layout_count));
            stats.built_lines = stats
                .built_lines
                .saturating_add(saturating_u32(built_lines));
            stats.built_glyphs = stats
                .built_glyphs
                .saturating_add(saturating_u32(built_glyphs));
        }
    }

    fn get_or_build(
        &mut self,
        font: &font::Font,
        fonts: &font::FontMap,
        content: &actors::TextContent,
        wrap_width_pixels: Option<i32>,
        line_spacing: Option<i32>,
        align: actors::TextAlign,
    ) -> ResolvedTextLayout<'_> {
        let key = TextLayoutKey {
            font_key: font_chain_key(font, fonts),
            line_spacing: line_spacing.unwrap_or(font.line_spacing),
            wrap_width_pixels: wrap_width_pixels.unwrap_or(-1),
        };
        match content {
            actors::TextContent::Static(_)
            | actors::TextContent::Owned(_)
            | actors::TextContent::Inline(_)
            | actors::TextContent::InlineU16(_)
            | actors::TextContent::InlineU32(_) => {
                let layout = match self.find_owned_layout(key, content.as_bytes()) {
                    Some(layout_index) => self.layouts[layout_index].as_ref(),
                    None => self.build_owned_layout(key, font, fonts, content.as_str()),
                };
                ResolvedTextLayout::cached(layout)
            }
            actors::TextContent::Shared(text) => {
                ResolvedTextLayout::cached(self.get_or_build_shared(key, font, fonts, text))
            }
            actors::TextContent::Dynamic(text) => {
                let slot = &mut self.dynamic_slots[usize::from(text.slot).min(7)];
                if !slot
                    .as_ref()
                    .is_some_and(|old| old.key == key && Arc::ptr_eq(&old.text, text))
                {
                    let layout = match slot.as_mut() {
                        Some(existing) => {
                            existing.key = key;
                            existing.text = Arc::clone(text);
                            &mut existing.layout
                        }
                        None => {
                            let inserted = slot.insert(DynamicTextLayoutSlot {
                                key,
                                text: Arc::clone(text),
                                layout: Box::new(CachedTextLayout::frame_inline_scratch()),
                            });
                            &mut inserted.layout
                        }
                    };
                    rebuild_cached_text_layout(
                        layout,
                        font,
                        fonts,
                        &text.text,
                        key.line_spacing,
                        key.wrap_width_pixels,
                        text_layout_mesh_seed(key, &text.text),
                    );
                    if let Some(stats) = self.frame_stats.as_mut() {
                        stats.misses = stats.misses.saturating_add(1);
                        stats.built_lines = stats
                            .built_lines
                            .saturating_add(saturating_u32(layout.lines.len()));
                        stats.built_glyphs = stats
                            .built_glyphs
                            .saturating_add(saturating_u32(layout.glyphs.len()));
                    }
                }
                ResolvedTextLayout::cached(&slot.as_ref().unwrap().layout)
            }
            actors::TextContent::FrameInline { text, slot } => {
                self.get_or_build_frame_inline_slot(key, font, fonts, *text, *slot, align)
            }
            actors::TextContent::PrewarmedU16 { text, domain } => ResolvedTextLayout::cached(
                self.get_or_build_prewarmed_u16(key, font, fonts, *text, *domain),
            ),
            actors::TextContent::PreparedU32 { text, slot } => {
                self.get_or_build_prepared_u32(key, font, fonts, *text, *slot)
            }
        }
    }

    fn get_or_build_prepared_u32(
        &mut self,
        key: TextLayoutKey,
        font: &font::Font,
        fonts: &font::FontMap,
        text: actors::InlineU32Text,
        slot: u8,
    ) -> ResolvedTextLayout<'_> {
        let slot_index = usize::from(slot);
        if !self
            .prepared_u32_slots
            .get(slot_index)
            .is_some_and(|slot| slot.key == Some(key))
        {
            return ResolvedTextLayout::cached(self.get_or_build_owned(
                key,
                font,
                fonts,
                text.as_str(),
            ));
        }
        let slot = &mut self.prepared_u32_slots[slot_index];
        if slot.value == Some(text) {
            if let Some(frame_stats) = self.frame_stats.as_mut() {
                frame_stats.owned_hits = frame_stats.owned_hits.saturating_add(1);
            }
            return ResolvedTextLayout {
                layout: &slot.layout,
                prepared_meshes: slot.meshes.as_ref(),
            };
        }
        slot.rebuild(key, text);
        if let Some(frame_stats) = self.frame_stats.as_mut() {
            frame_stats.misses = frame_stats.misses.saturating_add(1);
            frame_stats.built_lines = frame_stats.built_lines.saturating_add(1);
            frame_stats.built_glyphs = frame_stats
                .built_glyphs
                .saturating_add(saturating_u32(slot.layout.glyphs.len()));
        }
        ResolvedTextLayout {
            layout: &slot.layout,
            prepared_meshes: slot.meshes.as_ref(),
        }
    }

    fn get_or_build_frame_inline_slot(
        &mut self,
        key: TextLayoutKey,
        font: &font::Font,
        fonts: &font::FontMap,
        text: actors::InlineText,
        slot: u8,
        align: actors::TextAlign,
    ) -> ResolvedTextLayout<'_> {
        let Self {
            frame_inline_slots,
            frame_inline_fallback,
            frame_stats,
            ..
        } = self;
        let slot = frame_inline_slots
            .get_mut(usize::from(slot))
            .unwrap_or(frame_inline_fallback);
        if slot.key == Some((key, text)) {
            slot.ensure_mesh_align(key, text, align);
            if let Some(frame_stats) = frame_stats.as_mut() {
                frame_stats.owned_hits = frame_stats.owned_hits.saturating_add(1);
            }
            return ResolvedTextLayout {
                layout: &slot.layout,
                prepared_meshes: slot.meshes.as_ref(),
            };
        }
        if !slot.rebuild_prepared(key, text, align) {
            slot.disable_prepared();
            rebuild_cached_text_layout(
                &mut slot.layout,
                font,
                fonts,
                text.as_str(),
                key.line_spacing,
                key.wrap_width_pixels,
                text_layout_mesh_seed(key, text.as_str()),
            );
            slot.key = Some((key, text));
        }
        if let Some(frame_stats) = frame_stats.as_mut() {
            frame_stats.misses = frame_stats.misses.saturating_add(1);
            frame_stats.built_lines = frame_stats
                .built_lines
                .saturating_add(saturating_u32(slot.layout.lines.len()));
            frame_stats.built_glyphs = frame_stats
                .built_glyphs
                .saturating_add(saturating_u32(slot.layout.glyphs.len()));
        }
        ResolvedTextLayout {
            layout: &slot.layout,
            prepared_meshes: slot.meshes.as_ref(),
        }
    }

    fn get_or_build_prewarmed_u16(
        &mut self,
        key: TextLayoutKey,
        font: &font::Font,
        fonts: &font::FontMap,
        text: actors::InlineU16Text,
        domain: u8,
    ) -> &CachedTextLayout {
        let domain_index = usize::from(domain);
        let value_index = usize::from(text.value());
        let is_hit = self
            .prewarmed_u16_domains
            .get(usize::from(domain))
            .filter(|slot| slot.key == Some(key))
            .is_some_and(|slot| value_index < slot.layouts.len());
        if is_hit {
            if let Some(stats) = self.frame_stats.as_mut() {
                stats.owned_hits = stats.owned_hits.saturating_add(1);
            }
            return &self.prewarmed_u16_domains[domain_index].layouts[value_index];
        }
        self.get_or_build_owned(key, font, fonts, text.as_str())
    }

    fn get_or_build_owned(
        &mut self,
        key: TextLayoutKey,
        font: &font::Font,
        fonts: &font::FontMap,
        text: &str,
    ) -> &CachedTextLayout {
        match self.find_owned_layout(key, text.as_bytes()) {
            Some(layout_index) => self.layouts[layout_index].as_ref(),
            None => self.build_owned_layout(key, font, fonts, text),
        }
    }

    #[inline(always)]
    fn find_owned_layout(&mut self, key: TextLayoutKey, text: &[u8]) -> Option<usize> {
        let bucket_idx = if self
            .owned_buckets
            .get(self.last_owned_bucket)
            .is_some_and(|bucket| bucket.key == key)
        {
            self.last_owned_bucket
        } else {
            let idx = *self.bucket_indices.get(&key)?;
            self.last_owned_bucket = idx;
            idx
        };
        let layout_index = self.owned_buckets[bucket_idx].get(text)?;
        if let Some(frame_stats) = self.frame_stats.as_mut() {
            frame_stats.owned_hits = frame_stats.owned_hits.saturating_add(1);
        }
        Some(layout_index)
    }

    #[inline(never)]
    fn build_owned_layout(
        &mut self,
        key: TextLayoutKey,
        font: &font::Font,
        fonts: &font::FontMap,
        text: &str,
    ) -> &CachedTextLayout {
        if self.entry_count >= self.max_entries {
            return self.rebuild_uncached_layout(key, font, fonts, text);
        }
        let layout = Box::new(build_cached_text_layout(
            font,
            fonts,
            text,
            key.line_spacing,
            key.wrap_width_pixels,
            text_layout_mesh_seed(key, text),
        ));
        self.record_layout_build(layout.as_ref());
        if let Some(layout_index) = self.insert_owned_layout(key, text, layout) {
            self.layouts[layout_index].as_ref()
        } else {
            self.uncached_layout_ref()
        }
    }

    fn get_or_build_shared(
        &mut self,
        key: TextLayoutKey,
        font: &font::Font,
        fonts: &font::FontMap,
        text: &Arc<str>,
    ) -> &CachedTextLayout {
        let text_key = Arc::as_ptr(text) as *const () as usize;
        let text_ref = text.as_ref();
        if let Some(entry) = self
            .shared_aliases
            .get_mut(&text_key)
            .and_then(|entries| entries.iter_mut().find(|entry| entry.layout == key))
        {
            let layout_index = entry.layout_index;
            if let Some(frame_stats) = self.frame_stats.as_mut() {
                frame_stats.shared_hits = frame_stats.shared_hits.saturating_add(1);
            }
            return self.layouts[layout_index].as_ref();
        }

        if let Some(layout_index) = self.find_owned_layout(key, text_ref.as_bytes()) {
            if self.alias_count < self.max_aliases {
                let replaced =
                    self.insert_shared_alias(key, text_key, Arc::clone(text), layout_index);
                debug_assert!(replaced.is_none());
                self.alias_count += usize::from(replaced.is_none());
            }
            return self.layouts[layout_index].as_ref();
        }

        if self.alias_count >= self.max_aliases {
            return self.rebuild_uncached_layout(key, font, fonts, text_ref);
        }

        let layout = Box::new(build_cached_text_layout(
            font,
            fonts,
            text_ref,
            key.line_spacing,
            key.wrap_width_pixels,
            text_layout_mesh_seed(key, text_ref),
        ));
        self.record_layout_build(layout.as_ref());
        if let Some(layout_index) =
            self.insert_shared_layout(key, text_key, Arc::clone(text), layout)
        {
            self.layouts[layout_index].as_ref()
        } else {
            self.uncached_layout_ref()
        }
    }

    fn rebuild_uncached_layout(
        &mut self,
        key: TextLayoutKey,
        font: &font::Font,
        fonts: &font::FontMap,
        text: &str,
    ) -> &CachedTextLayout {
        let (built_lines, built_glyphs) = {
            let layout = self
                .uncached_layout
                .get_or_insert_with(|| Box::new(CachedTextLayout::empty()));
            rebuild_cached_text_layout(
                layout.as_mut(),
                font,
                fonts,
                text,
                key.line_spacing,
                key.wrap_width_pixels,
                text_layout_mesh_seed(key, text),
            );
            (layout.lines.len(), layout.glyphs.len())
        };
        if let Some(frame_stats) = self.frame_stats.as_mut() {
            frame_stats.misses = frame_stats.misses.saturating_add(1);
            frame_stats.built_lines = frame_stats
                .built_lines
                .saturating_add(saturating_u32(built_lines));
            frame_stats.built_glyphs = frame_stats
                .built_glyphs
                .saturating_add(saturating_u32(built_glyphs));
        }
        self.uncached_layout_ref()
    }
}

/// Prepares one independently retained frame-layout slot plus the shared
/// transient vertex and draw-sort pools. Slot storage grows only at this
/// boundary; an unprepared live slot saturates to the single reusable fallback.
pub fn prewarm_frame_inline_text_slot(
    cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    fonts: &font::FontMap,
    font_name: &'static str,
    text: actors::InlineText,
    slot: u8,
    vertex_buffers: usize,
) {
    let Some(font) = fonts.get(font_name) else {
        return;
    };
    let slot_index = usize::from(slot);
    if cache.frame_inline_slots.len() <= slot_index {
        cache
            .frame_inline_slots
            .resize_with(slot_index + 1, FrameInlineLayoutSlot::new);
    }
    let content = actors::TextContent::frame_inline_slot(text, slot);
    let layout = cache.get_or_build(font, fonts, &content, None, None, actors::TextAlign::Center);
    let vertices_per_buffer = layout.glyphs.len().saturating_mul(6);
    let texture_pages = layout.texture_pages.len().max(1);
    prewarm_transient_text_scratch(scratch, vertices_per_buffer, texture_pages, vertex_buffers);
}

/// Prepares one frame-inline slot from its complete ASCII glyph domain, with
/// two reusable geometry banks plus the shared transient fallback pools.
pub fn prewarm_prepared_inline_text_slot(
    cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    fonts: &font::FontMap,
    font_name: &'static str,
    glyph_domain: actors::InlineText,
    slot: u8,
    align: actors::TextAlign,
    vertex_buffers: usize,
) {
    prewarm_prepared_inline_text_slot_impl(
        cache,
        scratch,
        fonts,
        font_name,
        glyph_domain,
        slot,
        align,
        vertex_buffers,
        false,
    );
}

/// Prepares a reusable frame-inline slot whose distinct values may use the
/// renderer's bounded textured-geometry cache. This is for slow-changing text
/// with a small value domain: the render thread owns the session-lifetime cache,
/// first use inserts one small geometry, saturation falls back to the bounded
/// frame upload, no eviction runs during gameplay, and backend reset destroys the
/// entries. Backend cache counters, where supported, expose hits, misses, and
/// saturation; worst-case live work is one geometry insertion per changed slot.
pub fn prewarm_cached_prepared_inline_text_slot(
    cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    fonts: &font::FontMap,
    font_name: &'static str,
    glyph_domain: actors::InlineText,
    slot: u8,
    align: actors::TextAlign,
    vertex_buffers: usize,
) {
    prewarm_prepared_inline_text_slot_impl(
        cache,
        scratch,
        fonts,
        font_name,
        glyph_domain,
        slot,
        align,
        vertex_buffers,
        true,
    );
}

#[allow(clippy::too_many_arguments)]
fn prewarm_prepared_inline_text_slot_impl(
    cache: &mut TextLayoutCache,
    scratch: &mut ComposeScratch,
    fonts: &font::FontMap,
    font_name: &'static str,
    glyph_domain: actors::InlineText,
    slot: u8,
    align: actors::TextAlign,
    vertex_buffers: usize,
    cache_geometry: bool,
) {
    let Some(font) = fonts.get(font_name) else {
        return;
    };
    let slot_index = usize::from(slot);
    if cache.frame_inline_slots.len() <= slot_index {
        cache
            .frame_inline_slots
            .resize_with(slot_index + 1, FrameInlineLayoutSlot::new);
    }
    let key = TextLayoutKey {
        font_key: font_chain_key(font, fonts),
        line_spacing: font.line_spacing,
        wrap_width_pixels: -1,
    };
    cache.frame_inline_slots[slot_index].prepare(
        key,
        font,
        fonts,
        glyph_domain,
        align,
        cache_geometry,
    );
    let content = actors::TextContent::frame_inline_slot(glyph_domain, slot);
    let layout = cache.get_or_build(font, fonts, &content, None, None, align);
    let vertices_per_buffer = layout.glyphs.len().saturating_mul(6);
    let texture_pages = layout.texture_pages.len().max(1);
    prewarm_transient_text_scratch(scratch, vertices_per_buffer, texture_pages, vertex_buffers);
}

/// Prepares one bounded decimal glyph slot. The normal double-buffered live path
/// resolves through ten retained glyph records and two reusable mesh banks
/// without allocation, whole-value hashing, font lookup, layout insertion, or
/// per-value GPU caching.
pub fn prewarm_u32_text_slot(
    cache: &mut TextLayoutCache,
    fonts: &font::FontMap,
    font_name: &'static str,
    slot: u8,
    align: actors::TextAlign,
) {
    let Some(font) = fonts.get(font_name) else {
        return;
    };
    let slot_index = usize::from(slot);
    if cache.prepared_u32_slots.len() <= slot_index {
        cache
            .prepared_u32_slots
            .resize_with(slot_index + 1, PreparedU32LayoutSlot::new);
    }
    let key = TextLayoutKey {
        font_key: font_chain_key(font, fonts),
        line_spacing: font.line_spacing,
        wrap_width_pixels: -1,
    };
    let slot = &mut cache.prepared_u32_slots[slot_index];
    slot.prepare(key, font, fonts, align);
}

fn prewarm_transient_text_scratch(
    scratch: &mut ComposeScratch,
    vertices_per_buffer: usize,
    texture_pages: usize,
    vertex_buffers: usize,
) {
    let vertex_buffers = vertex_buffers.saturating_mul(texture_pages);
    if scratch.transient_text_mesh_builders.capacity() < texture_pages {
        scratch
            .transient_text_mesh_builders
            .reserve(texture_pages.saturating_sub(scratch.transient_text_mesh_builders.len()));
    }
    if scratch.z_counts.capacity() < vertex_buffers {
        scratch
            .z_counts
            .reserve(vertex_buffers.saturating_sub(scratch.z_counts.len()));
    }
    if scratch.z_perm.capacity() < vertex_buffers {
        scratch
            .z_perm
            .reserve(vertex_buffers.saturating_sub(scratch.z_perm.len()));
    }
    if scratch.tmesh_instances.capacity() < vertex_buffers {
        scratch
            .tmesh_instances
            .reserve(vertex_buffers.saturating_sub(scratch.tmesh_instances.len()));
    }
    if scratch.tmesh_geometries.capacity() < vertex_buffers {
        scratch
            .tmesh_geometries
            .reserve(vertex_buffers.saturating_sub(scratch.tmesh_geometries.len()));
    }
    if scratch.ops.capacity() < vertex_buffers {
        scratch
            .ops
            .reserve(vertex_buffers.saturating_sub(scratch.ops.len()));
    }
    scratch
        .recycled_text_mesh_vertices
        .reserve(vertex_buffers.saturating_sub(scratch.recycled_text_mesh_vertices.len()));
    while scratch.recycled_text_mesh_vertices.len() < vertex_buffers {
        scratch.recycled_text_mesh_vertices.push(Vec::new());
    }
    for vertices in scratch
        .recycled_text_mesh_vertices
        .iter_mut()
        .take(vertex_buffers)
    {
        if vertices.capacity() < vertices_per_buffer {
            vertices.reserve(vertices_per_buffer);
        }
    }
}

#[inline(always)]
const fn saturating_u32(value: usize) -> u32 {
    if value > u32::MAX as usize {
        u32::MAX
    } else {
        value as u32
    }
}

#[inline(always)]
fn elapsed_us_since(started: Instant) -> u32 {
    started.elapsed().as_micros().min(u128::from(u32::MAX)) as u32
}

#[inline(always)]
fn font_chain_key(font: &font::Font, fonts: &font::FontMap) -> u64 {
    if font.chain_key != 0 {
        return font.chain_key;
    }
    font_chain_key_slow(font, fonts)
}

#[cold]
#[inline(never)]
fn font_chain_key_slow(font: &font::Font, fonts: &font::FontMap) -> u64 {
    let mut hasher = DefaultHasher::new();
    let mut current = Some(font);
    while let Some(font) = current {
        (font as *const font::Font as usize).hash(&mut hasher);
        current = font.fallback_font_name.and_then(|name| fonts.get(name));
    }
    hasher.finish()
}

#[inline(always)]
fn text_layout_mesh_seed(key: TextLayoutKey, text: &str) -> u64 {
    let mut hasher = deadlib_hash::FxHasher::default();
    key.hash(&mut hasher);
    text.hash(&mut hasher);
    let seed = hasher.finish();
    if seed == renderer::INVALID_TMESH_CACHE_KEY {
        1
    } else {
        seed
    }
}

#[inline(always)]
fn text_batch_cache_key(
    layout_seed: u64,
    texture_page: TextPageId,
    stroke: bool,
    align: actors::TextAlign,
) -> u64 {
    let mut hasher = deadlib_hash::FxHasher::default();
    layout_seed.hash(&mut hasher);
    texture_page.hash(&mut hasher);
    stroke.hash(&mut hasher);
    match align {
        actors::TextAlign::Left => 0u8,
        actors::TextAlign::Center => 1u8,
        actors::TextAlign::Right => 2u8,
    }
    .hash(&mut hasher);
    let key = hasher.finish();
    if key == renderer::INVALID_TMESH_CACHE_KEY {
        layout_seed.wrapping_add(1).max(1)
    } else {
        key
    }
}

#[inline(always)]
fn cached_glyph(
    texture_pages: &mut TextPageBuilder,
    glyph: &font::Glyph,
    char_index: usize,
    draw_quad: bool,
) -> CachedGlyph {
    CachedGlyph {
        texture_page: intern_text_page(texture_pages, &glyph.texture_key),
        stroke_page: glyph
            .stroke_texture_key
            .as_ref()
            .map(|stroke_key| intern_text_page(texture_pages, stroke_key)),
        uv_scale: glyph.uv_scale,
        uv_offset: glyph.uv_offset,
        size: glyph.size,
        offset: glyph.offset,
        advance_i32: glyph.advance_i32,
        char_index,
        draw_quad,
    }
}

#[inline(always)]
fn glyph_has_fill_quad(glyph: &CachedGlyph) -> bool {
    glyph.draw_quad && glyph.size[0].abs() >= 1e-6 && glyph.size[1].abs() >= 1e-6
}

#[inline(always)]
fn glyph_mesh_page(glyph: &CachedGlyph, stroke: bool) -> Option<TextPageId> {
    if stroke {
        glyph.stroke_page
    } else {
        glyph_has_fill_quad(glyph).then_some(glyph.texture_page)
    }
}

#[inline(always)]
fn start_x_logical(align: actors::TextAlign, block_w_logical: f32, line_w_logical: f32) -> i32 {
    let align_value = match align {
        actors::TextAlign::Left => 0.0,
        actors::TextAlign::Center => 0.5,
        actors::TextAlign::Right => 1.0,
    };
    let start = (-0.5f32).mul_add(
        block_w_logical,
        align_value * (block_w_logical - line_w_logical),
    );
    lrint_ties_even(start) as i32
}

#[inline(always)]
const fn text_block_height_i(font_height: i32, line_spacing: i32, num_lines: usize) -> i32 {
    if num_lines > 1 {
        font_height + ((num_lines - 1) as i32 * line_spacing)
    } else {
        font_height
    }
}

#[inline(always)]
fn resolve_text_layout_placement(
    layout: &CachedTextLayout,
    scale: [f32; 2],
    fit_width: Option<f32>,
    fit_height: Option<f32>,
    max_width: Option<f32>,
    max_height: Option<f32>,
    max_w_pre_zoom: bool,
    max_h_pre_zoom: bool,
    parent: SmRect,
    align: [f32; 2],
    offset: [f32; 2],
) -> Option<TextLayoutPlacement> {
    let num_lines = layout.lines.len();
    if num_lines == 0 {
        return None;
    }

    let block_w_logical_even = whole_f32(quantize_up_even_i32(layout.max_logical_width_i));
    let block_h_logical_i = text_block_height_i(layout.font_height, layout.line_spacing, num_lines);
    let block_h_logical = whole_f32(if block_h_logical_i > 0 {
        block_h_logical_i
    } else if layout.font_height > 0 {
        layout.font_height
    } else {
        layout.line_spacing
    });

    let [sx, sy] = if fit_width.is_some()
        || fit_height.is_some()
        || max_width.is_some()
        || max_height.is_some()
    {
        limited_text_scale(
            [block_w_logical_even, block_h_logical],
            scale,
            [fit_width, fit_height],
            [max_width, max_height],
            [max_w_pre_zoom, max_h_pre_zoom],
        )
    } else {
        scale
    };
    if sx.abs() < 1e-6 || sy.abs() < 1e-6 {
        return None;
    }

    let size = Vector4::new(block_w_logical_even, block_h_logical, 0.0, 0.0)
        * Vector4::new(sx, sy, 0.0, 0.0);
    let origin =
        Vector4::new(parent.x, parent.y, 0.0, 0.0) + Vector4::new(offset[0], offset[1], 0.0, 0.0);
    let top_left = Vector4::new(align[0], align[1], 0.0, 0.0).mul_add(-size, origin);
    let center = Vector4::splat(0.5).mul_add(size, top_left);

    Some(TextLayoutPlacement {
        sx,
        sy,
        block_center_x: center.x,
        block_center_y: center.y,
    })
}

/// Applies a text actor's fit and maximum sizes to its scale. An unset limit is
/// infinite, which leaves the scale unchanged without a case of its own.
fn limited_text_scale(
    size: [f32; 2],
    scale: [f32; 2],
    fit: [Option<f32>; 2],
    max: [Option<f32>; 2],
    max_pre_zoom: [bool; 2],
) -> [f32; 2] {
    let fit_axis = |limit: Option<f32>, size: f32| {
        if size > 0.0 {
            limit.unwrap_or(f32::INFINITY) / size
        } else if limit.is_some() {
            1.0
        } else {
            f32::INFINITY
        }
    };
    let s_w_fit = fit_axis(fit[0], size[0]);
    let s_h_fit = fit_axis(fit[1], size[1]);
    let fit_s = if s_w_fit.is_infinite() && s_h_fit.is_infinite() {
        1.0
    } else {
        s_w_fit.min(s_h_fit).max(0.0)
    };

    let max_axis = |limit: Option<f32>, size: f32, scale: f32, pre_zoom: bool| {
        let limit = limit.unwrap_or(f32::INFINITY);
        let before_zoom = size * fit_s;
        let size = if pre_zoom {
            before_zoom
        } else {
            before_zoom * scale
        };
        let max_s = if size > limit {
            (limit / size).max(0.0)
        } else {
            1.0
        };
        scale * fit_s * max_s
    };
    [
        max_axis(max[0], size[0], scale[0], max_pre_zoom[0]),
        max_axis(max[1], size[1], scale[1], max_pre_zoom[1]),
    ]
}

#[inline(always)]
fn push_cached_line(
    lines: &mut Vec<CachedLine>,
    max_logical_width_i: &mut i32,
    width_i32: i32,
    glyph_start: usize,
    glyph_end: usize,
) {
    *max_logical_width_i = (*max_logical_width_i).max(width_i32);
    lines.push(CachedLine {
        width_i32,
        glyph_start,
        glyph_len: glyph_end.saturating_sub(glyph_start),
    });
}

#[inline(always)]
const fn attr_end(attr: &actors::TextAttribute) -> usize {
    attr.start.saturating_add(attr.length)
}

/// Reused start-order and active indices for sequential text draws. Each
/// buffer keeps eight indices inline and retains larger working sets for the
/// screen lifetime. Expired losers can remain until the winning attribute
/// expires: they cannot change last-matching-attribute precedence.
#[derive(Default)]
struct TextAttrScratch {
    start_order: SmallVec<[usize; 8]>,
    active: SmallVec<[usize; 8]>,
}

struct TextAttrCursor<'a> {
    attributes: &'a [actors::TextAttribute],
    scratch: &'a mut TextAttrScratch,
    active_max: Option<usize>,
    next_start: usize,
}

impl<'a> TextAttrCursor<'a> {
    fn new(
        attributes: &'a [actors::TextAttribute],
        scratch: &'a mut TextAttrScratch,
    ) -> Option<Self> {
        if attributes.is_empty() {
            return None;
        }
        scratch.start_order.clear();
        scratch.active.clear();
        scratch.active.reserve(attributes.len());
        scratch.start_order.extend(0..attributes.len());
        scratch
            .start_order
            .sort_unstable_by_key(|&index| attributes[index].start);
        Some(Self {
            attributes,
            scratch,
            active_max: None,
            next_start: 0,
        })
    }

    #[inline(always)]
    fn colors_for(&mut self, char_index: usize) -> [[f32; 4]; 4] {
        while self.next_start < self.scratch.start_order.len()
            && self.attributes[self.scratch.start_order[self.next_start]].start <= char_index
        {
            let index = self.scratch.start_order[self.next_start];
            if char_index < attr_end(&self.attributes[index]) {
                self.scratch.active.push(index);
                self.active_max = Some(self.active_max.map_or(index, |max| max.max(index)));
            }
            self.next_start += 1;
        }
        // Glyph indices advance monotonically. Only an expired winner requires
        // a new maximum; discard other expired attributes in the same scan.
        if self
            .active_max
            .is_some_and(|index| attr_end(&self.attributes[index]) <= char_index)
        {
            let mut active_max = None;
            self.scratch.active.retain(|&mut index| {
                if char_index < attr_end(&self.attributes[index]) {
                    active_max = Some(active_max.map_or(index, |max: usize| max.max(index)));
                    true
                } else {
                    false
                }
            });
            self.active_max = active_max;
        }
        self.active_max
            .map(|index| self.attributes[index].colors())
            .unwrap_or([[1.0; 4]; 4])
    }

    #[cfg(test)]
    fn tint_for(&mut self, char_index: usize) -> [f32; 4] {
        self.colors_for(char_index)[0]
    }
}

fn flush_wrapped_word(
    texture_pages: &mut TextPageBuilder,
    lines: &mut Vec<CachedLine>,
    max_logical_width_i: &mut i32,
    line_width: &mut i32,
    line_glyph_start: &mut usize,
    glyphs: &mut Vec<CachedGlyph>,
    line_has_word: &mut bool,
    word_active: &mut bool,
    word_width: &mut i32,
    word_first_char: usize,
    word_space_before: &mut Option<usize>,
    word_glyphs: &mut WordGlyphs,
    wrap_width_pixels: i32,
    space_glyph: Option<&font::Glyph>,
    space_width: i32,
    draws_space: bool,
) {
    if !*word_active {
        return;
    }

    if !*line_has_word {
        *line_width = *word_width;
        glyphs.extend(word_glyphs.drain(..));
        *line_has_word = true;
    } else if line_width.saturating_add(space_width + *word_width) <= wrap_width_pixels {
        *line_width += space_width + *word_width;
        if let Some(glyph) = space_glyph {
            glyphs.push(cached_glyph(
                texture_pages,
                glyph,
                word_space_before.unwrap_or(word_first_char.saturating_sub(1)),
                draws_space,
            ));
        }
        glyphs.extend(word_glyphs.drain(..));
    } else {
        push_cached_line(
            lines,
            max_logical_width_i,
            *line_width,
            *line_glyph_start,
            glyphs.len(),
        );
        *line_glyph_start = glyphs.len();
        *line_width = *word_width;
        glyphs.extend(word_glyphs.drain(..));
        *line_has_word = true;
    }

    *word_active = false;
    *word_width = 0;
    *word_space_before = None;
}

const VERTICES_PER_QUAD: usize = 6;

struct TextMeshBatchBuilder {
    texture_page: TextPageId,
    vertices: Vec<renderer::TexturedMeshVertex>,
}

#[inline(always)]
fn take_recycled_text_mesh_vertices(
    recycled_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
) -> Vec<renderer::TexturedMeshVertex> {
    recycled_vertices.pop().unwrap_or_default()
}

#[inline(always)]
fn text_mesh_batch_builder<'a>(
    builders: &'a mut Vec<TextMeshBatchBuilder>,
    recycled_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
    texture_page: TextPageId,
    glyphs: &[CachedGlyph],
    stroke: bool,
) -> &'a mut TextMeshBatchBuilder {
    if let Some(index) = builders
        .iter()
        .position(|builder| builder.texture_page == texture_page)
    {
        return &mut builders[index];
    }
    let mut vertices = take_recycled_text_mesh_vertices(recycled_vertices);
    if vertices.capacity() < glyphs.len() * VERTICES_PER_QUAD {
        // Go straight to the capacity that doubling would end at. Buffers rotate
        // between texts, so exact sizes would keep growing them bit by bit.
        let quads = glyphs
            .iter()
            .filter(|glyph| glyph_mesh_page(glyph, stroke) == Some(texture_page))
            .count();
        vertices.reserve(quads.next_power_of_two() * VERTICES_PER_QUAD);
    }
    builders.push(TextMeshBatchBuilder {
        texture_page,
        vertices,
    });
    builders
        .last_mut()
        .expect("text batch builder inserted for texture page")
}

#[inline(always)]
fn text_mesh_quad(
    quad_x: f32,
    quad_y: f32,
    size: [f32; 2],
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
) -> [renderer::TexturedMeshVertex; VERTICES_PER_QUAD] {
    let x0 = quad_x;
    let y0 = quad_y;
    let x1 = quad_x + size[0];
    let y1 = quad_y + size[1];
    let u0 = uv_offset[0];
    let v0 = uv_offset[1];
    let u1 = uv_offset[0] + uv_scale[0];
    let v1 = uv_offset[1] + uv_scale[1];
    let tex_matrix_scale = [1.0, 1.0];
    let color = [1.0; 4];

    let top_left = renderer::TexturedMeshVertex {
        normal: [0.0; 4],
        pos: [x0, y0, 0.0],
        uv: [u0, v0],
        tex_matrix_scale,
        color,
    };
    let bottom_left = renderer::TexturedMeshVertex {
        normal: [0.0; 4],
        pos: [x0, y1, 0.0],
        uv: [u0, v1],
        tex_matrix_scale,
        color,
    };
    let bottom_right = renderer::TexturedMeshVertex {
        normal: [0.0; 4],
        pos: [x1, y1, 0.0],
        uv: [u1, v1],
        tex_matrix_scale,
        color,
    };
    let top_right = renderer::TexturedMeshVertex {
        normal: [0.0; 4],
        pos: [x1, y0, 0.0],
        uv: [u1, v0],
        tex_matrix_scale,
        color,
    };
    [
        top_left,
        bottom_left,
        bottom_right,
        top_left,
        bottom_right,
        top_right,
    ]
}

fn build_text_mesh_batches_for_align(
    layout_seed: u64,
    font_height: i32,
    line_spacing: i32,
    max_logical_width_i: i32,
    lines: &[CachedLine],
    glyphs: &[CachedGlyph],
    align: actors::TextAlign,
    stroke: bool,
) -> Vec<CachedTextMeshBatch> {
    // Pages in the order in which they first appear. Counting their quads first
    // lets each batch allocate its shared vertices once, at their final size.
    let mut pages = SmallVec::<[(TextPageId, usize); 4]>::new();
    for line in lines {
        for glyph in &glyphs[line.glyph_start..line.glyph_start.saturating_add(line.glyph_len)] {
            let Some(texture_page) = glyph_mesh_page(glyph, stroke) else {
                continue;
            };
            match pages.iter_mut().find(|(page, _)| *page == texture_page) {
                Some((_, quads)) => *quads += 1,
                None => pages.push((texture_page, 1)),
            }
        }
    }

    let mut batches = Vec::with_capacity(pages.len());
    for &(texture_page, quads) in pages.iter() {
        let mut vertices: Arc<[_]> = std::iter::repeat_n(
            renderer::TexturedMeshVertex::default(),
            quads * VERTICES_PER_QUAD,
        )
        .collect();
        let mut unwritten = Arc::get_mut(&mut vertices)
            .expect("new batch vertices are uniquely owned")
            .as_chunks_mut()
            .0
            .iter_mut();
        visit_text_mesh_quads(
            font_height,
            line_spacing,
            max_logical_width_i,
            lines,
            glyphs,
            align,
            stroke,
            |page, quad_x, quad_y, size, uv_scale, uv_offset| {
                if page == texture_page
                    && let Some(quad) = unwritten.next()
                {
                    *quad = text_mesh_quad(quad_x, quad_y, size, uv_scale, uv_offset);
                }
            },
        );
        batches.push(CachedTextMeshBatch {
            texture_page,
            geom_cache_key: text_batch_cache_key(layout_seed, texture_page, stroke, align),
            vertices,
        });
    }
    batches
}

#[allow(clippy::too_many_arguments)]
fn visit_text_mesh_quads(
    font_height: i32,
    line_spacing: i32,
    max_logical_width_i: i32,
    lines: &[CachedLine],
    glyphs: &[CachedGlyph],
    align: actors::TextAlign,
    stroke: bool,
    mut visit: impl FnMut(TextPageId, f32, f32, [f32; 2], [f32; 2], [f32; 2]),
) {
    if lines.is_empty() || glyphs.is_empty() {
        return;
    }
    let block_w_logical_even = quantize_up_even_i32(max_logical_width_i) as f32;
    let block_h_logical_i = if lines.len() > 1 {
        font_height + ((lines.len() - 1) as i32 * line_spacing)
    } else {
        font_height
    };
    let mut pen_y_logical = lrint_ties_even(-(block_h_logical_i as f32) * 0.5) as i32;
    let line_padding = line_spacing - font_height;
    for line in lines {
        pen_y_logical += font_height;
        let baseline_local_logical = pen_y_logical as f32;
        let mut pen_x_logical = start_x_logical(align, block_w_logical_even, line.width_i32 as f32);
        let line_glyphs =
            &glyphs[line.glyph_start..line.glyph_start.saturating_add(line.glyph_len)];
        for glyph in line_glyphs {
            if let Some(texture_page) = glyph_mesh_page(glyph, stroke) {
                visit(
                    texture_page,
                    pen_x_logical as f32 + glyph.offset[0],
                    baseline_local_logical + glyph.offset[1],
                    glyph.size,
                    glyph.uv_scale,
                    glyph.uv_offset,
                );
            }
            pen_x_logical += glyph.advance_i32;
        }
        pen_y_logical += line_padding;
    }
}

#[allow(clippy::too_many_arguments)]
fn rebuild_prepared_text_mesh_batches(
    batches: &mut [PreparedTextMeshBatch],
    used_len: &mut usize,
    font_height: i32,
    line_spacing: i32,
    max_logical_width_i: i32,
    lines: &[CachedLine],
    glyphs: &[CachedGlyph],
    align: actors::TextAlign,
    stroke: bool,
) {
    *used_len = 0;
    // Prewarming includes every page this pass can use. Without any pages,
    // walking the glyphs cannot emit geometry (e.g. a font without strokes).
    if batches.is_empty() {
        return;
    }
    visit_text_mesh_quads(
        font_height,
        line_spacing,
        max_logical_width_i,
        lines,
        glyphs,
        align,
        stroke,
        |texture_page, quad_x, quad_y, size, uv_scale, uv_offset| {
            let (batch_index, first_quad) = match batches[..*used_len]
                .iter()
                .position(|batch| batch.texture_page == texture_page)
            {
                Some(index) => (index, false),
                None => {
                    let index = batches[*used_len..]
                        .iter()
                        .position(|batch| batch.texture_page == texture_page)
                        .map(|index| index + *used_len)
                        .expect("prepared digit page belongs to its prewarmed bank");
                    batches.swap(*used_len, index);
                    let inserted = *used_len;
                    *used_len += 1;
                    (inserted, true)
                }
            };
            let vertices = Arc::get_mut(&mut batches[batch_index].vertices)
                .expect("prepared text bank must remain uniquely owned");
            // Only the used prefix is submitted. Clear each page when
            // activated, leaving unused prewarmed buffers untouched.
            if first_quad {
                vertices.clear();
            }
            vertices.extend_from_slice(&text_mesh_quad(quad_x, quad_y, size, uv_scale, uv_offset));
        },
    );
}

#[inline(always)]
fn push_transient_text_mesh_quad(
    builders: &mut Vec<TextMeshBatchBuilder>,
    recycled_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
    texture_page: TextPageId,
    quad_x: f32,
    quad_y: f32,
    size: [f32; 2],
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    corner_colors: [[f32; 4]; 4],
    jitter_offset: Option<[f32; 2]>,
    distortion: f32,
    char_index: usize,
    glyphs: &[CachedGlyph],
    stroke: bool,
) {
    const CORNERS: [usize; 6] = [0, 2, 3, 0, 3, 1];
    let out =
        &mut text_mesh_batch_builder(builders, recycled_vertices, texture_page, glyphs, stroke)
            .vertices;
    let x0 = quad_x;
    let y0 = quad_y;
    let x1 = quad_x + size[0];
    let y1 = quad_y + size[1];
    let u0 = uv_offset[0];
    let v0 = uv_offset[1];
    let u1 = uv_offset[0] + uv_scale[0];
    let v1 = uv_offset[1] + uv_scale[1];
    let mut positions = [[x0, y0, 0.0], [x1, y0, 0.0], [x0, y1, 0.0], [x1, y1, 0.0]];
    let uvs = [[u0, v0], [u1, v0], [u0, v1], [u1, v1]];
    // The two triangles share corners 0 and 3. Deform each corner only once.
    if distortion.abs() > 1e-6 {
        for (corner, pos) in positions.iter_mut().enumerate() {
            let [dx, dy] = text_distortion_offset(distortion, char_index, corner, size[0], size[1]);
            pos[0] += dx;
            pos[1] += dy;
        }
    }
    if let Some([dx, dy]) = jitter_offset {
        for pos in &mut positions {
            pos[0] += dx;
            pos[1] += dy;
        }
    }
    let corners: [_; 4] = std::array::from_fn(|corner| renderer::TexturedMeshVertex {
        normal: [0.0; 4],
        pos: positions[corner],
        uv: uvs[corner],
        tex_matrix_scale: [1.0, 1.0],
        color: corner_colors[corner],
    });
    out.extend(CORNERS.iter().map(|&corner| corners[corner]));
}

/// BitmapText applies horizontal crop to whole glyphs rather than to a
/// rectangle: the left and right fractions select a run of the laid-out
/// glyphs, counted across lines. `None` draws every glyph.
fn text_glyph_crop_range(crop: [f32; 2], glyphs: usize) -> Option<std::ops::Range<usize>> {
    let [left, right] = crop;
    if left == 0.0 && right == 0.0 {
        return None;
    }
    if left + right >= 1.0 {
        return Some(0..0);
    }
    let count = glyphs as f32;
    let index = |value: f32| (lrint_ties_even(value).max(0.0) as usize).min(glyphs);
    let start = index(left * count);
    let end = index(count - right * count);
    Some(start..end.max(start))
}

#[cfg(test)]
fma_leaf! {
    fn build_transient_text_mesh_builders = transient_text_mesh_core(
        layout: &CachedTextLayout,
        visible_glyphs: usize,
        text_align: actors::TextAlign,
        attributes: &[actors::TextAttribute],
        jitter_seed: Option<u32>,
        distortion: f32,
        stroke: bool,
        glyph_range: Option<&std::ops::Range<usize>>,
        builders: &mut Vec<TextMeshBatchBuilder>,
        recycled_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
        attr_scratch: &mut TextAttrScratch,
    )
}

#[inline(always)]
fn transient_text_mesh_core(
    layout: &CachedTextLayout,
    visible_glyphs: usize,
    text_align: actors::TextAlign,
    attributes: &[actors::TextAttribute],
    jitter_seed: Option<u32>,
    distortion: f32,
    stroke: bool,
    glyph_range: Option<&std::ops::Range<usize>>,
    builders: &mut Vec<TextMeshBatchBuilder>,
    recycled_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
    attr_scratch: &mut TextAttrScratch,
) {
    builders.clear();
    if layout.lines.is_empty() || layout.glyphs.is_empty() {
        return;
    }

    let block_w_logical_even = quantize_up_even_i32(layout.max_logical_width_i) as f32;
    let block_h_logical_i = if layout.lines.len() > 1 {
        layout.font_height + ((layout.lines.len() - 1) as i32 * layout.line_spacing)
    } else {
        layout.font_height
    };
    let mut pen_y_logical = lrint_ties_even(-(block_h_logical_i as f32) * 0.5) as i32;
    let line_padding = layout.line_spacing - layout.font_height;
    let drawn_end = glyph_range.map_or(visible_glyphs, |range| range.end.min(visible_glyphs));
    let drawn_glyphs = &layout.glyphs[..drawn_end.min(layout.glyphs.len())];
    let drawn_glyphs =
        &drawn_glyphs[glyph_range.map_or(0, |range| range.start.min(drawn_glyphs.len()))..];
    let mut attr_cursor = (!stroke)
        .then(|| TextAttrCursor::new(attributes, attr_scratch))
        .flatten();

    for line in &layout.lines {
        if line.glyph_start >= visible_glyphs {
            break;
        }
        pen_y_logical += layout.font_height;
        let baseline_local_logical = whole_f32(pen_y_logical);
        let mut pen_x_logical =
            start_x_logical(text_align, block_w_logical_even, line.width_i32 as f32);
        let glyph_end = (line.glyph_start + line.glyph_len).min(visible_glyphs);
        let line_glyphs = &layout.glyphs[line.glyph_start..glyph_end];
        for (index, glyph) in line_glyphs.iter().enumerate() {
            let cropped =
                glyph_range.is_some_and(|range| !range.contains(&(line.glyph_start + index)));
            let texture_page = if cropped {
                None
            } else {
                glyph_mesh_page(glyph, stroke)
            };
            let Some(texture_page) = texture_page else {
                pen_x_logical += glyph.advance_i32;
                continue;
            };
            let colors = attr_cursor
                .as_mut()
                .map_or([[1.0; 4]; 4], |cursor| cursor.colors_for(glyph.char_index));
            push_transient_text_mesh_quad(
                builders,
                recycled_vertices,
                texture_page,
                whole_f32(pen_x_logical) + glyph.offset[0],
                baseline_local_logical + glyph.offset[1],
                glyph.size,
                glyph.uv_scale,
                glyph.uv_offset,
                colors,
                jitter_seed.map(|seed| text_jitter_offset(seed, glyph.char_index)),
                distortion,
                glyph.char_index,
                drawn_glyphs,
                stroke,
            );
            pen_x_logical += glyph.advance_i32;
        }
        pen_y_logical += line_padding;
    }
}

#[inline(always)]
const fn text_jitter_offset(seed: u32, char_index: usize) -> [f32; 2] {
    let mut value = seed.wrapping_mul(0x9e37_79b9);
    value ^= (char_index as u32).wrapping_mul(0x85eb_ca6b);
    value ^= value >> 16;
    value = value.wrapping_mul(0x7feb_352d);
    value ^= value >> 15;
    [(value & 1) as f32, ((value >> 1) % 3) as f32]
}

#[inline(always)]
fn text_distortion_offset(
    amount: f32,
    char_index: usize,
    corner: usize,
    width: f32,
    height: f32,
) -> [f32; 2] {
    let mut value = 0xa24b_aed4_u32;
    value ^= (char_index as u32).wrapping_mul(0x9e37_79b9);
    value ^= (corner as u32).wrapping_mul(0x85eb_ca6b);
    value ^= value >> 16;
    value = value.wrapping_mul(0x7feb_352d);
    value ^= value >> 15;
    let x = ((value % 9) as f32 / 8.0 - 0.5) * amount * width;
    value = value.rotate_left(13).wrapping_mul(0x846c_a68b);
    let y = ((value % 9) as f32 / 8.0 - 0.5) * amount * height;
    [x, y]
}

fn build_cached_text_layout(
    font: &font::Font,
    fonts: &font::FontMap,
    text: &str,
    line_spacing: i32,
    wrap_width_pixels: i32,
    layout_seed: u64,
) -> CachedTextLayout {
    build_cached_text_layout_reusing(
        font,
        fonts,
        text,
        line_spacing,
        wrap_width_pixels,
        layout_seed,
        CachedTextLayout::empty(),
    )
}

/// Logical width and height of a wrapped bitmap text block at unit zoom.
pub fn measure_wrapped_text(
    font: &font::Font,
    fonts: &font::FontMap,
    text: &str,
    wrap_width_pixels: i32,
) -> [i32; 2] {
    let layout = build_cached_text_layout(
        font,
        fonts,
        text,
        font.line_spacing,
        wrap_width_pixels,
        0,
    );
    [
        quantize_up_even_i32(layout.max_logical_width_i),
        text_block_height_i(layout.font_height, layout.line_spacing, layout.lines.len()),
    ]
}

fn rebuild_cached_text_layout(
    layout: &mut CachedTextLayout,
    font: &font::Font,
    fonts: &font::FontMap,
    text: &str,
    line_spacing: i32,
    wrap_width_pixels: i32,
    layout_seed: u64,
) {
    let reusable = std::mem::replace(layout, CachedTextLayout::empty());
    *layout = build_cached_text_layout_reusing(
        font,
        fonts,
        text,
        line_spacing,
        wrap_width_pixels,
        layout_seed,
        reusable,
    );
}

fn build_cached_text_layout_reusing(
    font: &font::Font,
    fonts: &font::FontMap,
    text: &str,
    line_spacing: i32,
    wrap_width_pixels: i32,
    layout_seed: u64,
    reusable: CachedTextLayout,
) -> CachedTextLayout {
    let draws_space = font.glyph_map.contains_key(&' ');
    let space_glyph = font::find_glyph(font, ' ', fonts);
    let space_width = space_glyph.map_or(0, |glyph| glyph.advance_i32);
    let mut max_logical_width_i = 0i32;
    let line_count = text
        .as_bytes()
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        .saturating_add(1);
    let mut lines = reusable.lines;
    lines.clear();
    if lines.capacity() < line_count {
        lines.reserve(line_count);
    }
    let mut glyphs = reusable.glyphs;
    glyphs.clear();
    if glyphs.capacity() < text.len() {
        glyphs.reserve(text.len());
    }
    let mut texture_pages = reusable.texture_pages;
    texture_pages.clear();
    let mut start_char = 0usize;

    for src in text.split('\n') {
        let mut char_index = start_char;
        if wrap_width_pixels < 0 {
            let mut width_i32 = 0i32;
            let line_glyph_start = glyphs.len();
            for ch in src.chars() {
                if let Some(glyph) = font::find_glyph(font, ch, fonts) {
                    width_i32 += glyph.advance_i32;
                    glyphs.push(cached_glyph(
                        &mut texture_pages,
                        glyph,
                        char_index,
                        ch != ' ' || draws_space,
                    ));
                }
                char_index += 1;
            }
            push_cached_line(
                &mut lines,
                &mut max_logical_width_i,
                width_i32,
                line_glyph_start,
                glyphs.len(),
            );
            start_char = char_index.saturating_add(1);
            continue;
        }

        let mut line_width = 0i32;
        let mut line_glyph_start = glyphs.len();
        let mut line_has_word = false;
        let mut pending_space = None;
        let mut word_active = false;
        let mut word_width = 0i32;
        let mut word_first_char = start_char;
        let mut word_space_before = None;
        let mut word_glyphs = WordGlyphs::new();

        for ch in src.chars() {
            if ch == ' ' {
                flush_wrapped_word(
                    &mut texture_pages,
                    &mut lines,
                    &mut max_logical_width_i,
                    &mut line_width,
                    &mut line_glyph_start,
                    &mut glyphs,
                    &mut line_has_word,
                    &mut word_active,
                    &mut word_width,
                    word_first_char,
                    &mut word_space_before,
                    &mut word_glyphs,
                    wrap_width_pixels,
                    space_glyph,
                    space_width,
                    draws_space,
                );
                pending_space.get_or_insert(char_index);
            } else {
                if !word_active {
                    word_active = true;
                    word_first_char = char_index;
                    word_space_before = pending_space.take();
                }
                if let Some(glyph) = font::find_glyph(font, ch, fonts) {
                    word_width += glyph.advance_i32;
                    word_glyphs.push(cached_glyph(&mut texture_pages, glyph, char_index, true));
                }
            }
            char_index += 1;
        }

        flush_wrapped_word(
            &mut texture_pages,
            &mut lines,
            &mut max_logical_width_i,
            &mut line_width,
            &mut line_glyph_start,
            &mut glyphs,
            &mut line_has_word,
            &mut word_active,
            &mut word_width,
            word_first_char,
            &mut word_space_before,
            &mut word_glyphs,
            wrap_width_pixels,
            space_glyph,
            space_width,
            draws_space,
        );

        if line_has_word {
            push_cached_line(
                &mut lines,
                &mut max_logical_width_i,
                line_width,
                line_glyph_start,
                glyphs.len(),
            );
        } else {
            push_cached_line(
                &mut lines,
                &mut max_logical_width_i,
                0,
                glyphs.len(),
                glyphs.len(),
            );
        }
        start_char = char_index.saturating_add(1);
    }

    CachedTextLayout {
        layout_seed,
        font_height: font.height,
        line_spacing,
        max_logical_width_i,
        texture_pages,
        lines,
        glyphs,
        fill_batches: CachedTextMeshVariants::default(),
        stroke_batches: CachedTextMeshVariants::default(),
    }
}

#[cfg(test)]
fn wrap_text_lines_by_words<F>(
    text: &str,
    wrap_width_pixels: i32,
    space_width: i32,
    mut word_width: F,
) -> Vec<Box<str>>
where
    F: FnMut(&str) -> i32,
{
    let mut out = Vec::new();
    for src in text.split('\n') {
        if wrap_width_pixels < 0 {
            out.push(src.into());
            continue;
        }
        let mut words = src.split(' ').filter(|word| !word.is_empty());
        let Some(first) = words.next() else {
            out.push("".into());
            continue;
        };
        let mut line = String::from(first);
        let mut line_width = word_width(first);
        for word in words {
            let width_to_add = space_width + word_width(word);
            if line_width + width_to_add <= wrap_width_pixels {
                line.push(' ');
                line.push_str(word);
                line_width += width_to_add;
            } else {
                out.push(line.into_boxed_str());
                line = word.to_owned();
                line_width = word_width(word);
            }
        }
        out.push(line.into_boxed_str());
    }
    out
}

/* ======================= ACTOR -> OBJECT CONVERSION ======================= */

#[derive(Clone, Copy)]
struct SmRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[inline(always)]
fn retained_frame_key(
    frame_id: u64,
    parent: SmRect,
    metrics: &Metrics,
    base_z: i16,
    style: ComposeStyle,
) -> RetainedFrameKey {
    RetainedFrameKey {
        frame_id,
        parent: [
            parent.x.to_bits(),
            parent.y.to_bits(),
            parent.w.to_bits(),
            parent.h.to_bits(),
        ],
        metrics: [
            metrics.left.to_bits(),
            metrics.right.to_bits(),
            metrics.top.to_bits(),
            metrics.bottom.to_bits(),
        ],
        tint: style.tint.map(f32::to_bits),
        base_z,
        blend: match style.blend {
            None => 0,
            Some(BlendMode::Alpha) => 1,
            Some(BlendMode::Add) => 2,
            Some(BlendMode::Multiply) => 3,
            Some(BlendMode::Subtract) => 4,
            Some(BlendMode::NoEffect) => 5,
        },
    }
}

/// Copies the output composed since `start`, the earlier lengths of the draw and
/// sprite lists, into `cached`, whose buffers are reused. What the `moving`
/// children composed is left out. Returns `None` when the output cannot be
/// retained.
fn capture_retained_frame(
    cached: &mut CachedRetainedFrame,
    objects: &FrameBuilder,
    sprite_instances: &[renderer::SpriteInstanceRaw],
    actor_meshes: Option<&[Arc<[renderer::TexturedMeshVertex]>]>,
    start: [usize; 2],
    moving: &[MovingOutput],
) -> Option<()> {
    cached.items.clear();
    cached
        .items
        .reserve(objects.items.len().checked_sub(start[0])?);
    cached.meshes.clear();
    if let Some(payloads) = cached.textured_meshes.as_mut().and_then(Arc::get_mut) {
        payloads.clear();
    } else {
        // An unfinished frame may still draw from the old ones.
        cached.textured_meshes = None;
    }
    cached.has_encoded_vertex_colors = false;
    cached.sprite_instances.clear();
    cached.gaps.clear();
    let mut own_used = 0;
    let mut from = start;
    for output in moving {
        capture_retained_range(
            cached,
            objects,
            sprite_instances,
            actor_meshes,
            from,
            output.start,
            &mut own_used,
        )?;
        cached.gaps.push(RetainedFrameGap {
            child: output.child,
            items: saturating_u32(cached.items.len()),
            sprites: saturating_u32(cached.sprite_instances.len()),
        });
        from = output.end;
    }
    let end = [objects.items.len(), sprite_instances.len()];
    capture_retained_range(
        cached,
        objects,
        sprite_instances,
        actor_meshes,
        from,
        end,
        &mut own_used,
    )
}

/// Copies the draws and sprites between two pairs of list lengths.
fn capture_retained_range(
    cached: &mut CachedRetainedFrame,
    objects: &FrameBuilder,
    sprite_instances: &[renderer::SpriteInstanceRaw],
    actor_meshes: Option<&[Arc<[renderer::TexturedMeshVertex]>]>,
    [object_start, sprite_start]: [usize; 2],
    [object_end, sprite_end]: [usize; 2],
    own_used: &mut usize,
) -> Option<()> {
    let items = objects.items.get(object_start..object_end)?;
    let sprites = sprite_instances.get(sprite_start..sprite_end)?;
    let CachedRetainedFrame {
        items: cached_items,
        meshes: cached_meshes,
        textured_meshes,
        has_encoded_vertex_colors,
        sprite_instances: cached_sprites,
        vertices: own_vertices,
        ..
    } = cached;
    // Copy the compact headers and typed payloads directly. Capturing never
    // edits geometry, so it needs no detached EditableDraw representation.
    for &source in items {
        let mut item = source;
        item.payload_index = match source.kind {
            DrawKind::Sprite => {
                let index = (source.payload_index as usize).checked_sub(sprite_start)?;
                if index >= sprites.len() {
                    return None;
                }
                saturating_u32(cached_sprites.len() + index)
            }
            DrawKind::Mesh => {
                let payload = objects
                    .meshes
                    .get(source.payload_index as usize)?
                    .as_ref()?;
                let index = saturating_u32(cached_meshes.len());
                cached_meshes.push(payload.clone());
                index
            }
            DrawKind::TexturedMesh => {
                let payload = objects.textured_mesh(source.payload_index);
                let resolved_vertices = objects.resolved_vertices(&payload.vertices);
                let vertices = match resolved_vertices {
                    PayloadVertices::Shared(vertices) => {
                        PayloadVertices::Shared(Arc::clone(vertices))
                    }
                    // Prepared text rotates its buffers and a transient buffer
                    // returns to the pool, so neither may be held here. The copy
                    // gets the same capacity, so longer text needs no growth.
                    PayloadVertices::Transient(source) => {
                        PayloadVertices::from_render(retained_vertex_copy(own_vertices, own_used, source))
                    }
                    PayloadVertices::Reusable(source) => {
                        PayloadVertices::from_render(retained_vertex_copy(own_vertices, own_used, source))
                    }
                    PayloadVertices::Arena { id, .. } => {
                        let shared = actor_meshes?.get(id.0 as usize)?;
                        PayloadVertices::Shared(Arc::clone(shared))
                    }
                    PayloadVertices::SameAs { .. } | PayloadVertices::Emitted { .. } => {
                        return None;
                    }
                };
                let payloads = Arc::get_mut(textured_meshes.get_or_insert_default())?;
                let index = saturating_u32(payloads.len());
                payloads.push(TexturedMeshPayload {
                    vertices,
                    ..*payload
                });
                index
            }
        };
        item.order = 0;
        *has_encoded_vertex_colors |=
            item.vertex_color_encoding != actors::VertexColorEncoding::Float;
        cached_items.push(item);
    }
    cached_sprites.extend_from_slice(sprites);
    Some(())
}

/// Copies `source` into the next of the entry's own buffers. A buffer that an
/// unfinished frame still draws from is left to that frame.
fn retained_vertex_copy(
    buffers: &mut Vec<Arc<Vec<renderer::TexturedMeshVertex>>>,
    used: &mut usize,
    source: &Vec<renderer::TexturedMeshVertex>,
) -> renderer::TexturedMeshVertices {
    let index = *used;
    *used += 1;
    if index == buffers.len() {
        buffers.push(Arc::default());
    } else if Arc::get_mut(&mut buffers[index]).is_none() {
        buffers[index] = Arc::default();
    }
    let buffer = Arc::get_mut(&mut buffers[index]).expect("the buffer was just made unique");
    buffer.clear();
    buffer.reserve(source.capacity());
    buffer.extend_from_slice(source);
    renderer::TexturedMeshVertices::Reusable(Arc::clone(&buffers[index]))
}

#[inline(always)]
fn append_retained_frame_core(
    cached: &CachedRetainedFrame,
    camera: u8,
    order_counter: &mut u32,
    out: &mut FrameBuilder,
    sprite_instances: &mut Vec<renderer::SpriteInstanceRaw>,
) {
    let sprite_start = saturating_u32(sprite_instances.len());
    sprite_instances.extend_from_slice(&cached.sprite_instances);
    let [mesh_start, textured_mesh_start] = out.append_retained_meshes(cached);
    out.append_retained_items(
        &cached.items,
        [sprite_start, mesh_start, textured_mesh_start],
        camera,
        order_counter,
    );
}

/// Appends kept output and composes the moving children in between.
#[inline(always)]
fn append_retained_frame_around_moving_core<T: TextureContext + ?Sized, const FMA: bool>(
    pass: &mut ComposePass<'_, T>,
    cached: &CachedRetainedFrame,
    children: &[actors::Actor],
    place: &ActorPlace<'_>,
) {
    let [mesh_start, textured_mesh_start] = pass.out.append_retained_meshes(cached);
    let append = |pass: &mut ComposePass<'_, T>, from: [usize; 2], to: [usize; 2]| {
        let sprite_shift =
            saturating_u32(pass.sprite_instances.len()).wrapping_sub(saturating_u32(from[1]));
        pass.sprite_instances
            .extend_from_slice(&cached.sprite_instances[from[1]..to[1]]);
        pass.out.append_retained_items(
            &cached.items[from[0]..to[0]],
            [sprite_shift, mesh_start, textured_mesh_start],
            place.camera,
            pass.order_counter,
        );
    };
    let mut from = [0; 2];
    for gap in &cached.gaps {
        let to = [gap.items as usize, gap.sprites as usize];
        append(pass, from, to);
        build_actor_pass::<T, FMA>(pass, &children[gap.child as usize], place);
        from = to;
    }
    let end = [cached.items.len(), cached.sprite_instances.len()];
    append(pass, from, end);
}

#[inline(always)]
#[allow(
    unsafe_code,
    reason = "FMA dispatch is hoisted once per composition pass"
)]
fn append_retained_frame_around_moving_pass<T: TextureContext + ?Sized, const FMA: bool>(
    pass: &mut ComposePass<'_, T>,
    cached: &CachedRetainedFrame,
    children: &[actors::Actor],
    place: &ActorPlace<'_>,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if FMA {
        #[inline(never)]
        #[target_feature(enable = "fma")]
        #[allow(unsafe_code, reason = "caller entered the pass after runtime FMA detection")]
        unsafe fn fused<T: TextureContext + ?Sized>(
            pass: &mut ComposePass<'_, T>,
            cached: &CachedRetainedFrame,
            children: &[actors::Actor],
            place: &ActorPlace<'_>,
        ) {
            append_retained_frame_around_moving_core::<T, true>(pass, cached, children, place);
        }
        // SAFETY: `FMA` is true only inside the FMA pass after runtime detection.
        return unsafe { fused(pass, cached, children, place) };
    }
    #[inline(never)]
    fn portable<T: TextureContext + ?Sized>(
        pass: &mut ComposePass<'_, T>,
        cached: &CachedRetainedFrame,
        children: &[actors::Actor],
        place: &ActorPlace<'_>,
    ) {
        append_retained_frame_around_moving_core::<T, false>(pass, cached, children, place);
    }
    portable(pass, cached, children, place);
}

#[inline(always)]
fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    (b - a).mul_add(t, a)
}

/// Bounds a sprite's or text's color and scale once its effect, if any, applied.
#[inline(always)]
fn clamp_effect_output(tint: &mut [f32; 4], scale: &mut [f32; 2]) {
    *tint = tint.map(|channel| channel.clamp(0.0, 1.0));
    *scale = scale.map(|axis| axis.max(0.0));
}

#[inline(never)]
#[allow(
    unsafe_code,
    reason = "runtime FMA detection guards the specialized call"
)]
fn apply_effect_to_sprite(
    effect: &anim::EffectState,
    elapsed: f32,
    tint: &mut [f32; 4],
    scale: &mut [f32; 2],
    rot_deg: &mut [f32; 3],
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: runtime detection checks CPU and OS support for FMA.
        return unsafe { apply_effect_to_sprite_fma(effect, elapsed, tint, scale, rot_deg) };
    }
    apply_effect_to_sprite_portable(effect, elapsed, tint, scale, rot_deg);
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "fma")]
#[allow(unsafe_code, reason = "entered only after runtime FMA detection")]
unsafe fn apply_effect_to_sprite_fma(
    effect: &anim::EffectState,
    elapsed: f32,
    tint: &mut [f32; 4],
    scale: &mut [f32; 2],
    rot_deg: &mut [f32; 3],
) {
    apply_effect_to_sprite_portable(effect, elapsed, tint, scale, rot_deg);
}

#[inline(always)]
fn apply_effect_to_sprite_portable(
    effect: &anim::EffectState,
    elapsed: f32,
    tint: &mut [f32; 4],
    scale: &mut [f32; 2],
    rot_deg: &mut [f32; 3],
) {
    // We currently don't have song beat/time split plumbed here, so use elapsed for both.
    let beat = elapsed;
    if matches!(effect.mode, anim::EffectMode::Spin) {
        // ITGmania spin uses effect delta from clock and does not use effectoffset.
        let units = anim::effect_clock_units(*effect, elapsed, beat);
        rot_deg[0] = effect.magnitude[0]
            .mul_add(units, rot_deg[0])
            .rem_euclid(360.0);
        rot_deg[1] = effect.magnitude[1]
            .mul_add(units, rot_deg[1])
            .rem_euclid(360.0);
        rot_deg[2] = effect.magnitude[2]
            .mul_add(units, rot_deg[2])
            .rem_euclid(360.0);
    }

    if matches!(
        effect.mode,
        anim::EffectMode::DiffuseBlink
            | anim::EffectMode::DiffuseRamp
            | anim::EffectMode::DiffuseShift
            | anim::EffectMode::Pulse
    ) && let Some(percent) = anim::effect_mix(*effect, elapsed, beat)
    {
        match effect.mode {
            anim::EffectMode::DiffuseBlink => {
                let alpha = tint[3];
                *tint = if percent > 0.5 {
                    effect.color1
                } else {
                    effect.color2
                };
                tint[3] *= alpha;
            }
            anim::EffectMode::DiffuseRamp => {
                for (i, out) in tint.iter_mut().enumerate() {
                    let c = lerp_f32(effect.color2[i], effect.color1[i], percent).clamp(0.0, 1.0);
                    *out *= c;
                }
            }
            anim::EffectMode::DiffuseShift => {
                let between = ((percent + 0.25) * 2.0 * std::f32::consts::PI)
                    .sin()
                    .mul_add(0.5, 0.5)
                    .clamp(0.0, 1.0);
                for (i, out) in tint.iter_mut().enumerate() {
                    let c = lerp_f32(effect.color2[i], effect.color1[i], between).clamp(0.0, 1.0);
                    *out *= c;
                }
            }
            anim::EffectMode::Pulse => {
                let offset = (percent * std::f32::consts::PI).sin().clamp(0.0, 1.0);
                let zoom = lerp_f32(effect.magnitude[0], effect.magnitude[1], offset).max(0.0);
                let sx = lerp_f32(effect.color2[0], effect.color1[0], offset).max(0.0);
                let sy = lerp_f32(effect.color2[1], effect.color1[1], offset).max(0.0);
                scale[0] *= zoom * sx;
                scale[1] *= zoom * sy;
            }
            anim::EffectMode::GlowBlink
            | anim::EffectMode::GlowRamp
            | anim::EffectMode::GlowShift
            | anim::EffectMode::Bob
            | anim::EffectMode::Bounce
            | anim::EffectMode::Wag
            | anim::EffectMode::Spin
            | anim::EffectMode::None => {}
        }
    }
}

#[inline(never)]
#[allow(
    unsafe_code,
    reason = "runtime FMA detection guards the specialized call"
)]
fn apply_effect_to_text(
    effect: &anim::EffectState,
    elapsed: f32,
    color: &mut [f32; 4],
    scale: &mut [f32; 2],
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: runtime detection checks CPU and OS support for FMA.
        return unsafe { apply_effect_to_text_fma(effect, elapsed, color, scale) };
    }
    apply_effect_to_text_portable(effect, elapsed, color, scale);
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "fma")]
#[allow(unsafe_code, reason = "entered only after runtime FMA detection")]
unsafe fn apply_effect_to_text_fma(
    effect: &anim::EffectState,
    elapsed: f32,
    color: &mut [f32; 4],
    scale: &mut [f32; 2],
) {
    apply_effect_to_text_portable(effect, elapsed, color, scale);
}

#[inline(always)]
fn apply_effect_to_text_portable(
    effect: &anim::EffectState,
    elapsed: f32,
    color: &mut [f32; 4],
    scale: &mut [f32; 2],
) {
    // We currently don't have song beat/time split plumbed here, so use elapsed for both.
    let beat = elapsed;
    if matches!(
        effect.mode,
        anim::EffectMode::DiffuseBlink
            | anim::EffectMode::DiffuseRamp
            | anim::EffectMode::DiffuseShift
            | anim::EffectMode::Pulse
    ) && let Some(percent) = anim::effect_mix(*effect, elapsed, beat)
    {
        match effect.mode {
            anim::EffectMode::DiffuseBlink => {
                let alpha = color[3];
                *color = if percent > 0.5 {
                    effect.color1
                } else {
                    effect.color2
                };
                color[3] *= alpha;
            }
            anim::EffectMode::DiffuseRamp => {
                for (i, out) in color.iter_mut().enumerate() {
                    let c = lerp_f32(effect.color2[i], effect.color1[i], percent).clamp(0.0, 1.0);
                    *out *= c;
                }
            }
            anim::EffectMode::DiffuseShift => {
                let between = ((percent + 0.25) * 2.0 * std::f32::consts::PI)
                    .sin()
                    .mul_add(0.5, 0.5)
                    .clamp(0.0, 1.0);
                for (i, out) in color.iter_mut().enumerate() {
                    let c = lerp_f32(effect.color2[i], effect.color1[i], between).clamp(0.0, 1.0);
                    *out *= c;
                }
            }
            anim::EffectMode::Pulse => {
                let offset = (percent * std::f32::consts::PI).sin().clamp(0.0, 1.0);
                let zoom = lerp_f32(effect.magnitude[0], effect.magnitude[1], offset).max(0.0);
                let sx = lerp_f32(effect.color2[0], effect.color1[0], offset).max(0.0);
                let sy = lerp_f32(effect.color2[1], effect.color1[1], offset).max(0.0);
                scale[0] *= zoom * sx;
                scale[1] *= zoom * sy;
            }
            anim::EffectMode::GlowBlink
            | anim::EffectMode::GlowRamp
            | anim::EffectMode::GlowShift
            | anim::EffectMode::Bob
            | anim::EffectMode::Bounce
            | anim::EffectMode::Wag
            | anim::EffectMode::Spin
            | anim::EffectMode::None => {}
        }
    }
}

#[inline(always)]
fn has_shadow(len: [f32; 2]) -> bool {
    len[0] != 0.0 || len[1] != 0.0
}

#[inline(always)]
const fn sprite_source_handle(
    source: &actors::SpriteSource,
    generation: u64,
) -> Option<renderer::TextureHandle> {
    match source {
        actors::SpriteSource::TextureHandle {
            handle,
            generation: handle_generation,
            ..
        }
        | actors::SpriteSource::ArenaTextureHandle {
            handle,
            generation: handle_generation,
            ..
        } if *handle != renderer::INVALID_TEXTURE_HANDLE && *handle_generation == generation => {
            Some(*handle)
        }
        actors::SpriteSource::RenderTarget { handle, .. } => Some(*handle),
        _ => None,
    }
}

fn push_shadow_objects_for_range(
    out: &mut FrameBuilder,
    sprite_instances: &mut Vec<renderer::SpriteInstanceRaw>,
    recycled_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
    start: usize,
    end: usize,
    len: [f32; 2],
    color: [f32; 4],
) {
    let t_world = Matrix4::from_translation(Vector3::new(len[0], len[1], 0.0));
    for i in start..end {
        let item = out.items[i];
        let z = item.z.saturating_sub(1);
        match item.kind {
            DrawKind::Sprite => {
                let mut sprite = sprite_instances[item.payload_index as usize];
                let mut shadow_tint = color;
                shadow_tint[3] *= sprite.tint[3];
                sprite.tint = shadow_tint;
                sprite.center[0] += len[0];
                sprite.center[1] += len[1];
                let new_sprite_index = sprite_instances.len() as u32;
                sprite_instances.push(sprite);
                out.push_sprite(
                    item.texture_handle,
                    item.order,
                    z,
                    item.blend,
                    item.camera,
                    new_sprite_index,
                );
            }
            DrawKind::Mesh => {
                let source = out.meshes[item.payload_index as usize]
                    .as_ref()
                    .expect("draw item references live mesh payload");
                let mut transform = source.transform;
                let mut tint = source.tint;
                tint[0] *= color[0];
                tint[1] *= color[1];
                tint[2] *= color[2];
                tint[3] *= color[3];
                transform = t_world * transform;
                out.push_mesh(
                    item.texture_handle,
                    item.order,
                    z,
                    item.blend,
                    item.camera,
                    MeshPayload {
                        transform,
                        tint,
                        vertices: source.vertices.clone(),
                    },
                );
            }
            DrawKind::TexturedMesh => {
                let source = out.textured_mesh(item.payload_index);
                let mut instance = source.instance;
                let mut shadow_tint = color;
                let native_sprite =
                    item.vertex_color_encoding == actors::VertexColorEncoding::RageVColor;
                if !native_sprite && !item.sprite_shadow {
                    shadow_tint[0] *= instance.tint[0];
                    shadow_tint[1] *= instance.tint[1];
                    shadow_tint[2] *= instance.tint[2];
                }
                shadow_tint[3] *= instance.tint[3];
                instance.tint = shadow_tint;
                instance.set_transform(t_world * instance.transform());
                let mut used_same_as = false;
                let vertices = if native_sprite {
                    let mut vertices = take_recycled_text_mesh_vertices(recycled_vertices);
                    vertices.extend_from_slice(out.resolved_vertices(&source.vertices).as_slice(None));
                    // Sprite::DrawTexture uses the first corner's diffuse alpha
                    // for all four shadow corners, separately for each fade quad.
                    for quad in vertices.chunks_mut(6) {
                        let alpha = quad[0].color[3];
                        for vertex in quad {
                            vertex.color = [1.0, 1.0, 1.0, alpha];
                        }
                    }
                    PayloadVertices::Transient(vertices)
                } else {
                    let is_owned = lent_payload(item.payload_index).is_none() && z < item.z;
                    match &source.vertices {
                        PayloadVertices::Shared(vertices) => {
                            if is_owned
                                && let Ok(len) = u32::try_from(vertices.len())
                                && len != 0
                            {
                                used_same_as = true;
                                PayloadVertices::SameAs {
                                    payload_index: item.payload_index,
                                    len,
                                }
                            } else {
                                PayloadVertices::Shared(Arc::clone(vertices))
                            }
                        }
                        PayloadVertices::Reusable(vertices) => {
                            if is_owned
                                && let Ok(len) = u32::try_from(vertices.len())
                                && len != 0
                            {
                                used_same_as = true;
                                PayloadVertices::SameAs {
                                    payload_index: item.payload_index,
                                    len,
                                }
                            } else {
                                PayloadVertices::Reusable(Arc::clone(vertices))
                            }
                        }
                        PayloadVertices::Transient(vertices) => {
                            let mut copy = take_recycled_text_mesh_vertices(recycled_vertices);
                            copy.extend_from_slice(vertices);
                            PayloadVertices::Transient(copy)
                        }
                        &PayloadVertices::Arena { id, len } => PayloadVertices::Arena { id, len },
                        &PayloadVertices::SameAs { payload_index, len } => {
                            used_same_as = true;
                            PayloadVertices::SameAs { payload_index, len }
                        }
                        PayloadVertices::Emitted { .. } => {
                            unreachable!("shadows are pushed before finish_frame emits geometries")
                        }
                    }
                };
                let payload = TexturedMeshPayload {
                    instance,
                    vertices,
                    geom_cache_key: if native_sprite {
                        renderer::INVALID_TMESH_CACHE_KEY
                    } else {
                        source.geom_cache_key
                    },
                    depth_test: source.depth_test,
                    depth_write: source.depth_write,
                    depth_test_on_fail: source.depth_test_on_fail,
                    clear_depth: source.clear_depth,
                    clear_depth_after: source.clear_depth_after,
                    sampler: source.sampler,
                };
                out.has_same_as |= used_same_as;
                out.push_textured_mesh(
                    item.texture_handle,
                    item.order,
                    z,
                    item.blend,
                    item.camera,
                    payload,
                );
            }
        }
        out.items.last_mut().expect("shadow emitted a draw").sprite_shadow = item.sprite_shadow;
        out.encode_vertex_colors(out.len() - 1, item.vertex_color_encoding);
    }
}

#[derive(Clone, Copy)]
struct ComposeStyle {
    tint: [f32; 4],
    blend: Option<BlendMode>,
}

/// Inputs, caches, and outputs shared by every actor of one composition pass.
///
/// Composition recurses through this one pointer. Passing each field on its own
/// would copy some twenty arguments to the stack for every actor.
struct ComposePass<'p, T: TextureContext + ?Sized> {
    m: &'p Metrics,
    fonts: &'p font::FontMap,
    scratch: &'p mut ComposeScratch,
    cameras: &'p mut Vec<Matrix4>,
    masks: &'p mut Vec<WorldRect>,
    order_counter: &'p mut u32,
    out: &'p mut FrameBuilder,
    sprite_instances: &'p mut Vec<renderer::SpriteInstanceRaw>,
    text_cache: &'p mut TextLayoutCache,
    texture_cache: &'p mut TextureLookupCache,
    texture_ctx: &'p T,
    actor_textures: Option<&'p [Arc<str>]>,
    actor_meshes: Option<&'p [Arc<[renderer::TexturedMeshVertex]>]>,
    total_elapsed: f32,
    /// The font of the previous text actor. Neighbors tend to share it.
    last_font: Option<(&'static str, &'p font::Font)>,
}

impl<'p, T: TextureContext + ?Sized> ComposePass<'p, T> {
    #[inline(always)]
    fn font(&mut self, name: &'static str) -> Option<&'p font::Font> {
        if let Some((last, font)) = self.last_font
            && std::ptr::eq(last, name)
        {
            return Some(font);
        }
        let font = self.fonts.get(name)?;
        self.last_font = Some((name, font));
        Some(font)
    }
}

/// Placement and style an actor inherits from its enclosing frame or segment.
#[derive(Clone, Copy)]
struct ActorPlace<'a> {
    parent: SmRect,
    base_z: i16,
    camera: u8,
    style: ComposeStyle,
    x_fold: Option<ActorXFold>,
    camera_prefix: Option<&'a Matrix4>,
}

impl ActorPlace<'_> {
    #[inline(always)]
    fn offset(&self, offset: [f32; 2]) -> [f32; 2] {
        self.x_fold.map_or(offset, |fold| fold.offset(offset))
    }

    /// Remaps a camera recorded inside a shared source into its destination.
    #[inline(always)]
    fn project(&self, view_proj: &Matrix4) -> Matrix4 {
        self.camera_prefix
            .map_or(*view_proj, |prefix| *prefix * *view_proj)
    }
}

#[inline(always)]
fn place_actor_rect_core(
    place: &ActorPlace<'_>,
    align: [f32; 2],
    offset: [f32; 2],
    size: [SizeSpec; 2],
) -> SmRect {
    place_rect(place.parent, align, place.offset(offset), size)
}

struct ActorSequenceState {
    base_camera: u8,
    active_camera: u8,
    camera_stack: SmallVec<[u8; 4]>,
    last_root_camera: Option<(Matrix4, u8)>,
}

impl ActorSequenceState {
    fn new(base_camera: u8) -> Self {
        Self {
            base_camera,
            active_camera: base_camera,
            camera_stack: SmallVec::new(),
            last_root_camera: None,
        }
    }

    fn camera_id(&mut self, matrix: Matrix4, cameras: &mut Vec<Matrix4>) -> u8 {
        if let Some((last, id)) = self.last_root_camera
            && last == matrix
        {
            return id;
        }
        cameras.push(matrix);
        let id = cameras.len().saturating_sub(1).try_into().unwrap_or(0u8);
        self.last_root_camera = Some((matrix, id));
        id
    }
}

impl ComposeStyle {
    #[inline(always)]
    fn child(self, tint: [f32; 4], blend: Option<BlendMode>) -> Self {
        Self {
            tint: mul_rgba(self.tint, tint),
            blend: self.blend.or(blend),
        }
    }
}

#[inline(always)]
fn mul_rgba(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]]
}

fn rage_vertex_color(color: [f32; 4]) -> [f32; 4] {
    // RageTypes.h::FTOC truncates 256 bins, then clamps to an unsigned byte.
    // Keep this at draw submission: actor/tween colors remain floating point.
    color.map(|channel| f32::from((channel * 256.0) as u8) / 255.0)
}

fn rage_multi_vertex_color(color: [f32; 4], tint: [f32; 4]) -> [f32; 4] {
    // ActorMultiVertex::SetVertexColor stores FTOC bytes. DrawPrimitives then
    // multiplies those bytes by the final float diffuse and truncates again,
    // without FTOC's 256 scale. A white channel therefore modulates 255.
    std::array::from_fn(|axis| {
        let byte = (color[axis] * 256.0) as u8;
        f32::from((f32::from(byte) * tint[axis]) as u8) / 255.0
    })
}

fn pack_draw_vertex_colors(
    builder: &mut FrameBuilder,
    sprites: &mut [renderer::SpriteInstanceRaw],
    recycled_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
    actor_meshes: Option<&[Arc<[renderer::TexturedMeshVertex]>]>,
) {
    if !std::mem::take(&mut builder.has_encoded_vertex_colors) {
        return;
    }
    builder.materialize_same_as_in_range(0);
    // Every parent/proxy tint and generated shadow is now present. Visibility
    // decisions used the original float alpha, even when its packed byte is 0.
    for index in 0..builder.items.len() {
        let kind = builder.items[index].kind;
        if kind == DrawKind::Mesh {
            // Colored meshes are copied to the final vertex buffer below;
            // encode during that copy, preserving their shared source buffers.
            continue;
        }
        let encoding = std::mem::take(&mut builder.items[index].vertex_color_encoding);
        if encoding == actors::VertexColorEncoding::Float {
            continue;
        }
        let payload_index = builder.items[index].payload_index;
        match kind {
            DrawKind::Sprite => {
                let sprite = &mut sprites[payload_index as usize];
                sprite.tint = rage_vertex_color(sprite.tint);
            }
            DrawKind::TexturedMesh => {
                let (glow, modulate, all_binary) = {
                    let mesh = builder.textured_mesh(payload_index);
                    let glow = mesh.instance.texture_mask > 0.5;
                    let modulate =
                        encoding == actors::VertexColorEncoding::RageMultiVertex && !glow;
                    let slice = mesh.vertices.as_slice(actor_meshes);
                    let all_binary = slice.iter().all(|vertex| {
                        vertex
                            .color
                            .iter()
                            .all(|&channel| channel == 1.0 || (!glow && channel == 0.0))
                    });
                    (glow, modulate, all_binary)
                };
                if all_binary {
                    let mesh = builder.own_textured_mesh(index);
                    mesh.instance.tint = if modulate {
                        rage_multi_vertex_color([1.0; 4], mesh.instance.tint)
                    } else {
                        rage_vertex_color(mesh.instance.tint)
                    };
                    continue;
                }
                let mesh = builder.own_textured_mesh(index);
                let source = std::mem::replace(&mut mesh.vertices, PayloadVertices::Transient(Vec::new()));
                let mut vertices = match source {
                    PayloadVertices::Transient(vertices) => vertices,
                    source => {
                        let mut vertices = take_recycled_text_mesh_vertices(recycled_vertices);
                        vertices.extend_from_slice(source.as_slice(actor_meshes));
                        vertices
                    }
                };
                for vertex in &mut vertices {
                    vertex.color = if glow {
                        rage_vertex_color(mesh.instance.tint)
                    } else if modulate {
                        rage_multi_vertex_color(vertex.color, mesh.instance.tint)
                    } else {
                        rage_vertex_color(mul_rgba(vertex.color, mesh.instance.tint))
                    };
                }
                mesh.vertices = PayloadVertices::Transient(vertices);
                mesh.instance.tint = [1.0; 4];
                mesh.geom_cache_key = renderer::INVALID_TMESH_CACHE_KEY;
            }
            DrawKind::Mesh => unreachable!("colored meshes are packed while finalizing the frame"),
        }
    }
}

#[inline(always)]
fn build_actor_list_pass<T: TextureContext + ?Sized, const FMA: bool>(
    pass: &mut ComposePass<'_, T>,
    actors: &[actors::Actor],
    place: &ActorPlace<'_>,
) {
    let mut sequence = ActorSequenceState::new(place.camera);
    build_actor_sequence_pass::<T, FMA>(pass, actors, None, &mut sequence, *place);
}

#[inline(always)]
#[allow(
    unsafe_code,
    reason = "FMA dispatch is hoisted once per composition pass"
)]
fn build_actor_sequence_pass<T: TextureContext + ?Sized, const FMA: bool>(
    pass: &mut ComposePass<'_, T>,
    actors: &[actors::Actor],
    segment_camera: Option<&ActorSegmentCamera<'_>>,
    sequence: &mut ActorSequenceState,
    place: ActorPlace<'_>,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if FMA {
        #[target_feature(enable = "fma")]
        #[allow(unsafe_code, reason = "caller entered the pass after runtime FMA detection")]
        unsafe fn fused<T: TextureContext + ?Sized>(
            pass: &mut ComposePass<'_, T>,
            actors: &[actors::Actor],
            segment_camera: Option<&ActorSegmentCamera<'_>>,
            sequence: &mut ActorSequenceState,
            place: ActorPlace<'_>,
        ) {
            build_actor_sequence_core::<T, true>(pass, actors, segment_camera, sequence, place);
        }
        // SAFETY: `FMA` is true only inside the FMA pass after runtime detection.
        return unsafe { fused(pass, actors, segment_camera, sequence, place) };
    }
    fn portable<T: TextureContext + ?Sized>(
        pass: &mut ComposePass<'_, T>,
        actors: &[actors::Actor],
        segment_camera: Option<&ActorSegmentCamera<'_>>,
        sequence: &mut ActorSequenceState,
        place: ActorPlace<'_>,
    ) {
        build_actor_sequence_core::<T, false>(pass, actors, segment_camera, sequence, place);
    }
    portable(pass, actors, segment_camera, sequence, place);
}

/// Composes one actor slice. `place.camera` follows the active camera scope.
#[inline(always)]
fn build_actor_sequence_core<T: TextureContext + ?Sized, const FMA: bool>(
    pass: &mut ComposePass<'_, T>,
    actors: &[actors::Actor],
    segment_camera: Option<&ActorSegmentCamera<'_>>,
    sequence: &mut ActorSequenceState,
    mut place: ActorPlace<'_>,
) {
    let mut root_camera_id = None;
    for actor in actors {
        match actor {
            actors::Actor::CameraPush { view_proj } => {
                let view_proj = place.project(view_proj);
                let matrix = segment_camera.map_or(view_proj, |camera| view_proj * *camera.suffix);
                sequence.camera_stack.push(sequence.active_camera);
                sequence.active_camera = sequence.camera_id(matrix, pass.cameras);
                root_camera_id = None;
            }
            actors::Actor::CameraPop => {
                sequence.active_camera =
                    sequence.camera_stack.pop().unwrap_or(sequence.base_camera);
            }
            actors::Actor::Camera {
                view_proj,
                children,
            } => {
                let view_proj = place.project(view_proj);
                place.camera = push_camera(
                    pass.cameras,
                    segment_camera.map_or(view_proj, |camera| view_proj * *camera.suffix),
                );
                build_actor_list_pass::<T, FMA>(pass, children, &place);
            }
            _ => {
                if sequence.camera_stack.is_empty() {
                    sequence.active_camera =
                        if let Some(root_camera) = segment_camera.map(|camera| camera.root) {
                            *root_camera_id.get_or_insert_with(|| {
                                sequence.camera_id(place.project(root_camera), pass.cameras)
                            })
                        } else {
                            sequence.base_camera
                        };
                }
                place.camera = sequence.active_camera;
                build_actor_pass::<T, FMA>(pass, actor, &place);
            }
        }
    }
}

/// Registers one camera matrix and returns its frame-local index.
fn push_camera(cameras: &mut Vec<Matrix4>, view_proj: Matrix4) -> u8 {
    cameras.push(view_proj);
    cameras.len().saturating_sub(1).try_into().unwrap_or(0u8)
}

#[inline(always)]
fn resolved_sprite_source<'a>(
    source: &'a actors::SpriteSource,
    actor_textures: Option<&'a [Arc<str>]>,
) -> Option<(bool, bool, &'a str)> {
    Some(match source {
        actors::SpriteSource::TextureStatic(name) => (false, true, *name),
        actors::SpriteSource::Texture(name) => (false, false, name.as_ref()),
        actors::SpriteSource::TextureHandle { key, .. } => (false, false, key.as_ref()),
        actors::SpriteSource::ArenaTextureHandle { id, .. } => {
            let Some(textures) = actor_textures else {
                debug_assert!(false, "arena texture draw composed without its arena");
                return None;
            };
            let Some(key) = textures.get(id.0 as usize) else {
                debug_assert!(false, "arena texture draw has an invalid texture ID");
                return None;
            };
            (false, false, key.as_ref())
        }
        actors::SpriteSource::RenderTarget { .. } => (false, true, "__render_target"),
        actors::SpriteSource::Solid => (true, true, "__white"),
    })
}

fma_pass_leaf! {
    fn flat_sprite_pass = flat_sprite_core<T>(
        pass: &mut ComposePass<'_, T>,
        sprite: &actors::FlatSprite,
        tints: &FlatTintStack,
        place: &ActorPlace<'_>,
    )
}

fma_pass_leaf! {
    fn flat_textured_mesh_pass = flat_textured_mesh_core<T>(
        pass: &mut ComposePass<'_, T>,
        mesh: &actors::FlatTexturedMesh,
        tints: &FlatTintStack,
        place: &ActorPlace<'_>,
    )
}

fma_pass_leaf! {
    fn flat_prepared_text_pass = flat_prepared_text_core<T>(
        pass: &mut ComposePass<'_, T>,
        text: &FlatPreparedTextView,
        place: &ActorPlace<'_>,
    )
}

#[inline(always)]
fn build_flat_draw_slice_pass<T: TextureContext + ?Sized, const FMA: bool>(
    pass: &mut ComposePass<'_, T>,
    draws: &[actors::FlatDraw],
    tints: &FlatTintStack,
    place: &ActorPlace<'_>,
) {
    for draw in draws {
        match draw {
            actors::FlatDraw::Sprite(sprite) => {
                flat_sprite_pass::<T, FMA>(pass, sprite, tints, place);
            }
            actors::FlatDraw::TexturedMesh(mesh) => {
                flat_textured_mesh_pass::<T, FMA>(pass, mesh, tints, place);
            }
            actors::FlatDraw::PreparedU32(text) => {
                let view = FlatPreparedTextView {
                    align: text.align,
                    offset: text.offset,
                    color: tints.apply(text.color),
                    font: text.font,
                    content: actors::TextContent::PreparedU32 {
                        text: text.text,
                        slot: text.slot,
                    },
                    align_text: text.align_text,
                    z: text.z,
                    scale: text.scale,
                    blend: text.blend,
                    shadow_len: text.shadow_len,
                    shadow_color: tints.apply(text.shadow_color),
                };
                flat_prepared_text_pass::<T, FMA>(pass, &view, place);
            }
            actors::FlatDraw::PreparedInline(text) => {
                let view = FlatPreparedTextView {
                    align: text.align,
                    offset: text.offset,
                    color: tints.apply(text.color),
                    font: text.font,
                    content: actors::TextContent::FrameInline {
                        text: text.text,
                        slot: text.slot,
                    },
                    align_text: text.align_text,
                    z: text.z,
                    scale: text.scale,
                    blend: text.blend,
                    shadow_len: text.shadow_len,
                    shadow_color: tints.apply(text.shadow_color),
                };
                flat_prepared_text_pass::<T, FMA>(pass, &view, place);
            }
        }
    }
}

#[inline(always)]
fn flat_sprite_core<T: TextureContext + ?Sized>(
    pass: &mut ComposePass<'_, T>,
    sprite: &actors::FlatSprite,
    tints: &FlatTintStack,
    place: &ActorPlace<'_>,
) {
    let Some((is_solid, is_static, texture_name)) =
        resolved_sprite_source(&sprite.source, pass.actor_textures)
    else {
        return;
    };
    let rect = place_actor_rect_core(
        place,
        [0.5, 0.5],
        sprite.center,
        [SizeSpec::Px(sprite.size[0]), SizeSpec::Px(sprite.size[1])],
    );
    let mut passes = [tints.apply(sprite.tint), [0.0; 4]];
    let pass_count = if sprite.glow[3] > 0.0001 {
        passes[1] = tints.apply(sprite.glow);
        2
    } else {
        1
    };
    let texture_handle = sprite_source_handle(&sprite.source, pass.texture_cache.generation);
    push_sprite_passes(
        pass.out,
        pass.sprite_instances,
        pass.order_counter,
        place.base_z.saturating_add(sprite.z),
        place.camera,
        rect,
        pass.m,
        is_solid,
        &passes[..pass_count],
        Some(sprite.uv_rect),
        None,
        None,
        sprite.flip_x,
        sprite.flip_y,
        0.0,
        0.0,
        0.0,
        0.0,
        sprite.fade[0],
        sprite.fade[1],
        sprite.fade[2],
        sprite.fade[3],
        place.style.blend.unwrap_or(sprite.blend),
        sprite.rot_x_deg,
        sprite.rot_y_deg,
        sprite.rot_z_deg,
        [0.0, 0.0],
        sprite.world_z,
        [0.0, 0.0],
        [0.0, 1.0],
        None,
        texture_handle,
        &mut TextureLookup::new_with_static(
            pass.texture_cache,
            pass.texture_ctx,
            texture_name,
            is_static,
        ),
        pass.total_elapsed,
        |out, _, _, before, _, _, _| {
            out.encode_vertex_colors(before, sprite.vertex_color_encoding);
        },
    );
}

#[cfg(test)]
fn build_flat_draws<T: TextureContext + ?Sized>(
    pass: &mut ComposePass<'_, T>,
    segment: &ActorSegment<'_>,
    parent: SmRect,
    sequence: &mut ActorSequenceState,
) {
    build_flat_draws_pass::<T, false>(pass, segment, parent, sequence);
}

#[inline(always)]
fn build_flat_draws_pass<T: TextureContext + ?Sized, const FMA: bool>(
    pass: &mut ComposePass<'_, T>,
    segment: &ActorSegment<'_>,
    parent: SmRect,
    sequence: &mut ActorSequenceState,
) {
    let (enclosing_matrix, fragments, proxy_style, tint) = match segment.source {
        ActorSegmentSource::Actors { draws, tint, .. } => (
            None,
            [(draws, segment.cameras[2]), (&[][..], None)],
            None,
            *tint,
        ),
        ActorSegmentSource::Flat { draws, tail, tint } => (
            segment.cameras[0],
            [(draws, segment.cameras[1]), (tail, segment.cameras[2])],
            None,
            *tint,
        ),
        ActorSegmentSource::StyledFlat { draws, tail, style } => (
            segment.cameras[0],
            [(draws, segment.cameras[1]), (tail, segment.cameras[2])],
            Some(*style),
            IDENTITY_TINT,
        ),
    };
    if fragments.iter().all(|(draws, _)| draws.is_empty()) {
        return;
    }
    let projected = |matrix: Matrix4| {
        segment.projection_prefix.map_or(matrix, |prefix| *prefix * matrix)
    };
    let enclosing_camera = enclosing_matrix.map(|matrix| {
        let matrix = projected(*matrix);
        let id = push_camera(pass.cameras, matrix);
        sequence.last_root_camera = Some((matrix, id));
        id
    });
    let tints = proxy_style.map_or(
        FlatTintStack {
            stages: [tint, [1.0; 4], [1.0; 4]],
            len: 1,
        },
        |style| style.tints,
    );
    let style = ComposeStyle {
        tint: [1.0; 4],
        blend: segment.blend,
    };
    let (flat_offset, fixed_z, x_fold) = match segment.placement {
        ActorSegmentPlacement::None => ([0.0, 0.0], false, None),
        ActorSegmentPlacement::Offset(offset) => (offset, false, None),
        ActorSegmentPlacement::XFold(x_fold) => ([0.0, 0.0], false, Some(x_fold)),
        ActorSegmentPlacement::XFoldOffset(x_fold, offset) => (offset, false, Some(x_fold)),
        ActorSegmentPlacement::FlatOffset(offset) => {
            (offset, true, proxy_style.and_then(|style| style.x_fold))
        }
    };
    let parent = place_rect(
        parent,
        [0.0, 0.0],
        flat_offset,
        [SizeSpec::Fill, SizeSpec::Fill],
    );
    for (draws, source_camera) in fragments {
        if draws.is_empty() {
            continue;
        }
        let camera = match source_camera {
            Some(matrix) if enclosing_camera.is_some() => {
                // Each source run represents its own nested CameraPush and
                // therefore keeps a distinct table entry even for equal
                // matrices. The enclosing scope itself was registered once.
                let matrix = projected(*matrix);
                let id = push_camera(pass.cameras, matrix);
                sequence.last_root_camera = Some((matrix, id));
                id
            }
            Some(matrix) => sequence.camera_id(projected(*matrix), pass.cameras),
            None => enclosing_camera.unwrap_or(sequence.active_camera),
        };
        let proxy_start = pass.out.len();
        let place = ActorPlace {
            parent,
            base_z: if fixed_z { 0 } else { segment.z_shift },
            camera,
            style,
            x_fold,
            camera_prefix: None,
        };
        build_flat_draw_slice_pass::<T, FMA>(pass, draws, &tints, &place);
        if fixed_z {
            let items = &mut pass.out.items[proxy_start..];
            // Flat draws allocate increasing orders; shadows reuse their source
            // order. The first emitted draw therefore has the minimum order.
            let first_order = items.first().map_or(*pass.order_counter, |item| item.order);
            debug_assert!(items.iter().all(|item| item.order >= first_order));
            // ActorProxy normalizes each camera-delimited source run by local
            // Z before its own fixed layer replaces those values.
            items.sort_unstable_by_key(|item| item.sort_key());
            for (index, item) in items.iter_mut().enumerate() {
                item.z = segment.z_shift;
                item.order = first_order.saturating_add(saturating_u32(index));
            }
        }
    }
}

struct FlatPreparedTextView {
    align: [f32; 2],
    offset: [f32; 2],
    color: [f32; 4],
    font: &'static str,
    content: actors::TextContent,
    align_text: actors::TextAlign,
    z: i16,
    scale: [f32; 2],
    blend: BlendMode,
    shadow_len: [f32; 2],
    shadow_color: [f32; 4],
}

#[cfg(test)]
fma_leaf! {
    fn build_flat_prepared_text = flat_prepared_text_core<T>(
        pass: &mut ComposePass<'_, T>,
        text: &FlatPreparedTextView,
        place: &ActorPlace<'_>,
    )
}

#[inline(always)]
fn flat_prepared_text_core<T: TextureContext + ?Sized>(
    pass: &mut ComposePass<'_, T>,
    text: &FlatPreparedTextView,
    place: &ActorPlace<'_>,
) {
    let ActorPlace {
        parent,
        base_z,
        camera,
        style,
        x_fold,
        camera_prefix: _,
    } = *place;
    let Some(font) = pass.font(text.font) else {
        return;
    };
    let (m, fonts, texture_ctx) = (pass.m, pass.fonts, pass.texture_ctx);
    let texture_generation = pass.texture_cache.generation;
    let scratch = &mut *pass.scratch;
    let order_counter = &mut *pass.order_counter;
    let out = &mut *pass.out;
    let resolved =
        pass.text_cache
            .get_or_build(font, fonts, &text.content, None, None, text.align_text);
    let layout = resolved.layout;
    if layout.lines.is_empty() {
        return;
    }
    let Some(placement) = resolve_text_layout_placement(
        layout,
        x_fold.map_or(text.scale, |fold| fold.text_scale(text.scale)),
        None,
        None,
        None,
        None,
        false,
        false,
        parent,
        text.align,
        place.offset(text.offset),
    ) else {
        return;
    };

    let transform = text_world_transform(&placement, &Matrix4::IDENTITY, m);
    let prepared_meshes = resolved.prepared_meshes;
    let effect_color = mul_rgba(text.color, style.tint);
    let mut stroke_color = font.default_stroke_color;
    stroke_color[3] *= effect_color[3];
    let needs_stroke = stroke_color[3] > 0.0 && !font.stroke_texture_map.is_empty();
    let blend = style.blend.unwrap_or(text.blend);
    let layer = base_z.saturating_add(text.z);
    let before = out.len();
    let mut stroke_start = None;
    let transient_frame_inline = matches!(&text.content, actors::TextContent::FrameInline { .. })
        && prepared_meshes
            .and_then(|meshes| meshes.batches(text.align_text, false))
            .is_none();

    if transient_frame_inline {
        let (builders, recycled_vertices, attr_scratch) = scratch.transient_text_mesh_scratch();
        transient_text_mesh_core(
            layout,
            layout.glyphs.len(),
            text.align_text,
            &[],
            None,
            0.0,
            false,
            None,
            builders,
            recycled_vertices,
            attr_scratch,
        );
        push_transient_text_mesh_builders(
            out,
            layout,
            builders,
            &transform,
            [1.0; 4],
            texture_generation,
            texture_ctx,
        );
        if needs_stroke {
            stroke_start = Some(out.len());
            transient_text_mesh_core(
                layout,
                layout.glyphs.len(),
                text.align_text,
                &[],
                None,
                0.0,
                true,
                None,
                builders,
                recycled_vertices,
                attr_scratch,
            );
            push_transient_text_mesh_builders(
                out,
                layout,
                builders,
                &transform,
                stroke_color,
                texture_generation,
                texture_ctx,
            );
        }
    } else {
        push_resolved_text_mesh_batches(
            out,
            layout,
            prepared_meshes,
            text.align_text,
            false,
            None,
            &transform,
            [1.0; 4],
            texture_generation,
            texture_ctx,
        );
        if needs_stroke {
            stroke_start = Some(out.len());
            push_resolved_text_mesh_batches(
                out,
                layout,
                prepared_meshes,
                text.align_text,
                true,
                None,
                &transform,
                stroke_color,
                texture_generation,
                texture_ctx,
            );
        }
    }
    if let Some(stroke_start) = stroke_start {
        // Preserve the reserved stroke slots; the final pass writes metadata.
        *order_counter = order_counter.saturating_add(saturating_u32(out.len() - stroke_start));
    }
    let end = out.len();
    for object in out.items.iter_mut().take(end).skip(before) {
        object.z = layer;
        object.order = *order_counter;
        *order_counter = order_counter.saturating_add(1);
        object.blend = blend;
        object.camera = camera;
        if object.kind == DrawKind::TexturedMesh {
            let payload = out.textured_meshes[object.payload_index as usize]
                .as_mut()
                .expect("draw item references live textured-mesh payload");
            for (component, color) in payload.instance.tint.iter_mut().zip(effect_color) {
                *component *= color;
            }
        }
    }
    if has_shadow(text.shadow_len) {
        push_shadow_objects_for_range(
            out,
            pass.sprite_instances,
            &mut scratch.recycled_text_mesh_vertices,
            before,
            end,
            text.shadow_len,
            mul_rgba(text.shadow_color, style.tint),
        );
    }
}

enum TexturedMeshPlacement {
    Flat {
        direct_affine: bool,
    },
    Actor {
        align: [f32; 2],
        size: [SizeSpec; 2],
    },
}

struct TexturedMeshActorView<'a> {
    environment: Option<&'a actors::MeshEnvironment>,
    placement: TexturedMeshPlacement,
    offset: [f32; 2],
    world_z: f32,
    local_transform: &'a Matrix4,
    texture: &'a actors::MeshTexture,
    tint: [f32; 4],
    glow: [f32; 4],
    vertex_color_encoding: actors::VertexColorEncoding,
    vertices: TexturedMeshActorVertices<'a>,
    geom_cache_key: renderer::TMeshCacheKey,
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    uv_tex_shift: [f32; 2],
    depth_test: bool,
    depth_write: bool,
    depth_test_on_fail: bool,
    clear_depth: bool,
    clear_depth_after: bool,
    cull_mode: deadlib_render_core::CullMode,
    blend: BlendMode,
    z: i16,
}

#[derive(Clone, Copy)]
enum TexturedMeshActorVertices<'a> {
    Shared(&'a Arc<[renderer::TexturedMeshVertex]>),
    Reusable(&'a Arc<Vec<renderer::TexturedMeshVertex>>),
    Arena { id: actors::ActorMeshId, len: u32 },
}

impl TexturedMeshActorVertices<'_> {
    #[inline(always)]
    fn is_empty(self) -> bool {
        match self {
            Self::Shared(vertices) => vertices.is_empty(),
            Self::Reusable(vertices) => vertices.is_empty(),
            Self::Arena { len, .. } => len == 0,
        }
    }

    #[inline(always)]
    fn to_payload_vertices(self) -> PayloadVertices {
        match self {
            Self::Shared(vertices) => PayloadVertices::Shared(Arc::clone(vertices)),
            Self::Reusable(vertices) => PayloadVertices::Reusable(Arc::clone(vertices)),
            Self::Arena { id, len } => PayloadVertices::Arena { id, len },
        }
    }
}

#[inline(always)]
fn textured_mesh_actor_view(actor: &actors::Actor) -> Option<TexturedMeshActorView<'_>> {
    let (
        align,
        offset,
        world_z,
        size,
        local_transform,
        texture,
        tint,
        glow,
        geom_cache_key,
        uv_scale,
        uv_offset,
        uv_tex_shift,
        depth_test,
        depth_write,
        depth_test_on_fail,
        clear_depth,
        clear_depth_after,
        cull_mode,
        blend,
        z,
    ) = match actor {
        actors::Actor::TexturedMesh {
            align,
            offset,
            world_z,
            size,
            local_transform,
            texture,
            tint,
            glow,
            geom_cache_key,
            uv_scale,
            uv_offset,
            uv_tex_shift,
            depth_test,
            depth_write,
            depth_test_on_fail,
            clear_depth,
            clear_depth_after,
            cull_mode,
            blend,
            z,
            ..
        }
        | actors::Actor::ReusableTexturedMesh {
            align,
            offset,
            world_z,
            size,
            local_transform,
            texture,
            tint,
            glow,
            geom_cache_key,
            uv_scale,
            uv_offset,
            uv_tex_shift,
            depth_test,
            depth_write,
            depth_test_on_fail,
            clear_depth,
            clear_depth_after,
            cull_mode,
            blend,
            z,
            ..
        } => (
            *align,
            *offset,
            *world_z,
            *size,
            local_transform,
            texture,
            *tint,
            *glow,
            *geom_cache_key,
            *uv_scale,
            *uv_offset,
            *uv_tex_shift,
            *depth_test,
            *depth_write,
            *depth_test_on_fail,
            *clear_depth,
            *clear_depth_after,
            *cull_mode,
            *blend,
            *z,
        ),
        _ => return None,
    };
    let vertices = match actor {
        actors::Actor::TexturedMesh { vertices, .. } => TexturedMeshActorVertices::Shared(vertices),
        actors::Actor::ReusableTexturedMesh { vertices, .. } => {
            TexturedMeshActorVertices::Reusable(vertices)
        }
        _ => unreachable!("textured mesh fields were matched above"),
    };
    let environment = match actor {
        actors::Actor::TexturedMesh { environment, .. }
        | actors::Actor::ReusableTexturedMesh { environment, .. } => environment.as_ref(),
        _ => None,
    };
    let vertex_color_encoding = match actor {
        actors::Actor::TexturedMesh {
            vertex_color_encoding,
            ..
        }
        | actors::Actor::ReusableTexturedMesh {
            vertex_color_encoding,
            ..
        } => *vertex_color_encoding,
        _ => actors::VertexColorEncoding::Float,
    };
    Some(TexturedMeshActorView {
        environment,
        placement: TexturedMeshPlacement::Actor { align, size },
        offset,
        world_z,
        local_transform,
        texture,
        tint,
        glow,
        vertex_color_encoding,
        vertices,
        geom_cache_key,
        uv_scale,
        uv_offset,
        uv_tex_shift,
        depth_test,
        depth_write,
        depth_test_on_fail,
        clear_depth,
        clear_depth_after,
        cull_mode,
        blend,
        z,
    })
}

/// Recover the eye-space camera from its projection. Menu cameras are ITG's
/// identity view in top-left screen coordinates. Perspective rows separate
/// the view basis from the off-axis frustum before normals are transformed.
fn sphere_view(camera: Option<&Matrix4>, m: &Metrics) -> Matrix4 {
    let screen = Matrix4::from_cols(
        Vector4::X,
        -Vector4::Y,
        Vector4::Z,
        Vector4::new(-m.left, m.top, 0.0, 1.0),
    );
    let Some(camera) = camera else { return screen };
    let z = -camera.row(3);
    let length = z.truncate().length();
    if length <= f32::EPSILON {
        return screen;
    }
    let z = z / length;
    let row_x = camera.row(0) / length;
    let row_y = camera.row(1) / length;
    let x = row_x - z * row_x.truncate().dot(z.truncate());
    let y = row_y - z * row_y.truncate().dot(z.truncate());
    let x = x / x.truncate().length().max(f32::EPSILON);
    let y = -y / y.truncate().length().max(f32::EPSILON);
    Matrix4::from_cols(x, y, z, Vector4::W).transpose()
}

/// Whether a retained local matrix admits the flat placement shortcut with
/// the same float bits as the full matrix product.
#[must_use]
pub fn flat_mesh_supports_affine_placement(local: &Matrix4) -> bool {
    local.is_finite()
        && local.w_axis.w == 1.0
        && [local.x_axis, local.y_axis, local.z_axis]
            .iter()
            .all(|axis| {
                axis.w.to_bits() == 0
                // In a zero result, either nonnegative input guarantees one
                // positive zero term in every lane of the original product.
                && (!axis.x.is_sign_negative() || !axis.z.is_sign_negative())
            })
}

#[inline(always)]
fn place_flat_mesh_affine(
    local: &Matrix4,
    parent: SmRect,
    m: &Metrics,
    offset: [f32; 2],
    world_z: f32,
) -> Option<Matrix4> {
    let translation = Vector4::new(
        m.left + (parent.x + offset[0]),
        m.top - (parent.y + offset[1]),
        world_z,
        0.0,
    );
    if !translation.is_finite() {
        return None;
    }
    let flip_y = Vector4::new(1.0, -1.0, 1.0, 1.0);
    let reflect_basis = |axis| axis * flip_y + Vector4::ZERO;
    Some(Matrix4::from_cols(
        reflect_basis(local.x_axis),
        reflect_basis(local.y_axis),
        reflect_basis(local.z_axis),
        local.w_axis * flip_y + (translation + Vector4::ZERO),
    ))
}

/// `from_translation(translation) * from_scale([scale_x, scale_y, 1])`.
#[inline(always)]
fn scaled_translation(translation: Vector3, scale_x: f32, scale_y: f32) -> Matrix4 {
    let offset = Vector4::new(translation.x, translation.y, translation.z, 0.0);
    if !offset.is_finite() || !scale_x.is_finite() || !scale_y.is_finite() {
        std::hint::cold_path();
        return Matrix4::from_translation(translation)
            * Matrix4::from_scale(Vector3::new(scale_x, scale_y, 1.0));
    }
    // Every other product term is a zero, so the sums only turn -0 into +0.
    Matrix4::from_cols(
        Vector4::new(scale_x, 0.0, 0.0, 0.0) + Vector4::ZERO,
        Vector4::new(0.0, scale_y, 0.0, 0.0) + Vector4::ZERO,
        Vector4::Z,
        offset + Vector4::W,
    )
}

/// The world transform shared by a text actor's fill and stroke batches.
#[inline(always)]
fn text_world_transform(
    placement: &TextLayoutPlacement,
    local_transform: &Matrix4,
    m: &Metrics,
) -> Matrix4 {
    let transform = scaled_translation(
        Vector3::new(
            m.left + placement.block_center_x,
            m.top - placement.block_center_y,
            0.0,
        ),
        placement.sx,
        -placement.sy,
    );
    // Multiplying the finite matrix above by the identity returns it unchanged.
    if *local_transform == Matrix4::IDENTITY && transform.w_axis.is_finite() {
        transform
    } else {
        transform * *local_transform
    }
}

#[inline(always)]
fn textured_mesh_world_placement(
    placement: &TexturedMeshPlacement,
    parent: SmRect,
    m: &Metrics,
    offset: [f32; 2],
    world_z: f32,
) -> Matrix4 {
    let (align, size) = match placement {
        TexturedMeshPlacement::Flat { .. } => ([0.0; 2], [SizeSpec::Px(0.0); 2]),
        TexturedMeshPlacement::Actor { align, size } => (*align, *size),
    };
    let rect = place_rect(parent, align, offset, size);
    scaled_translation(
        Vector3::new(m.left + rect.x, m.top - rect.y, world_z),
        1.0,
        -1.0,
    )
}

#[inline(always)]
fn push_textured_mesh_passes<T: TextureContext + ?Sized>(
    pass: &mut ComposePass<'_, T>,
    mesh: &TexturedMeshActorView<'_>,
    place: &ActorPlace<'_>,
) {
    if mesh.vertices.is_empty() {
        return;
    }
    let ActorPlace {
        parent,
        base_z,
        camera,
        style,
        ..
    } = *place;
    let (m, texture_ctx) = (pass.m, pass.texture_ctx);
    let camera_matrix = pass.cameras.get(camera as usize);
    let texture_cache = &mut *pass.texture_cache;
    let order_counter = &mut *pass.order_counter;
    let out = &mut *pass.out;

    if !(mesh.tint[3] > 0.0 || mesh.glow[3] > 0.0001) {
        // Invisible passes still consume the actor's position in painter order.
        *order_counter = order_counter.saturating_add(1);
        return;
    }

    let offset = place.offset(mesh.offset);
    let placement =
        || textured_mesh_world_placement(&mesh.placement, parent, m, offset, mesh.world_z);
    let transform = if matches!(
        mesh.placement,
        TexturedMeshPlacement::Flat {
            direct_affine: true
        }
    ) && mesh
        .environment
        .is_none_or(|env| env.sphere.is_none() && !env.sphere_from_local)
        && let Some(transform) =
            place_flat_mesh_affine(mesh.local_transform, parent, m, offset, mesh.world_z)
    {
        transform
    } else {
        placement() * *mesh.local_transform
    };
    let texture_handle = match mesh.texture {
        actors::MeshTexture::Handle(handle) => *handle,
        actors::MeshTexture::TextureHandle {
            handle,
            generation,
            ..
        }
        | actors::MeshTexture::ArenaHandle {
            handle,
            generation,
            ..
        } if *handle != renderer::INVALID_TEXTURE_HANDLE
            && *generation == texture_cache.generation =>
        {
            *handle
        }
        actors::MeshTexture::Key(key) | actors::MeshTexture::TextureHandle { key, .. } => {
            texture_cache.entry(key).handle(texture_ctx, key)
        }
        actors::MeshTexture::ArenaHandle { id, .. } => {
            if let Some(key) = pass
                .actor_textures
                .and_then(|textures| textures.get(id.0 as usize))
            {
                texture_cache.entry(key).handle(texture_ctx, key)
            } else {
                debug_assert!(false, "arena mesh texture composed without valid arena entry");
                renderer::INVALID_TEXTURE_HANDLE
            }
        }
    };
    let mut sphere_rows = [[0.0; 4]; 3];
    let mut additive_texture = 0;
    let mut additive_uv = [1.0, 1.0, 0.0, 0.0];
    if let Some(environment) = mesh.environment {
        if let Some(sphere) = environment.sphere.as_deref() {
            let view = sphere
                .camera
                .filter(|(projection, _)| camera_matrix == Some(projection))
                .map_or_else(|| sphere_view(camera_matrix, m), |(_, view)| view);
            let eye = view * placement() * sphere.transform;
            sphere_rows = [
                eye.row(0).to_array(),
                eye.row(1).to_array(),
                eye.row(2).to_array(),
            ];
            if let Some(key) = &sphere.additive_texture {
                additive_texture = texture_cache.entry(key).handle(texture_ctx, key);
            }
            let uv = sphere.additive_uv;
            additive_uv = [uv[2] - uv[0], uv[3] - uv[1], uv[0], uv[1]];
        } else if environment.sphere_from_local {
            let view = sphere_view(camera_matrix, m);
            let eye = view * placement() * *mesh.local_transform;
            sphere_rows = [
                eye.row(0).to_array(),
                eye.row(1).to_array(),
                eye.row(2).to_array(),
            ];
        }
    }
    let actor_blend = style.blend.unwrap_or(mesh.blend);
    let layer = base_z.saturating_add(mesh.z);
    let base_order = *order_counter;
    *order_counter = base_order.saturating_add(1);
    let start = out.len();
    // A glow-only mesh has no diffuse pass, just like a glow-only Sprite.
    if mesh.tint[3] > 0.0 {
        out.push_textured_mesh(
            texture_handle,
            base_order,
            layer,
            actor_blend,
            camera,
            TexturedMeshPayload {
                instance: renderer::TexturedMeshInstanceRaw {
                    sphere_rows,
                    additive_texture,
                    additive_uv,
                    cull_mode: mesh.cull_mode as u8 as f32,
                    ..renderer::TexturedMeshInstanceRaw::new(
                        transform,
                        mul_rgba(mesh.tint, style.tint),
                        mesh.uv_scale,
                        mesh.uv_offset,
                        mesh.uv_tex_shift,
                        false,
                    )
                },
                vertices: mesh.vertices.to_payload_vertices(),
                geom_cache_key: mesh.geom_cache_key,
                depth_test: mesh.depth_test,
                depth_write: mesh.depth_write,
                depth_test_on_fail: mesh.depth_test_on_fail,
                clear_depth: mesh.clear_depth,
                clear_depth_after: mesh.clear_depth_after && mesh.glow[3] <= 0.0001,
                sampler: mesh.environment.and_then(|environment| environment.sampler),
            },
        );
    }
    if mesh.glow[3] > 0.0001 {
        let glow_order = *order_counter;
        *order_counter = glow_order.saturating_add(1);
        out.push_textured_mesh(
            texture_handle,
            glow_order,
            layer,
            actor_blend,
            camera,
            TexturedMeshPayload {
                instance: renderer::TexturedMeshInstanceRaw {
                    cull_mode: mesh.cull_mode as u8 as f32,
                    ..renderer::TexturedMeshInstanceRaw::new(
                        transform,
                        mul_rgba(mesh.glow, style.tint),
                        mesh.uv_scale,
                        mesh.uv_offset,
                        mesh.uv_tex_shift,
                        true,
                    )
                },
                vertices: mesh.vertices.to_payload_vertices(),
                geom_cache_key: mesh.geom_cache_key,
                depth_test: mesh.depth_test,
                depth_write: mesh.depth_write,
                depth_test_on_fail: mesh.depth_test_on_fail,
                clear_depth: mesh.clear_depth && mesh.tint[3] <= 0.0,
                clear_depth_after: mesh.clear_depth_after,
                sampler: mesh.environment.and_then(|environment| environment.sampler),
            },
        );
    }
    out.encode_vertex_colors(start, mesh.vertex_color_encoding);
}

fma_pass_leaf! {
    fn build_textured_mesh_actor_pass = textured_mesh_actor_core<T>(
        pass: &mut ComposePass<'_, T>,
        actor: &actors::Actor,
        place: &ActorPlace<'_>,
    )
}

#[inline(always)]
fn textured_mesh_actor_core<T: TextureContext + ?Sized>(
    pass: &mut ComposePass<'_, T>,
    actor: &actors::Actor,
    place: &ActorPlace<'_>,
) {
    if let Some(mesh) = textured_mesh_actor_view(actor) {
        push_textured_mesh_passes(pass, &mesh, place);
    }
}

#[inline(always)]
fn flat_textured_mesh_core<T: TextureContext + ?Sized>(
    pass: &mut ComposePass<'_, T>,
    mesh: &actors::FlatTexturedMesh,
    tints: &FlatTintStack,
    place: &ActorPlace<'_>,
) {
    push_textured_mesh_passes(
        pass,
        &TexturedMeshActorView {
            placement: TexturedMeshPlacement::Flat {
                direct_affine: mesh.direct_affine_placement,
            },
            offset: mesh.offset,
            world_z: mesh.world_z,
            environment: mesh.environment.as_ref(),
            local_transform: &mesh.local_transform,
            texture: &mesh.texture,
            tint: tints.apply(mesh.tint),
            glow: tints.apply(mesh.glow),
            vertex_color_encoding: mesh.vertex_color_encoding,
            vertices: match &mesh.vertices {
                actors::FlatMeshVertices::Shared(vertices) => {
                    TexturedMeshActorVertices::Shared(vertices)
                }
                actors::FlatMeshVertices::Reusable(vertices) => {
                    TexturedMeshActorVertices::Reusable(vertices)
                }
                &actors::FlatMeshVertices::Arena { id, len } => {
                    TexturedMeshActorVertices::Arena { id, len }
                }
            },
            geom_cache_key: mesh.geom_cache_key,
            uv_scale: mesh.uv_scale,
            uv_offset: mesh.uv_offset,
            uv_tex_shift: mesh.uv_tex_shift,
            depth_test: mesh.depth_test,
            depth_write: mesh.depth_write,
            depth_test_on_fail: mesh.depth_test_on_fail,
            clear_depth: mesh.clear_depth,
            clear_depth_after: mesh.clear_depth_after,
            cull_mode: mesh.cull_mode,
            blend: mesh.blend,
            z: mesh.z,
        },
        place,
    );
}

#[cfg(test)]
fn build_actor<T: TextureContext + ?Sized>(
    pass: &mut ComposePass<'_, T>,
    actor: &actors::Actor,
    place: &ActorPlace<'_>,
) {
    build_actor_pass::<T, false>(pass, actor, place);
}

/// Dispatches one actor. Every arm is out of line, so walking frames and
/// skipping hidden actors never sets up the larger leaf stack frames.
#[inline(always)]
fn build_actor_pass<T: TextureContext + ?Sized, const FMA: bool>(
    pass: &mut ComposePass<'_, T>,
    actor: &actors::Actor,
    place: &ActorPlace<'_>,
) {
    match actor {
        actors::Actor::Sprite { visible, .. } => {
            if *visible {
                build_sprite_actor_pass::<T, FMA>(pass, actor, place);
            }
        }
        actors::Actor::Text { .. } => build_text_actor_pass::<T, FMA>(pass, actor, place),
        actors::Actor::Mesh { visible, .. } | actors::Actor::ReusableMesh { visible, .. } => {
            if *visible {
                build_mesh_actor_pass::<T, FMA>(pass, actor, place);
            }
        }
        actors::Actor::TexturedMesh { visible, .. }
        | actors::Actor::ReusableTexturedMesh { visible, .. } => {
            if *visible {
                build_textured_mesh_actor_pass::<T, FMA>(pass, actor, place);
            }
        }
        actors::Actor::Frame {
            align,
            offset,
            size,
            children,
            background,
            z,
        } => {
            let rect = place_actor_rect_core(place, *align, *offset, *size);
            let place = ActorPlace {
                parent: rect,
                base_z: place.base_z.saturating_add(*z),
                ..*place
            };
            if let Some(background) = background {
                push_frame_background_pass::<T, FMA>(pass, background, &place);
            }
            build_actor_list_pass::<T, FMA>(pass, children, &place);
        }
        actors::Actor::SharedFrame {
            align,
            offset,
            size,
            children,
            background,
            z,
            tint,
            blend,
        } => {
            let rect = place_actor_rect_core(place, *align, *offset, *size);
            let place = ActorPlace {
                parent: rect,
                base_z: place.base_z.saturating_add(*z),
                style: place.style.child(*tint, *blend),
                x_fold: None,
                ..*place
            };
            if let Some(background) = background {
                push_frame_background_pass::<T, FMA>(pass, background, &place);
            }
            build_actor_list_pass::<T, FMA>(pass, children, &place);
        }
        actors::Actor::RetainedFrame { visible, .. } => {
            if *visible {
                build_retained_frame_actor_pass::<T, FMA>(pass, actor, place);
            }
        }
        actors::Actor::Camera {
            view_proj,
            children,
        } => {
            let camera = push_camera(pass.cameras, place.project(view_proj));
            build_actor_list_pass::<T, FMA>(pass, children, &ActorPlace { camera, ..*place });
        }
        actors::Actor::SharedTransform { .. } => {
            build_shared_transform_actor_pass::<T, FMA>(pass, actor, place);
        }
        actors::Actor::SharedCamera {
            view_proj,
            children,
        } => {
            let camera = push_camera(pass.cameras, *view_proj);
            let place = ActorPlace {
                parent: SmRect {
                    x: 0.0,
                    y: 0.0,
                    w: pass.m.right - pass.m.left,
                    h: pass.m.top - pass.m.bottom,
                },
                camera,
                x_fold: None,
                camera_prefix: None,
                ..*place
            };
            build_actor_list_pass::<T, FMA>(pass, children, &place);
        }
        actors::Actor::CameraPush { .. } | actors::Actor::CameraPop => {}
        actors::Actor::Shadow { len, color, child } => {
            let start = pass.out.len();
            build_actor_pass::<T, FMA>(pass, child, place);
            if has_shadow(*len) {
                push_shadow_actor(pass, start, *len, *color, place.style);
            }
        }
    }
}

#[inline(never)]
fn push_shadow_actor<T: TextureContext + ?Sized>(
    pass: &mut ComposePass<'_, T>,
    start: usize,
    len: [f32; 2],
    color: [f32; 4],
    style: ComposeStyle,
) {
    let end = pass.out.len();
    let native_sprite = pass.out.items[start..end]
        .iter()
        .all(|item| item.vertex_color_encoding == actors::VertexColorEncoding::RageVColor);
    push_shadow_objects_for_range(
        pass.out,
        pass.sprite_instances,
        &mut pass.scratch.recycled_text_mesh_vertices,
        start,
        end,
        len,
        if native_sprite {
            color
        } else {
            mul_rgba(color, style.tint)
        },
    );
}

#[inline(always)]
#[allow(
    unsafe_code,
    reason = "FMA dispatch is hoisted once per composition pass"
)]
fn build_shared_transform_actor_pass<T: TextureContext + ?Sized, const FMA: bool>(
    pass: &mut ComposePass<'_, T>,
    actor: &actors::Actor,
    place: &ActorPlace<'_>,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if FMA {
        #[inline(never)]
        #[target_feature(enable = "fma")]
        #[allow(unsafe_code, reason = "caller entered the pass after runtime FMA detection")]
        unsafe fn fused<T: TextureContext + ?Sized>(
            pass: &mut ComposePass<'_, T>,
            actor: &actors::Actor,
            place: &ActorPlace<'_>,
        ) {
            build_shared_transform_actor_core::<T, true>(pass, actor, place);
        }
        // SAFETY: `FMA` is true only inside the FMA pass after runtime detection.
        return unsafe { fused(pass, actor, place) };
    }
    #[inline(never)]
    fn portable<T: TextureContext + ?Sized>(
        pass: &mut ComposePass<'_, T>,
        actor: &actors::Actor,
        place: &ActorPlace<'_>,
    ) {
        build_shared_transform_actor_core::<T, false>(pass, actor, place);
    }
    portable(pass, actor, place);
}

#[inline(always)]
fn build_shared_transform_actor_core<T: TextureContext + ?Sized, const FMA: bool>(
    pass: &mut ComposePass<'_, T>,
    actor: &actors::Actor,
    place: &ActorPlace<'_>,
) {
    let actors::Actor::SharedTransform {
        transform,
        source_view_proj,
        children,
        isolate_order,
        z,
        tint,
        blend,
    } = actor
    else {
        return;
    };
    let active = pass
        .cameras
        .get(place.camera as usize)
        .copied()
        .unwrap_or(Matrix4::IDENTITY);
    let root = active * *transform;
    let prefix = root * source_view_proj.inverse();
    let camera = push_camera(pass.cameras, root);
    let start = pass.out.len();
    let first_order = *pass.order_counter;
    let layer = place.base_z.saturating_add(*z);
    build_actor_list_pass::<T, FMA>(
        pass,
        children,
        &ActorPlace {
            base_z: layer,
            camera,
            style: place.style.child(*tint, *blend),
            camera_prefix: Some(&prefix),
            ..*place
        },
    );
    if *isolate_order {
        // Reuse the frame's prewarmed sort scratch. Only this already
        // emitted subtree is visited; no new payloads or storage exist.
        let items = &mut pass.out.items[start..];
        sort_draw_items(items, pass.scratch);
        for (index, item) in items.iter_mut().enumerate() {
            item.z = layer;
            item.order = first_order.saturating_add(saturating_u32(index));
        }
    }
}

#[inline(always)]
#[allow(
    unsafe_code,
    reason = "FMA dispatch is hoisted once per composition pass"
)]
fn build_retained_frame_actor_pass<T: TextureContext + ?Sized, const FMA: bool>(
    pass: &mut ComposePass<'_, T>,
    actor: &actors::Actor,
    place: &ActorPlace<'_>,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if FMA {
        #[inline(never)]
        #[target_feature(enable = "fma")]
        #[allow(unsafe_code, reason = "caller entered the pass after runtime FMA detection")]
        unsafe fn fused<T: TextureContext + ?Sized>(
            pass: &mut ComposePass<'_, T>,
            actor: &actors::Actor,
            place: &ActorPlace<'_>,
        ) {
            build_retained_frame_actor_core::<T, true>(pass, actor, place);
        }
        // SAFETY: `FMA` is true only inside the FMA pass after runtime detection.
        return unsafe { fused(pass, actor, place) };
    }
    #[inline(never)]
    fn portable<T: TextureContext + ?Sized>(
        pass: &mut ComposePass<'_, T>,
        actor: &actors::Actor,
        place: &ActorPlace<'_>,
    ) {
        build_retained_frame_actor_core::<T, false>(pass, actor, place);
    }
    portable(pass, actor, place);
}

#[inline(always)]
fn build_retained_frame_actor_core<T: TextureContext + ?Sized, const FMA: bool>(
    pass: &mut ComposePass<'_, T>,
    actor: &actors::Actor,
    place: &ActorPlace<'_>,
) {
    let actors::Actor::RetainedFrame {
        align,
        offset,
        size,
        frame,
        z,
        tint,
        blend,
        visible: _,
    } = actor
    else {
        return;
    };
    let rect = place_actor_rect_core(place, *align, *offset, *size);
    let layer = place.base_z.saturating_add(*z);
    let child_style = place.style.child(*tint, *blend);
    // Draw items name their camera, and nothing else in them depends on it.
    let cacheable = pass.masks.is_empty();
    let key = retained_frame_key(frame.id(), rect, pass.m, layer, child_style);
    let stamp = if frame.is_live() {
        (frame.revision(), pass.texture_cache.generation)
    } else {
        (0, 0)
    };

    let child_place = ActorPlace {
        parent: rect,
        base_z: layer,
        style: child_style,
        x_fold: None,
        ..*place
    };

    let mut visit_pos = None;
    if cacheable {
        let cache = &mut pass.scratch.retained_frames;
        let (pos, slot_idx) = cache.lookup_slot(&key);
        visit_pos = Some(pos);
        if let Some(slot_idx) = slot_idx
            && cache.entries[slot_idx].cached.stamp == stamp
        {
            cache.stats.hits = cache.stats.hits.saturating_add(1);
            let pass_number = cache.pass;
            let slot = &mut cache.entries[slot_idx];
            slot.used = pass_number;
            if slot.cached.gaps.is_empty() {
                append_retained_frame_core(
                    &slot.cached,
                    place.camera,
                    pass.order_counter,
                    pass.out,
                    pass.sprite_instances,
                );
                return;
            }
            // Composing a child borrows the whole pass. `slot.used` stays set
            // on the slot so nested frames cannot treat it as stale.
            let kept = std::mem::take(&mut slot.cached);
            append_retained_frame_around_moving_pass::<T, FMA>(
                pass,
                &kept,
                frame.children(),
                &child_place,
            );
            if let Some(slot) = pass
                .scratch
                .retained_frames
                .entries
                .get_mut(slot_idx)
                .filter(|slot| slot.key == key)
            {
                slot.cached = kept;
            }
            return;
        }
        cache.stats.misses = cache.stats.misses.saturating_add(1);
    }

    let start = [pass.out.len(), pass.sprite_instances.len()];
    let camera_start = pass.cameras.len();
    let mask_start = pass.masks.len();
    let mut moving = std::mem::take(&mut pass.scratch.retained_frames.moving);
    moving.clear();
    let mut sequence = ActorSequenceState::new(place.camera);
    let mut compose = |pass: &mut ComposePass<'_, T>, children: &[actors::Actor]| {
        build_actor_sequence_pass::<T, FMA>(pass, children, None, &mut sequence, child_place);
        [pass.out.len(), pass.sprite_instances.len()]
    };
    let mut next = 0;
    for &child in frame.moving() {
        let index = child as usize;
        let start = compose(pass, &frame.children()[next..index]);
        next = index + 1;
        let end = compose(pass, &frame.children()[index..next]);
        moving.push(MovingOutput { child, start, end });
    }
    compose(pass, &frame.children()[next..]);

    if cacheable && pass.cameras.len() == camera_start && pass.masks.len() == mask_start {
        retain_composed_frame(pass, key, stamp, start, &moving, visit_pos);
    }
    pass.scratch.retained_frames.moving = moving;
}

/// Keeps what a fragment composed since `start` for the next passes.
fn retain_composed_frame<T: TextureContext + ?Sized>(
    pass: &mut ComposePass<'_, T>,
    key: RetainedFrameKey,
    stamp: (u64, u64),
    start: [usize; 2],
    moving: &[MovingOutput],
    visit_pos: Option<usize>,
) {
    // Release any recycled `RetainedFrame` `Reusable` buffers before
    // `capture_retained_frame` mutates `own_vertices` via `Arc::get_mut`.
    pass.scratch.recycled_geometries.clear_reusable();
    let cache = &mut pass.scratch.retained_frames;
    let slot_idx = if let Some(&existing) = cache.index.get(&key) {
        usize::from(existing)
    } else if cache.entries.len() < MAX_RETAINED_FRAME_ENTRIES {
        let idx = cache.entries.len();
        cache.entries.push(RetainedFrameSlot {
            key,
            used: cache.pass,
            cached: CachedRetainedFrame::default(),
        });
        cache.index.insert(key, idx as u8);
        idx
    } else {
        let Some(evict_idx) = cache.choose_eviction_slot(&key, stamp) else {
            cache.stats.saturated = cache.stats.saturated.saturating_add(1);
            return;
        };
        let old_key = cache.entries[evict_idx].key;
        cache.index.remove(&old_key);
        cache.entries[evict_idx].key = key;
        cache.index.insert(key, evict_idx as u8);
        evict_idx
    };
    let slot = &mut cache.entries[slot_idx];
    slot.used = cache.pass;
    slot.cached.stamp = stamp;
    if capture_retained_frame(
        &mut slot.cached,
        pass.out,
        pass.sprite_instances,
        pass.actor_meshes,
        start,
        moving,
    )
    .is_none()
    {
        cache.remove_slot(slot_idx);
    } else if let Some(pos) = visit_pos {
        cache.record_visit(pos, slot_idx as u8);
    }
}

fma_pass_leaf! {
    fn push_frame_background_pass = frame_background_core<T>(
        pass: &mut ComposePass<'_, T>,
        background: &actors::Background,
        place: &ActorPlace<'_>,
    )
}

#[inline(always)]
fn frame_background_core<T: TextureContext + ?Sized>(
    pass: &mut ComposePass<'_, T>,
    background: &actors::Background,
    place: &ActorPlace<'_>,
) {
    let (is_solid, texture_name, tint) = match background {
        actors::Background::Color(color) => (true, "__white", *color),
        actors::Background::Texture(texture) => (false, &**texture, [1.0; 4]),
    };
    push_sprite_passes(
        pass.out,
        pass.sprite_instances,
        pass.order_counter,
        place.base_z,
        place.camera,
        place.parent,
        pass.m,
        is_solid,
        &[tint],
        None,
        None,
        None,
        false,
        false,
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        BlendMode::Alpha,
        0.0,
        0.0,
        0.0,
        [0.0, 0.0],
        0.0,
        [0.0, 0.0],
        [0.0, 1.0],
        None,
        None,
        &mut TextureLookup::new(pass.texture_cache, pass.texture_ctx, texture_name),
        pass.total_elapsed,
        |_, _, _, _, _, _, _| {},
    );
}

fma_pass_leaf! {
    fn build_mesh_actor_pass = mesh_actor_core<T>(
        pass: &mut ComposePass<'_, T>,
        actor: &actors::Actor,
        place: &ActorPlace<'_>,
    )
}

#[inline(always)]
fn mesh_actor_core<T: TextureContext + ?Sized>(
    pass: &mut ComposePass<'_, T>,
    actor: &actors::Actor,
    place: &ActorPlace<'_>,
) {
    let (align, offset, size, tint, encoding, blend, z) = match actor {
        actors::Actor::Mesh {
            align,
            offset,
            size,
            tint,
            vertex_color_encoding,
            vertices,
            visible: _,
            blend,
            z,
        } => {
            if vertices.is_empty() {
                return;
            }
            (
                align,
                offset,
                size,
                tint,
                *vertex_color_encoding,
                *blend,
                *z,
            )
        }
        actors::Actor::ReusableMesh {
            align,
            offset,
            size,
            tint,
            vertex_color_encoding,
            vertices,
            vertex_range,
            visible: _,
            blend,
            z,
        } => {
            if vertices.is_empty()
                || vertex_range
                    .as_ref()
                    .is_some_and(|range| range.is_empty() || range.end > vertices.len())
            {
                return;
            }
            (
                align,
                offset,
                size,
                tint,
                *vertex_color_encoding,
                *blend,
                *z,
            )
        }
        _ => return,
    };
    let tint = mul_rgba(place.style.tint, *tint);
    if encoding != actors::VertexColorEncoding::Float && tint[3] <= 0.0 {
        return;
    }

    let rect = place_actor_rect_core(place, *align, *offset, *size);
    let transform = scaled_translation(
        Vector3::new(pass.m.left + rect.x, pass.m.top - rect.y, 0.0),
        1.0,
        -1.0,
    );

    let order = *pass.order_counter;
    *pass.order_counter = order.saturating_add(1);
    pass.out.push_mesh(
        renderer::INVALID_TEXTURE_HANDLE,
        order,
        place.base_z.saturating_add(z),
        place.style.blend.unwrap_or(blend),
        place.camera,
        MeshPayload {
            transform,
            tint,
            vertices: match actor {
                actors::Actor::Mesh { vertices, .. } => MeshVertices::Shared(Arc::clone(vertices)),
                actors::Actor::ReusableMesh {
                    vertices,
                    vertex_range: Some(range),
                    ..
                } => MeshVertices::ReusableRange(Arc::clone(vertices), range.clone()),
                actors::Actor::ReusableMesh { vertices, .. } => {
                    MeshVertices::Reusable(Arc::clone(vertices))
                }
                _ => return,
            },
        },
    );
    pass.out.encode_vertex_colors(pass.out.len() - 1, encoding);
}

fma_pass_leaf! {
    fn build_sprite_actor_pass = sprite_actor_core<T>(
        pass: &mut ComposePass<'_, T>,
        actor: &actors::Actor,
        place: &ActorPlace<'_>,
    )
}

/// Composes one visible sprite; the caller has already skipped hidden ones.
#[inline(always)]
fn sprite_actor_core<T: TextureContext + ?Sized>(
    pass: &mut ComposePass<'_, T>,
    actor: &actors::Actor,
    place: &ActorPlace<'_>,
) {
    let actors::Actor::Sprite {
        align,
        offset,
        world_z,
        size,
        source,
        tint,
        z,
        cell,
        grid,
        uv_rect,
        visible: _,
        flip_x,
        flip_y,
        cropleft,
        cropright,
        croptop,
        cropbottom,
        blend,
        mask_source,
        mask_dest,
        glow,
        fadeleft,
        faderight,
        fadetop,
        fadebottom,
        rot_z_deg,
        rot_x_deg,
        rot_y_deg,
        skew,
        local_offset,
        local_offset_rot_sin_cos,
        texcoordvelocity,
        animate,
        state_delay,
        scale,
        shadow_len,
        shadow_color,
        effect,
        vertex_color_encoding,
    } = actor
    else {
        return;
    };
    let Some((is_solid, is_static, texture_name)) =
        resolved_sprite_source(source, pass.actor_textures)
    else {
        return;
    };
    let style = place.style;
    let texture_handle = sprite_source_handle(source, pass.texture_cache.generation);
    let mut texture = TextureLookup::new_with_static(
        pass.texture_cache,
        pass.texture_ctx,
        texture_name,
        is_static,
    );

    let mut chosen_cell = *cell;
    let mut chosen_grid = *grid;

    let render_target_size = match source {
        actors::SpriteSource::RenderTarget { size, .. } => Some(*size),
        _ => None,
    };
    if !is_solid && render_target_size.is_none() && uv_rect.is_none() {
        let (cols, rows) = grid.unwrap_or_else(|| texture.sheet());
        chosen_grid = Some((cols, rows));
        let total = cols.saturating_mul(rows).max(1);

        let start_linear: u32 = match *cell {
            Some((cx, cy)) if cy != u32::MAX => {
                let cx = cx.min(cols.saturating_sub(1));
                let cy = cy.min(rows.saturating_sub(1));
                cy.saturating_mul(cols).saturating_add(cx)
            }
            Some((i, _)) => i,
            None => 0,
        };

        if *animate && *state_delay > 0.0 && total > 1 {
            let steps = (pass.total_elapsed / *state_delay) as u32;
            let idx = (start_linear + (steps % total)) % total;
            chosen_cell = Some((idx, u32::MAX));
        } else if chosen_cell.is_none() && total > 1 {
            chosen_cell = Some((0, u32::MAX));
        }
    }

    let mut effect_tint = *tint;
    let mut effect_scale = *scale;
    let mut effect_rot = [*rot_x_deg, *rot_y_deg, *rot_z_deg];
    if effect.mode != anim::EffectMode::None {
        apply_effect_to_sprite(
            effect,
            pass.total_elapsed,
            &mut effect_tint,
            &mut effect_scale,
            &mut effect_rot,
        );
    }
    clamp_effect_output(&mut effect_tint, &mut effect_scale);
    effect_tint = mul_rgba(effect_tint, style.tint);

    let resolved_size = resolve_sprite_size_like_sm(
        *size,
        is_solid,
        *uv_rect,
        chosen_cell,
        chosen_grid,
        effect_scale,
        &mut texture,
        render_target_size,
    );

    let rect = place_actor_rect_core(place, *align, *offset, resolved_size);
    if *mask_source {
        pass.masks.push(sm_rect_to_world_edges(rect, pass.m));
        if !*mask_dest {
            return;
        }
    }
    if *mask_dest && pass.masks.is_empty() {
        return;
    }

    let mut passes = [effect_tint, [0.0; 4]];
    let pass_count = if glow[3] > 0.0001 {
        passes[1] = mul_rgba(*glow, style.tint);
        2
    } else {
        1
    };
    let layer = place.base_z.saturating_add(*z);
    let masks = &*pass.masks;
    let recycled_vertices = &mut pass.scratch.recycled_text_mesh_vertices;
    push_sprite_passes(
        pass.out,
        pass.sprite_instances,
        pass.order_counter,
        layer,
        place.camera,
        rect,
        pass.m,
        is_solid,
        &passes[..pass_count],
        *uv_rect,
        chosen_cell,
        chosen_grid,
        *flip_x,
        *flip_y,
        *cropleft,
        *cropright,
        *croptop,
        *cropbottom,
        *fadeleft,
        *faderight,
        *fadetop,
        *fadebottom,
        style.blend.unwrap_or(*blend),
        effect_rot[0],
        effect_rot[1],
        effect_rot[2],
        *skew,
        *world_z,
        *local_offset,
        *local_offset_rot_sin_cos,
        *texcoordvelocity,
        texture_handle,
        &mut texture,
        pass.total_elapsed,
        |out, sprite_instances, order_counter, before, before_sprite, first_order, glow_pass| {
            if *mask_dest {
                clip_objects_range_to_world_masks(
                    out,
                    sprite_instances,
                    before,
                    before_sprite,
                    masks,
                    recycled_vertices,
                );
                // Clipping can drop, keep, or split the draw.
                *order_counter = first_order;
                for item in &mut out.items[before..] {
                    item.z = layer;
                    item.order = *order_counter;
                    *order_counter = order_counter.saturating_add(1);
                }
            }
            out.encode_vertex_colors(before, *vertex_color_encoding);
            if !glow_pass && has_shadow(*shadow_len) {
                let end = out.len();
                push_shadow_objects_for_range(
                    out,
                    sprite_instances,
                    recycled_vertices,
                    before,
                    end,
                    *shadow_len,
                    if *vertex_color_encoding == actors::VertexColorEncoding::RageVColor {
                        *shadow_color
                    } else {
                        mul_rgba(*shadow_color, style.tint)
                    },
                );
            }
        },
    );
}

fma_pass_leaf! {
    fn build_text_actor_pass = text_actor_core<T>(
        pass: &mut ComposePass<'_, T>,
        actor: &actors::Actor,
        place: &ActorPlace<'_>,
    )
}

#[inline(always)]
fn text_actor_core<T: TextureContext + ?Sized>(
    pass: &mut ComposePass<'_, T>,
    actor: &actors::Actor,
    place: &ActorPlace<'_>,
) {
    let actors::Actor::Text {
        align,
        offset,
        local_transform,
        color,
        stroke_color,
        font,
        content,
        attributes,
        align_text,
        z,
        scale,
        fit_width,
        fit_height,
        line_spacing,
        wrap_width_pixels,
        max_width,
        max_height,
        max_w_pre_zoom,
        max_h_pre_zoom,
        jitter,
        distortion,
        clip,
        glyph_crop,
        mask_dest,
        blend,
        shadow_len,
        shadow_color,
        glow: _,
        effect,
    } = actor
    else {
        return;
    };
    let ActorPlace {
        parent,
        base_z,
        camera,
        style,
        x_fold,
        camera_prefix: _,
    } = *place;
    let known_font = pass.font(*font);
    let (m, fonts, texture_ctx) = (pass.m, pass.fonts, pass.texture_ctx);
    let total_elapsed = pass.total_elapsed;
    let texture_generation = pass.texture_cache.generation;
    let masks = &*pass.masks;
    let scratch = &mut *pass.scratch;
    let order_counter = &mut *pass.order_counter;
    let out = &mut *pass.out;
    let sprite_instances = &mut *pass.sprite_instances;
    if *mask_dest && masks.is_empty() {
        return;
    }
    if let Some(fm) = known_font {
        let frame_inline = matches!(content, actors::TextContent::FrameInline { .. });
        let resolved = pass.text_cache.get_or_build(
            fm,
            fonts,
            content,
            *wrap_width_pixels,
            *line_spacing,
            *align_text,
        );
        let layout = resolved.layout;
        let prepared_meshes = resolved.prepared_meshes;
        if layout.lines.is_empty() {
            return;
        }
        let visible_glyphs = attributes.visible_glyphs(layout.glyphs.len());
        if visible_glyphs == 0 {
            return;
        }
        let partial_text = visible_glyphs < layout.glyphs.len();
        let glyph_range = text_glyph_crop_range(*glyph_crop, layout.glyphs.len());
        if glyph_range.as_ref().is_some_and(|range| range.is_empty()) {
            return;
        }
        let mut effect_color = *color;
        let mut effect_scale = x_fold.map_or(*scale, |fold| fold.text_scale(*scale));
        if effect.mode != anim::EffectMode::None {
            apply_effect_to_text(effect, total_elapsed, &mut effect_color, &mut effect_scale);
        }
        clamp_effect_output(&mut effect_color, &mut effect_scale);
        effect_color = mul_rgba(effect_color, style.tint);
        let mut stroke_rgba = stroke_color
            .map(|color| mul_rgba(color, style.tint))
            .unwrap_or(fm.default_stroke_color);
        stroke_rgba[3] *= effect_color[3];
        let actor_blend = style.blend.unwrap_or(*blend);
        let needs_stroke = stroke_rgba[3] > 0.0 && !fm.stroke_texture_map.is_empty();
        let clip_world = (*clip).map(|[x, y, w, h]| {
            sm_rect_to_world_edges(
                SmRect {
                    x: parent.x + x,
                    y: parent.y + y,
                    w,
                    h,
                },
                m,
            )
        });
        let before = out.len();
        let before_sprite = sprite_instances.len();
        let layer = base_z.saturating_add(*z);
        let end = if let Some(placement) = resolve_text_layout_placement(
            layout,
            effect_scale,
            *fit_width,
            *fit_height,
            *max_width,
            *max_height,
            *max_w_pre_zoom,
            *max_h_pre_zoom,
            parent,
            *align,
            place.offset(*offset),
        ) {
            let transform = text_world_transform(&placement, local_transform, m);
            let text_distortion = distortion.max(0.0);
            let transient_frame_inline = frame_inline
                && prepared_meshes
                    .and_then(|meshes| meshes.batches(*align_text, false))
                    .is_none();
            if !transient_frame_inline
                && attributes.as_slice().is_empty()
                && !*jitter
                && text_distortion <= 1e-6
                && glyph_range.is_none()
            {
                push_resolved_text_mesh_batches(
                    out,
                    layout,
                    prepared_meshes,
                    *align_text,
                    false,
                    partial_text.then(|| TextMeshReveal {
                        glyphs: &layout.glyphs[..visible_glyphs],
                        recycled_vertices: &mut scratch.recycled_text_mesh_vertices,
                    }),
                    &transform,
                    [1.0; 4],
                    texture_generation,
                    texture_ctx,
                );
                if let Some(clip_world) = clip_world {
                    clip_objects_range_to_world_rect(
                        out,
                        sprite_instances,
                        before,
                        before_sprite,
                        clip_world,
                        &mut scratch.recycled_text_mesh_vertices,
                    );
                }
                if needs_stroke {
                    let stroke_start = out.len();
                    let stroke_start_sprite = sprite_instances.len();
                    push_resolved_text_mesh_batches(
                        out,
                        layout,
                        prepared_meshes,
                        *align_text,
                        true,
                        partial_text.then(|| TextMeshReveal {
                            glyphs: &layout.glyphs[..visible_glyphs],
                            recycled_vertices: &mut scratch.recycled_text_mesh_vertices,
                        }),
                        &transform,
                        stroke_rgba,
                        texture_generation,
                        texture_ctx,
                    );
                    if let Some(clip_world) = clip_world {
                        clip_objects_range_to_world_rect(
                            out,
                            sprite_instances,
                            stroke_start,
                            stroke_start_sprite,
                            clip_world,
                            &mut scratch.recycled_text_mesh_vertices,
                        );
                    }
                    // Reserve these slots before masking and final metadata assignment.
                    *order_counter += (out.len() - stroke_start) as u32;
                }
            } else {
                let (builders, recycled_vertices, attr_scratch) =
                    scratch.transient_text_mesh_scratch();
                transient_text_mesh_core(
                    layout,
                    visible_glyphs,
                    *align_text,
                    attributes.as_slice(),
                    jitter.then(|| (total_elapsed * 8.0) as u32),
                    text_distortion,
                    false,
                    glyph_range.as_ref(),
                    builders,
                    recycled_vertices,
                    attr_scratch,
                );
                push_transient_text_mesh_builders(
                    out,
                    layout,
                    builders,
                    &transform,
                    [1.0; 4],
                    texture_generation,
                    texture_ctx,
                );
                if let Some(clip_world) = clip_world {
                    clip_objects_range_to_world_rect(
                        out,
                        sprite_instances,
                        before,
                        before_sprite,
                        clip_world,
                        recycled_vertices,
                    );
                }
                if needs_stroke {
                    let stroke_start = out.len();
                    let stroke_start_sprite = sprite_instances.len();
                    if transient_frame_inline
                        || partial_text
                        || text_distortion > 1e-6
                        || glyph_range.is_some()
                    {
                        transient_text_mesh_core(
                            layout,
                            visible_glyphs,
                            *align_text,
                            &[],
                            None,
                            text_distortion,
                            true,
                            glyph_range.as_ref(),
                            builders,
                            recycled_vertices,
                            attr_scratch,
                        );
                        push_transient_text_mesh_builders(
                            out,
                            layout,
                            builders,
                            &transform,
                            stroke_rgba,
                            texture_generation,
                            texture_ctx,
                        );
                    } else {
                        push_resolved_text_mesh_batches(
                            out,
                            layout,
                            prepared_meshes,
                            *align_text,
                            true,
                            None,
                            &transform,
                            stroke_rgba,
                            texture_generation,
                            texture_ctx,
                        );
                    }
                    if let Some(clip_world) = clip_world {
                        clip_objects_range_to_world_rect(
                            out,
                            sprite_instances,
                            stroke_start,
                            stroke_start_sprite,
                            clip_world,
                            recycled_vertices,
                        );
                    }
                    // Reserve these slots before masking and final metadata assignment.
                    *order_counter += (out.len() - stroke_start) as u32;
                }
            }
            out.len()
        } else {
            before
        };
        if *mask_dest {
            clip_objects_range_to_world_masks(
                out,
                sprite_instances,
                before,
                before_sprite,
                masks,
                &mut scratch.recycled_text_mesh_vertices,
            );
        }
        for obj in out.items.iter_mut().take(end).skip(before) {
            obj.z = layer;
            obj.order = {
                let o = *order_counter;
                *order_counter += 1;
                o
            };
            obj.blend = actor_blend;
            obj.camera = camera;
            if obj.kind == DrawKind::TexturedMesh {
                let payload = out.textured_meshes[obj.payload_index as usize]
                    .as_mut()
                    .expect("draw item references live textured-mesh payload");
                let instance = &mut payload.instance;
                instance.tint[0] *= effect_color[0];
                instance.tint[1] *= effect_color[1];
                instance.tint[2] *= effect_color[2];
                instance.tint[3] *= effect_color[3];
            }
        }
        if has_shadow(*shadow_len) {
            push_shadow_objects_for_range(
                out,
                sprite_instances,
                &mut scratch.recycled_text_mesh_vertices,
                before,
                end,
                *shadow_len,
                mul_rgba(*shadow_color, style.tint),
            );
        }
    }
}

/* ======================= LAYOUT HELPERS ======================= */

#[inline(always)]
fn resolve_sprite_size_like_sm<T: TextureContext + ?Sized>(
    size: [SizeSpec; 2],
    is_solid: bool,
    _uv_rect: Option<[f32; 4]>,
    cell: Option<(u32, u32)>,
    grid: Option<(u32, u32)>,
    scale: [f32; 2],
    texture: &mut TextureLookup<'_, T>,
    native_size: Option<[f32; 2]>,
) -> [SizeSpec; 2] {
    use SizeSpec::Px;

    #[inline(always)]
    fn native_dims<T: TextureContext + ?Sized>(
        is_solid: bool,
        cell: Option<(u32, u32)>,
        grid: Option<(u32, u32)>,
        texture: &mut TextureLookup<'_, T>,
    ) -> (f32, f32) {
        if is_solid {
            return (1.0, 1.0);
        }
        let Some(meta) = texture.dims() else {
            return (0.0, 0.0);
        };
        let (mut tw, mut th) = (meta.w as f32, meta.h as f32);
        if cell.is_some() {
            let (gc, gr) = grid.unwrap_or_else(|| texture.sheet());
            let cols = gc.max(1);
            let rows = gr.max(1);
            tw /= cols as f32;
            th /= rows as f32;
        }
        (tw, th)
    }

    let (w, h) = match (size[0], size[1]) {
        (Px(w), Px(h)) if w == 0.0 && h == 0.0 => (w, h),
        (Px(w), Px(h)) if w > 0.0 && h == 0.0 => (w, h),
        (Px(w), Px(h)) if w == 0.0 && h > 0.0 => (w, h),
        _ => return size,
    };

    let (nw, nh) = native_size.map_or_else(
        || native_dims(is_solid, cell, grid, texture),
        |size| (size[0], size[1]),
    );
    let aspect = if nw > 0.0 && nh > 0.0 { nh / nw } else { 1.0 };

    if w == 0.0 && h == 0.0 {
        [Px(nw * scale[0]), Px(nh * scale[1])]
    } else if h == 0.0 {
        [Px(w), Px(w * aspect)]
    } else {
        let inv_aspect = if aspect > 0.0 { 1.0 / aspect } else { 1.0 };
        [Px(h * inv_aspect), Px(h)]
    }
}

#[inline(always)]
fn place_rect(parent: SmRect, align: [f32; 2], offset: [f32; 2], size: [SizeSpec; 2]) -> SmRect {
    let w = match size[0] {
        SizeSpec::Px(w) => w,
        SizeSpec::Fill => parent.w,
    };
    let h = match size[1] {
        SizeSpec::Px(h) => h,
        SizeSpec::Fill => parent.h,
    };
    let rx = parent.x;
    let ry = parent.y;
    let ax = align[0];
    let ay = align[1];
    SmRect {
        x: ax.mul_add(-w, rx + offset[0]),
        y: ay.mul_add(-h, ry + offset[1]),
        w,
        h,
    }
}

#[inline(always)]
fn calculate_uvs<T: TextureContext + ?Sized>(
    uv_rect: Option<[f32; 4]>,
    cell: Option<(u32, u32)>,
    grid: Option<(u32, u32)>,
    flip_x: bool,
    flip_y: bool,
    cl: f32,
    cr: f32,
    ct: f32,
    cb: f32,
    texcoordvelocity: Option<[f32; 2]>,
    texture: &mut TextureLookup<'_, T>,
    total_elapsed: f32,
) -> ([f32; 2], [f32; 2]) {
    let (mut uv_scale, mut uv_offset) = if let Some([u0, v0, u1, v1]) = uv_rect {
        let du = (u1 - u0).abs().max(1e-6);
        let dv = (v1 - v0).abs().max(1e-6);
        ([du, dv], [u0.min(u1), v0.min(v1)])
    } else if let Some((cx, cy)) = cell {
        let (gc, gr) = grid.unwrap_or_else(|| texture.sheet());
        let cols = gc.max(1);
        let rows = gr.max(1);
        let (col, row) = if cy == u32::MAX {
            let idx = cx;
            (idx % cols, (idx / cols).min(rows.saturating_sub(1)))
        } else {
            (
                cx.min(cols.saturating_sub(1)),
                cy.min(rows.saturating_sub(1)),
            )
        };
        let s = [1.0 / cols as f32, 1.0 / rows as f32];
        let o = [col as f32 * s[0], row as f32 * s[1]];
        (s, o)
    } else {
        ([1.0, 1.0], [0.0, 0.0])
    };

    uv_offset[0] = uv_scale[0].mul_add(cl, uv_offset[0]);
    uv_offset[1] = uv_scale[1].mul_add(ct, uv_offset[1]);
    uv_scale[0] *= (1.0 - cl - cr).max(0.0);
    uv_scale[1] *= (1.0 - ct - cb).max(0.0);

    if flip_x {
        uv_offset[0] += uv_scale[0];
        uv_scale[0] = -uv_scale[0];
    }
    if flip_y {
        uv_offset[1] += uv_scale[1];
        uv_scale[1] = -uv_scale[1];
    }

    if let Some(vel) = texcoordvelocity {
        // Few sprites scroll. A real branch keeps the compiler from always
        // multiplying the unused payload, whose stray bits can be denormal and
        // cost a microcode assist per sprite.
        std::hint::cold_path();
        uv_offset[0] = vel[0].mul_add(total_elapsed, uv_offset[0]);
        uv_offset[1] = vel[1].mul_add(total_elapsed, uv_offset[1]);
    }

    (uv_scale, uv_offset)
}

fn sprite_rotation_matrix(rot_x_deg: f32, rot_y_deg: f32, rot_z_deg: f32) -> Matrix4 {
    // RageMatrixRotationXYZ, conjugated into this presenter's Y-up geometry.
    // Sprite X/Y retain native angles; callers already convert Z to world space.
    // Keep the native coefficients instead of accumulating three matrix products.
    let [x, y, z] = [-rot_x_deg, rot_y_deg, rot_z_deg]
        .map(|degrees| degrees * (std::f32::consts::PI / 180.0));
    let (sx, cx) = (x.sin(), x.cos());
    let (sy, cy) = (y.sin(), y.cos());
    let (sz, cz) = (z.sin(), z.cos());
    Matrix4::from_cols_array(&[
        cz * cy, cz * sy * sx + sz * cx, cz * sy * cx + sz * -sx, 0.0,
        -sz * cy, -sz * sy * sx + cz * cx, -sz * sy * cx + cz * -sx, 0.0,
        -sy, cy * sx, cy * cx, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ])
}

/// Places a sprite whose rotation or skew needs mesh geometry. Out of line
/// because ordinary sprites never build these matrices.
#[inline(never)]
fn sprite_mesh_transform(
    center: Vector3,
    rot_deg: [f32; 3],
    skew: [f32; 2],
    crop_offset: Vector2,
    size: [f32; 2],
) -> Matrix4 {
    let skew_x = Matrix4::from_cols_array(&[
        1.0, 0.0, 0.0, 0.0, skew[0], 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]);
    let skew_y = Matrix4::from_cols_array(&[
        1.0, skew[1], 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]);
    let rotation = if rot_deg[0] != 0.0 || rot_deg[1] != 0.0 {
        sprite_rotation_matrix(rot_deg[0], rot_deg[1], rot_deg[2])
    } else {
        Matrix4::from_rotation_z(rot_deg[2].to_radians())
    };
    Matrix4::from_translation(center)
        * rotation
        * skew_x
        * skew_y
        * Matrix4::from_translation(Vector3::new(crop_offset.x, crop_offset.y, 0.0))
        * Matrix4::from_scale(Vector3::new(size[0], size[1], 1.0))
}

fn sprite_edge_fade(
    crop: [f32; 4],
    visible_size: [f32; 2],
    fade: [f32; 4],
    flips: [bool; 2],
) -> [f32; 4] {
    // Crop and flips cannot make a zero fade nonzero.
    if fade.iter().all(|&value| value <= 0.0) {
        return [0.0; 4];
    }
    // Sprite::DrawPrimitives specifies fades before crop. Negative crop can
    // cancel a fade; opposing fades shrink together to fit the visible area.
    let mut result = std::array::from_fn::<_, 4, _>(|index| {
        (fade[index].clamp(0.0, 1.0) + crop[index].min(0.0)).max(0.0)
    });
    for axis in 0..2 {
        let first = axis * 2;
        let sum = result[first] + result[first + 1];
        if sum > 0.0 && visible_size[axis] < sum {
            let scale = visible_size[axis] / sum;
            result[first] *= scale;
            result[first + 1] *= scale;
        }
        result[first] = (result[first] / visible_size[axis]).clamp(0.0, 1.0);
        result[first + 1] = (result[first + 1] / visible_size[axis]).clamp(0.0, 1.0);
        if flips[axis] {
            result.swap(first, first + 1);
        }
    }
    result
}

// The first tint is diffuse; the optional second tint is glow. Finish each
// visible pass before emitting the next so clipping and diffuse shadows keep
// their original ordering, while both passes reuse the unmodified geometry.
#[inline(always)]
fn push_sprite_passes<T: TextureContext + ?Sized>(
    out: &mut FrameBuilder,
    sprite_instances: &mut Vec<renderer::SpriteInstanceRaw>,
    order_counter: &mut u32,
    layer: i16,
    camera: u8,
    rect: SmRect,
    m: &Metrics,
    is_solid: bool,
    tints: &[[f32; 4]],
    uv_rect: Option<[f32; 4]>,
    cell: Option<(u32, u32)>,
    grid: Option<(u32, u32)>,
    flip_x: bool,
    flip_y: bool,
    cropleft: f32,
    cropright: f32,
    croptop: f32,
    cropbottom: f32,
    fadeleft: f32,
    faderight: f32,
    fadetop: f32,
    fadebottom: f32,
    blend: BlendMode,
    rot_x_deg: f32,
    rot_y_deg: f32,
    rot_z_deg: f32,
    skew: [f32; 2],
    world_z: f32,
    local_offset: [f32; 2],
    local_offset_rot_sin_cos: [f32; 2],
    texcoordvelocity: Option<[f32; 2]>,
    texture_handle: Option<renderer::TextureHandle>,
    texture: &mut TextureLookup<'_, T>,
    total_elapsed: f32,
    mut finish_pass: impl FnMut(
        &mut FrameBuilder,
        &mut Vec<renderer::SpriteInstanceRaw>,
        &mut u32,
        usize,
        usize,
        u32,
        bool,
    ),
) {
    if tints.iter().all(|tint| tint[3] <= 0.0) {
        return;
    }

    let (cl, cr, ct, cb) = clamp_crop_fractions(cropleft, cropright, croptop, cropbottom);

    let (base_center, base_size) = sm_rect_to_world_center_size(rect, m);
    if base_size.x <= 0.0 || base_size.y <= 0.0 {
        return;
    }

    let sx_crop = (1.0 - cl - cr).max(0.0);
    let sy_crop = (1.0 - ct - cb).max(0.0);
    if sx_crop <= 0.0 || sy_crop <= 0.0 {
        return;
    }

    // StepMania parity: crop shifts geometry toward the un-cropped side(s).
    // (This matches Sprite::DrawTexture(), which moves quad vertices instead of the actor.)
    let center_x = ((cl - cr) * base_size.x).mul_add(0.5, base_center.x);
    let center_y = ((cb - ct) * base_size.y).mul_add(0.5, base_center.y);
    let size_x = base_size.x * sx_crop;
    let size_y = base_size.y * sy_crop;
    let (uv_scale, uv_offset) = if is_solid {
        ([1.0, 1.0], [0.0, 0.0])
    } else {
        calculate_uvs(
            uv_rect,
            cell,
            grid,
            flip_x,
            flip_y,
            cl,
            cr,
            ct,
            cb,
            texcoordvelocity,
            texture,
            total_elapsed,
        )
    };

    let texture_handle = match texture_handle {
        Some(handle) => handle,
        None if is_solid => texture.white_handle(),
        None => texture.handle(),
    };

    let edge_fade = sprite_edge_fade(
        [cropleft, cropright, croptop, cropbottom],
        [sx_crop, sy_crop],
        [fadeleft, faderight, fadetop, fadebottom],
        [flip_x, flip_y],
    );
    let has_xy_rotation = rot_x_deg != 0.0 || rot_y_deg != 0.0;
    if has_xy_rotation || skew[0].abs() > f32::EPSILON || skew[1].abs() > f32::EPSILON {
        let offset_sin = local_offset_rot_sin_cos[0];
        let offset_cos = local_offset_rot_sin_cos[1];
        let offset_world = Vector2::new(
            offset_cos.mul_add(local_offset[0], -offset_sin * local_offset[1]),
            offset_sin.mul_add(local_offset[0], offset_cos * local_offset[1]),
        );
        let transform = sprite_mesh_transform(
            Vector3::new(
                base_center.x + offset_world.x,
                base_center.y + offset_world.y,
                world_z,
            ),
            [rot_x_deg, rot_y_deg, rot_z_deg],
            skew,
            Vector2::new(center_x - base_center.x, center_y - base_center.y),
            [size_x, size_y],
        );
        let mut instance = renderer::TexturedMeshInstanceRaw::new(
            transform,
            tints[0],
            uv_scale,
            uv_offset,
            [0.0, 0.0],
            false,
        );
        let vertices = sprite_mesh_vertices(edge_fade);
        for (pass, &tint) in tints.iter().enumerate() {
            if tint[3] <= 0.0 {
                continue;
            }
            let before = out.len();
            let before_sprite = sprite_instances.len();
            instance.tint = tint;
            instance.texture_mask = f32::from(pass != 0);
            let order = *order_counter;
            *order_counter = order.saturating_add(1);
            out.push_textured_mesh(
                texture_handle,
                order,
                layer,
                blend,
                camera,
                TexturedMeshPayload {
                    instance,
                    vertices: PayloadVertices::Shared(Arc::clone(&vertices)),
                    geom_cache_key: renderer::INVALID_TMESH_CACHE_KEY,
                    depth_test: false,
                    depth_write: false,
                    depth_test_on_fail: false,
                    clear_depth: false,
                    clear_depth_after: false,
                    // Changing geometry must not change a Sprite's texture
                    // filtering, addressing, or render-target nearest tag.
                    sampler: Some(renderer::MeshSampler::Texture),
                },
            );
            out.items
                .last_mut()
                .expect("sprite emitted a mesh")
                .sprite_shadow = true;
            finish_pass(
                out,
                sprite_instances,
                order_counter,
                before,
                before_sprite,
                order,
                pass != 0,
            );
        }
        return;
    }

    let (sin_z, cos_z) = if rot_z_deg == 0.0 {
        (0.0, 1.0)
    } else {
        rot_z_deg.to_radians().sin_cos()
    };
    // Sprite::DrawTexture crops local vertices before Actor's rotation. Keep
    // that original pivot when the cropped quad uses the fast sprite path.
    let (center_x, center_y) = if rot_z_deg == 0.0 {
        (center_x, center_y)
    } else {
        let crop_x = center_x - base_center.x;
        let crop_y = center_y - base_center.y;
        (
            cos_z.mul_add(crop_x, -sin_z * crop_y) + base_center.x,
            sin_z.mul_add(crop_x, cos_z * crop_y) + base_center.y,
        )
    };

    let mut instance = renderer::SpriteInstanceRaw {
        center: [center_x, center_y, world_z, 0.0],
        size: [size_x, size_y],
        rot_sin_cos: [sin_z, cos_z],
        tint: tints[0],
        uv_scale,
        uv_offset,
        local_offset,
        local_offset_rot_sin_cos,
        edge_fade,
        texture_mask: 0.0,
    };
    for (pass, &tint) in tints.iter().enumerate() {
        if tint[3] <= 0.0 {
            continue;
        }
        let before = out.len();
        let before_sprite = sprite_instances.len();
        instance.tint = tint;
        instance.texture_mask = f32::from(pass != 0);
        sprite_instances.push(instance);
        let order = *order_counter;
        *order_counter = order.saturating_add(1);
        out.push_sprite(
            texture_handle,
            order,
            layer,
            blend,
            camera,
            before_sprite as u32,
        );
        finish_pass(
            out,
            sprite_instances,
            order_counter,
            before,
            before_sprite,
            order,
            pass != 0,
        );
    }
}

fn sprite_mesh_vertices(edge_fade: [f32; 4]) -> Arc<[renderer::TexturedMeshVertex]> {
    if !edge_fade.iter().any(|&value| value > 0.0) {
        return Arc::clone(unit_sprite_vertices());
    }
    let axis_breaks = |left: f32, right: f32| {
        let mut values = [0.0, 1.0, 1.0, 1.0];
        if left > 0.0 { values[2] = left; }
        if right > 0.0 { values[3] = 1.0 - right; }
        values.sort_unstable_by(f32::total_cmp);
        values
    };
    let xs = axis_breaks(edge_fade[0], edge_fade[1]);
    let ys = axis_breaks(edge_fade[2], edge_fade[3]);
    let vertex = |u: f32, v: f32| {
        let mut alpha: f32 = 1.0;
        for (distance, fade) in [u, 1.0 - u, v, 1.0 - v].into_iter().zip(edge_fade) {
            if fade > 0.0 { alpha = alpha.min((distance / fade).clamp(0.0, 1.0)); }
        }
        renderer::TexturedMeshVertex {
            pos: [u - 0.5, 0.5 - v, 0.0],
            uv: [u, v],
            color: [1.0, 1.0, 1.0, alpha],
            ..renderer::TexturedMeshVertex::default()
        }
    };
    // The sprite shader takes the minimum of four linear edge ramps. At most
    // nine cells reproduce that surface; each corner cell's diagonal follows
    // the meeting of its two ramps. Diffuse/glow share this bounded geometry.
    let mut vertices = [renderer::TexturedMeshVertex::default(); 54];
    let mut count = 0;
    for y in ys.windows(2).filter(|pair| pair[0] < pair[1]) {
        for x in xs.windows(2).filter(|pair| pair[0] < pair[1]) {
            let [a, b, c, d] = [
                vertex(x[0], y[0]), vertex(x[1], y[0]),
                vertex(x[1], y[1]), vertex(x[0], y[1]),
            ];
            let cell = if a.color[3] + c.color[3] >= b.color[3] + d.color[3] {
                [a, b, c, a, c, d]
            } else {
                [a, b, d, b, c, d]
            };
            vertices[count..count + 6].copy_from_slice(&cell);
            count += 6;
        }
    }
    Arc::from(&vertices[..count])
}

fn unit_sprite_vertices() -> &'static Arc<[renderer::TexturedMeshVertex]> {
    static VERTICES: OnceLock<Arc<[renderer::TexturedMeshVertex]>> = OnceLock::new();
    VERTICES.get_or_init(|| {
        let white = [1.0; 4];
        let tex_matrix_scale = [1.0, 1.0];
        Arc::from(
            [
                renderer::TexturedMeshVertex {
                    normal: [0.0; 4],
                    pos: [-0.5, 0.5, 0.0],
                    uv: [0.0, 0.0],
                    color: white,
                    tex_matrix_scale,
                },
                renderer::TexturedMeshVertex {
                    normal: [0.0; 4],
                    pos: [0.5, 0.5, 0.0],
                    uv: [1.0, 0.0],
                    color: white,
                    tex_matrix_scale,
                },
                renderer::TexturedMeshVertex {
                    normal: [0.0; 4],
                    pos: [0.5, -0.5, 0.0],
                    uv: [1.0, 1.0],
                    color: white,
                    tex_matrix_scale,
                },
                renderer::TexturedMeshVertex {
                    normal: [0.0; 4],
                    pos: [-0.5, 0.5, 0.0],
                    uv: [0.0, 0.0],
                    color: white,
                    tex_matrix_scale,
                },
                renderer::TexturedMeshVertex {
                    normal: [0.0; 4],
                    pos: [0.5, -0.5, 0.0],
                    uv: [1.0, 1.0],
                    color: white,
                    tex_matrix_scale,
                },
                renderer::TexturedMeshVertex {
                    normal: [0.0; 4],
                    pos: [-0.5, -0.5, 0.0],
                    uv: [0.0, 1.0],
                    color: white,
                    tex_matrix_scale,
                },
            ]
            .as_slice(),
        )
    })
}

#[inline(always)]
#[must_use]
const fn clamp_crop_fractions(l: f32, r: f32, t: f32, b: f32) -> (f32, f32, f32, f32) {
    (
        l.clamp(0.0, 1.0),
        r.clamp(0.0, 1.0),
        t.clamp(0.0, 1.0),
        b.clamp(0.0, 1.0),
    )
}

#[inline(always)]
#[must_use]
fn lrint_ties_even(v: f32) -> f32 {
    if v.is_finite() {
        v.round_ties_even()
    } else {
        0.0
    }
}

#[inline(always)]
#[must_use]
const fn quantize_up_even_i32(v: i32) -> i32 {
    if v <= 0 {
        0
    } else if (v & 1) != 0 {
        v + 1
    } else {
        v
    }
}

struct TextMeshReveal<'a> {
    glyphs: &'a [CachedGlyph],
    recycled_vertices: &'a mut Vec<Vec<renderer::TexturedMeshVertex>>,
}

#[allow(clippy::too_many_arguments)]
fn push_resolved_text_mesh_batches<T: TextureContext + ?Sized>(
    out: &mut FrameBuilder,
    layout: &CachedTextLayout,
    prepared_meshes: Option<&PreparedTextMeshes>,
    align: actors::TextAlign,
    stroke: bool,
    mut reveal: Option<TextMeshReveal<'_>>,
    transform: &Matrix4,
    tint: [f32; 4],
    texture_generation: u64,
    texture_ctx: &T,
) {
    if reveal.is_none()
        && let Some(batches) = prepared_meshes.and_then(|meshes| meshes.batches(align, stroke))
    {
        push_prepared_text_mesh_batches(
            out,
            layout,
            batches,
            transform,
            tint,
            texture_generation,
            texture_ctx,
        );
        return;
    }
    let batches = if stroke {
        layout.stroke_batches(align)
    } else {
        layout.fill_batches(align)
    };
    if batches.is_empty() || tint[3] <= 0.0 {
        return;
    }
    out.reserve(batches.len());
    for batch in batches {
        let revealed = reveal.as_mut().map(|reveal| {
            let vertex_count = VERTICES_PER_QUAD
                * reveal
                    .glyphs
                    .iter()
                    .filter(|glyph| glyph_mesh_page(glyph, stroke) == Some(batch.texture_page))
                    .count();
            (vertex_count, &mut *reveal.recycled_vertices)
        });
        let (vertices, geom_cache_key) = match revealed {
            // Batches follow the order in which their pages first appear in the text.
            Some((0, _)) => break,
            Some((vertex_count, recycled_vertices)) if vertex_count < batch.vertices.len() => {
                let mut vertices = take_recycled_text_mesh_vertices(recycled_vertices);
                vertices.extend_from_slice(&batch.vertices[..vertex_count]);
                (
                    renderer::TexturedMeshVertices::Transient(vertices),
                    renderer::INVALID_TMESH_CACHE_KEY,
                )
            }
            _ => (
                renderer::TexturedMeshVertices::Shared(Arc::clone(&batch.vertices)),
                batch.geom_cache_key,
            ),
        };
        out.push_textured_mesh(
            layout
                .texture_page(batch.texture_page)
                .texture_handle(texture_generation, texture_ctx),
            0,
            0,
            BlendMode::Alpha,
            0,
            TexturedMeshPayload {
                instance: renderer::TexturedMeshInstanceRaw::new(
                    *transform,
                    tint,
                    [1.0, 1.0],
                    [0.0, 0.0],
                    [0.0, 0.0],
                    false,
                ),
                vertices: PayloadVertices::from_render(vertices),
                geom_cache_key,
                depth_test: false,
                depth_write: false,
                depth_test_on_fail: false,
                clear_depth: false,
                clear_depth_after: false,
                sampler: None,
            },
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn push_prepared_text_mesh_batches<T: TextureContext + ?Sized>(
    out: &mut FrameBuilder,
    layout: &CachedTextLayout,
    batches: &[PreparedTextMeshBatch],
    transform: &Matrix4,
    tint: [f32; 4],
    texture_generation: u64,
    texture_ctx: &T,
) {
    if batches.is_empty() || tint[3] <= 0.0 {
        return;
    }

    out.reserve(batches.len());
    for batch in batches {
        out.push_textured_mesh(
            layout
                .texture_page(batch.texture_page)
                .texture_handle(texture_generation, texture_ctx),
            0,
            0,
            BlendMode::Alpha,
            0,
            TexturedMeshPayload {
                instance: renderer::TexturedMeshInstanceRaw::new(
                    *transform,
                    tint,
                    [1.0, 1.0],
                    [0.0, 0.0],
                    [0.0, 0.0],
                    false,
                ),
                vertices: PayloadVertices::Reusable(Arc::clone(&batch.vertices)),
                geom_cache_key: batch.geom_cache_key,
                depth_test: false,
                depth_write: false,
                depth_test_on_fail: false,
                clear_depth: false,
                clear_depth_after: false,
                sampler: None,
            },
        );
    }
}

fn push_transient_text_mesh_builders<T: TextureContext + ?Sized>(
    out: &mut FrameBuilder,
    layout: &CachedTextLayout,
    builders: &mut Vec<TextMeshBatchBuilder>,
    transform: &Matrix4,
    tint: [f32; 4],
    texture_generation: u64,
    texture_ctx: &T,
) {
    if builders.is_empty() || tint[3] <= 0.0 {
        return;
    }

    out.reserve(builders.len());
    for builder in builders.drain(..) {
        if builder.vertices.is_empty() {
            continue;
        }
        out.push_textured_mesh(
            layout
                .texture_page(builder.texture_page)
                .texture_handle(texture_generation, texture_ctx),
            0,
            0,
            BlendMode::Alpha,
            0,
            TexturedMeshPayload {
                instance: renderer::TexturedMeshInstanceRaw::new(
                    *transform,
                    tint,
                    [1.0, 1.0],
                    [0.0, 0.0],
                    [0.0, 0.0],
                    false,
                ),
                vertices: PayloadVertices::Transient(builder.vertices),
                geom_cache_key: renderer::INVALID_TMESH_CACHE_KEY,
                depth_test: false,
                depth_write: false,
                depth_test_on_fail: false,
                clear_depth: false,
                clear_depth_after: false,
                sampler: None,
            },
        );
    }
}

#[inline(always)]
fn sm_rect_to_world_center_size(rect: SmRect, m: &Metrics) -> (Vector2, Vector2) {
    (
        Vector2::new(
            0.5f32.mul_add(rect.w, m.left + rect.x),
            m.top - 0.5f32.mul_add(rect.h, rect.y),
        ),
        Vector2::new(rect.w, rect.h),
    )
}

#[derive(Clone, Copy, Debug)]
struct WorldRect {
    left: f32,
    right: f32,
    bottom: f32,
    top: f32,
}

#[inline(always)]
fn sm_rect_to_world_edges(rect: SmRect, m: &Metrics) -> WorldRect {
    let left = m.left + rect.x;
    let right = rect.w.mul_add(1.0, left);

    let top = m.top - rect.y;
    let bottom = top - rect.h;

    WorldRect {
        left,
        right,
        bottom,
        top,
    }
}

fn clip_objects_range_to_world_masks(
    objects: &mut FrameBuilder,
    sprite_instances: &mut Vec<renderer::SpriteInstanceRaw>,
    start: usize,
    sprite_start: usize,
    masks: &[WorldRect],
    recycled_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
) {
    if start >= objects.len() {
        return;
    }
    objects.materialize_same_as_in_range(start);
    if masks.is_empty() {
        for index in start..objects.len() {
            let object = objects.take_object(index);
            recycle_transient_object_vertices(object.object_type, recycled_vertices);
        }
        objects.truncate(start);
        sprite_instances.truncate(sprite_start);
        return;
    }
    if let [mask] = masks {
        clip_objects_range_to_world_rect(
            objects,
            sprite_instances,
            start,
            sprite_start,
            *mask,
            recycled_vertices,
        );
        return;
    }
    let len = objects.len();
    let mut write = start;
    for read in start..len {
        let mut object = objects.take_object(read);
        let keep =
            clip_object_to_world_masks(&mut object, sprite_instances, masks, recycled_vertices);
        if keep {
            objects.replace_object(read, object);
            if write != read {
                objects.swap(write, read);
            }
            write += 1;
        } else {
            recycle_transient_object_vertices(object.object_type, recycled_vertices);
        }
    }
    objects.truncate(write);
    compact_sprite_instances_for_range(objects, start, sprite_instances, sprite_start);
}

struct ClippedSpriteObject {
    object_type: EditablePayload,
    sprite: Option<renderer::SpriteInstanceRaw>,
}

#[allow(
    unsafe_code,
    reason = "runtime FMA detection guards the specialized call"
)]
fn object_world_area(
    object_type: &EditablePayload,
    sprite_instances: &[renderer::SpriteInstanceRaw],
) -> f32 {
    match object_type {
        EditablePayload::Sprite(index) => {
            let sprite = sprite_instances[*index as usize];
            (sprite.size[0] * sprite.size[1]).abs()
        }
        EditablePayload::TexturedMesh {
            instance, vertices, ..
        } => {
            let vertices = vertices.as_ref();
            if vertices.len() < 3 {
                return 0.0;
            }
            let transform = instance.transform();
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            if std::arch::is_x86_feature_detected!("fma") {
                // SAFETY: runtime detection checks CPU and OS support for FMA.
                return unsafe { textured_mesh_world_area_fma(vertices, &transform) };
            }
            textured_mesh_world_area_portable(vertices, &transform)
        }
        EditablePayload::Mesh { .. } => 0.0,
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "fma")]
#[allow(unsafe_code, reason = "entered only after runtime FMA detection")]
unsafe fn textured_mesh_world_area_fma(
    vertices: &[renderer::TexturedMeshVertex],
    transform: &Matrix4,
) -> f32 {
    textured_mesh_world_area_portable(vertices, transform)
}

#[inline(always)]
fn textured_mesh_world_area_portable(
    vertices: &[renderer::TexturedMeshVertex],
    transform: &Matrix4,
) -> f32 {
    let mut area = 0.0_f32;
    // Resolve storage once and keep the original triangle/reduction order.
    for triangle in vertices.as_chunks::<3>().0 {
        let p0 = world_xy_3d(transform, triangle[0].pos);
        let p1 = world_xy_3d(transform, triangle[1].pos);
        let p2 = world_xy_3d(transform, triangle[2].pos);
        let a = (p1[1] - p0[1]).mul_add(-(p2[0] - p0[0]), (p1[0] - p0[0]) * (p2[1] - p0[1]));
        area = 0.5f32.mul_add(a.abs(), area);
    }
    area
}

fn clip_object_to_world_masks(
    obj: &mut EditableDraw,
    sprite_instances: &mut [renderer::SpriteInstanceRaw],
    masks: &[WorldRect],
    recycled_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
) -> bool {
    // Every candidate clips the same source in the same world transform.
    // Bounds cost one vertex traversal regardless of the number of masks.
    let textured_mesh_bounds = match &obj.object_type {
        EditablePayload::TexturedMesh {
            instance, vertices, ..
        } => {
            let Some(bounds) = textured_mesh_world_bounds(vertices, instance.transform()) else {
                return false;
            };
            Some(bounds)
        }
        _ => None,
    };
    let mut best_obj: Option<ClippedSpriteObject> = None;
    let mut best_area = -1.0_f32;
    let mut best_is_source = false;
    let mut source_area = None;
    for &mask in masks {
        if mask.left >= mask.right || mask.bottom >= mask.top {
            continue;
        }
        let unchanged = if let Some(bounds) = textured_mesh_bounds {
            if bounds.right < mask.left
                || bounds.left > mask.right
                || bounds.top < mask.bottom
                || bounds.bottom > mask.top
            {
                continue;
            }
            bounds.left >= mask.left
                && bounds.right <= mask.right
                && bounds.bottom >= mask.bottom
                && bounds.top <= mask.top
        } else {
            matches!(obj.object_type, EditablePayload::Mesh { .. })
        };
        if unchanged {
            // A contained candidate borrows the source. Preserve strict area
            // comparisons and mask order: rounding can still favor a later clip.
            let area = *source_area
                .get_or_insert_with(|| object_world_area(&obj.object_type, sprite_instances));
            if area > best_area {
                best_area = area;
                best_is_source = true;
                if let Some(previous) = best_obj.take() {
                    recycle_transient_object_vertices(previous.object_type, recycled_vertices);
                }
            }
            continue;
        }
        let Some(candidate) = clipped_sprite_object_to_world_rect(
            obj,
            sprite_instances,
            mask,
            Some(&mut *recycled_vertices),
            textured_mesh_bounds,
        ) else {
            continue;
        };
        let area = candidate.sprite.map_or_else(
            || object_world_area(&candidate.object_type, sprite_instances),
            |sprite| (sprite.size[0] * sprite.size[1]).abs(),
        );
        if area > best_area {
            best_area = area;
            best_is_source = false;
            if let Some(previous) = best_obj.replace(candidate) {
                recycle_transient_object_vertices(previous.object_type, recycled_vertices);
            }
        } else {
            recycle_transient_object_vertices(candidate.object_type, recycled_vertices);
        }
    }
    if best_is_source {
        true
    } else if let Some(chosen) = best_obj {
        if let Some(sprite) = chosen.sprite
            && let EditablePayload::Sprite(index) = &chosen.object_type
        {
            sprite_instances[*index as usize] = sprite;
        }
        let source = std::mem::replace(&mut obj.object_type, chosen.object_type);
        recycle_transient_object_vertices(source, recycled_vertices);
        true
    } else {
        false
    }
}

fn recycle_transient_object_vertices(
    object_type: EditablePayload,
    recycled_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
) {
    let EditablePayload::TexturedMesh {
        vertices: renderer::TexturedMeshVertices::Transient(mut vertices),
        ..
    } = object_type
    else {
        return;
    };
    if recycled_vertices.len() >= MAX_RECYCLED_TEXT_MESH_VERTEX_BUFFERS {
        return;
    }
    vertices.clear();
    recycled_vertices.push(vertices);
}

fn clip_objects_range_to_world_rect(
    objects: &mut FrameBuilder,
    sprite_instances: &mut Vec<renderer::SpriteInstanceRaw>,
    start: usize,
    sprite_start: usize,
    clip: WorldRect,
    recycled_vertices: &mut Vec<Vec<renderer::TexturedMeshVertex>>,
) {
    if start >= objects.len() {
        return;
    }
    objects.materialize_same_as_in_range(start);
    if clip.left >= clip.right || clip.bottom >= clip.top {
        for index in start..objects.len() {
            let object = objects.take_object(index);
            recycle_transient_object_vertices(object.object_type, recycled_vertices);
        }
        objects.truncate(start);
        sprite_instances.truncate(sprite_start);
        return;
    }

    let len = objects.len();
    let mut write = start;
    for read in start..len {
        let item = objects.items[read];
        let keep = match item.kind {
            DrawKind::Sprite => {
                // Ordinary clipping changes only the instance. Detach a draw
                // only when rotation promotes the sprite to a textured mesh.
                if let Some(clipped) = clipped_sprite_instance_to_world_rect(
                    item.payload_index,
                    &sprite_instances[item.payload_index as usize],
                    clip,
                    Some(&mut *recycled_vertices),
                ) {
                    if let EditablePayload::Sprite(_) = clipped.object_type {
                        if let Some(sprite) = clipped.sprite {
                            sprite_instances[item.payload_index as usize] = sprite;
                        }
                    } else {
                        objects.replace_object(
                            read,
                            EditableDraw {
                                texture_handle: item.texture_handle,
                                order: item.order,
                                z: item.z,
                                blend: item.blend,
                                camera: item.camera,
                                object_type: clipped.object_type,
                            },
                        );
                    }
                    true
                } else {
                    false
                }
            }
            DrawKind::Mesh => true,
            DrawKind::TexturedMesh => {
                let mut object = objects.take_object(read);
                let keep = clip_sprite_object_to_world_rect_with_recycled(
                    &mut object,
                    sprite_instances,
                    clip,
                    Some(&mut *recycled_vertices),
                );
                if keep {
                    objects.replace_object(read, object);
                } else {
                    recycle_transient_object_vertices(object.object_type, recycled_vertices);
                }
                keep
            }
        };
        if keep {
            if write != read {
                objects.swap(write, read);
            }
            write += 1;
        }
    }
    objects.truncate(write);
    compact_sprite_instances_for_range(objects, start, sprite_instances, sprite_start);
}

fn compact_sprite_instances_for_range(
    objects: &mut FrameBuilder,
    start: usize,
    sprite_instances: &mut Vec<renderer::SpriteInstanceRaw>,
    sprite_start: usize,
) {
    let mut write = sprite_start;
    for item in &mut objects.items[start..] {
        if item.kind != DrawKind::Sprite {
            continue;
        }
        let read = item.payload_index as usize;
        if read != write {
            let sprite = sprite_instances[read];
            item.payload_index = write as u32;
            if write < sprite_instances.len() {
                sprite_instances[write] = sprite;
            } else {
                sprite_instances.push(sprite);
            }
        }
        write += 1;
    }
    sprite_instances.truncate(write);
}

#[cfg(test)]
fn clip_sprite_object_to_world_rect(
    obj: &mut EditableDraw,
    sprite_instances: &mut Vec<renderer::SpriteInstanceRaw>,
    clip: WorldRect,
) -> bool {
    clip_sprite_object_to_world_rect_with_recycled(obj, sprite_instances, clip, None)
}

fn clip_sprite_object_to_world_rect_with_recycled(
    obj: &mut EditableDraw,
    sprite_instances: &mut Vec<renderer::SpriteInstanceRaw>,
    clip: WorldRect,
    mut recycled_vertices: Option<&mut Vec<Vec<renderer::TexturedMeshVertex>>>,
) -> bool {
    if clip.left >= clip.right || clip.bottom >= clip.top {
        return false;
    }
    let mut textured_mesh_bounds = None;
    match &obj.object_type {
        EditablePayload::Mesh { .. } => return true,
        EditablePayload::TexturedMesh {
            instance, vertices, ..
        } => {
            let transform = instance.transform();
            let Some(bounds) = textured_mesh_world_bounds(vertices.as_ref(), transform) else {
                return false;
            };
            if bounds.right < clip.left
                || bounds.left > clip.right
                || bounds.top < clip.bottom
                || bounds.bottom > clip.top
            {
                return false;
            }
            if bounds.left >= clip.left
                && bounds.right <= clip.right
                && bounds.bottom >= clip.bottom
                && bounds.top <= clip.top
            {
                return true;
            }
            textured_mesh_bounds = Some(bounds);
        }
        EditablePayload::Sprite(_) => {}
    }

    let Some(clipped) = clipped_sprite_object_to_world_rect(
        obj,
        sprite_instances,
        clip,
        recycled_vertices.as_deref_mut(),
        textured_mesh_bounds,
    ) else {
        return false;
    };
    if let Some(sprite) = clipped.sprite
        && let EditablePayload::Sprite(index) = &clipped.object_type
    {
        sprite_instances[*index as usize] = sprite;
    }
    let source = std::mem::replace(&mut obj.object_type, clipped.object_type);
    if let Some(pool) = recycled_vertices {
        // Transient text is rebuilt from this pool on the next frame. Keep
        // both the source and clipped output alive instead of losing a buffer.
        recycle_transient_object_vertices(source, pool);
    }
    true
}

// Callers keep unchanged mesh payloads themselves; only partial textured
// meshes and sprites reach this geometry-producing path.
fma_leaf! {
    fn clipped_sprite_instance_to_world_rect = clipped_sprite_instance_core(
        index: u32,
        sprite: &renderer::SpriteInstanceRaw,
        clip: WorldRect,
        recycled_vertices: Option<&mut Vec<Vec<renderer::TexturedMeshVertex>>>,
    ) -> Option<ClippedSpriteObject>
}

#[inline(always)]
fn clipped_sprite_instance_core(
    index: u32,
    sprite: &renderer::SpriteInstanceRaw,
    clip: WorldRect,
    recycled_vertices: Option<&mut Vec<Vec<renderer::TexturedMeshVertex>>>,
) -> Option<ClippedSpriteObject> {
    let eps = 1e-6;
    let offset_world = [
        sprite.local_offset_rot_sin_cos[1].mul_add(
            sprite.local_offset[0],
            -(sprite.local_offset_rot_sin_cos[0] * sprite.local_offset[1]),
        ),
        sprite.local_offset_rot_sin_cos[0].mul_add(
            sprite.local_offset[0],
            sprite.local_offset_rot_sin_cos[1] * sprite.local_offset[1],
        ),
    ];
    let world_center = [
        sprite.center[0] + offset_world[0],
        sprite.center[1] + offset_world[1],
    ];
    if sprite.rot_sin_cos[0].abs() > eps || sprite.rot_sin_cos[1] < 1.0 - eps {
        return clip_rotated_sprite_to_world_rect(
            sprite.tint,
            sprite.center,
            sprite.size,
            sprite.rot_sin_cos,
            sprite.uv_scale,
            sprite.uv_offset,
            offset_world,
            clip,
            sprite.texture_mask != 0.0,
            recycled_vertices,
        );
    }

    let w = sprite.size[0];
    let h = sprite.size[1];
    if w <= eps || h <= eps {
        return None;
    }

    let half_w = w * 0.5;
    let half_h = h * 0.5;

    let left = world_center[0] - half_w;
    let right = world_center[0] + half_w;
    let bottom = world_center[1] - half_h;
    let top = world_center[1] + half_h;

    if left >= clip.left && right <= clip.right && bottom >= clip.bottom && top <= clip.top {
        return Some(ClippedSpriteObject {
            object_type: EditablePayload::Sprite(index),
            sprite: None,
        });
    }

    let inter_left = left.max(clip.left);
    let inter_right = right.min(clip.right);
    let inter_bottom = bottom.max(clip.bottom);
    let inter_top = top.min(clip.top);
    if inter_left >= inter_right || inter_bottom >= inter_top {
        return None;
    }

    let inv_w = 1.0 / w;
    let inv_h = 1.0 / h;

    let cl = ((inter_left - left) * inv_w).clamp(0.0, 1.0);
    let cr = ((right - inter_right) * inv_w).clamp(0.0, 1.0);
    let cb = ((inter_bottom - bottom) * inv_h).clamp(0.0, 1.0);
    let ct = ((top - inter_top) * inv_h).clamp(0.0, 1.0);

    let sx_crop = (1.0 - cl - cr).max(0.0);
    let sy_crop = (1.0 - ct - cb).max(0.0);
    if sx_crop <= eps || sy_crop <= eps {
        return None;
    }

    let uv_offset = [
        sprite.uv_scale[0].mul_add(cl, sprite.uv_offset[0]),
        sprite.uv_scale[1].mul_add(ct, sprite.uv_offset[1]),
    ];
    let uv_scale = [sprite.uv_scale[0] * sx_crop, sprite.uv_scale[1] * sy_crop];

    let center_x = ((cl - cr) * w).mul_add(0.5, world_center[0]) - offset_world[0];
    let center_y = ((cb - ct) * h).mul_add(0.5, world_center[1]) - offset_world[1];
    let new_w = w * sx_crop;
    let new_h = h * sy_crop;

    Some(ClippedSpriteObject {
        object_type: EditablePayload::Sprite(index),
        sprite: Some(renderer::SpriteInstanceRaw {
            center: [center_x, center_y, sprite.center[2], sprite.center[3]],
            size: [new_w, new_h],
            rot_sin_cos: sprite.rot_sin_cos,
            tint: sprite.tint,
            uv_scale,
            uv_offset,
            local_offset: sprite.local_offset,
            local_offset_rot_sin_cos: sprite.local_offset_rot_sin_cos,
            edge_fade: sprite.edge_fade,
            texture_mask: sprite.texture_mask,
        }),
    })
}

fn clipped_sprite_object_to_world_rect(
    obj: &EditableDraw,
    sprite_instances: &[renderer::SpriteInstanceRaw],
    clip: WorldRect,
    recycled_vertices: Option<&mut Vec<Vec<renderer::TexturedMeshVertex>>>,
    textured_mesh_bounds: Option<WorldRect>,
) -> Option<ClippedSpriteObject> {
    if clip.left >= clip.right || clip.bottom >= clip.top {
        return None;
    }
    match &obj.object_type {
        EditablePayload::Sprite(index) => clipped_sprite_instance_to_world_rect(
            *index,
            &sprite_instances[*index as usize],
            clip,
            recycled_vertices,
        ),
        EditablePayload::TexturedMesh {
            instance,
            sampler,
            vertices: mesh_vertices,
            ..
        } => {
            let vertices = mesh_vertices.as_ref();
            let transform = instance.transform();
            let bounds = match textured_mesh_bounds {
                Some(bounds) => bounds,
                None => textured_mesh_world_bounds(vertices, transform)?,
            };
            if bounds.right < clip.left
                || bounds.left > clip.right
                || bounds.top < clip.bottom
                || bounds.bottom > clip.top
            {
                return None;
            }
            let mut clipped = clip_textured_mesh_to_world_rect(
                instance.tint,
                vertices,
                transform,
                instance.uv_scale,
                instance.uv_offset,
                instance.uv_tex_shift,
                clip,
                instance.texture_mask != 0.0,
                recycled_vertices,
            )?;
            if let EditablePayload::TexturedMesh {
                sampler: clipped_sampler,
                ..
            } = &mut clipped.object_type
            {
                *clipped_sampler = *sampler;
            }
            Some(clipped)
        }
        EditablePayload::Mesh { .. } => unreachable!("callers keep colored meshes unchanged"),
    }
}

#[derive(Clone, Copy)]
struct ClipVertex {
    pos: [f32; 2],
    world_z: f32,
    uv: [f32; 2],
    color: [f32; 4],
}

#[inline(always)]
fn sprite_world_xy(
    center: [f32; 4],
    size: [f32; 2],
    rot_sin_cos: [f32; 2],
    offset_world: [f32; 2],
    p: [f32; 2],
) -> [f32; 2] {
    let local_x = p[0] * size[0];
    let local_y = p[1] * size[1];
    [
        rot_sin_cos[1].mul_add(
            local_x,
            (-rot_sin_cos[0]).mul_add(local_y, center[0]) + offset_world[0],
        ),
        rot_sin_cos[0].mul_add(
            local_x,
            rot_sin_cos[1].mul_add(local_y, center[1]) + offset_world[1],
        ),
    ]
}

#[inline(always)]
fn world_xy_3d(t: &Matrix4, p: [f32; 3]) -> [f32; 2] {
    let clip = *t * Vector4::new(p[0], p[1], p[2], 1.0);
    let inv_w = if clip.w.abs() > f32::EPSILON {
        clip.w.recip()
    } else {
        1.0
    };
    [clip.x * inv_w, clip.y * inv_w]
}

#[inline(always)]
fn is_affine_world_transform(t: &Matrix4) -> bool {
    t.x_axis.w == 0.0 && t.y_axis.w == 0.0 && t.z_axis.w == 0.0 && t.w_axis.w == 1.0
}

#[inline(always)]
fn affine_world_xy_3d(t: &Matrix4, p: [f32; 3]) -> [f32; 2] {
    [
        t.z_axis
            .x
            .mul_add(p[2], t.y_axis.x.mul_add(p[1], t.x_axis.x * p[0]))
            + t.w_axis.x,
        t.z_axis
            .y
            .mul_add(p[2], t.y_axis.y.mul_add(p[1], t.x_axis.y * p[0]))
            + t.w_axis.y,
    ]
}

#[allow(
    unsafe_code,
    reason = "runtime FMA detection guards the specialized call"
)]
fn textured_mesh_world_bounds(
    vertices: &[renderer::TexturedMeshVertex],
    transform: Matrix4,
) -> Option<WorldRect> {
    if is_affine_world_transform(&transform) {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if vertices.len() >= 4 && std::arch::is_x86_feature_detected!("fma") {
            // SAFETY: runtime detection checks CPU and OS support for FMA.
            return unsafe { textured_mesh_world_bounds_fma(vertices, &transform) };
        }
        textured_mesh_world_bounds_with(vertices, |pos| affine_world_xy_3d(&transform, pos))
    } else {
        textured_mesh_world_bounds_with(vertices, |pos| world_xy_3d(&transform, pos))
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "fma")]
#[allow(unsafe_code, reason = "entered only after runtime FMA detection")]
unsafe fn textured_mesh_world_bounds_fma(
    vertices: &[renderer::TexturedMeshVertex],
    transform: &Matrix4,
) -> Option<WorldRect> {
    // Bounds only drive comparisons; vector reduction may choose different
    // zero signs or NaN payloads without changing clipping decisions.
    textured_mesh_world_bounds_with(vertices, |pos| affine_world_xy_3d(transform, pos))
}

#[inline(always)]
fn textured_mesh_world_bounds_with(
    vertices: &[renderer::TexturedMeshVertex],
    mut world_xy: impl FnMut([f32; 3]) -> [f32; 2],
) -> Option<WorldRect> {
    let first = vertices.first()?;
    let first = world_xy(first.pos);
    let mut bounds = WorldRect {
        left: first[0],
        right: first[0],
        bottom: first[1],
        top: first[1],
    };
    for vertex in &vertices[1..] {
        let p = world_xy(vertex.pos);
        bounds.left = bounds.left.min(p[0]);
        bounds.right = bounds.right.max(p[0]);
        bounds.bottom = bounds.bottom.min(p[1]);
        bounds.top = bounds.top.max(p[1]);
    }
    Some(bounds)
}

#[inline(always)]
fn lerp_clip(a: ClipVertex, b: ClipVertex, t: f32) -> ClipVertex {
    let t = t.clamp(0.0, 1.0);
    ClipVertex {
        pos: [
            (b.pos[0] - a.pos[0]).mul_add(t, a.pos[0]),
            (b.pos[1] - a.pos[1]).mul_add(t, a.pos[1]),
        ],
        world_z: (b.world_z - a.world_z).mul_add(t, a.world_z),
        uv: [
            (b.uv[0] - a.uv[0]).mul_add(t, a.uv[0]),
            (b.uv[1] - a.uv[1]).mul_add(t, a.uv[1]),
        ],
        color: [
            (b.color[0] - a.color[0]).mul_add(t, a.color[0]),
            (b.color[1] - a.color[1]).mul_add(t, a.color[1]),
            (b.color[2] - a.color[2]).mul_add(t, a.color[2]),
            (b.color[3] - a.color[3]).mul_add(t, a.color[3]),
        ],
    }
}

// Keep the portable edge loop compact; the FMA path inlines its body.
#[inline(never)]
fn clip_poly_edge_into(
    poly: &[ClipVertex],
    axis: usize,
    bound: f32,
    keep_greater: bool,
    out: &mut ClipPolygon,
) {
    clip_poly_edge_into_inner(poly, axis, bound, keep_greater, out);
}

#[inline(always)]
fn clip_poly_edge_into_inner(
    poly: &[ClipVertex],
    axis: usize,
    bound: f32,
    keep_greater: bool,
    out: &mut ClipPolygon,
) {
    out.clear();
    if poly.is_empty() {
        return;
    }
    let mut prev = poly[poly.len() - 1];
    let mut prev_in = if keep_greater {
        prev.pos[axis] >= bound
    } else {
        prev.pos[axis] <= bound
    };

    for &curr in poly {
        let curr_in = if keep_greater {
            curr.pos[axis] >= bound
        } else {
            curr.pos[axis] <= bound
        };
        if prev_in != curr_in {
            let denom = curr.pos[axis] - prev.pos[axis];
            if denom.abs() > 1e-6 {
                let t = (bound - prev.pos[axis]) / denom;
                out.push(lerp_clip(prev, curr, t));
            }
        }
        if curr_in {
            out.push(curr);
        }
        prev = curr;
        prev_in = curr_in;
    }
}

fn clip_polygon_to_world_rect(poly: &[ClipVertex], clip: WorldRect) -> ClipPolygon {
    let mut a = ClipPolygon::new();
    let mut b = ClipPolygon::new();
    clip_poly_edge_into(poly, 0, clip.left, true, &mut a);
    clip_poly_edge_into(&a, 0, clip.right, false, &mut b);
    clip_poly_edge_into(&b, 1, clip.bottom, true, &mut a);
    clip_poly_edge_into(&a, 1, clip.top, false, &mut b);
    b
}

#[inline(always)]
fn clip_polygon_to_world_rect_inline(poly: &[ClipVertex], clip: WorldRect) -> ClipPolygon {
    let mut a = ClipPolygon::new();
    let mut b = ClipPolygon::new();
    clip_poly_edge_into_inner(poly, 0, clip.left, true, &mut a);
    clip_poly_edge_into_inner(&a, 0, clip.right, false, &mut b);
    clip_poly_edge_into_inner(&b, 1, clip.bottom, true, &mut a);
    clip_poly_edge_into_inner(&a, 1, clip.top, false, &mut b);
    b
}

#[inline(always)]
fn baked_tmesh_uv(
    vertex: &renderer::TexturedMeshVertex,
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    uv_tex_shift: [f32; 2],
) -> [f32; 2] {
    [
        uv_tex_shift[0].mul_add(
            vertex.tex_matrix_scale[0] - 1.0,
            vertex.uv[0].mul_add(uv_scale[0], uv_offset[0]),
        ),
        uv_tex_shift[1].mul_add(
            vertex.tex_matrix_scale[1] - 1.0,
            vertex.uv[1].mul_add(uv_scale[1], uv_offset[1]),
        ),
    ]
}

#[inline(always)]
fn clipped_text_mesh_out<'a>(
    out: &'a mut Option<Vec<renderer::TexturedMeshVertex>>,
    recycled_vertices: &mut Option<&mut Vec<Vec<renderer::TexturedMeshVertex>>>,
    source_len: usize,
) -> &'a mut Vec<renderer::TexturedMeshVertex> {
    out.get_or_insert_with(|| {
        let mut vertices = recycled_vertices
            .take()
            .map(take_recycled_text_mesh_vertices)
            .unwrap_or_default();
        vertices.reserve(source_len.min(48));
        vertices
    })
}

#[allow(
    unsafe_code,
    reason = "runtime FMA detection guards the specialized call"
)]
fn clip_textured_mesh_to_world_rect(
    tint: [f32; 4],
    vertices: &[renderer::TexturedMeshVertex],
    transform: Matrix4,
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    uv_tex_shift: [f32; 2],
    clip: WorldRect,
    texture_mask: bool,
    recycled_vertices: Option<&mut Vec<Vec<renderer::TexturedMeshVertex>>>,
) -> Option<ClippedSpriteObject> {
    if vertices.len() < 3 {
        return None;
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: runtime detection guards this feature-specific entry point.
        return unsafe {
            clip_textured_mesh_to_world_rect_fma(
                tint,
                vertices,
                transform,
                uv_scale,
                uv_offset,
                uv_tex_shift,
                clip,
                texture_mask,
                recycled_vertices,
            )
        };
    }
    clip_textured_mesh_to_world_rect_inner::<false>(
        tint,
        vertices,
        transform,
        uv_scale,
        uv_offset,
        uv_tex_shift,
        clip,
        texture_mask,
        recycled_vertices,
    )
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "fma")]
#[allow(unsafe_code, reason = "entered only after runtime FMA detection")]
#[allow(clippy::too_many_arguments)]
unsafe fn clip_textured_mesh_to_world_rect_fma(
    tint: [f32; 4],
    vertices: &[renderer::TexturedMeshVertex],
    transform: Matrix4,
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    uv_tex_shift: [f32; 2],
    clip: WorldRect,
    texture_mask: bool,
    recycled_vertices: Option<&mut Vec<Vec<renderer::TexturedMeshVertex>>>,
) -> Option<ClippedSpriteObject> {
    // Packed interpolation can select different NaN payloads/signs; all
    // non-NaN vertex values retain the existing arithmetic.
    clip_textured_mesh_to_world_rect_inner::<true>(
        tint,
        vertices,
        transform,
        uv_scale,
        uv_offset,
        uv_tex_shift,
        clip,
        texture_mask,
        recycled_vertices,
    )
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn clip_textured_mesh_to_world_rect_inner<const FMA: bool>(
    tint: [f32; 4],
    vertices: &[renderer::TexturedMeshVertex],
    transform: Matrix4,
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    uv_tex_shift: [f32; 2],
    clip: WorldRect,
    texture_mask: bool,
    recycled_vertices: Option<&mut Vec<Vec<renderer::TexturedMeshVertex>>>,
) -> Option<ClippedSpriteObject> {
    if is_affine_world_transform(&transform) {
        clip_textured_mesh_to_world_rect_with::<FMA>(
            tint,
            vertices,
            uv_scale,
            uv_offset,
            uv_tex_shift,
            clip,
            texture_mask,
            recycled_vertices,
            |pos| {
                let xy = affine_world_xy_3d(&transform, pos);
                let z = transform.z_axis.z.mul_add(
                    pos[2], transform.y_axis.z.mul_add(pos[1], transform.x_axis.z * pos[0]),
                ) + transform.w_axis.z;
                [xy[0], xy[1], z]
            },
        )
    } else {
        clip_textured_mesh_to_world_rect_with::<FMA>(
            tint,
            vertices,
            uv_scale,
            uv_offset,
            uv_tex_shift,
            clip,
            texture_mask,
            recycled_vertices,
            |pos| {
                let clip = transform * Vector4::new(pos[0], pos[1], pos[2], 1.0);
                let inv_w = if clip.w.abs() > f32::EPSILON { clip.w.recip() } else { 1.0 };
                [clip.x * inv_w, clip.y * inv_w, clip.z * inv_w]
            },
        )
    }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn clip_textured_mesh_to_world_rect_with<const FMA: bool>(
    tint: [f32; 4],
    vertices: &[renderer::TexturedMeshVertex],
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    uv_tex_shift: [f32; 2],
    clip: WorldRect,
    texture_mask: bool,
    mut recycled_vertices: Option<&mut Vec<Vec<renderer::TexturedMeshVertex>>>,
    mut world_xyz: impl FnMut([f32; 3]) -> [f32; 3],
) -> Option<ClippedSpriteObject> {
    if vertices.len() < 3 {
        return None;
    }

    let mut out: Option<Vec<renderer::TexturedMeshVertex>> = None;
    for tri in vertices.as_chunks::<3>().0 {
        let p0 = world_xyz(tri[0].pos);
        let p1 = world_xyz(tri[1].pos);
        let p2 = world_xyz(tri[2].pos);
        let left = p0[0].min(p1[0]).min(p2[0]);
        let right = p0[0].max(p1[0]).max(p2[0]);
        let bottom = p0[1].min(p1[1]).min(p2[1]);
        let top = p0[1].max(p1[1]).max(p2[1]);
        if right < clip.left || left > clip.right || top < clip.bottom || bottom > clip.top {
            continue;
        }

        let uv0 = baked_tmesh_uv(&tri[0], uv_scale, uv_offset, uv_tex_shift);
        let uv1 = baked_tmesh_uv(&tri[1], uv_scale, uv_offset, uv_tex_shift);
        let uv2 = baked_tmesh_uv(&tri[2], uv_scale, uv_offset, uv_tex_shift);
        if left >= clip.left && right <= clip.right && bottom >= clip.bottom && top <= clip.top {
            let out = clipped_text_mesh_out(&mut out, &mut recycled_vertices, vertices.len());
            out.extend(
                [
                    (p0, uv0, tri[0].color),
                    (p1, uv1, tri[1].color),
                    (p2, uv2, tri[2].color),
                ]
                .map(|(pos, uv, color)| renderer::TexturedMeshVertex {
                    normal: [0.0; 4],
                    pos,
                    uv,
                    tex_matrix_scale: [1.0, 1.0],
                    color,
                }),
            );
            continue;
        }

        let poly = [
            ClipVertex {
                pos: [p0[0], p0[1]],
                world_z: p0[2],
                uv: uv0,
                color: tri[0].color,
            },
            ClipVertex {
                pos: [p1[0], p1[1]],
                world_z: p1[2],
                uv: uv1,
                color: tri[1].color,
            },
            ClipVertex {
                pos: [p2[0], p2[1]],
                world_z: p2[2],
                uv: uv2,
                color: tri[2].color,
            },
        ];
        let clipped = if FMA {
            clip_polygon_to_world_rect_inline(&poly, clip)
        } else {
            clip_polygon_to_world_rect(&poly, clip)
        };
        if clipped.len() < 3 {
            continue;
        }
        let out = clipped_text_mesh_out(&mut out, &mut recycled_vertices, vertices.len());

        let base = clipped[0];
        let mut i = 1usize;
        while i + 1 < clipped.len() {
            out.extend([base, clipped[i], clipped[i + 1]].map(|vertex| {
                renderer::TexturedMeshVertex {
                    normal: [0.0; 4],
                    pos: [vertex.pos[0], vertex.pos[1], vertex.world_z],
                    uv: vertex.uv,
                    tex_matrix_scale: [1.0, 1.0],
                    color: vertex.color,
                }
            }));
            i += 1;
        }
    }

    let out = out?;
    if out.is_empty() {
        return None;
    }

    Some(ClippedSpriteObject {
        object_type: EditablePayload::TexturedMesh {
            instance: renderer::TexturedMeshInstanceRaw::new(
                Matrix4::IDENTITY,
                tint,
                [1.0, 1.0],
                [0.0, 0.0],
                [0.0, 0.0],
                texture_mask,
            ),
            vertices: renderer::TexturedMeshVertices::Transient(out),
            geom_cache_key: renderer::INVALID_TMESH_CACHE_KEY,
            depth_test: false,
            depth_write: false,
            depth_test_on_fail: false,
            clear_depth: false,
            clear_depth_after: false,
            sampler: None,
        },
        sprite: None,
    })
}

#[allow(
    unsafe_code,
    reason = "runtime FMA detection guards the specialized call"
)]
#[allow(clippy::too_many_arguments)]
fn clip_rotated_sprite_to_world_rect(
    tint: [f32; 4],
    center: [f32; 4],
    size: [f32; 2],
    rot_sin_cos: [f32; 2],
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    offset_world: [f32; 2],
    clip: WorldRect,
    texture_mask: bool,
    recycled_vertices: Option<&mut Vec<Vec<renderer::TexturedMeshVertex>>>,
) -> Option<ClippedSpriteObject> {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: runtime detection guards this feature-specific entry point.
        return unsafe {
            clip_rotated_sprite_to_world_rect_fma(
                tint,
                center,
                size,
                rot_sin_cos,
                uv_scale,
                uv_offset,
                offset_world,
                clip,
                texture_mask,
                recycled_vertices,
            )
        };
    }
    clip_rotated_sprite_to_world_rect_inner::<false>(
        tint,
        center,
        size,
        rot_sin_cos,
        uv_scale,
        uv_offset,
        offset_world,
        clip,
        texture_mask,
        recycled_vertices,
    )
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "fma")]
#[allow(unsafe_code, reason = "entered only after runtime FMA detection")]
#[allow(clippy::too_many_arguments)]
unsafe fn clip_rotated_sprite_to_world_rect_fma(
    tint: [f32; 4],
    center: [f32; 4],
    size: [f32; 2],
    rot_sin_cos: [f32; 2],
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    offset_world: [f32; 2],
    clip: WorldRect,
    texture_mask: bool,
    recycled_vertices: Option<&mut Vec<Vec<renderer::TexturedMeshVertex>>>,
) -> Option<ClippedSpriteObject> {
    clip_rotated_sprite_to_world_rect_inner::<true>(
        tint,
        center,
        size,
        rot_sin_cos,
        uv_scale,
        uv_offset,
        offset_world,
        clip,
        texture_mask,
        recycled_vertices,
    )
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn clip_rotated_sprite_to_world_rect_inner<const FMA: bool>(
    tint: [f32; 4],
    center: [f32; 4],
    size: [f32; 2],
    rot_sin_cos: [f32; 2],
    uv_scale: [f32; 2],
    uv_offset: [f32; 2],
    offset_world: [f32; 2],
    clip: WorldRect,
    texture_mask: bool,
    recycled_vertices: Option<&mut Vec<Vec<renderer::TexturedMeshVertex>>>,
) -> Option<ClippedSpriteObject> {
    // Keep corner transforms and all four edges in the FMA-enabled body so
    // LLVM can pack position, UV and color interpolation. The portable path
    // retains compact edge calls. Fused arithmetic stays unchanged; unspecified
    // NaN payload/sign bits may differ between the compiled paths.
    let poly = [
        ClipVertex {
            pos: sprite_world_xy(
                center,
                size,
                rot_sin_cos,
                offset_world,
                [-0.5_f32, -0.5_f32],
            ),
            world_z: center[2],
            uv: [uv_offset[0], uv_offset[1] + uv_scale[1]],
            color: [1.0; 4],
        },
        ClipVertex {
            pos: sprite_world_xy(center, size, rot_sin_cos, offset_world, [0.5_f32, -0.5_f32]),
            world_z: center[2],
            uv: [uv_offset[0] + uv_scale[0], uv_offset[1] + uv_scale[1]],
            color: [1.0; 4],
        },
        ClipVertex {
            pos: sprite_world_xy(center, size, rot_sin_cos, offset_world, [0.5_f32, 0.5_f32]),
            world_z: center[2],
            uv: [uv_offset[0] + uv_scale[0], uv_offset[1]],
            color: [1.0; 4],
        },
        ClipVertex {
            pos: sprite_world_xy(center, size, rot_sin_cos, offset_world, [-0.5_f32, 0.5_f32]),
            world_z: center[2],
            uv: [uv_offset[0], uv_offset[1]],
            color: [1.0; 4],
        },
    ];
    let clipped = if FMA {
        clip_polygon_to_world_rect_inline(&poly, clip)
    } else {
        clip_polygon_to_world_rect(&poly, clip)
    };
    if clipped.len() < 3 {
        return None;
    }

    // A clipped quad emits at most 18 vertices. Borrow the existing bounded
    // composition pool only after clipping succeeds, then recycle with the frame.
    let mut out = recycled_vertices
        .map(take_recycled_text_mesh_vertices)
        .unwrap_or_default();
    out.reserve((clipped.len() - 2) * 3);
    let base = clipped[0];
    let mut i = 1usize;
    while i + 1 < clipped.len() {
        for v in [base, clipped[i], clipped[i + 1]] {
            out.push(renderer::TexturedMeshVertex {
                normal: [0.0; 4],
                pos: [v.pos[0], v.pos[1], v.world_z],
                uv: v.uv,
                tex_matrix_scale: [1.0, 1.0],
                color: v.color,
            });
        }
        i += 1;
    }

    Some(ClippedSpriteObject {
        object_type: EditablePayload::TexturedMesh {
            instance: renderer::TexturedMeshInstanceRaw::new(
                Matrix4::IDENTITY,
                tint,
                [1.0, 1.0],
                [0.0, 0.0],
                [0.0, 0.0],
                texture_mask,
            ),
            vertices: renderer::TexturedMeshVertices::Transient(out),
            geom_cache_key: renderer::INVALID_TMESH_CACHE_KEY,
            depth_test: false,
            depth_write: false,
            depth_test_on_fail: false,
            clear_depth: false,
            clear_depth_after: false,
            sampler: None,
        },
        sprite: None,
    })
}

#[cfg(test)]
mod tests {
    mod sprite_passes {
        include!("compose_sprite_passes.rs");
    }

    mod native_vertex_colors {
        include!("compose_native_vertex_colors.rs");
    }

    mod text_mesh {
        include!("compose_text_mesh.rs");
    }

    use super::{
        ActorSegment, ActorXFold, ByteIndex, CachedGlyph, CachedTextLayout, CachedTextMeshBatch,
        CachedTextMeshVariants, CachedTextPage, ComposeScratch, DrawItem, EditableDraw,
        EditablePayload, FrameBuilder, MeshPayload, MeshVertices, TextAttrCursor, TextAttrScratch,
        TextLayoutCache, TextLayoutKey, TextMeshBatchBuilder, TextPageId, TextureCacheEntry,
        TextureContext, TextureLookup, TextureLookupCache, TextureMeta, WorldRect,
        build_cached_text_layout, build_screen_cached_with_scratch_and_texture_context,
        build_screen_cached_with_scratch_and_texture_context_and_actor_resources,
        build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources,
        build_transient_text_mesh_builders, clip_object_to_world_masks,
        clip_sprite_object_to_world_rect, clipped_sprite_object_to_world_rect, finish_frame,
        font_chain_key, gather_finalized_sprites, mul_rgba,
        prewarm_cached_prepared_inline_text_slot, prewarm_frame_inline_text_slot,
        prewarm_prepared_inline_text_slot, prewarm_u32_text_slot, push_shadow_objects_for_range,
        resolve_sprite_size_like_sm, sort_composed_draw_items, sort_draw_items,
        wrap_text_lines_by_words,
    };
    use crate::actors::{
        Actor, ActorResourceArena, FlatDraw, FlatMeshVertices, FlatPreparedInline, FlatPreparedU32,
        FlatSprite, FlatTexturedMesh, InlineText, InlineU32Text, RetainedActorFrame, SizeSpec,
        SpriteSource, TextAlign, TextAttribute, TextAttributes, TextContent,
    };
    use crate::anim::EffectState;
    use crate::font;
    use crate::font::{Font, Glyph, GlyphMap};
    use crate::space::Metrics;
    use deadlib_render_core::{
        BlendMode, DrawOp, INVALID_TEXTURE_HANDLE, INVALID_TMESH_CACHE_KEY, MeshRun, MeshVertex,
        RenderFrame, SpriteInstanceRaw, SpriteRun, TMeshCacheKey, TexturedMeshGeometry,
        TexturedMeshInstanceRaw, TexturedMeshRun, TexturedMeshVertex, render_target_texture_handle,
    };
    use deadlib_math::{Mat4 as Matrix4, Vec3 as Vector3};
    use std::cell::Cell;
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;

    #[derive(Clone, Copy)]
    struct TestDrawTextureContext;

    impl TextureContext for TestDrawTextureContext {
        fn texture_registry_generation(&self) -> u64 {
            1
        }

        fn texture_dims(&self, _key: &str) -> Option<TextureMeta> {
            None
        }

        fn sprite_sheet_dims(&self, key: &str) -> (u32, u32) {
            crate::font::parse_sprite_sheet_dims_from_key(key)
        }

        fn texture_handle(&self, key: &str) -> deadlib_render_core::TextureHandle {
            key.bytes()
                .fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
                    (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
                })
                .max(1)
        }
    }

    fn build_screen(
        actors: &[Actor],
        clear_color: [f32; 4],
        metrics: &Metrics,
        fonts: &font::FontMap,
        total_elapsed: f32,
    ) -> RenderFrame {
        super::build_screen_with_texture_context(
            actors,
            clear_color,
            metrics,
            fonts,
            total_elapsed,
            &TestDrawTextureContext,
        )
    }

    fn build_screen_cached_with_scratch(
        actors: &[Actor],
        clear_color: [f32; 4],
        metrics: &Metrics,
        fonts: &font::FontMap,
        total_elapsed: f32,
        text_cache: &mut TextLayoutCache,
        scratch: &mut ComposeScratch,
    ) -> RenderFrame {
        build_screen_cached_with_scratch_and_texture_context(
            actors,
            clear_color,
            metrics,
            fonts,
            total_elapsed,
            text_cache,
            scratch,
            &TestDrawTextureContext,
        )
    }

    fn test_sprite_instance(x: f32) -> SpriteInstanceRaw {
        SpriteInstanceRaw {
            center: [x, 0.0, 0.0, 1.0],
            size: [1.0; 2],
            rot_sin_cos: [0.0, 1.0],
            tint: [1.0; 4],
            uv_scale: [1.0; 2],
            uv_offset: [0.0; 2],
            local_offset: [0.0; 2],
            local_offset_rot_sin_cos: [0.0, 1.0],
            edge_fade: [0.0; 4],
            texture_mask: 0.0,
        }
    }

    fn finish_test_builder(
        builder: FrameBuilder,
        sprite_instances: Vec<SpriteInstanceRaw>,
    ) -> RenderFrame {
        finish_test_builder_with_stats::<false>(builder, sprite_instances).0
    }

    fn finish_test_builder_with_stats<const TRACK_SPRITE_RUNS: bool>(
        mut builder: FrameBuilder,
        sprite_instances: Vec<SpriteInstanceRaw>,
    ) -> (RenderFrame, super::SpriteGatherStats) {
        let mut mesh_vertices = Vec::new();
        let mut tmesh_instances = Vec::new();
        let mut tmesh_geometries = Vec::new();
        let mut ops = Vec::new();
        let mut geometry_index = super::FrameGeometryIndex::default();
        let mut recycled_geometries = super::RecycledGeometryPool::default();
        let mut recycled_text = Vec::new();
        let stats = finish_frame(
            TRACK_SPRITE_RUNS,
            &mut builder,
            None,
            &mut recycled_geometries,
            &mut recycled_text,
            &mut mesh_vertices,
            &mut tmesh_instances,
            &mut tmesh_geometries,
            &mut ops,
            &mut geometry_index,
        );
        (
            RenderFrame {
                clear_color: [0.0; 4],
                render_targets: Vec::new(),
                cameras: vec![Matrix4::IDENTITY],
                sprite_instances,
                mesh_vertices,
                tmesh_instances,
                tmesh_geometries,
                ops,
            },
            stats,
        )
    }

    fn assert_test_frames_equal(expected: &RenderFrame, actual: &RenderFrame) {
        assert_eq!(expected.clear_color, actual.clear_color);
        assert_eq!(expected.render_targets.len(), actual.render_targets.len());
        assert_eq!(expected.cameras, actual.cameras);
        assert_eq!(expected.sprite_instances, actual.sprite_instances);
        assert_eq!(expected.mesh_vertices, actual.mesh_vertices);
        assert_eq!(expected.tmesh_instances, actual.tmesh_instances);
        assert_eq!(
            expected.tmesh_geometries.len(),
            actual.tmesh_geometries.len()
        );
        for (expected, actual) in expected
            .tmesh_geometries
            .iter()
            .zip(&actual.tmesh_geometries)
        {
            assert_eq!(expected.cache_key, actual.cache_key);
            assert_eq!(expected.vertices.as_ref(), actual.vertices.as_ref());
        }
        assert_eq!(expected.ops, actual.ops);
    }

    fn assert_test_frames_semantic(expected: &RenderFrame, actual: &RenderFrame) {
        assert_eq!(expected.clear_color, actual.clear_color);
        assert_eq!(expected.cameras, actual.cameras);
        assert_eq!(expected.sprite_instances, actual.sprite_instances);
        assert_eq!(expected.mesh_vertices, actual.mesh_vertices);
        assert_eq!(expected.tmesh_instances, actual.tmesh_instances);
        assert_eq!(expected.ops.len(), actual.ops.len());
        for (expected_op, actual_op) in expected.ops.iter().zip(&actual.ops) {
            match (*expected_op, *actual_op) {
                (DrawOp::TexturedMesh(expected_run), DrawOp::TexturedMesh(actual_run)) => {
                    assert_eq!(expected_run.instance_start, actual_run.instance_start);
                    assert_eq!(expected_run.instance_count, actual_run.instance_count);
                    assert_eq!(expected_run.blend, actual_run.blend);
                    assert_eq!(expected_run.texture_handle, actual_run.texture_handle);
                    assert_eq!(expected_run.camera, actual_run.camera);
                    assert_eq!(expected_run.depth_test, actual_run.depth_test);
                    assert_eq!(expected_run.clear_depth, actual_run.clear_depth);
                    let expected_geometry =
                        &expected.tmesh_geometries[expected_run.geometry as usize];
                    let actual_geometry = &actual.tmesh_geometries[actual_run.geometry as usize];
                    assert_eq!(
                        expected_geometry.vertices.as_ref(),
                        actual_geometry.vertices.as_ref()
                    );
                }
                _ => assert_eq!(expected_op, actual_op),
            }
        }
    }

    fn sprite_painter_stream(
        frame: &RenderFrame,
    ) -> Vec<(
        BlendMode,
        deadlib_render_core::TextureHandle,
        u8,
        SpriteInstanceRaw,
    )> {
        let mut stream = Vec::new();
        for op in &frame.ops {
            let DrawOp::Sprite(run) = *op else {
                panic!("sprite-only test frame contains a non-sprite operation");
            };
            for index in run.instance_start..run.instance_start + run.instance_count {
                stream.push((
                    run.blend,
                    run.texture_handle,
                    run.camera,
                    frame.sprite_instances[index as usize],
                ));
            }
        }
        stream
    }

    #[test]
    fn fallback_sprite_gather_coalesces_without_changing_painter_output() {
        let sprites = vec![
            test_sprite_instance(0.0),
            test_sprite_instance(1.0),
            test_sprite_instance(2.0),
            test_sprite_instance(3.0),
        ];
        let make_builder = || {
            let mut builder = FrameBuilder::default();
            for (order, (index, z)) in [(0, 0), (2, 0), (1, 1), (3, 1)].into_iter().enumerate() {
                builder.push_sprite(7, order as u32, z, BlendMode::Alpha, 0, index);
            }
            builder
        };

        let ungathered = finish_test_builder(make_builder(), sprites.clone());
        let (mut gathered, inline_gather) =
            finish_test_builder_with_stats::<true>(make_builder(), sprites);
        let mut gather_scratch = Vec::new();
        gather_finalized_sprites(
            &mut gathered.ops,
            &mut gathered.sprite_instances,
            &mut gather_scratch,
            inline_gather,
        );

        assert_eq!(ungathered.ops.len(), 4);
        assert_eq!(gathered.ops.len(), 1);
        assert_eq!(inline_gather.sprites, 4);
        assert_eq!(inline_gather.runs_before, 4);
        assert_eq!(inline_gather.runs_after, 1);
        assert_ne!(ungathered.sprite_instances, gathered.sprite_instances);
        assert_eq!(
            sprite_painter_stream(&ungathered),
            sprite_painter_stream(&gathered)
        );
    }

    #[test]
    fn inline_sprite_analysis_tracks_mixed_draws() {
        let mut builder = FrameBuilder::default();
        builder.push_sprite(7, 0, 0, BlendMode::Alpha, 0, 0);
        builder.push_sprite(INVALID_TEXTURE_HANDLE, 1, 0, BlendMode::Alpha, 0, 1);
        builder.push_sprite(7, 2, 0, BlendMode::Alpha, 0, 2);
        builder.push_mesh(
            0,
            3,
            0,
            BlendMode::Alpha,
            0,
            MeshPayload {
                transform: Matrix4::IDENTITY,
                tint: [1.0; 4],
                vertices: MeshVertices::Shared(Arc::from([MeshVertex::default(); 3])),
            },
        );
        builder.push_sprite(7, 4, 0, BlendMode::Alpha, 0, 3);

        let (_, inline) = finish_test_builder_with_stats::<true>(
            builder,
            (0..4)
                .map(|index| test_sprite_instance(index as f32))
                .collect(),
        );
        assert_eq!(inline.sprites, 3);
        assert_eq!(inline.runs_before, 3);
        assert_eq!(inline.runs_after, 2);
    }

    fn sprite_run(frame: &RenderFrame, index: usize) -> SpriteRun {
        let DrawOp::Sprite(run) = frame.ops[index] else {
            panic!("expected sprite draw operation");
        };
        run
    }

    fn mesh_run(frame: &RenderFrame, index: usize) -> MeshRun {
        let DrawOp::Mesh(run) = frame.ops[index] else {
            panic!("expected mesh draw operation");
        };
        run
    }

    fn tmesh_draw(
        frame: &RenderFrame,
        index: usize,
    ) -> (
        TexturedMeshRun,
        &TexturedMeshInstanceRaw,
        &TexturedMeshGeometry,
    ) {
        let DrawOp::TexturedMesh(run) = frame.ops[index] else {
            panic!("expected textured-mesh draw operation");
        };
        let instance = frame
            .tmesh_instances
            .get(run.instance_start as usize)
            .expect("textured-mesh run references an instance");
        let geometry = frame
            .tmesh_geometries
            .get(run.geometry as usize)
            .expect("textured-mesh run references geometry");
        (run, instance, geometry)
    }

    #[derive(Default)]
    struct TestTextureContext {
        generation: u64,
        dims: HashMap<String, TextureMeta>,
        handles: HashMap<String, deadlib_render_core::TextureHandle>,
    }

    impl TextureContext for TestTextureContext {
        fn texture_registry_generation(&self) -> u64 {
            self.generation
        }

        fn texture_dims(&self, key: &str) -> Option<TextureMeta> {
            self.dims.get(key).copied()
        }

        fn sprite_sheet_dims(&self, key: &str) -> (u32, u32) {
            crate::font::parse_sprite_sheet_dims_from_key(key)
        }

        fn texture_handle(&self, key: &str) -> deadlib_render_core::TextureHandle {
            self.handles
                .get(key)
                .copied()
                .unwrap_or(deadlib_render_core::INVALID_TEXTURE_HANDLE)
        }
    }

    fn boxed_lines(lines: &[&str]) -> Vec<Box<str>> {
        lines.iter().map(|line| Box::<str>::from(*line)).collect()
    }

    fn test_layout() -> CachedTextLayout {
        CachedTextLayout {
            layout_seed: 1,
            font_height: 10,
            line_spacing: 10,
            max_logical_width_i: 0,
            texture_pages: Vec::new(),
            lines: Vec::new(),
            glyphs: Vec::new(),
            fill_batches: CachedTextMeshVariants::default(),
            stroke_batches: CachedTextMeshVariants::default(),
        }
    }

    fn test_glyph(texture_key: &Arc<str>) -> Glyph {
        Glyph {
            texture_key: Arc::clone(texture_key),
            stroke_texture_key: None,
            tex_rect: [0.0, 0.0, 8.0, 8.0],
            uv_scale: [0.5, 0.5],
            uv_offset: [0.0, 0.0],
            size: [8.0, 10.0],
            offset: [0.0, -10.0],
            advance: 8.0,
            advance_i32: 8,
        }
    }

    fn test_stroked_glyph(texture_key: &Arc<str>, stroke_key: &Arc<str>) -> Glyph {
        let mut glyph = test_glyph(texture_key);
        glyph.stroke_texture_key = Some(Arc::clone(stroke_key));
        glyph
    }

    fn test_sprite(source: SpriteSource) -> Actor {
        Actor::Sprite {
            vertex_color_encoding: Default::default(),
            align: [0.0, 0.0],
            offset: [4.0, 8.0],
            world_z: 0.0,
            size: [SizeSpec::Px(16.0), SizeSpec::Px(32.0)],
            source,
            tint: [0.8, 0.6, 0.4, 1.0],
            glow: [0.0; 4],
            skew: [0.0; 2],
            z: 2,
            cell: None,
            grid: None,
            uv_rect: None,
            visible: true,
            flip_x: false,
            flip_y: false,
            cropleft: 0.0,
            cropright: 0.0,
            croptop: 0.0,
            cropbottom: 0.0,
            fadeleft: 0.0,
            faderight: 0.0,
            fadetop: 0.0,
            fadebottom: 0.0,
            blend: BlendMode::Alpha,
            mask_source: false,
            mask_dest: false,
            rot_x_deg: 0.0,
            rot_y_deg: 0.0,
            rot_z_deg: 0.0,
            local_offset: [0.0, 0.0],
            local_offset_rot_sin_cos: [0.0, 1.0],
            texcoordvelocity: None,
            animate: false,
            state_delay: 0.0,
            scale: [1.0, 1.0],
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0; 4],
            effect: EffectState::default(),
        }
    }

    #[test]
    fn skewed_render_target_sprite_preserves_clamp_and_filter() {
        for nearest in [false, true] {
            let handle = deadlib_render_core::render_target_sample_handle(render_target_texture_handle(17), nearest);
            let mut actor = test_sprite(SpriteSource::RenderTarget {handle, size: [64.0, 32.0]});
            let Actor::Sprite {skew, ..} = &mut actor else {unreachable!()};
            *skew = [0.375, -0.25];
            let frame = super::build_passes(
                std::iter::once(super::ActorSegment::new(&[actor])), &[], [0.0; 4],
                &Metrics {left: -64.0, right: 64.0, top: 32.0, bottom: -32.0},
                &font::FontMap::default(), 0.0, &mut TextLayoutCache::default(),
                &mut ComposeScratch::default(), &super::NULL_TEXTURE_CONTEXT, None);
            let DrawOp::TexturedMesh(run) = frame.ops[0] else {panic!("skewed sprite must use mesh geometry")};
            let sampler = deadlib_render_core::texture_sampler_desc(
                deadlib_render_core::SamplerDesc::default(), run.texture_handle, true, run.sampler);
            assert_eq!(sampler.wrap, deadlib_render_core::SamplerWrap::Clamp,
                "a sprite becoming mesh geometry must keep render-target clamp addressing");
            assert_eq!(sampler.filter, if nearest {deadlib_render_core::SamplerFilter::Nearest}
                else {deadlib_render_core::SamplerFilter::Linear});
        }
    }

    #[test]
    fn render_targets_compose_dependency_order_without_replaying_onscreen() {
        let screen = render_target_texture_handle(1);
        let strips = render_target_texture_handle(2);
        let target_sprite = |handle| {
            test_sprite(SpriteSource::RenderTarget {
                handle,
                size: [64.0, 32.0],
            })
        };
        let targets = vec![
            crate::actors::RenderTarget {
                texture_handle: screen,
                size: [128, 64],
                viewport: [128, 64],
                logical_size: [64.0, 32.0],
                float_color: false,
                alpha: false,
                depth: false,
                preserve: false,
                children: Arc::from([test_sprite(SpriteSource::Solid)]),
            },
            crate::actors::RenderTarget {
                texture_handle: strips,
                size: [128, 64],
                viewport: [128, 64],
                logical_size: [64.0, 32.0],
                float_color: false,
                alpha: true,
                depth: false,
                preserve: false,
                children: Arc::from([target_sprite(screen)]),
            },
        ];
        let metrics = Metrics {
            left: -32.0,
            right: 32.0,
            top: 16.0,
            bottom: -16.0,
        };

        let fonts = font::FontMap::default();
        let mut text_cache = TextLayoutCache::default();
        let mut scratch = ComposeScratch::default();
        let actors = [target_sprite(strips)];
        let frame = super::build_passes(
            std::iter::once(super::ActorSegment::new(&actors)),
            &targets,
            [0.0, 0.0, 0.0, 1.0],
            &metrics,
            &fonts,
            0.0,
            &mut text_cache,
            &mut scratch,
            &super::NULL_TEXTURE_CONTEXT,
            None,
        );

        assert_eq!(frame.render_targets.len(), 2);
        assert_eq!(scratch.render_target_scratches.len(), 2);
        assert!(scratch.render_target_scratches.capacity() >= 2);
        assert_eq!(frame.render_targets[0].texture_handle, screen);
        assert_eq!(frame.render_targets[1].texture_handle, strips);
        assert_eq!(
            (
                frame.render_targets[0].width,
                frame.render_targets[0].height
            ),
            (128, 64)
        );
        assert!(!frame.render_targets[0].alpha);
        assert!(frame.render_targets[1].alpha);
        let DrawOp::Sprite(strips_input) = frame.render_targets[1].ops[0] else {
            panic!("second render target must sample the first");
        };
        assert_eq!(strips_input.texture_handle, screen);
        let DrawOp::Sprite(main) = frame.ops[0] else {
            panic!("main pass must draw only the final target sprite");
        };
        assert_eq!(main.texture_handle, strips);
        assert_eq!(frame.sprite_instances.len(), 1);
    }

    #[test]
    fn build_screen_reserves_recycled_buffers_from_len() {
        let actor = Actor::Mesh {
            vertex_color_encoding: Default::default(),
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            tint: [1.0; 4],
            vertices: Arc::from(vec![MeshVertex::default(); 3]),
            visible: true,
            blend: BlendMode::Alpha,
            z: 0,
        };
        let actors = vec![actor; 101];
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let fonts = font::FontMap::default();
        let mut text_cache = TextLayoutCache::default();
        let mut scratch = ComposeScratch::default();
        scratch.frame_builder.items = Vec::with_capacity(100);
        scratch.cameras = Vec::with_capacity(2);
        scratch.masks = Vec::with_capacity(4);

        let render = build_screen_cached_with_scratch(
            &actors,
            [0.0, 0.0, 0.0, 1.0],
            &metrics,
            &fonts,
            0.0,
            &mut text_cache,
            &mut scratch,
        );

        assert!(scratch.frame_builder.items.capacity() >= actors.len().saturating_mul(4));
        assert_eq!(render.mesh_vertices.len(), actors.len().saturating_mul(3));
        assert!(render.cameras.capacity() >= 4);
    }

    #[test]
    fn reusable_mesh_composes_shared_vertices_and_tint() {
        let vertices = Arc::new(vec![MeshVertex {
            pos: [3.0, 7.0],
            color: [0.8, 0.6, 0.4, 0.5],
        }]);
        let actors = [Actor::ReusableMesh {
            vertex_range: None,
            vertex_color_encoding: Default::default(),
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            size: [SizeSpec::Px(1.0), SizeSpec::Px(1.0)],
            tint: [0.5, 0.25, 1.0, 0.75],
            vertices: Arc::clone(&vertices),
            visible: true,
            blend: BlendMode::Alpha,
            z: 4,
        }];
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };

        let render = build_screen(&actors, [0.0; 4], &metrics, &font::FontMap::default(), 0.0);
        let run = mesh_run(&render, 0);
        let composed = &render.mesh_vertices
            [run.vertex_start as usize..(run.vertex_start + run.vertex_count) as usize];
        assert_eq!(composed.len(), vertices.len());
        assert_eq!(composed[0].color, [0.4, 0.15, 0.4, 0.375]);
    }

    #[test]
    fn reusable_mesh_draws_only_the_selected_triangles() {
        let vertices = Arc::new(
            (0..12)
                .map(|x| MeshVertex {
                    pos: [x as f32, 0.0],
                    color: [1.0; 4],
                })
                .collect(),
        );
        let actors = [Actor::ReusableMesh {
            align: [0.0; 2],
            offset: [-3.0, 0.0],
            size: [SizeSpec::Px(12.0), SizeSpec::Px(1.0)],
            tint: [1.0; 4],
            vertex_color_encoding: Default::default(),
            vertices,
            vertex_range: Some(3..9),
            visible: true,
            blend: BlendMode::Alpha,
            z: 4,
        }];
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let frame = build_screen(&actors, [0.0; 4], &metrics, &font::FontMap::default(), 0.0);
        let run = mesh_run(&frame, 0);
        assert_eq!(run.vertex_count, 6);
        for (index, vertex) in frame.mesh_vertices.iter().enumerate() {
            assert_eq!(vertex.pos[0], index as f32);
        }
    }

    #[test]
    fn transient_textured_mesh_buffers_do_not_coalesce() {
        let instance = TexturedMeshInstanceRaw::new(
            Matrix4::IDENTITY,
            [1.0; 4],
            [1.0; 2],
            [0.0; 2],
            [0.0; 2],
            false,
        );
        let object = |x| EditableDraw {
            texture_handle: 1,
            order: x as u32,
            z: 0,
            blend: BlendMode::Alpha,
            camera: 0,
            object_type: EditablePayload::TexturedMesh {
                instance,
                vertices: deadlib_render_core::TexturedMeshVertices::Transient(vec![
                    TexturedMeshVertex {
                        normal: [0.0; 4],
                        pos: [x, 0.0, 0.0],
                        ..TexturedMeshVertex::default()
                    },
                ]),
                geom_cache_key: INVALID_TMESH_CACHE_KEY,
                depth_test: false,
                depth_write: false,
                depth_test_on_fail: false,
                clear_depth: false,
                clear_depth_after: false,
                sampler: None,
            },
        };
        let mut builder = FrameBuilder::default();
        builder.push(object(1.0));
        builder.push(object(2.0));
        let mut mesh_vertices = Vec::new();
        let mut instances = Vec::new();
        let mut geometries = Vec::new();
        let mut ops = Vec::new();
        let mut geometry_index = super::FrameGeometryIndex::default();

        let mut recycled_geometries = super::RecycledGeometryPool::default();
        let mut recycled_text = Vec::new();
        super::finish_frame(
            false,
            &mut builder,
            None,
            &mut recycled_geometries,
            &mut recycled_text,
            &mut mesh_vertices,
            &mut instances,
            &mut geometries,
            &mut ops,
            &mut geometry_index,
        );

        assert_eq!(ops.len(), 2);
        assert_eq!(instances.len(), 2);
        assert_eq!(geometries.len(), 2);
        assert!(matches!(ops[0], DrawOp::TexturedMesh(run) if run.geometry == 0));
        assert!(matches!(ops[1], DrawOp::TexturedMesh(run) if run.geometry == 1));
    }

    #[test]
    fn textured_geometry_entry_dedupes_and_preserves_saturation() {
        let vertices = || {
            deadlib_render_core::TexturedMeshVertices::Shared(Arc::from([
                TexturedMeshVertex::default(),
            ]))
        };
        let mut geometries = Vec::new();
        let mut map = super::FrameGeometryIndex::default();

        for key in 1..=super::FRAME_TMESH_GEOMS_MAX as u64 {
            let identity = super::TMeshGeomKey::Cached(key);
            assert_eq!(
                super::push_tmesh_geometry(
                    vertices,
                    key,
                    Some(identity),
                    &mut geometries,
                    &mut map,
                ),
                key as u32 - 1,
            );
            assert_eq!(
                super::push_tmesh_geometry(
                    vertices,
                    key,
                    Some(identity),
                    &mut geometries,
                    &mut map,
                ),
                key as u32 - 1,
            );
        }

        assert_eq!(geometries.len(), super::FRAME_TMESH_GEOMS_MAX);
        assert_eq!(map.entries.len(), super::FRAME_TMESH_GEOMS_MAX);
        let saturated_key = super::FRAME_TMESH_GEOMS_MAX as u64 + 1;
        let saturated_identity = super::TMeshGeomKey::Cached(saturated_key);
        assert_eq!(
            super::push_tmesh_geometry(
                vertices,
                saturated_key,
                Some(saturated_identity),
                &mut geometries,
                &mut map,
            ),
            super::FRAME_TMESH_GEOMS_MAX as u32,
        );
        assert_eq!(
            super::push_tmesh_geometry(
                vertices,
                saturated_key,
                Some(saturated_identity),
                &mut geometries,
                &mut map,
            ),
            super::FRAME_TMESH_GEOMS_MAX as u32 + 1,
        );
        assert_eq!(map.entries.len(), super::FRAME_TMESH_GEOMS_MAX);
    }

    #[test]
    fn flat_camera_scope_matches_nested_camera() {
        let vertices: Arc<[MeshVertex]> = Arc::from([
            MeshVertex {
                pos: [0.0, 0.0],
                color: [1.0, 0.0, 0.0, 1.0],
            },
            MeshVertex {
                pos: [12.0, 0.0],
                color: [0.0, 1.0, 0.0, 1.0],
            },
            MeshVertex {
                pos: [0.0, 9.0],
                color: [0.0, 0.0, 1.0, 1.0],
            },
        ]);
        let mesh = Actor::Mesh {
            vertex_color_encoding: Default::default(),
            align: [0.0, 0.0],
            offset: [3.0, 4.0],
            size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            tint: [1.0; 4],
            vertices,
            visible: true,
            blend: BlendMode::Alpha,
            z: 7,
        };
        let view_proj = Matrix4::from_cols_array(&[
            1.0, 0.0, 0.0, 0.0, //
            0.0, 2.0, 0.0, 0.0, //
            0.0, 0.0, 3.0, 0.0, //
            4.0, 5.0, 6.0, 1.0,
        ]);
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let fonts = font::FontMap::default();
        let nested = [Actor::Camera {
            view_proj,
            children: vec![mesh.clone()],
        }];
        let flat = [Actor::CameraPush { view_proj }, mesh, Actor::CameraPop];

        let nested_render = build_screen(&nested, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);
        let flat_render = build_screen(&flat, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);

        assert_eq!(nested_render.clear_color, flat_render.clear_color);
        assert_eq!(nested_render.cameras.len(), flat_render.cameras.len());
        for (nested_camera, flat_camera) in nested_render.cameras.iter().zip(&flat_render.cameras) {
            assert_eq!(nested_camera.to_cols_array(), flat_camera.to_cols_array());
        }
        assert_eq!(nested_render.ops, flat_render.ops);
        assert_eq!(nested_render.mesh_vertices, flat_render.mesh_vertices);

        // Repeated Models under the same frame must reuse its camera rather
        // than exhaust the u8 camera IDs and fall back to the default camera.
        let repeated = flat
            .iter()
            .cloned()
            .cycle()
            .take(300 * flat.len())
            .collect::<Vec<_>>();
        let repeated_render = build_screen(&repeated, [0.0; 4], &metrics, &fonts, 0.0);
        assert_eq!(repeated_render.cameras.len(), 2);
        assert!(repeated_render.ops.iter().all(|op| matches!(op,
            deadlib_render_core::DrawOp::Mesh(run) if run.camera == 1)));

        let resources = ActorResourceArena::new(0);
        let mut contiguous_text = TextLayoutCache::default();
        let mut contiguous_scratch = ComposeScratch::default();
        let contiguous = build_screen_cached_with_scratch_and_texture_context_and_actor_resources(
            &flat,
            [0.0, 0.0, 0.0, 1.0],
            &metrics,
            &fonts,
            0.0,
            &mut contiguous_text,
            &mut contiguous_scratch,
            &TestDrawTextureContext,
            &resources,
        );
        let segments = [
            ActorSegment::new(&flat[..1]),
            ActorSegment::new(&flat[1..2]),
            ActorSegment::new(&flat[2..]),
        ];
        let mut segmented_text = TextLayoutCache::default();
        let mut segmented_scratch = ComposeScratch::default();
        let segmented =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &segments,
                [0.0, 0.0, 0.0, 1.0],
                &metrics,
                &fonts,
                0.0,
                &mut segmented_text,
                &mut segmented_scratch,
                &TestDrawTextureContext,
                &resources,
            );
        assert_test_frames_equal(&contiguous, &segmented);
    }

    #[test]
    fn shifted_actor_segment_matches_materialized_actor_z() {
        let vertices: Arc<[MeshVertex]> = Arc::from([
            MeshVertex {
                pos: [0.0, 0.0],
                color: [1.0; 4],
            },
            MeshVertex {
                pos: [12.0, 0.0],
                color: [1.0; 4],
            },
            MeshVertex {
                pos: [0.0, 9.0],
                color: [1.0; 4],
            },
        ]);
        let source = [Actor::Mesh {
            vertex_color_encoding: Default::default(),
            align: [0.0, 0.0],
            offset: [3.0, 4.0],
            size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            tint: [0.5, 0.25, 0.75, 0.8],
            vertices: Arc::clone(&vertices),
            visible: true,
            blend: BlendMode::Alpha,
            z: 7,
        }];
        let materialized = [Actor::Mesh {
            vertex_color_encoding: Default::default(),
            align: [0.0, 0.0],
            offset: [3.0, 4.0],
            size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            tint: [0.5, 0.25, 0.75, 0.8],
            vertices,
            visible: true,
            blend: BlendMode::Alpha,
            z: 107,
        }];
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let fonts = font::FontMap::default();
        let expected = build_screen(&materialized, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);
        let resources = ActorResourceArena::new(0);
        let mut text = TextLayoutCache::default();
        let mut scratch = ComposeScratch::default();
        let actual =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[ActorSegment::shifted(&source, 100)],
                [0.0, 0.0, 0.0, 1.0],
                &metrics,
                &fonts,
                0.0,
                &mut text,
                &mut scratch,
                &TestDrawTextureContext,
                &resources,
            );
        assert_test_frames_equal(&expected, &actual);
    }

    #[test]
    fn isolated_subtrees_keep_local_layers_and_sibling_order() {
        let metrics = Metrics::centered(640.0, 480.0);
        let quad = |color: [f32; 4], z: i16| Actor::Frame {
            align: [0.0; 2],
            offset: [10.0; 2],
            size: [SizeSpec::Px(10.0); 2],
            children: Vec::new(),
            background: Some(crate::actors::Background::Color(color)),
            z,
        };
        let red = [1.0, 0.0, 0.0, 1.0];
        let green = [0.0, 1.0, 0.0, 1.0];
        let blue = [0.0, 0.0, 1.0, 1.0];
        for isolated in [false, true] {
            let children: Arc<[Actor]> =
                Arc::from([quad(blue, 200), quad(red, 90), quad(green, 140)]);
            let actors = std::array::from_fn::<_, 2, _>(|_| Actor::SharedTransform {
                transform: Matrix4::IDENTITY,
                source_view_proj: metrics.projection(),
                children: Arc::clone(&children),
                isolate_order: isolated,
                z: 0,
                tint: [1.0; 4],
                blend: None,
            });
            let frame = build_screen(&actors, [0.0; 4], &metrics, &font::FontMap::default(), 0.0);
            let colors: Vec<_> = frame
                .ops
                .iter()
                .flat_map(|op| {
                    let deadlib_render_core::DrawOp::Sprite(run) = op else {
                        panic!("quad stays a sprite")
                    };
                    frame.sprite_instances[run.instance_start as usize
                        ..(run.instance_start + run.instance_count) as usize]
                        .iter()
                        .map(|instance| instance.tint)
                })
                .collect();
            assert_eq!(
                colors,
                if isolated {
                    vec![red, green, blue, red, green, blue]
                } else {
                    vec![red, red, green, green, blue, blue]
                }
            );
        }
    }

    #[test]
    fn shared_transform_remaps_nested_source_cameras() {
        let metrics = Metrics {
            left: -800.0,
            right: 800.0,
            top: 450.0,
            bottom: -450.0,
        };
        let source_view_proj =
            deadlib_math::Mat4::orthographic_rh_gl(-427.0, 427.0, -240.0, 240.0, -1.0, 1.0);
        let nested_view_proj =
            Matrix4::from_translation(Vector3::new(0.25, -0.5, 0.0)) * source_view_proj;
        let transform = Matrix4::from_translation(Vector3::new(-800.0, 450.0, 0.0))
            * Matrix4::from_scale(Vector3::new(1600.0 / 854.0, 1600.0 / 854.0, 1.0))
            * Matrix4::from_translation(Vector3::new(800.0, -450.0, 0.0));
        let actors = [Actor::SharedTransform {
            isolate_order: false,
            transform,
            source_view_proj,
            children: Arc::from([
                Actor::CameraPush {
                    view_proj: nested_view_proj,
                },
                Actor::CameraPop,
            ]),
            z: 0,
            tint: [1.0; 4],
            blend: None,
        }];

        let render = build_screen(
            &actors,
            [0.0, 0.0, 0.0, 1.0],
            &metrics,
            &font::FontMap::default(),
            0.0,
        );
        let root_view_proj = deadlib_math::Mat4::orthographic_rh_gl(
            metrics.left,
            metrics.right,
            metrics.bottom,
            metrics.top,
            -1.0,
            1.0,
        );
        let expected = [
            root_view_proj,
            root_view_proj * transform,
            root_view_proj * transform * source_view_proj.inverse() * nested_view_proj,
        ];
        assert_eq!(render.cameras.len(), expected.len());
        for (actual, expected) in render.cameras.iter().zip(expected) {
            for (actual, expected) in actual
                .to_cols_array()
                .into_iter()
                .zip(expected.to_cols_array())
            {
                assert!((actual - expected).abs() < 0.00001);
            }
        }
    }

    #[test]
    fn actor_segment_keeps_camera_metadata_borrowed() {
        assert!(
            // The screen transform adds one borrowed pointer, never a matrix.
            std::mem::size_of::<ActorSegment<'_>>()
                <= 96 + std::mem::size_of::<&Matrix4>(),
            "actor segments must not embed retained 4x4 camera matrices: {} bytes",
            std::mem::size_of::<ActorSegment<'_>>()
        );
    }

    #[test]
    fn flat_mesh_placement_matches_actor_matrix_arithmetic() {
        use super::{
            SmRect, TexturedMeshPlacement, flat_mesh_supports_affine_placement,
            place_flat_mesh_affine, place_rect, textured_mesh_world_placement,
        };
        use deadlib_math::Vec4;

        let mut affine = Matrix4::from_rotation_x(0.31)
            * Matrix4::from_rotation_z(-1.6)
            * Matrix4::from_scale(Vector3::new(-1.25, 0.5, 2.0));
        affine.w_axis = Vec4::new(-0.0, 2.0, -3.0, 1.0);
        let mut signed_zero_basis = Matrix4::IDENTITY;
        signed_zero_basis.x_axis = Vec4::new(-1.0, 0.0, -2.0, 0.0);
        let mut projective = affine;
        projective.x_axis.w = -0.03125;
        projective.y_axis.w = 0.0625;
        projective.w_axis.w = 0.75;
        let mut nonfinite = affine;
        nonfinite.z_axis.x = f32::INFINITY;
        let local_transforms = [
            (Matrix4::IDENTITY, true),
            (affine, true),
            (signed_zero_basis, false),
            (projective, false),
            (nonfinite, false),
        ];
        let size = [SizeSpec::Px(0.0); 2];

        for origin in [[-0.0; 2], [30.5, -205.0], [-15.0, 5.0]] {
            let parent = SmRect {
                x: origin[0],
                y: origin[1],
                w: 640.0,
                h: 480.0,
            };
            let metrics = Metrics {
                left: origin[0],
                top: origin[1],
                right: 640.0,
                bottom: -480.0,
            };
            for offset in [
                [-0.0, 0.0],
                [1.125, -120.32],
                [-98.51, 300.0],
                [f32::INFINITY, 22.5],
                [22.5, f32::NAN],
            ] {
                for world_z in [-0.0, 0.0, 17.4, -10.125, f32::NEG_INFINITY] {
                    let rect = place_rect(parent, [0.0; 2], offset, size);
                    let translation =
                        Vector3::new(metrics.left + rect.x, metrics.top - rect.y, world_z);
                    let expected = Matrix4::from_translation(translation)
                        * Matrix4::from_scale(Vector3::new(1.0, -1.0, 1.0));
                    for (local, direct_affine) in local_transforms {
                        assert_eq!(flat_mesh_supports_affine_placement(&local), direct_affine);
                        let fast = direct_affine
                            .then(|| {
                                place_flat_mesh_affine(&local, parent, &metrics, offset, world_z)
                            })
                            .flatten();
                        assert_eq!(fast.is_some(), direct_affine && translation.is_finite());
                        let actual = fast
                            .unwrap_or_else(|| {
                                textured_mesh_world_placement(
                                    &TexturedMeshPlacement::Flat { direct_affine },
                                    parent,
                                    &metrics,
                                    offset,
                                    world_z,
                                ) * local
                            })
                            .to_cols_array();
                        let expected = (expected * local).to_cols_array();
                        for (actual, expected) in actual.into_iter().zip(expected) {
                            if expected.is_nan() {
                                assert!(actual.is_nan());
                            } else {
                                assert_eq!(actual.to_bits(), expected.to_bits());
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn flat_draw_tail_matches_actor_render_frame() {
        let view_proj = Matrix4::from_translation(Vector3::new(3.0, 4.0, 5.0));
        let eye = Matrix4::from_rotation_x(0.3) * Matrix4::from_scale(Vector3::new(0.9, -0.9, 1.0));
        let environment = crate::actors::MeshEnvironment::sphere_map(
            None,
            crate::actors::MeshSphereMap {
                camera: Some((view_proj, eye)),
                transform: Matrix4::from_rotation_y(0.7),
                additive_texture: Some(Arc::from("reflection.png")),
                additive_uv: [0.0, 0.0, 1.0, 1.0],
            },
        );
        let source = SpriteSource::static_texture("flat-note.png");
        let vertices: Arc<[TexturedMeshVertex]> = Arc::from([
            TexturedMeshVertex {
                normal: [0.0, 0.0, 1.0, 6.0],
                pos: [-1.0, -1.0, 0.0],
                uv: [0.0, 0.0],
                tex_matrix_scale: [1.0, 1.0],
                color: [1.0; 4],
            },
            TexturedMeshVertex {
                normal: [0.0, 0.0, 1.0, 6.0],
                pos: [1.0, -1.0, 0.0],
                uv: [1.0, 0.0],
                tex_matrix_scale: [1.0, 1.0],
                color: [1.0; 4],
            },
            TexturedMeshVertex {
                normal: [0.0, 0.0, 1.0, 6.0],
                pos: [0.0, 1.0, 0.0],
                uv: [0.5, 1.0],
                tex_matrix_scale: [1.0, 1.0],
                color: [1.0; 4],
            },
        ]);
        let sprite = FlatSprite {
            vertex_color_encoding: Default::default(),
            center: [32.0, 48.0],
            world_z: 7.0,
            size: [64.0, 64.0],
            source: source.clone(),
            tint: [0.8, 0.7, 0.6, 0.5],
            glow: [1.0, 1.0, 1.0, 0.25],
            uv_rect: [0.1, 0.2, 0.8, 0.9],
            flip_x: true,
            flip_y: false,
            fade: [0.1, 0.2, 0.3, 0.4],
            blend: BlendMode::Alpha,
            rot_x_deg: -123.0,
            rot_y_deg: 12.0,
            rot_z_deg: 24.0,
            z: 8,
        };
        let mesh = FlatTexturedMesh {
            vertex_color_encoding: Default::default(),
            environment: Some(environment.clone()),
            offset: [16.0, 20.0],
            world_z: 9.0,
            local_transform: Matrix4::from_rotation_z(0.25),
            direct_affine_placement: true,
            texture: "flat-model.png".into(),
            tint: [0.4, 0.5, 0.6, 0.7],
            glow: [0.8, 0.9, 1.0, 0.2],
            vertices: FlatMeshVertices::Shared(Arc::clone(&vertices)),
            geom_cache_key: 41,
            uv_scale: [0.5, 0.75],
            uv_offset: [0.1, 0.2],
            uv_tex_shift: [0.3, 0.4],
            depth_test: false,
            depth_write: false,
            depth_test_on_fail: false,
            clear_depth: false,
            clear_depth_after: false,
            cull_mode: deadlib_render_core::CullMode::Back,
            blend: BlendMode::Add,
            z: 9,
        };
        let actor_sprite = Actor::Sprite {
            vertex_color_encoding: Default::default(),
            align: [0.5, 0.5],
            offset: sprite.center,
            world_z: sprite.world_z,
            size: [SizeSpec::Px(sprite.size[0]), SizeSpec::Px(sprite.size[1])],
            source,
            tint: sprite.tint,
            glow: sprite.glow,
            skew: [0.0; 2],
            z: sprite.z,
            cell: None,
            grid: None,
            uv_rect: Some(sprite.uv_rect),
            visible: true,
            flip_x: sprite.flip_x,
            flip_y: sprite.flip_y,
            cropleft: 0.0,
            cropright: 0.0,
            croptop: 0.0,
            cropbottom: 0.0,
            fadeleft: sprite.fade[0],
            faderight: sprite.fade[1],
            fadetop: sprite.fade[2],
            fadebottom: sprite.fade[3],
            blend: sprite.blend,
            mask_source: false,
            mask_dest: false,
            rot_x_deg: sprite.rot_x_deg,
            rot_y_deg: sprite.rot_y_deg,
            rot_z_deg: sprite.rot_z_deg,
            local_offset: [0.0, 0.0],
            local_offset_rot_sin_cos: [0.0, 1.0],
            texcoordvelocity: None,
            animate: false,
            state_delay: 0.0,
            scale: [1.0, 1.0],
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0; 4],
            effect: EffectState::default(),
        };
        let actor_mesh = Actor::TexturedMesh {
            vertex_color_encoding: Default::default(),
            environment: Some(environment.clone()),
            align: [0.0, 0.0],
            offset: mesh.offset,
            world_z: mesh.world_z,
            size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            local_transform: mesh.local_transform,
            texture: mesh.texture.clone(),
            tint: mesh.tint,
            glow: mesh.glow,
            vertices,
            geom_cache_key: mesh.geom_cache_key,
            uv_scale: mesh.uv_scale,
            uv_offset: mesh.uv_offset,
            uv_tex_shift: mesh.uv_tex_shift,
            depth_test: mesh.depth_test,
            depth_write: mesh.depth_write,
            depth_test_on_fail: mesh.depth_test_on_fail,
            clear_depth: mesh.clear_depth,
            clear_depth_after: mesh.clear_depth_after,
            cull_mode: mesh.cull_mode,
            visible: true,
            blend: mesh.blend,
            z: mesh.z,
        };
        let mut prefix = actor_mesh.clone();
        let Actor::TexturedMesh { z, .. } = &mut prefix else {
            unreachable!();
        };
        *z = 7;
        let expected_actors = [
            Actor::CameraPush { view_proj },
            prefix.clone(),
            actor_sprite,
            actor_mesh,
            Actor::CameraPop,
        ];
        let flat_draws = [FlatDraw::Sprite(sprite), FlatDraw::TexturedMesh(mesh)];
        let camera_scope = [Actor::CameraPush { view_proj }, prefix, Actor::CameraPop];
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let fonts = font::FontMap::default();
        let expected = build_screen(
            &expected_actors,
            [0.0, 0.0, 0.0, 1.0],
            &metrics,
            &fonts,
            0.0,
        );
        let resources = ActorResourceArena::new(0);
        let mut text = TextLayoutCache::default();
        let mut scratch = ComposeScratch::default();
        let actual =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[ActorSegment::new(&camera_scope).with_flat_draws(&flat_draws, Some(&view_proj))],
                [0.0, 0.0, 0.0, 1.0],
                &metrics,
                &fonts,
                0.0,
                &mut text,
                &mut scratch,
                &TestDrawTextureContext,
                &resources,
            );
        assert_test_frames_equal(&expected, &actual);

        // Both Model passes retain culling/environment state through flat draws.
        // The tilted Sprite also emits diffuse/glow meshes, with no Model state.
        assert!(actual.sprite_instances.is_empty());
        assert_eq!(actual.tmesh_instances.len(), 6);
        let model_texture = TestDrawTextureContext.texture_handle("flat-model.png");
        let model_instances: Vec<_> = actual.ops.iter().filter_map(|op| match op {
            DrawOp::TexturedMesh(run) if run.texture_handle == model_texture => Some(run),
            _ => None,
        }).flat_map(|run| {
            let start = run.instance_start as usize;
            &actual.tmesh_instances[start..start + run.instance_count as usize]
        }).collect();
        assert_eq!(model_instances.len(), 4);
        let expected_eye = eye
            * Matrix4::from_translation(Vector3::new(16.0, 80.0, 9.0))
            * Matrix4::from_scale(Vector3::new(1.0, -1.0, 1.0))
            * environment.sphere.as_deref().unwrap().transform;
        for instance in &model_instances {
            if instance.texture_mask > 0.5 {
                assert_eq!(instance.sphere_rows, [[0.0; 4]; 3]);
                assert_eq!(instance.additive_texture, 0);
            } else {
                assert_eq!(
                    instance.sphere_rows,
                    [
                        expected_eye.row(0).to_array(),
                        expected_eye.row(1).to_array(),
                        expected_eye.row(2).to_array()
                    ]
                );
                assert_ne!(instance.additive_texture, 0);
            }
        }
        assert!(model_instances.iter().all(|i| i.cull_mode == 1.0));
        let sprite_texture = TestDrawTextureContext.texture_handle("flat-note.png");
        let mut sprite_instances = 0;
        for run in actual.ops.iter().filter_map(|op| match op {
            DrawOp::TexturedMesh(run) if run.texture_handle == sprite_texture => Some(run),
            _ => None,
        }) {
            let start = run.instance_start as usize;
            for instance in &actual.tmesh_instances[start..start + run.instance_count as usize] {
                assert_eq!(instance.cull_mode, 0.0);
                assert_eq!(instance.sphere_rows, [[0.0; 4]; 3]);
                assert_eq!(instance.additive_texture, 0);
                sprite_instances += 1;
            }
        }
        assert_eq!(sprite_instances, 2);
        let root_camera = Matrix4::from_scale(Vector3::new(0.8, 0.9, 1.0));
        let camera_suffix = Matrix4::from_rotation_z(0.2);
        let tint = [0.7, 0.8, 0.9, 0.6];
        let fold = Some(ActorXFold::new(50.0, 0.75));
        let mut expected_text = TextLayoutCache::default();
        let mut expected_scratch = ComposeScratch::default();
        let expected_transformed =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[ActorSegment::transformed(
                    &expected_actors,
                    100,
                    &tint,
                    Some(BlendMode::Add),
                    &root_camera,
                    &camera_suffix,
                    fold,
                )],
                [0.0, 0.0, 0.0, 1.0],
                &metrics,
                &fonts,
                0.0,
                &mut expected_text,
                &mut expected_scratch,
                &TestDrawTextureContext,
                &resources,
            );
        let mut actual_text = TextLayoutCache::default();
        let mut actual_scratch = ComposeScratch::default();
        let actual_transformed =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[ActorSegment::transformed(
                    &camera_scope,
                    100,
                    &tint,
                    Some(BlendMode::Add),
                    &root_camera,
                    &camera_suffix,
                    fold,
                )
                .with_flat_draws(&flat_draws, Some(&(view_proj * camera_suffix)))],
                [0.0, 0.0, 0.0, 1.0],
                &metrics,
                &fonts,
                0.0,
                &mut actual_text,
                &mut actual_scratch,
                &TestDrawTextureContext,
                &resources,
            );
        assert_test_frames_equal(&expected_transformed, &actual_transformed);
    }

    #[test]
    fn transformed_actor_segment_matches_materialized_style_and_cameras() {
        let vertices: Arc<[MeshVertex]> = Arc::from([
            MeshVertex {
                pos: [0.0, 0.0],
                color: [1.0; 4],
            },
            MeshVertex {
                pos: [12.0, 0.0],
                color: [1.0; 4],
            },
            MeshVertex {
                pos: [0.0, 9.0],
                color: [1.0; 4],
            },
        ]);
        let mesh = |tint, blend, z| Actor::Mesh {
            vertex_color_encoding: Default::default(),
            align: [0.0, 0.0],
            offset: [3.0, 4.0],
            size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            tint,
            vertices: Arc::clone(&vertices),
            visible: true,
            blend,
            z,
        };
        let view_proj = Matrix4::from_translation(Vector3::new(3.0, 4.0, 5.0));
        let root_camera = Matrix4::from_scale(Vector3::new(0.5, 0.75, 1.0));
        let camera_suffix = Matrix4::from_rotation_z(0.25);
        let source = [
            mesh([0.5, 0.25, 0.75, 0.8], BlendMode::Alpha, 7),
            Actor::CameraPush { view_proj },
            mesh([0.25, 0.5, 0.8, 1.0], BlendMode::Multiply, 8),
            Actor::CameraPop,
            mesh([0.6, 0.3, 0.2, 0.9], BlendMode::Subtract, 10),
            Actor::Camera {
                view_proj,
                children: vec![mesh([0.2, 0.4, 0.6, 0.8], BlendMode::Subtract, 9)],
            },
        ];
        let segment_tint = [0.8, 0.7, 0.6, 0.5];
        let materialized = [
            Actor::CameraPush {
                view_proj: root_camera,
            },
            mesh(
                mul_rgba([0.5, 0.25, 0.75, 0.8], segment_tint),
                BlendMode::Add,
                107,
            ),
            Actor::CameraPop,
            Actor::CameraPush {
                view_proj: view_proj * camera_suffix,
            },
            mesh(
                mul_rgba([0.25, 0.5, 0.8, 1.0], segment_tint),
                BlendMode::Add,
                108,
            ),
            Actor::CameraPop,
            Actor::CameraPush {
                view_proj: root_camera,
            },
            mesh(
                mul_rgba([0.6, 0.3, 0.2, 0.9], segment_tint),
                BlendMode::Add,
                110,
            ),
            Actor::CameraPop,
            Actor::Camera {
                view_proj: view_proj * camera_suffix,
                children: vec![mesh(
                    mul_rgba([0.2, 0.4, 0.6, 0.8], segment_tint),
                    BlendMode::Add,
                    109,
                )],
            },
        ];
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let fonts = font::FontMap::default();
        let expected = build_screen(&materialized, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);
        let resources = ActorResourceArena::new(0);
        let mut text = TextLayoutCache::default();
        let mut scratch = ComposeScratch::default();
        let actual =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[ActorSegment::transformed(
                    &source,
                    100,
                    &segment_tint,
                    Some(BlendMode::Add),
                    &root_camera,
                    &camera_suffix,
                    None,
                )],
                [0.0, 0.0, 0.0, 1.0],
                &metrics,
                &fonts,
                0.0,
                &mut text,
                &mut scratch,
                &TestDrawTextureContext,
                &resources,
            );
        assert_test_frames_equal(&expected, &actual);
    }

    #[test]
    fn folded_actor_segment_matches_materialized_wrapper_boundaries() {
        let vertices: Arc<[MeshVertex]> = Arc::from([
            MeshVertex {
                pos: [0.0, 0.0],
                color: [1.0; 4],
            },
            MeshVertex {
                pos: [12.0, 0.0],
                color: [1.0; 4],
            },
            MeshVertex {
                pos: [0.0, 9.0],
                color: [1.0; 4],
            },
        ]);
        let mesh = |x| Actor::Mesh {
            vertex_color_encoding: Default::default(),
            align: [0.0, 0.0],
            offset: [x, 4.0],
            size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            tint: [1.0; 4],
            vertices: Arc::clone(&vertices),
            visible: true,
            blend: BlendMode::Alpha,
            z: 0,
        };
        let text = test_stroked_text_actor();
        let source = vec![
            mesh(20.0),
            Actor::Frame {
                align: [0.0, 0.0],
                offset: [30.0, 0.0],
                size: [SizeSpec::Fill, SizeSpec::Fill],
                children: vec![mesh(40.0)],
                background: None,
                z: 0,
            },
            Actor::SharedFrame {
                align: [0.0, 0.0],
                offset: [50.0, 0.0],
                size: [SizeSpec::Fill, SizeSpec::Fill],
                children: Arc::from([mesh(60.0)]),
                background: None,
                z: 0,
                tint: [1.0; 4],
                blend: None,
            },
            Actor::Camera {
                view_proj: Matrix4::IDENTITY,
                children: vec![mesh(70.0)],
            },
            Actor::Shadow {
                len: [1.0, 1.0],
                color: [0.0, 0.0, 0.0, 1.0],
                child: Box::new(mesh(80.0)),
            },
            text.clone(),
        ];
        let mut materialized_text = text;
        let Actor::Text { offset, scale, .. } = &mut materialized_text else {
            unreachable!("test text helper returns a text actor");
        };
        offset[0] = 55.0;
        scale[0] = 0.5;
        let materialized = vec![
            mesh(60.0),
            Actor::Frame {
                align: [0.0, 0.0],
                offset: [65.0, 0.0],
                size: [SizeSpec::Fill, SizeSpec::Fill],
                children: vec![mesh(70.0)],
                background: None,
                z: 0,
            },
            Actor::SharedFrame {
                align: [0.0, 0.0],
                offset: [75.0, 0.0],
                size: [SizeSpec::Fill, SizeSpec::Fill],
                children: Arc::from([mesh(60.0)]),
                background: None,
                z: 0,
                tint: [1.0; 4],
                blend: None,
            },
            Actor::Camera {
                view_proj: Matrix4::IDENTITY,
                children: vec![mesh(85.0)],
            },
            Actor::Shadow {
                len: [1.0, 1.0],
                color: [0.0, 0.0, 0.0, 1.0],
                child: Box::new(mesh(90.0)),
            },
            materialized_text,
        ];
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let expected = build_screen(&materialized, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);
        let resources = ActorResourceArena::new(0);
        let mut text_cache = TextLayoutCache::default();
        let mut scratch = ComposeScratch::default();
        let actual =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[ActorSegment::folded(
                    &source,
                    0,
                    ActorXFold::new(100.0, 0.5),
                )],
                [0.0, 0.0, 0.0, 1.0],
                &metrics,
                &fonts,
                0.0,
                &mut text_cache,
                &mut scratch,
                &TestDrawTextureContext,
                &resources,
            );
        assert_test_frames_equal(&expected, &actual);
    }

    fn test_font() -> Font {
        let texture_key = Arc::<str>::from("test_font_page");
        let glyph_a = test_glyph(&texture_key);
        let glyph_b = test_glyph(&texture_key);
        let mut glyph_map = GlyphMap::default();
        glyph_map.insert('A', glyph_a.clone());
        glyph_map.insert('B', glyph_b.clone());
        let mut ascii = std::array::from_fn(|_| None);
        ascii['A' as usize] = Some(glyph_a);
        ascii['B' as usize] = Some(glyph_b);
        Font {
            glyph_map,
            ascii_glyphs: Box::new(ascii),
            default_glyph: None,
            line_spacing: 10,
            height: 10,
            fallback_font_name: None,
            cache_tag: 1,
            chain_key: 1,
            default_stroke_color: [0.0; 4],
            stroke_texture_map: HashMap::new(),
            texture_hints_map: HashMap::new(),
        }
    }

    fn test_font_split_pages() -> Font {
        let texture_key_a = Arc::<str>::from("test_font_page_a");
        let texture_key_b = Arc::<str>::from("test_font_page_b");
        let glyph_a = test_glyph(&texture_key_a);
        let glyph_b = test_glyph(&texture_key_b);
        let mut glyph_map = GlyphMap::default();
        glyph_map.insert('A', glyph_a.clone());
        glyph_map.insert('B', glyph_b.clone());
        let mut ascii = std::array::from_fn(|_| None);
        ascii['A' as usize] = Some(glyph_a);
        ascii['B' as usize] = Some(glyph_b);
        Font {
            glyph_map,
            ascii_glyphs: Box::new(ascii),
            default_glyph: None,
            line_spacing: 10,
            height: 10,
            fallback_font_name: None,
            cache_tag: 2,
            chain_key: 2,
            default_stroke_color: [0.0; 4],
            stroke_texture_map: HashMap::new(),
            texture_hints_map: HashMap::new(),
        }
    }

    fn test_font_with_stroke() -> Font {
        let texture_key = Arc::<str>::from("test_font_page");
        let stroke_key = Arc::<str>::from("test_font_stroke_page");
        let glyph_a = test_stroked_glyph(&texture_key, &stroke_key);
        let glyph_b = test_stroked_glyph(&texture_key, &stroke_key);
        let mut glyph_map = GlyphMap::default();
        glyph_map.insert('A', glyph_a.clone());
        glyph_map.insert('B', glyph_b.clone());
        let mut ascii = std::array::from_fn(|_| None);
        ascii['A' as usize] = Some(glyph_a);
        ascii['B' as usize] = Some(glyph_b);
        let mut stroke_texture_map = HashMap::new();
        stroke_texture_map.insert(
            "test_font_page".to_owned(),
            "test_font_stroke_page".to_owned(),
        );
        Font {
            glyph_map,
            ascii_glyphs: Box::new(ascii),
            default_glyph: None,
            line_spacing: 10,
            height: 10,
            fallback_font_name: None,
            cache_tag: 2,
            chain_key: 2,
            default_stroke_color: [1.0; 4],
            stroke_texture_map,
            texture_hints_map: HashMap::new(),
        }
    }

    fn test_split_stroke_font(
        fill_a: &Arc<str>,
        fill_b: &Arc<str>,
        stroke_a: &Arc<str>,
        stroke_b: &Arc<str>,
    ) -> Font {
        let glyph_a = test_stroked_glyph(fill_a, stroke_a);
        let glyph_b = test_stroked_glyph(fill_b, stroke_b);
        let glyph_map = GlyphMap::from_iter([('A', glyph_a.clone()), ('B', glyph_b.clone())]);
        let mut ascii = std::array::from_fn(|_| None);
        ascii['A' as usize] = Some(glyph_a);
        ascii['B' as usize] = Some(glyph_b);
        let stroke_texture_map = HashMap::from([
            (fill_a.to_string(), stroke_a.to_string()),
            (fill_b.to_string(), stroke_b.to_string()),
        ]);
        Font {
            glyph_map,
            ascii_glyphs: Box::new(ascii),
            default_glyph: None,
            line_spacing: 10,
            height: 10,
            fallback_font_name: None,
            cache_tag: 4,
            chain_key: 4,
            default_stroke_color: [1.0; 4],
            stroke_texture_map,
            texture_hints_map: HashMap::new(),
        }
    }

    fn test_numeric_font() -> Font {
        let fill = [
            Arc::<str>::from("test_numeric_fill_a"),
            Arc::<str>::from("test_numeric_fill_b"),
        ];
        let stroke = [
            Arc::<str>::from("test_numeric_stroke_a"),
            Arc::<str>::from("test_numeric_stroke_b"),
        ];
        let mut glyph_map = GlyphMap::default();
        let mut ascii = std::array::from_fn(|_| None);
        for (index, byte) in b"0123456789-./%() ".iter().copied().enumerate() {
            let ch = char::from(byte);
            let glyph = test_stroked_glyph(&fill[index % 2], &stroke[index % 2]);
            glyph_map.insert(ch, glyph.clone());
            ascii[ch as usize] = Some(glyph);
        }
        Font {
            glyph_map,
            ascii_glyphs: Box::new(ascii),
            default_glyph: None,
            line_spacing: 10,
            height: 10,
            fallback_font_name: None,
            cache_tag: 5,
            chain_key: 5,
            default_stroke_color: [1.0; 4],
            stroke_texture_map: HashMap::from([
                (fill[0].to_string(), stroke[0].to_string()),
                (fill[1].to_string(), stroke[1].to_string()),
            ]),
            texture_hints_map: HashMap::new(),
        }
    }

    fn test_stroked_text_actor() -> Actor {
        Actor::Text {
            align: [0.0, 0.0],
            offset: [10.0, 20.0],
            local_transform: Matrix4::IDENTITY,
            color: [1.0; 4],
            stroke_color: Some([1.0; 4]),
            glow: [0.0; 4],
            font: "test",
            content: TextContent::static_str("AB"),
            attributes: TextAttributes::default(),
            align_text: TextAlign::Left,
            z: 0,
            scale: [1.0, 1.0],
            fit_width: None,
            fit_height: None,
            line_spacing: None,
            wrap_width_pixels: None,
            max_width: None,
            max_height: None,
            max_w_pre_zoom: false,
            max_h_pre_zoom: false,
            jitter: false,
            distortion: 0.0,
            clip: None,
            glyph_crop: [0.0; 2],
            mask_dest: false,
            blend: BlendMode::Alpha,
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0; 4],
            effect: EffectState::default(),
        }
    }

    fn test_numeric_actor(content: TextContent) -> Actor {
        let mut actor = test_stroked_text_actor();
        let Actor::Text {
            font,
            content: actor_content,
            align_text,
            shadow_len,
            shadow_color,
            ..
        } = &mut actor
        else {
            unreachable!("test text actor remains text");
        };
        *font = "numeric";
        *actor_content = content;
        *align_text = TextAlign::Center;
        *shadow_len = [2.0, 2.0];
        *shadow_color = [0.25, 0.5, 0.75, 0.8];
        actor
    }

    #[derive(Default)]
    struct CountingPageContext {
        generation: Cell<u64>,
        handle_calls: Cell<u32>,
    }

    impl TextureContext for CountingPageContext {
        fn texture_registry_generation(&self) -> u64 {
            self.generation.get()
        }

        fn texture_dims(&self, _key: &str) -> Option<TextureMeta> {
            None
        }

        fn sprite_sheet_dims(&self, _key: &str) -> (u32, u32) {
            (1, 1)
        }

        fn texture_handle(&self, key: &str) -> deadlib_render_core::TextureHandle {
            self.handle_calls.set(self.handle_calls.get() + 1);
            let page = match key {
                "fill_a" => 1,
                "fill_b" => 2,
                "stroke_a" => 3,
                "stroke_b" => 4,
                _ => panic!("unexpected text page {key}"),
            };
            self.generation.get().wrapping_mul(100).wrapping_add(page)
        }
    }

    #[test]
    fn text_layout_builds_only_requested_fill_align() {
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let font = fonts.get("test").expect("test font");
        let layout = build_cached_text_layout(font, &fonts, "AB", font.line_spacing, -1, 17);

        assert!(!layout.fill_batches.is_built(TextAlign::Left));
        assert!(!layout.fill_batches.is_built(TextAlign::Center));
        assert!(!layout.fill_batches.is_built(TextAlign::Right));
        assert!(!layout.stroke_batches.is_built(TextAlign::Left));

        let left_batches = layout.fill_batches(TextAlign::Left);
        assert_eq!(left_batches.len(), 1);

        assert!(layout.fill_batches.is_built(TextAlign::Left));
        assert!(!layout.fill_batches.is_built(TextAlign::Center));
        assert!(!layout.fill_batches.is_built(TextAlign::Right));
        assert!(!layout.stroke_batches.is_built(TextAlign::Left));
    }

    #[test]
    fn prewarmed_u16_domain_builds_requested_geometry_and_directly_resolves_value() {
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let font = fonts.get("test").expect("test font");
        let mut cache = TextLayoutCache::new(1);

        cache.prewarm_u16_domain(&fonts, "test", 7, 500, None, TextAlign::Left);
        let content = TextContent::prewarmed_u16(500, 7);
        let layout = cache.get_or_build(font, &fonts, &content, None, None, TextAlign::Left);

        assert_eq!(content.as_str(), "500");
        assert!(layout.fill_batches.is_built(TextAlign::Left));
        assert!(!layout.fill_batches.is_built(TextAlign::Center));
        assert!(!layout.fill_batches.is_built(TextAlign::Right));
        assert!(!layout.stroke_batches.is_built(TextAlign::Left));
        assert_eq!(cache.entry_count, 0);
    }

    #[test]
    fn saturated_layout_rebuilds_match_fresh_owned_and_shared_layouts() {
        fn signature(layout: &CachedTextLayout) -> (u64, i32, usize, Vec<(i32, usize)>) {
            (
                layout.layout_seed,
                layout.max_logical_width_i,
                layout.glyphs.len(),
                layout
                    .lines
                    .iter()
                    .map(|line| (line.width_i32, line.glyph_len))
                    .collect(),
            )
        }

        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let font = fonts.get("test").expect("test font");
        let key = TextLayoutKey {
            font_key: font_chain_key(font, &fonts),
            line_spacing: font.line_spacing,
            wrap_width_pixels: -1,
        };
        let expected_ab = build_cached_text_layout(
            font,
            &fonts,
            "AB",
            key.line_spacing,
            key.wrap_width_pixels,
            super::text_layout_mesh_seed(key, "AB"),
        );
        let expected_b = build_cached_text_layout(
            font,
            &fonts,
            "B",
            key.line_spacing,
            key.wrap_width_pixels,
            super::text_layout_mesh_seed(key, "B"),
        );

        let mut owned = TextLayoutCache::new(1);
        owned.prewarm_text(&fonts, "test", "A", None);
        owned.lock_growth();
        owned.begin_frame_stats(true);
        let (first_signature, fallback_ptr, glyph_capacity) = {
            let layout = owned.get_or_build_owned(key, font, &fonts, "AB");
            (
                signature(layout),
                std::ptr::from_ref(layout),
                layout.glyphs.capacity(),
            )
        };
        let (second_signature, rebuilt_ptr, rebuilt_glyph_capacity) = {
            let layout = owned.get_or_build_owned(key, font, &fonts, "B");
            (
                signature(layout),
                std::ptr::from_ref(layout),
                layout.glyphs.capacity(),
            )
        };
        assert_eq!(first_signature, signature(&expected_ab));
        assert_eq!(second_signature, signature(&expected_b));
        assert_eq!(fallback_ptr, rebuilt_ptr);
        assert!(rebuilt_glyph_capacity >= glyph_capacity);
        assert_eq!(owned.entry_count, 1);
        assert!(owned.owned_layout(key, "AB").is_none());
        let stats = owned.frame_stats();
        assert_eq!(stats.misses, 2);
        assert_eq!(stats.built_lines, 2);
        assert_eq!(stats.built_glyphs, 3);

        let mut shared = TextLayoutCache::new(1);
        shared.prewarm_text(&fonts, "test", "A", None);
        shared.lock_growth();
        let shared_ab = Arc::<str>::from("AB");
        let shared_b = Arc::<str>::from("B");
        assert_eq!(
            signature(shared.get_or_build_shared(key, font, &fonts, &shared_ab)),
            signature(&expected_ab)
        );
        assert_eq!(
            signature(shared.get_or_build_shared(key, font, &fonts, &shared_b)),
            signature(&expected_b)
        );
        assert_eq!(shared.alias_count, 0);
    }

    #[test]
    fn text_layout_builds_stroke_batches_only_on_demand() {
        let fonts = font::FontMap::from_iter([("test", test_font_with_stroke())]);
        let font = fonts.get("test").expect("test font");
        let layout = build_cached_text_layout(font, &fonts, "AB", font.line_spacing, -1, 23);

        assert!(!layout.stroke_batches.is_built(TextAlign::Left));

        let stroke_batches = layout.stroke_batches(TextAlign::Left);
        assert_eq!(stroke_batches.len(), 1);
        assert!(layout.stroke_batches.is_built(TextAlign::Left));
        assert!(!layout.stroke_batches.is_built(TextAlign::Center));
        assert!(!layout.fill_batches.is_built(TextAlign::Left));
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn text_page_ids_shrink_cached_records() {
        assert_eq!(std::mem::size_of::<TextPageId>(), 4);
        assert_eq!(std::mem::size_of::<Option<TextPageId>>(), 4);
        assert_eq!(std::mem::size_of::<CachedGlyph>(), 56);
        assert_eq!(std::mem::size_of::<CachedTextMeshBatch>(), 32);
        assert_eq!(std::mem::size_of::<CachedTextMeshVariants>(), 48);
        assert_eq!(std::mem::size_of::<CachedTextLayout>(), 192);
        assert_eq!(std::mem::size_of::<TextMeshBatchBuilder>(), 32);
        assert_eq!(std::mem::size_of::<CachedTextPage>(), 32);
    }

    #[test]
    fn cached_layout_owns_font_pages() {
        let fill_a = Arc::<str>::from("fill_a");
        let fill_b = Arc::<str>::from("fill_b");
        let stroke_a = Arc::<str>::from("stroke_a");
        let stroke_b = Arc::<str>::from("stroke_b");
        let weak_pages = [
            Arc::downgrade(&fill_a),
            Arc::downgrade(&fill_b),
            Arc::downgrade(&stroke_a),
            Arc::downgrade(&stroke_b),
        ];
        let mut fonts = font::FontMap::from_iter([(
            "test",
            test_split_stroke_font(&fill_a, &fill_b, &stroke_a, &stroke_b),
        )]);
        let font = fonts.get("test").expect("test font");
        let key = TextLayoutKey {
            font_key: font_chain_key(font, &fonts),
            line_spacing: font.line_spacing,
            wrap_width_pixels: -1,
        };
        let mut cache = TextLayoutCache::new(1);
        cache.prewarm_text(&fonts, "test", "AB", None);

        fonts.remove("test");
        drop((fill_a, fill_b, stroke_a, stroke_b));

        let layout = cache.owned_layout(key, "AB").expect("cached layout");
        assert_eq!(layout.texture_pages.len(), 4);
        assert!(weak_pages.iter().all(|page| page.strong_count() == 1));

        cache.clear();
        assert!(weak_pages.iter().all(|page| page.strong_count() == 0));
    }

    #[test]
    fn cached_layout_dedupes_equal_page_keys() {
        let page_a = Arc::<str>::from("equal_page");
        let page_b = Arc::<str>::from(String::from("equal_page"));
        assert!(!Arc::ptr_eq(&page_a, &page_b));
        let glyph_a = test_glyph(&page_a);
        let glyph_b = test_glyph(&page_b);
        let glyph_map = GlyphMap::from_iter([('A', glyph_a.clone()), ('B', glyph_b.clone())]);
        let mut ascii = std::array::from_fn(|_| None);
        ascii['A' as usize] = Some(glyph_a);
        ascii['B' as usize] = Some(glyph_b);
        let font = Font {
            glyph_map,
            ascii_glyphs: Box::new(ascii),
            default_glyph: None,
            line_spacing: 10,
            height: 10,
            fallback_font_name: None,
            cache_tag: 5,
            chain_key: 5,
            default_stroke_color: [0.0; 4],
            stroke_texture_map: HashMap::new(),
            texture_hints_map: HashMap::new(),
        };
        let fonts = font::FontMap::from_iter([("test", font)]);
        let font = fonts.get("test").expect("test font");
        let layout = build_cached_text_layout(font, &fonts, "AB", 10, -1, 29);

        assert_eq!(layout.texture_pages.len(), 1);
        assert_eq!(layout.glyphs[0].texture_page, layout.glyphs[1].texture_page);
        let batches = layout.fill_batches(TextAlign::Left);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].vertices.len(), 12);
    }

    #[test]
    fn cached_and_transient_pages_match() {
        let fill_a = Arc::<str>::from("fill_a");
        let fill_b = Arc::<str>::from("fill_b");
        let stroke_a = Arc::<str>::from("stroke_a");
        let stroke_b = Arc::<str>::from("stroke_b");
        let fonts = font::FontMap::from_iter([(
            "test",
            test_split_stroke_font(&fill_a, &fill_b, &stroke_a, &stroke_b),
        )]);
        let font = fonts.get("test").expect("test font");
        let layout = build_cached_text_layout(font, &fonts, "ABA\nBA", 10, -1, 31);
        let mut builders = Vec::new();
        let mut recycled = Vec::new();

        let fill = layout.fill_batches(TextAlign::Center);
        assert_eq!(fill.len(), 2);
        assert_eq!(
            layout.texture_page(fill[0].texture_page).key.as_ref(),
            "fill_a"
        );
        assert_eq!(
            layout.texture_page(fill[1].texture_page).key.as_ref(),
            "fill_b"
        );
        assert_eq!([fill[0].vertices.len(), fill[1].vertices.len()], [18, 12]);
        assert!(
            fill.iter()
                .all(|batch| batch.geom_cache_key != INVALID_TMESH_CACHE_KEY)
        );
        assert_ne!(fill[0].geom_cache_key, fill[1].geom_cache_key);
        build_transient_text_mesh_builders(
            &layout,
            layout.glyphs.len(),
            TextAlign::Center,
            &[],
            None,
            0.0,
            false,
            None,
            &mut builders,
            &mut recycled,
            &mut TextAttrScratch::default(),
        );
        assert_eq!(builders.len(), fill.len());
        for (builder, batch) in builders.iter().zip(fill) {
            assert_eq!(builder.texture_page, batch.texture_page);
            assert_eq!(builder.vertices.as_slice(), batch.vertices.as_ref());
        }

        let stroke = layout.stroke_batches(TextAlign::Center);
        assert_eq!(stroke.len(), 2);
        assert_eq!(
            layout.texture_page(stroke[0].texture_page).key.as_ref(),
            "stroke_a"
        );
        assert_eq!(
            layout.texture_page(stroke[1].texture_page).key.as_ref(),
            "stroke_b"
        );
        build_transient_text_mesh_builders(
            &layout,
            layout.glyphs.len(),
            TextAlign::Center,
            &[],
            None,
            0.0,
            true,
            None,
            &mut builders,
            &mut recycled,
            &mut TextAttrScratch::default(),
        );
        assert_eq!(builders.len(), stroke.len());
        for (builder, batch) in builders.iter().zip(stroke) {
            assert_eq!(builder.texture_page, batch.texture_page);
            assert_eq!(builder.vertices.as_slice(), batch.vertices.as_ref());
        }
    }

    #[test]
    fn glyph_reveal_keeps_the_full_layout_and_draws_a_prefix_across_lines() {
        let a = Arc::<str>::from("fill_a");
        let b = Arc::<str>::from("fill_b");
        let stroke_a = Arc::<str>::from("stroke_a");
        let stroke_b = Arc::<str>::from("stroke_b");
        let mut font = test_split_stroke_font(&a, &b, &stroke_a, &stroke_b);
        font.ascii_glyphs[usize::from(b' ')] = Some(test_glyph(&b));
        let fonts = font::FontMap::from_iter([("test", font)]);
        let metrics = Metrics::centered(100.0, 100.0);
        let mut actor = test_stroked_text_actor();
        let Actor::Text {
            content, align_text, ..
        } = &mut actor
        else {
            unreachable!("test text actor remains text");
        };
        *content = TextContent::Shared(Arc::from(" A\nABA"));
        *align_text = TextAlign::Center;
        let mut cache = TextLayoutCache::default();
        let mut scratch = ComposeScratch::default();
        let mut draw = |actor: &Actor| {
            build_screen_cached_with_scratch(
                std::slice::from_ref(actor),
                [0.0; 4],
                &metrics,
                &fonts,
                0.0,
                &mut cache,
                &mut scratch,
            )
        };
        let full = draw(&actor);
        assert_eq!(full.ops.len(), 4);
        for (fraction, a_vertices, b_vertices) in [(0.2, 0, 0), (0.6, 12, 0), (0.8, 12, 6)] {
            let Actor::Text { attributes, .. } = &mut actor else {
                unreachable!("test text actor remains text");
            };
            *attributes = TextAttributes::GlyphReveal(fraction);
            let frame = draw(&actor);
            let mut index = 0;
            for full_index in 0..full.ops.len() {
                let (full_run, full_instance, full_geometry) = tmesh_draw(&full, full_index);
                let count = match full_geometry.vertices.len() {
                    18 => a_vertices,
                    6 => b_vertices,
                    len => panic!("unexpected full text batch length {len}"),
                };
                if count == 0 {
                    continue;
                }
                let (run, instance, geometry) = tmesh_draw(&frame, index);
                assert_eq!(run.texture_handle, full_run.texture_handle);
                assert_eq!(instance, full_instance);
                assert_eq!(geometry.vertices.as_ref(), &full_geometry.vertices[..count]);
                let expected_key = if count == full_geometry.vertices.len() {
                    full_geometry.cache_key
                } else {
                    INVALID_TMESH_CACHE_KEY
                };
                assert_eq!(geometry.cache_key, expected_key);
                index += 1;
            }
            assert_eq!(frame.ops.len(), index);
        }
    }

    #[test]
    fn sprite_compaction_preserves_mixed_draws_and_untouched_prefix() {
        use deadlib_render_core::frame_compare::compare_render_frames_semantic;

        for survivors in [&[2, 3, 4, 5][..], &[2, 4, 6], &[3, 5, 6], &[]] {
            let mut sprites: Vec<_> = (0..8)
                .map(|index| test_sprite_instance(index as f32))
                .collect();
            sprites[4].tint[0] = f32::from_bits(0x7fc0_0012);
            sprites[5].uv_offset[1] = -0.0;
            let capacity = sprites.capacity();
            let mut builder = FrameBuilder::default();
            for index in 0..2 {
                builder.push_sprite(7, index, 0, BlendMode::Alpha, 0, index);
            }
            for &index in survivors {
                builder.push_mesh(
                    0,
                    index,
                    0,
                    BlendMode::Add,
                    0,
                    MeshPayload {
                        transform: Matrix4::IDENTITY,
                        tint: [1.0; 4],
                        vertices: MeshVertices::Shared(Arc::from([
                            MeshVertex {
                                pos: [0.0, 0.0],
                                color: [1.0; 4],
                            },
                            MeshVertex {
                                pos: [1.0, 0.0],
                                color: [1.0; 4],
                            },
                            MeshVertex {
                                pos: [0.0, 1.0],
                                color: [1.0; 4],
                            },
                        ])),
                    },
                );
                builder.push_sprite(7, index, 0, BlendMode::Alpha, 0, index);
            }
            let prefix = builder.items[..2].to_vec();
            let expected = finish_test_builder(
                FrameBuilder {
                    items: builder.items.clone(),
                    meshes: builder.meshes.clone(),
                    textured_meshes: builder.textured_meshes.clone(),
                    lent_meshes: Vec::new(),
                    has_encoded_vertex_colors: builder.has_encoded_vertex_colors,
                    has_same_as: builder.has_same_as,
                },
                sprites.clone(),
            );

            super::compact_sprite_instances_for_range(&mut builder, 2, &mut sprites, 2);

            assert_eq!(&builder.items[..2], prefix);
            assert_eq!(sprites.len(), 2 + survivors.len());
            assert_eq!(sprites.capacity(), capacity);
            assert_eq!(
                builder
                    .items
                    .iter()
                    .filter(|item| item.kind == super::DrawKind::Sprite)
                    .map(|item| item.payload_index)
                    .collect::<Vec<_>>(),
                (0..sprites.len() as u32).collect::<Vec<_>>()
            );
            let actual = finish_test_builder(builder, sprites);
            compare_render_frames_semantic(&expected, &actual).unwrap();
        }
    }

    #[test]
    fn stroked_text_preserves_order_slots_before_final_metadata() {
        let fonts = font::FontMap::from_iter([(
            "test",
            test_split_stroke_font(
                &Arc::from("fill_a"),
                &Arc::from("fill_b"),
                &Arc::from("stroke_a"),
                &Arc::from("stroke_b"),
            ),
        )]);
        let metrics = Metrics {
            left: 0.0,
            right: 200.0,
            top: 100.0,
            bottom: 0.0,
        };
        let parent = super::SmRect {
            x: 0.0,
            y: 0.0,
            w: 200.0,
            h: 100.0,
        };
        let style = super::ComposeStyle {
            tint: [0.8; 4],
            blend: Some(BlendMode::Add),
        };
        // Clipping before stroke bookkeeping frees its slots; a later mask
        // still consumes them, even when it removes every draw item.
        for (flat, transient, clipping, start, expected_count, expected_next) in [
            (false, false, 0, 11, 4, 17),
            (false, true, 0, 11, 4, 17),
            (false, false, 1, 11, 0, 11),
            (false, true, 1, 11, 0, 11),
            (false, false, 2, 11, 0, 13),
            (false, true, 2, 11, 0, 13),
            (false, false, 0, u32::MAX - 6, 4, u32::MAX),
            (true, false, 0, 11, 4, 17),
            (true, false, 0, u32::MAX - 3, 4, u32::MAX),
        ] {
            let mut out = FrameBuilder::default();
            let mut sprites = Vec::new();
            let mut scratch = ComposeScratch::default();
            let mut text_cache = TextLayoutCache::default();
            let mut texture_cache = TextureLookupCache::default();
            let mut next = start;
            let mut masks = vec![WorldRect {
                left: 150.0,
                right: 160.0,
                bottom: 150.0,
                top: 160.0,
            }];
            let mut pass = super::ComposePass {
                m: &metrics,
                fonts: &fonts,
                scratch: &mut scratch,
                cameras: &mut Vec::new(),
                masks: &mut masks,
                order_counter: &mut next,
                out: &mut out,
                sprite_instances: &mut sprites,
                text_cache: &mut text_cache,
                texture_cache: &mut texture_cache,
                texture_ctx: &TestDrawTextureContext,
                actor_textures: None,
                actor_meshes: None,
                total_elapsed: 0.25,
                last_font: None,
            };
            let place = super::ActorPlace {
                parent,
                base_z: 7,
                camera: 2,
                style,
                x_fold: None,
                camera_prefix: None,
            };
            if flat {
                super::build_flat_prepared_text(
                    &mut pass,
                    &super::FlatPreparedTextView {
                        align: [0.0; 2],
                        offset: [10.0, 20.0],
                        color: [1.0; 4],
                        font: "test",
                        content: TextContent::static_str("AB"),
                        align_text: TextAlign::Left,
                        z: 0,
                        scale: [1.0; 2],
                        blend: BlendMode::Alpha,
                        shadow_len: [0.0; 2],
                        shadow_color: [0.0; 4],
                    },
                    &place,
                );
            } else {
                let mut actor = test_stroked_text_actor();
                let Actor::Text {
                    jitter,
                    clip,
                    mask_dest,
                    ..
                } = &mut actor
                else {
                    unreachable!()
                };
                *jitter = transient;
                *clip = (clipping == 1).then_some([150.0, 150.0, 10.0, 10.0]);
                *mask_dest = clipping == 2;
                super::build_actor(&mut pass, &actor, &place);
            }
            assert_eq!(
                out.len(),
                expected_count,
                "flat {flat}, transient {transient}, clip {clipping}"
            );
            assert_eq!(next, expected_next);
            for (index, item) in out.items.iter().enumerate() {
                assert_eq!(
                    item.order,
                    start.saturating_add(2).saturating_add(index as u32)
                );
                assert_eq!((item.z, item.camera, item.blend), (7, 2, BlendMode::Add));
            }
        }
    }

    #[test]
    fn text_page_handles_follow_registry_generation() {
        let fill_a = Arc::<str>::from("fill_a");
        let fill_b = Arc::<str>::from("fill_b");
        let stroke_a = Arc::<str>::from("stroke_a");
        let stroke_b = Arc::<str>::from("stroke_b");
        let fonts = font::FontMap::from_iter([(
            "test",
            test_split_stroke_font(&fill_a, &fill_b, &stroke_a, &stroke_b),
        )]);
        let actors = [test_stroked_text_actor()];
        let metrics = Metrics {
            left: 0.0,
            right: 200.0,
            top: 100.0,
            bottom: 0.0,
        };
        let textures = CountingPageContext::default();
        textures.generation.set(1);
        let mut cache = TextLayoutCache::new(1);

        let first = build_screen_cached_with_scratch_and_texture_context(
            &actors,
            [0.0; 4],
            &metrics,
            &fonts,
            0.0,
            &mut cache,
            &mut ComposeScratch::default(),
            &textures,
        );
        assert_eq!(textures.handle_calls.get(), 4);
        assert_eq!(
            first
                .ops
                .iter()
                .map(|op| match op {
                    DrawOp::TexturedMesh(run) => run.texture_handle,
                    _ => panic!("stroked text emits textured meshes"),
                })
                .collect::<Vec<_>>(),
            [101, 102, 103, 104]
        );

        let _ = build_screen_cached_with_scratch_and_texture_context(
            &actors,
            [0.0; 4],
            &metrics,
            &fonts,
            0.0,
            &mut cache,
            &mut ComposeScratch::default(),
            &textures,
        );
        assert_eq!(textures.handle_calls.get(), 4);

        textures.generation.set(2);
        let refreshed = build_screen_cached_with_scratch_and_texture_context(
            &actors,
            [0.0; 4],
            &metrics,
            &fonts,
            0.0,
            &mut cache,
            &mut ComposeScratch::default(),
            &textures,
        );
        assert_eq!(textures.handle_calls.get(), 8);
        assert_eq!(
            refreshed
                .ops
                .iter()
                .map(|op| match op {
                    DrawOp::TexturedMesh(run) => run.texture_handle,
                    _ => panic!("stroked text emits textured meshes"),
                })
                .collect::<Vec<_>>(),
            [201, 202, 203, 204]
        );
    }

    #[test]
    fn max_generation_never_hits_uncached_stamp() {
        let textures = CountingPageContext::default();
        textures.generation.set(u64::MAX);
        let page = CachedTextPage::new(Arc::from("fill_a"));

        let first = page.texture_handle(u64::MAX, &textures);
        let second = page.texture_handle(u64::MAX, &textures);

        assert_eq!(first, second);
        assert_eq!(textures.handle_calls.get(), 2);
    }

    #[test]
    fn wrapwidthpixels_wraps_on_spaces() {
        let lines = wrap_text_lines_by_words("A BB CCC", 3, 1, |word| word.len() as i32);
        assert_eq!(lines, boxed_lines(&["A", "BB", "CCC"]));
    }

    #[test]
    fn wrapwidthpixels_keeps_empty_lines() {
        let lines = wrap_text_lines_by_words("AA\n\nBB CC", 5, 1, |word| word.len() as i32);
        assert_eq!(lines, boxed_lines(&["AA", "", "BB CC"]));
    }

    #[test]
    fn wrapwidthpixels_keeps_long_word_on_own_line() {
        let lines = wrap_text_lines_by_words("AAAA BB", 3, 1, |word| word.len() as i32);
        assert_eq!(lines, boxed_lines(&["AAAA", "BB"]));
    }

    #[test]
    fn text_attr_cursor_uses_last_matching_attribute() {
        let attrs = [
            TextAttribute {
                start: 2,
                length: 4,
                color: [1.0, 0.0, 0.0, 1.0],
                vertex_colors: None,
                glow: None,
            },
            TextAttribute {
                start: 3,
                length: 2,
                color: [0.0, 1.0, 0.0, 1.0],
                vertex_colors: None,
                glow: None,
            },
            TextAttribute {
                start: 2,
                length: 1,
                color: [0.0, 0.0, 1.0, 1.0],
                vertex_colors: None,
                glow: None,
            },
        ];
        let mut scratch = TextAttrScratch::default();
        let mut cursor =
            TextAttrCursor::new(&attrs, &mut scratch).expect("attributes should build a cursor");

        assert_eq!(cursor.tint_for(0), [1.0; 4]);
        assert_eq!(cursor.tint_for(2), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(cursor.tint_for(3), [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(cursor.tint_for(5), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(cursor.tint_for(6), [1.0; 4]);
    }

    #[test]
    fn text_attr_cursor_keeps_slice_order_precedence_with_unsorted_starts() {
        let attrs = [
            TextAttribute {
                start: 5,
                length: 1,
                color: [0.0, 1.0, 0.0, 1.0],
                vertex_colors: None,
                glow: None,
            },
            TextAttribute {
                start: 0,
                length: 10,
                color: [1.0, 0.0, 0.0, 1.0],
                vertex_colors: None,
                glow: None,
            },
        ];
        let mut scratch = TextAttrScratch::default();
        let mut cursor =
            TextAttrCursor::new(&attrs, &mut scratch).expect("attributes should build a cursor");

        assert_eq!(cursor.tint_for(5), [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn text_attr_cursor_handles_skipped_char_indices() {
        let attrs = [
            TextAttribute {
                start: 1,
                length: 1,
                color: [1.0, 0.0, 0.0, 1.0],
                vertex_colors: None,
                glow: None,
            },
            TextAttribute {
                start: 2,
                length: 3,
                color: [0.0, 1.0, 0.0, 1.0],
                vertex_colors: None,
                glow: None,
            },
            TextAttribute {
                start: 5,
                length: 2,
                color: [0.0, 0.0, 1.0, 1.0],
                vertex_colors: None,
                glow: None,
            },
        ];
        let mut scratch = TextAttrScratch::default();
        let mut cursor =
            TextAttrCursor::new(&attrs, &mut scratch).expect("attributes should build a cursor");

        assert_eq!(cursor.tint_for(0), [1.0; 4]);
        assert_eq!(cursor.tint_for(3), [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(cursor.tint_for(6), [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn reused_attribute_cursor_matches_slice_precedence() {
        let mut scratch = TextAttrScratch::default();
        for count in [1, 8, 9, 32, 128, 257, 3, 0] {
            let mut attrs: Vec<_> = (0..count)
                .map(|i| TextAttribute {
                    start: (i * 37) % 90,
                    length: (i * 17) % 70,
                    color: [i as f32, 0.25, 0.5, 0.75],
                    vertex_colors: (i % 3 == 0).then_some([[i as f32; 4]; 4]),
                    glow: None,
                })
                .collect();
            for step in 0..3 {
                if let Some(attr) = attrs.last_mut() {
                    attr.start = usize::MAX - 3;
                    attr.length = if step == 0 { 0 } else { 10 };
                }
                let Some(mut cursor) = TextAttrCursor::new(&attrs, &mut scratch) else {
                    assert!(attrs.is_empty());
                    continue;
                };
                for index in (0..180)
                    .step_by(3)
                    .chain([usize::MAX - 2, usize::MAX - 1, usize::MAX])
                {
                    let expected = attrs
                        .iter()
                        .rev()
                        .find(|attr| {
                            attr.start <= index && index < attr.start.saturating_add(attr.length)
                        })
                        .map_or([[1.0; 4]; 4], |attr| attr.colors());
                    assert_eq!(
                        cursor.colors_for(index),
                        expected,
                        "count={count}, step={step}, index={index}"
                    );
                }
                attrs.reverse();
            }
        }
    }

    #[test]
    fn mask_clip_chooses_largest_intersection() {
        let mut sprite_instances = vec![SpriteInstanceRaw {
            center: [0.0, 0.0, 0.0, 0.0],
            size: [10.0, 10.0],
            rot_sin_cos: [0.0, 1.0],
            tint: [1.0; 4],
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            local_offset: [0.0, 0.0],
            local_offset_rot_sin_cos: [0.0, 1.0],
            edge_fade: [0.0; 4],
            texture_mask: 0.0,
        }];
        let mut obj = EditableDraw {
            object_type: EditablePayload::Sprite(0),
            texture_handle: 0,
            blend: BlendMode::Alpha,
            z: 0,
            order: 0,
            camera: 0,
        };

        assert!(clip_object_to_world_masks(
            &mut obj,
            &mut sprite_instances,
            &[
                WorldRect {
                    left: -2.0,
                    right: 2.0,
                    bottom: -2.0,
                    top: 2.0,
                },
                WorldRect {
                    left: -5.0,
                    right: 5.0,
                    bottom: -5.0,
                    top: 5.0,
                },
            ],
            &mut Vec::new(),
        ));

        if let EditablePayload::Sprite(index) = &obj.object_type {
            let sprite = sprite_instances[*index as usize];
            assert_eq!(sprite.size, [10.0, 10.0]);
            assert_eq!(sprite.uv_scale, [1.0, 1.0]);
            assert_eq!(sprite.uv_offset, [0.0, 0.0]);
        } else {
            panic!("expected sprite to remain in fast clip path");
        }
    }

    #[test]
    fn contained_masks_keep_buf() {
        let source = vec![TexturedMeshVertex::default(); 3];
        let source_ptr = source.as_ptr();
        let mut obj = EditableDraw {
            object_type: EditablePayload::TexturedMesh {
                instance: TexturedMeshInstanceRaw::new(
                    Matrix4::IDENTITY,
                    [1.0; 4],
                    [1.0, 1.0],
                    [0.0, 0.0],
                    [0.0, 0.0],
                    false,
                ),
                vertices: deadlib_render_core::TexturedMeshVertices::Transient(source),
                geom_cache_key: INVALID_TMESH_CACHE_KEY,
                depth_test: false,
                depth_write: false,
                depth_test_on_fail: false,
                clear_depth: false,
                clear_depth_after: false,
                sampler: None,
            },
            texture_handle: 0,
            blend: BlendMode::Alpha,
            z: 0,
            order: 0,
            camera: 0,
        };
        let first = Vec::with_capacity(3);
        let second = Vec::with_capacity(3);
        let pool_ptrs = [first.as_ptr(), second.as_ptr()];
        let mut recycled_vertices = vec![first, second];

        assert!(clip_object_to_world_masks(
            &mut obj,
            &mut [],
            &[
                WorldRect {
                    left: -1.0,
                    right: 1.0,
                    bottom: -1.0,
                    top: 1.0,
                },
                WorldRect {
                    left: -2.0,
                    right: 2.0,
                    bottom: -2.0,
                    top: 2.0,
                },
            ],
            &mut recycled_vertices,
        ));

        let EditablePayload::TexturedMesh { vertices, .. } = &obj.object_type else {
            panic!("clipped object should remain a textured mesh");
        };
        let deadlib_render_core::TexturedMeshVertices::Transient(vertices) = vertices else {
            panic!("clipped transient geometry should remain recyclable");
        };
        assert_eq!(vertices.as_ptr(), source_ptr);
        assert_eq!(recycled_vertices.len(), 2);
        assert_eq!(
            [recycled_vertices[0].as_ptr(), recycled_vertices[1].as_ptr()],
            pool_ptrs
        );
    }

    #[test]
    fn single_mask_textured_mesh_matches_independent_bounds_clipping() {
        let textured_mesh_vertex = |pos| TexturedMeshVertex {
            normal: [0.0; 4],
            pos,
            ..TexturedMeshVertex::default()
        };
        let vertices: Arc<[TexturedMeshVertex]> = Arc::from([
            textured_mesh_vertex([-4.0, -4.0, 0.0]),
            textured_mesh_vertex([4.0, -4.0, 0.0]),
            textured_mesh_vertex([4.0, 4.0, 0.0]),
            textured_mesh_vertex([-4.0, -4.0, 0.0]),
            textured_mesh_vertex([4.0, 4.0, 0.0]),
            textured_mesh_vertex([-4.0, 4.0, 0.0]),
        ]);
        let source = EditableDraw {
            object_type: EditablePayload::TexturedMesh {
                instance: TexturedMeshInstanceRaw::new(
                    Matrix4::IDENTITY,
                    [0.25, 0.5, 0.75, 1.0],
                    [0.75, 0.5],
                    [0.125, 0.25],
                    [0.0, 0.0],
                    false,
                ),
                vertices: deadlib_render_core::TexturedMeshVertices::Shared(vertices),
                geom_cache_key: 41,
                depth_test: true,
                depth_write: true,
                depth_test_on_fail: false,
                clear_depth: false,
                clear_depth_after: false,
                sampler: None,
            },
            texture_handle: 17,
            blend: BlendMode::Add,
            z: 3,
            order: 9,
            camera: 0,
        };
        let clip = WorldRect {
            left: -1.0,
            right: 3.0,
            bottom: -3.0,
            top: 2.0,
        };
        let expected = clipped_sprite_object_to_world_rect(&source, &[], clip, None, None).unwrap();
        let mut actual = source.clone();

        assert!(clip_sprite_object_to_world_rect(
            &mut actual,
            &mut Vec::new(),
            clip,
        ));
        assert_eq!(actual.texture_handle, source.texture_handle);
        assert_eq!(actual.blend, source.blend);
        assert_eq!(actual.z, source.z);
        assert_eq!(actual.order, source.order);
        let (
            EditablePayload::TexturedMesh {
                instance: actual_instance,
                vertices: actual_vertices,
                geom_cache_key: actual_key,
                depth_test: actual_depth,
                depth_write: actual_write,
                depth_test_on_fail: false,
                clear_depth: actual_clear,
                clear_depth_after: actual_clear_after,
                sampler: None,
            },
            EditablePayload::TexturedMesh {
                instance: expected_instance,
                vertices: expected_vertices,
                geom_cache_key: expected_key,
                depth_test: expected_depth,
                depth_write: expected_write,
                depth_test_on_fail: false,
                clear_depth: expected_clear,
                clear_depth_after: expected_clear_after,
                sampler: None,
            },
        ) = (&actual.object_type, &expected.object_type)
        else {
            panic!("partial clipping should produce textured meshes");
        };
        assert_eq!(actual_instance, expected_instance);
        assert_eq!(actual_vertices.as_ref(), expected_vertices.as_ref());
        assert_eq!(actual_key, expected_key);
        assert_eq!(actual_depth, expected_depth);
        assert_eq!(actual_write, expected_write);
        assert_eq!(actual_clear, expected_clear);
        assert_eq!(actual_clear_after, expected_clear_after);
    }

    #[test]
    fn rotated_clip_preserves_texture_handle() {
        let mut sprite_instances = vec![SpriteInstanceRaw {
            center: [0.0, 0.0, 0.0, 0.0],
            size: [10.0, 10.0],
            rot_sin_cos: [45.0_f32.to_radians().sin(), 45.0_f32.to_radians().cos()],
            tint: [0.25, 0.5, 0.75, 1.0],
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            local_offset: [0.0, 0.0],
            local_offset_rot_sin_cos: [0.0, 1.0],
            edge_fade: [0.0; 4],
            texture_mask: 0.0,
        }];
        let mut obj = EditableDraw {
            object_type: EditablePayload::Sprite(0),
            texture_handle: 17,
            blend: BlendMode::Alpha,
            z: 0,
            order: 0,
            camera: 0,
        };

        assert!(clip_sprite_object_to_world_rect(
            &mut obj,
            &mut sprite_instances,
            WorldRect {
                left: -3.0,
                right: 3.0,
                bottom: -3.0,
                top: 3.0,
            },
        ));

        match &obj.object_type {
            EditablePayload::TexturedMesh {
                instance, vertices, ..
            } => {
                assert_eq!(obj.texture_handle, 17);
                assert_eq!(instance.transform(), Matrix4::IDENTITY);
                assert!(!vertices.is_empty());
            }
            _ => panic!("expected rotated clip to produce textured mesh"),
        }
    }

    #[test]
    fn texture_lookup_cache_uses_frame_ptr_tables() {
        let mut cache = TextureLookupCache::default();
        let mut texture_ctx = TestTextureContext {
            generation: 1,
            ..TestTextureContext::default()
        };
        let key = Arc::<str>::from("frame_tex");
        let key_ptr = key.as_ref() as *const str;
        let key_addr = TextureLookupCache::ptr_cache_key(key_ptr);
        let fingerprint = TextureLookupCache::key_fingerprint(key.as_ref());
        cache.begin_frame(&texture_ctx);
        texture_ctx
            .dims
            .insert(String::from(key.as_ref()), TextureMeta { w: 64, h: 32 });
        texture_ctx.handles.insert(String::from(key.as_ref()), 11);
        cache.entries.insert(
            key_addr,
            TextureCacheEntry {
                fingerprint,
                validated_frame: cache.frame,
                dims: Some(TextureMeta { w: 64, h: 32 }),
                sheet: Some((4, 2)),
                handle: Some(11),
            },
        );

        let entry = cache.entry(key.as_ref());
        let Some(meta) = entry.dims(&texture_ctx, key.as_ref()) else {
            panic!("expected cached texture dims");
        };
        assert_eq!(meta.w, 64);
        assert_eq!(meta.h, 32);
        assert_eq!(entry.sheet(&texture_ctx, key.as_ref()), (4, 2));
        assert_eq!(entry.handle(&texture_ctx, key.as_ref()), 11);

        cache.begin_frame(&texture_ctx);
        assert!(
            cache
                .validated_entry(key_addr, "other_frame_tex")
                .dims(&texture_ctx, "other_frame_tex")
                .is_none()
        );
        assert_eq!(
            cache.entry(key.as_ref()).dims(&texture_ctx, key.as_ref()),
            Some(TextureMeta { w: 64, h: 32 })
        );
        assert_eq!(cache.entries[&key_addr].validated_frame, cache.frame);

        assert_eq!(cache.entries.len(), 1);

        cache.generation = cache.generation.wrapping_sub(1);
        cache.begin_frame(&texture_ctx);

        assert!(cache.entries.is_empty());
    }

    #[test]
    fn arena_texture_actor_composes_like_owned_texture_actor() {
        let key: Arc<str> = Arc::from("noteskin/tap");
        let mut texture_ctx = TestTextureContext {
            generation: 3,
            ..TestTextureContext::default()
        };
        texture_ctx.handles.insert(key.to_string(), 17);
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let fonts = font::FontMap::default();

        let owned = [test_sprite(SpriteSource::TextureHandle {
            key: Arc::clone(&key),
            handle: 17,
            generation: 3,
        })];
        let arena = ActorResourceArena::new(1);
        let cached = AtomicU64::new(0);
        let arena_actor = [test_sprite(arena.texture_source(&key, 17, 3, &cached))];
        let mut owned_cache = TextLayoutCache::default();
        let mut owned_scratch = ComposeScratch::default();
        let mut arena_cache = TextLayoutCache::default();
        let mut arena_scratch = ComposeScratch::default();

        let owned_render = build_screen_cached_with_scratch_and_texture_context(
            &owned,
            [0.0; 4],
            &metrics,
            &fonts,
            0.0,
            &mut owned_cache,
            &mut owned_scratch,
            &texture_ctx,
        );
        let arena_render = build_screen_cached_with_scratch_and_texture_context_and_actor_resources(
            &arena_actor,
            [0.0; 4],
            &metrics,
            &fonts,
            0.0,
            &mut arena_cache,
            &mut arena_scratch,
            &texture_ctx,
            &arena,
        );

        assert_eq!(arena_render.ops, owned_render.ops);
        assert_eq!(arena_render.sprite_instances, owned_render.sprite_instances);
        assert_eq!(sprite_run(&arena_render, 0).texture_handle, 17);
    }

    #[test]
    fn inferred_sprite_grid_matches_explicit_grid() {
        use deadlib_render_core::frame_compare::compare_render_frames_semantic;

        let metrics = Metrics {
            left: 0.0,
            right: 256.0,
            top: 256.0,
            bottom: 0.0,
        };
        let fonts = font::FontMap::default();
        for (key, sheet) in [("grid 4x2.png", (4, 2)), ("grid 1x1.png", (1, 1))] {
            let mut texture_ctx = TestTextureContext::default();
            texture_ctx
                .dims
                .insert(key.into(), TextureMeta { w: 128, h: 64 });
            texture_ctx.handles.insert(key.into(), 17);
            let compose = |actor| {
                super::build_screen_with_texture_context(
                    &[actor],
                    [0.0; 4],
                    &metrics,
                    &fonts,
                    0.7,
                    &texture_ctx,
                )
            };
            for selected_cell in [None, Some((5, u32::MAX)), Some((1, 1)), Some((77, 9))] {
                for dimensions in [[0.0, 0.0], [48.0, 0.0], [0.0, 48.0], [48.0, 48.0]] {
                    for (animated, delay) in [(false, 0.0), (true, 0.0), (true, 0.125)] {
                        let mut inferred = test_sprite(SpriteSource::TextureStatic(key));
                        let Actor::Sprite {
                            cell,
                            size,
                            animate,
                            state_delay,
                            glow,
                            ..
                        } = &mut inferred
                        else {
                            unreachable!()
                        };
                        *cell = selected_cell;
                        *size = dimensions.map(SizeSpec::Px);
                        *animate = animated;
                        *state_delay = delay;
                        *glow = [0.2, 0.4, 0.6, 0.5];
                        let mut explicit = inferred.clone();
                        let Actor::Sprite { grid, .. } = &mut explicit else {
                            unreachable!()
                        };
                        *grid = Some(sheet);
                        let expected = compose(explicit);
                        let actual = compose(inferred);
                        assert!(!actual.ops.is_empty());
                        compare_render_frames_semantic(&expected, &actual).unwrap_or_else(|error| {
                            panic!("{key}, cell {selected_cell:?}, size {dimensions:?}, animate {animated}, delay {delay}: {error}")
                        });
                    }
                }
            }
        }
    }

    #[test]
    fn custom_texture_rect_does_not_change_native_sprite_size() {
        const KEY: &str = "compose_test/custom_rect_size.png";
        let mut texture_ctx = TestTextureContext::default();
        texture_ctx
            .dims
            .insert(String::from(KEY), TextureMeta { w: 256, h: 128 });
        let mut cache = TextureLookupCache::default();

        let plain = resolve_sprite_size_like_sm(
            [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            false,
            None,
            None,
            None,
            [1.0, 1.0],
            &mut TextureLookup::new(&mut cache, &texture_ctx, KEY),
            None,
        );
        let repeated = resolve_sprite_size_like_sm(
            [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            false,
            Some([0.0, 0.0, 60.0, 60.0]),
            None,
            None,
            [1.0, 1.0],
            &mut TextureLookup::new(&mut cache, &texture_ctx, KEY),
            None,
        );
        let zoomed = resolve_sprite_size_like_sm(
            [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            false,
            Some([0.0, 0.0, 60.0, 60.0]),
            None,
            None,
            [20.0, 20.0],
            &mut TextureLookup::new(&mut cache, &texture_ctx, KEY),
            None,
        );

        fn assert_px_size(size: [SizeSpec; 2], want: [f32; 2]) {
            let [SizeSpec::Px(got_w), SizeSpec::Px(got_h)] = size else {
                panic!("expected pixel size, got {size:?}");
            };
            assert!(
                (got_w - want[0]).abs() <= 1e-6,
                "width mismatch: {got_w} vs {}",
                want[0]
            );
            assert!(
                (got_h - want[1]).abs() <= 1e-6,
                "height mismatch: {got_h} vs {}",
                want[1]
            );
        }

        assert_px_size(plain, [256.0, 128.0]);
        assert_px_size(repeated, [256.0, 128.0]);
        assert_px_size(zoomed, [5120.0, 2560.0]);
    }

    #[test]
    fn lock_growth_saturates_future_inserts() {
        let key = TextLayoutKey {
            font_key: 7,
            line_spacing: 10,
            wrap_width_pixels: -1,
        };
        let mut cache = TextLayoutCache::new(4);
        assert!(
            cache
                .insert_owned_layout(key, "alpha", Box::new(test_layout()))
                .is_some()
        );
        assert_eq!(cache.entry_count, 1);

        cache.lock_growth();

        assert_eq!(cache.max_entries, 1);
        assert_eq!(cache.max_aliases, 0);
        assert!(
            cache
                .insert_owned_layout(key, "beta", Box::new(test_layout()))
                .is_none()
        );
        assert_eq!(cache.entry_count, 1);
        assert!(cache.owned_layout(key, "beta").is_none());
        assert!(cache.uncached_layout.is_some());
    }

    #[test]
    fn lock_growth_with_reserve_retains_late_owned_misses_until_full() {
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let mut cache = TextLayoutCache::new(3);
        cache.prewarm_text(&fonts, "test", "A", None);
        cache.lock_growth_with_reserve(1);
        cache.begin_frame_stats(true);

        cache.prewarm_text(&fonts, "test", "B", None);
        cache.prewarm_text(&fonts, "test", "B", None);
        cache.prewarm_text(&fonts, "test", "AB", None);
        cache.prewarm_text(&fonts, "test", "AB", None);

        let stats = cache.frame_stats();
        assert_eq!(stats.owned_hits, 1);
        assert_eq!(stats.misses, 3);
        assert_eq!(stats.owned_entries, 2);
    }

    #[test]
    fn frame_inline_layout_matches_owned_without_cache_growth() {
        fn signature(
            layout: &CachedTextLayout,
        ) -> (i32, i32, usize, Vec<(i32, usize)>, Vec<(i32, usize)>) {
            (
                layout.line_spacing,
                layout.max_logical_width_i,
                layout.glyphs.len(),
                layout
                    .lines
                    .iter()
                    .map(|line| (line.width_i32, line.glyph_len))
                    .collect(),
                layout
                    .glyphs
                    .iter()
                    .map(|glyph| (glyph.advance_i32, glyph.char_index))
                    .collect(),
            )
        }

        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let font = &fonts["test"];
        let key = TextLayoutKey {
            font_key: font_chain_key(font, &fonts),
            line_spacing: font.line_spacing,
            wrap_width_pixels: -1,
        };
        let mut cache = TextLayoutCache::new(4);
        let owned = signature(cache.get_or_build_owned(key, font, &fonts, "ABAB"));
        let text = InlineText::copy_from("ABAB").expect("test text fits inline");
        let frame =
            cache.get_or_build_frame_inline_slot(key, font, &fonts, text, 0, TextAlign::Center);
        let frame = signature(frame.layout);

        assert_eq!(frame, owned);
        assert_eq!(cache.entry_count, 1);

        cache.begin_frame_stats(true);
        let other = InlineText::copy_from("BABA").expect("test text fits inline");
        let _ =
            cache.get_or_build_frame_inline_slot(key, font, &fonts, other, 0, TextAlign::Center);
        let _ =
            cache.get_or_build_frame_inline_slot(key, font, &fonts, other, 0, TextAlign::Center);
        let stats = cache.frame_stats();
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.owned_hits, 1);
        assert_eq!(stats.owned_entries, 1);
    }

    #[test]
    fn frame_inline_byte_index_matches_linear_lookup() {
        let domain = b"0123456789-.ms";
        let mut index = ByteIndex::new();
        let mut linear = Vec::new();
        for &byte in domain {
            if linear.contains(&byte) {
                continue;
            }
            index.insert(byte, linear.len());
            linear.push(byte);
        }

        for byte in u8::MIN..=u8::MAX {
            assert_eq!(
                index.get(byte),
                linear.iter().position(|&known| known == byte),
                "byte {byte}"
            );
        }
        index.clear();
        assert!((u8::MIN..=u8::MAX).all(|byte| index.get(byte).is_none()));
    }

    #[test]
    fn frame_inline_prewarm_sizes_reusable_vertex_buffers() {
        let fonts = font::FontMap::from_iter([("test", test_font_split_pages())]);
        let mut cache = TextLayoutCache::new(4);
        let mut scratch = ComposeScratch::default();
        let text = InlineText::copy_from("ABABABABABA").expect("test text fits inline");

        prewarm_frame_inline_text_slot(&mut cache, &mut scratch, &fonts, "test", text, 0, 4);

        assert_eq!(cache.entry_count, 0);
        assert_eq!(scratch.recycled_text_mesh_vertices.len(), 8);
        assert!(
            scratch
                .recycled_text_mesh_vertices
                .iter()
                .all(|vertices| vertices.capacity() >= text.as_str().len() * 6)
        );
    }

    #[test]
    fn frame_inline_slots_retain_independent_last_values() {
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let font = &fonts["test"];
        let key = TextLayoutKey {
            font_key: font_chain_key(font, &fonts),
            line_spacing: font.line_spacing,
            wrap_width_pixels: -1,
        };
        let mut cache = TextLayoutCache::new(1);
        let mut scratch = ComposeScratch::default();
        let first = InlineText::copy_from("AB").expect("test text fits");
        let second = InlineText::copy_from("BA").expect("test text fits");
        prewarm_frame_inline_text_slot(&mut cache, &mut scratch, &fonts, "test", first, 3, 2);
        prewarm_frame_inline_text_slot(&mut cache, &mut scratch, &fonts, "test", second, 4, 2);
        cache.begin_frame_stats(true);

        let _ =
            cache.get_or_build_frame_inline_slot(key, font, &fonts, first, 3, TextAlign::Center);
        let _ =
            cache.get_or_build_frame_inline_slot(key, font, &fonts, second, 4, TextAlign::Center);
        let changed = InlineText::copy_from("ABA").expect("test text fits");
        let _ =
            cache.get_or_build_frame_inline_slot(key, font, &fonts, changed, 3, TextAlign::Center);
        let _ =
            cache.get_or_build_frame_inline_slot(key, font, &fonts, second, 4, TextAlign::Center);
        let _ =
            cache.get_or_build_frame_inline_slot(key, font, &fonts, changed, 3, TextAlign::Center);

        let stats = cache.frame_stats();
        assert_eq!(stats.owned_hits, 4);
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.owned_entries, 0);
        assert_eq!(cache.frame_inline_slots.len(), 5);
    }

    #[test]
    fn prepared_frame_inline_matches_owned_text_across_values_and_alignment() {
        fn actor(content: TextContent, align: TextAlign) -> Actor {
            let mut actor = test_stroked_text_actor();
            let Actor::Text {
                content: actor_content,
                align_text,
                ..
            } = &mut actor
            else {
                unreachable!("test text actor remains text");
            };
            *actor_content = content;
            *align_text = align;
            actor
        }

        let fonts = font::FontMap::from_iter([("test", test_font_split_pages())]);
        let metrics = Metrics {
            left: 0.0,
            right: 640.0,
            top: 240.0,
            bottom: -240.0,
        };
        let mut owned_cache = TextLayoutCache::new(8);
        let mut owned_scratch = ComposeScratch::default();
        let mut prepared_cache = TextLayoutCache::new(1);
        let mut prepared_scratch = ComposeScratch::default();
        let glyph_domain = InlineText::copy_from("AB").expect("test domain fits inline");
        prewarm_prepared_inline_text_slot(
            &mut prepared_cache,
            &mut prepared_scratch,
            &fonts,
            "test",
            glyph_domain,
            7,
            TextAlign::Left,
            4,
        );

        for (value, align) in [
            ("AB", TextAlign::Left),
            ("BA", TextAlign::Right),
            ("AAB", TextAlign::Center),
            ("BBAA", TextAlign::Left),
            // Drop pages from both reusable banks, then reactivate them in a
            // different order. Old glyphs must never survive a page's reuse.
            ("A", TextAlign::Left),
            ("B", TextAlign::Right),
            ("", TextAlign::Center),
            ("", TextAlign::Left),
            ("BB", TextAlign::Center),
            ("AA", TextAlign::Right),
            ("BA", TextAlign::Left),
        ] {
            let inline = InlineText::copy_from(value).expect("test value fits inline");
            let expected_actors = [actor(TextContent::Inline(inline), align)];
            let prepared_actors = [actor(TextContent::frame_inline_slot(inline, 7), align)];
            let mut expected = build_screen_cached_with_scratch(
                &expected_actors,
                [0.1, 0.2, 0.3, 1.0],
                &metrics,
                &fonts,
                0.25,
                &mut owned_cache,
                &mut owned_scratch,
            );
            let mut actual = build_screen_cached_with_scratch(
                &prepared_actors,
                [0.1, 0.2, 0.3, 1.0],
                &metrics,
                &fonts,
                0.25,
                &mut prepared_cache,
                &mut prepared_scratch,
            );

            assert_test_frames_semantic(&expected, &actual);
            assert!(actual.tmesh_geometries.iter().all(|geometry| matches!(
                geometry.vertices,
                deadlib_render_core::TexturedMeshVertices::Reusable(_)
            )));
            assert!(
                actual
                    .tmesh_geometries
                    .iter()
                    .all(|geometry| geometry.cache_key == INVALID_TMESH_CACHE_KEY)
            );
            owned_scratch.recycle_frame(&mut expected);
            prepared_scratch.recycle_frame(&mut actual);
        }

        assert_eq!(prepared_cache.entry_count, 0);
    }

    #[test]
    fn cached_prepared_frame_inline_reuses_content_geometry_keys() {
        let fonts = font::FontMap::from_iter([("test", test_font_split_pages())]);
        let metrics = Metrics {
            left: 0.0,
            right: 640.0,
            top: 240.0,
            bottom: -240.0,
        };
        let mut cache = TextLayoutCache::new(1);
        let mut scratch = ComposeScratch::default();
        prewarm_cached_prepared_inline_text_slot(
            &mut cache,
            &mut scratch,
            &fonts,
            "test",
            InlineText::copy_from("AB").expect("test domain fits inline"),
            3,
            TextAlign::Left,
            4,
        );

        let mut key_for = |value: &str| {
            let mut actor = test_stroked_text_actor();
            let Actor::Text { content, .. } = &mut actor else {
                unreachable!("test text actor remains text");
            };
            *content = TextContent::frame_inline_slot(
                InlineText::copy_from(value).expect("test value fits inline"),
                3,
            );
            let mut frame = build_screen_cached_with_scratch(
                &[actor],
                [0.0, 0.0, 0.0, 1.0],
                &metrics,
                &fonts,
                0.0,
                &mut cache,
                &mut scratch,
            );
            assert!(frame.tmesh_geometries.iter().all(|geometry| {
                geometry.cache_key != deadlib_render_core::INVALID_TMESH_CACHE_KEY
                    && matches!(
                        geometry.vertices,
                        deadlib_render_core::TexturedMeshVertices::Reusable(_)
                    )
            }));
            let key = frame.tmesh_geometries[0].cache_key;
            scratch.recycle_frame(&mut frame);
            key
        };

        let first_a = key_for("A");
        let b = key_for("B");
        let second_a = key_for("A");
        assert_ne!(first_a, b);
        assert_eq!(first_a, second_a);
        assert_eq!(cache.entry_count, 0);
    }

    #[test]
    fn prepared_frame_inline_banks_fall_back_when_both_frames_are_busy() {
        fn compose(
            value: &str,
            metrics: &Metrics,
            fonts: &font::FontMap,
            cache: &mut TextLayoutCache,
            scratch: &mut ComposeScratch,
        ) -> RenderFrame {
            let text = InlineText::copy_from(value).expect("test value fits inline");
            let mut actor = test_stroked_text_actor();
            let Actor::Text { content, .. } = &mut actor else {
                unreachable!("test text actor remains text");
            };
            *content = TextContent::frame_inline_slot(text, 0);
            build_screen_cached_with_scratch(
                &[actor],
                [0.0, 0.0, 0.0, 1.0],
                metrics,
                fonts,
                0.0,
                cache,
                scratch,
            )
        }

        let fonts = font::FontMap::from_iter([("test", test_font_split_pages())]);
        let metrics = Metrics {
            left: 0.0,
            right: 640.0,
            top: 240.0,
            bottom: -240.0,
        };
        let mut cache = TextLayoutCache::new(1);
        let mut scratch = ComposeScratch::default();
        let glyph_domain = InlineText::copy_from("AB").expect("test domain fits inline");
        prewarm_prepared_inline_text_slot(
            &mut cache,
            &mut scratch,
            &fonts,
            "test",
            glyph_domain,
            0,
            TextAlign::Left,
            4,
        );

        let mut first = compose("A", &metrics, &fonts, &mut cache, &mut scratch);
        let first_vertices = first.tmesh_geometries[0].vertices.as_ref().to_vec();
        let mut second = compose("B", &metrics, &fonts, &mut cache, &mut scratch);
        let mut saturated = compose("AB", &metrics, &fonts, &mut cache, &mut scratch);
        assert!(matches!(
            saturated.tmesh_geometries[0].vertices,
            deadlib_render_core::TexturedMeshVertices::Transient(_)
        ));
        assert_eq!(
            first.tmesh_geometries[0].vertices.as_ref(),
            first_vertices.as_slice()
        );

        scratch.recycle_frame(&mut saturated);
        scratch.recycle_frame(&mut first);
        scratch.recycle_frame(&mut second);
        let mut reused = compose("BA", &metrics, &fonts, &mut cache, &mut scratch);
        assert!(matches!(
            reused.tmesh_geometries[0].vertices,
            deadlib_render_core::TexturedMeshVertices::Reusable(_)
        ));
        scratch.recycle_frame(&mut reused);
    }

    #[test]
    fn prepared_u32_matches_owned_text_without_value_cache_growth() {
        let fonts = font::FontMap::from_iter([("numeric", test_numeric_font())]);
        let metrics = Metrics {
            left: 0.0,
            right: 640.0,
            top: 240.0,
            bottom: -240.0,
        };
        let mut owned_cache = TextLayoutCache::new(32);
        let mut owned_scratch = ComposeScratch::default();
        let mut prepared_cache = TextLayoutCache::new(1);
        let mut prepared_scratch = ComposeScratch::default();
        prewarm_u32_text_slot(&mut prepared_cache, &fonts, "numeric", 7, TextAlign::Center);
        prepared_cache.begin_frame_stats(true);

        let values = [0, 1, 8, 9, 10, 99, 100, 2_048, 8_193, u32::MAX];
        for value in values {
            let expected_actors = [test_numeric_actor(TextContent::inline_u32(value))];
            let prepared_actors = [test_numeric_actor(TextContent::prepared_u32(value, 7))];
            let mut expected = build_screen_cached_with_scratch(
                &expected_actors,
                [0.1, 0.2, 0.3, 1.0],
                &metrics,
                &fonts,
                0.25,
                &mut owned_cache,
                &mut owned_scratch,
            );
            let mut actual = build_screen_cached_with_scratch(
                &prepared_actors,
                [0.1, 0.2, 0.3, 1.0],
                &metrics,
                &fonts,
                0.25,
                &mut prepared_cache,
                &mut prepared_scratch,
            );

            assert_test_frames_semantic(&expected, &actual);
            owned_scratch.recycle_frame(&mut expected);
            prepared_scratch.recycle_frame(&mut actual);
        }

        let repeated = [test_numeric_actor(TextContent::prepared_u32(u32::MAX, 7))];
        let mut frame = build_screen_cached_with_scratch(
            &repeated,
            [0.1, 0.2, 0.3, 1.0],
            &metrics,
            &fonts,
            0.25,
            &mut prepared_cache,
            &mut prepared_scratch,
        );
        prepared_scratch.recycle_frame(&mut frame);

        let stats = prepared_cache.frame_stats();
        assert_eq!(stats.misses, values.len() as u32);
        assert_eq!(stats.owned_hits, 1);
        assert_eq!(stats.owned_entries, 0);
        assert_eq!(prepared_cache.entry_count, 0);
        assert_eq!(prepared_cache.prepared_u32_slots.len(), 8);
    }

    #[test]
    fn flat_prepared_u32_matches_actor_with_segment_style() {
        let fonts = font::FontMap::from_iter([("numeric", test_numeric_font())]);
        let metrics = Metrics {
            left: 0.0,
            right: 640.0,
            top: 240.0,
            bottom: -240.0,
        };
        let value = 81_934;
        let mut actor = test_numeric_actor(TextContent::prepared_u32(value, 7));
        let Actor::Text { stroke_color, .. } = &mut actor else {
            unreachable!("numeric actor remains text");
        };
        *stroke_color = None;
        let actor = [actor];
        let draws = [FlatDraw::PreparedU32(FlatPreparedU32 {
            align: [0.0, 0.0],
            offset: [10.0, 20.0],
            color: [1.0; 4],
            font: "numeric",
            text: InlineU32Text::new(value),
            slot: 7,
            align_text: TextAlign::Center,
            z: 0,
            scale: [1.0, 1.0],
            blend: BlendMode::Alpha,
            shadow_len: [2.0, 2.0],
            shadow_color: [0.25, 0.5, 0.75, 0.8],
        })];
        let resources = ActorResourceArena::new(0);
        let root_camera = Matrix4::from_rotation_z(0.15);
        let tint = [0.75, 0.5, 0.25, 0.8];
        let x_fold = ActorXFold::new(100.0, 0.75);
        let mut actor_cache = TextLayoutCache::new(1);
        let mut actor_scratch = ComposeScratch::default();
        prewarm_u32_text_slot(&mut actor_cache, &fonts, "numeric", 7, TextAlign::Center);
        let expected =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[ActorSegment::transformed(
                    &actor,
                    100,
                    &tint,
                    Some(BlendMode::Add),
                    &root_camera,
                    &Matrix4::IDENTITY,
                    Some(x_fold),
                )],
                [0.1, 0.2, 0.3, 1.0],
                &metrics,
                &fonts,
                0.25,
                &mut actor_cache,
                &mut actor_scratch,
                &TestDrawTextureContext,
                &resources,
            );

        let mut flat_cache = TextLayoutCache::new(1);
        let mut flat_scratch = ComposeScratch::default();
        prewarm_u32_text_slot(&mut flat_cache, &fonts, "numeric", 7, TextAlign::Center);
        let actual =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[ActorSegment::transformed(
                    &[],
                    100,
                    &tint,
                    Some(BlendMode::Add),
                    &root_camera,
                    &Matrix4::IDENTITY,
                    Some(x_fold),
                )
                .with_flat_draws(&draws, Some(&root_camera))],
                [0.1, 0.2, 0.3, 1.0],
                &metrics,
                &fonts,
                0.25,
                &mut flat_cache,
                &mut flat_scratch,
                &TestDrawTextureContext,
                &resources,
            );

        assert_test_frames_equal(&expected, &actual);
    }

    #[test]
    fn flat_prepared_inline_matches_actor_with_segment_style() {
        let fonts = font::FontMap::from_iter([("numeric", test_numeric_font())]);
        let metrics = Metrics {
            left: 0.0,
            right: 640.0,
            top: 240.0,
            bottom: -240.0,
        };
        let glyph_domain =
            InlineText::copy_from("-/()0123456789").expect("test glyph domain fits inline");
        let value = InlineText::copy_from("12/34").expect("test value fits inline");
        let mut actor = test_numeric_actor(TextContent::frame_inline_slot(value, 7));
        let Actor::Text { stroke_color, .. } = &mut actor else {
            unreachable!("numeric actor remains text");
        };
        *stroke_color = None;
        let actor = [actor];
        let draws = [FlatDraw::PreparedInline(FlatPreparedInline {
            align: [0.0, 0.0],
            offset: [10.0, 20.0],
            color: [1.0; 4],
            font: "numeric",
            text: value,
            slot: 7,
            align_text: TextAlign::Center,
            z: 0,
            scale: [1.0, 1.0],
            blend: BlendMode::Alpha,
            shadow_len: [2.0, 2.0],
            shadow_color: [0.25, 0.5, 0.75, 0.8],
        })];
        let resources = ActorResourceArena::new(0);
        let root_camera = Matrix4::from_rotation_z(0.15);
        let tint = [0.75, 0.5, 0.25, 0.8];
        let x_fold = ActorXFold::new(100.0, 0.75);
        let mut actor_cache = TextLayoutCache::new(1);
        let mut actor_scratch = ComposeScratch::default();
        prewarm_prepared_inline_text_slot(
            &mut actor_cache,
            &mut actor_scratch,
            &fonts,
            "numeric",
            glyph_domain,
            7,
            TextAlign::Center,
            4,
        );
        let expected =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[ActorSegment::transformed(
                    &actor,
                    100,
                    &tint,
                    Some(BlendMode::Add),
                    &root_camera,
                    &Matrix4::IDENTITY,
                    Some(x_fold),
                )],
                [0.1, 0.2, 0.3, 1.0],
                &metrics,
                &fonts,
                0.25,
                &mut actor_cache,
                &mut actor_scratch,
                &TestDrawTextureContext,
                &resources,
            );

        let mut flat_cache = TextLayoutCache::new(1);
        let mut flat_scratch = ComposeScratch::default();
        prewarm_prepared_inline_text_slot(
            &mut flat_cache,
            &mut flat_scratch,
            &fonts,
            "numeric",
            glyph_domain,
            7,
            TextAlign::Center,
            4,
        );
        let actual =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[ActorSegment::transformed(
                    &[],
                    100,
                    &tint,
                    Some(BlendMode::Add),
                    &root_camera,
                    &Matrix4::IDENTITY,
                    Some(x_fold),
                )
                .with_flat_draws(&draws, Some(&root_camera))],
                [0.1, 0.2, 0.3, 1.0],
                &metrics,
                &fonts,
                0.25,
                &mut flat_cache,
                &mut flat_scratch,
                &TestDrawTextureContext,
                &resources,
            );

        assert_test_frames_equal(&expected, &actual);
    }

    #[test]
    fn prepared_u32_banks_preserve_busy_frames_and_reuse_after_release() {
        fn reusable_ptr(frame: &RenderFrame) -> *const TexturedMeshVertex {
            let deadlib_render_core::TexturedMeshVertices::Reusable(vertices) =
                &frame.tmesh_geometries[0].vertices
            else {
                panic!("prepared text should use reusable geometry");
            };
            vertices.as_ptr()
        }

        fn compose(
            value: u32,
            metrics: &Metrics,
            fonts: &font::FontMap,
            cache: &mut TextLayoutCache,
            scratch: &mut ComposeScratch,
        ) -> RenderFrame {
            build_screen_cached_with_scratch(
                &[test_numeric_actor(TextContent::prepared_u32(value, 0))],
                [0.0, 0.0, 0.0, 1.0],
                metrics,
                fonts,
                0.0,
                cache,
                scratch,
            )
        }

        let fonts = font::FontMap::from_iter([("numeric", test_numeric_font())]);
        let metrics = Metrics {
            left: 0.0,
            right: 640.0,
            top: 240.0,
            bottom: -240.0,
        };
        let mut cache = TextLayoutCache::new(1);
        let mut scratch = ComposeScratch::default();
        prewarm_u32_text_slot(&mut cache, &fonts, "numeric", 0, TextAlign::Center);

        let mut first = compose(12, &metrics, &fonts, &mut cache, &mut scratch);
        let first_ptr = reusable_ptr(&first);
        let first_vertices = first.tmesh_geometries[0].vertices.as_ref().to_vec();
        let mut second = compose(13, &metrics, &fonts, &mut cache, &mut scratch);
        assert_ne!(first_ptr, reusable_ptr(&second));

        let mut saturated = compose(14, &metrics, &fonts, &mut cache, &mut scratch);
        assert!(matches!(
            saturated.tmesh_geometries[0].vertices,
            deadlib_render_core::TexturedMeshVertices::Shared(_)
        ));
        assert_eq!(
            first.tmesh_geometries[0].vertices.as_ref(),
            first_vertices.as_slice()
        );

        scratch.recycle_frame(&mut saturated);
        scratch.recycle_frame(&mut first);
        scratch.recycle_frame(&mut second);
        let mut reused = compose(15, &metrics, &fonts, &mut cache, &mut scratch);
        assert_eq!(first_ptr, reusable_ptr(&reused));
        scratch.recycle_frame(&mut reused);
    }

    #[test]
    fn lock_growth_with_reserve_retains_late_shared_aliases_until_full() {
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let font = &fonts["test"];
        let key = TextLayoutKey {
            font_key: font_chain_key(font, &fonts),
            line_spacing: font.line_spacing,
            wrap_width_pixels: -1,
        };
        let mut cache = TextLayoutCache::new(3);
        let first = Arc::<str>::from("A");
        let retained = Arc::<str>::from("B");
        let saturated = Arc::<str>::from("AB");
        let _ = cache.get_or_build_shared(key, font, &fonts, &first);
        cache.lock_growth_with_reserve(1);
        cache.begin_frame_stats(true);

        let _ = cache.get_or_build_shared(key, font, &fonts, &retained);
        let _ = cache.get_or_build_shared(key, font, &fonts, &retained);
        let _ = cache.get_or_build_shared(key, font, &fonts, &saturated);
        let _ = cache.get_or_build_shared(key, font, &fonts, &saturated);

        let stats = cache.frame_stats();
        assert_eq!(stats.shared_hits, 1);
        assert_eq!(stats.misses, 3);
        assert_eq!(stats.shared_aliases, 2);
    }

    #[test]
    fn dynamic_text_replaces_layout_without_filling_persistent_cache() {
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let font = &fonts["test"];
        let mut cache = TextLayoutCache::new(1);
        cache.lock_growth();
        for i in 1..500 {
            let content = TextContent::Dynamic(Arc::new(crate::actors::DynamicText {
                text: "AB".repeat(i % 30 + 1),
                slot: 0,
            }));
            cache.begin_frame_stats(true);
            let _ = cache.get_or_build(font, &fonts, &content, Some(60), None, TextAlign::Left);
            for _ in 0..20 {
                let _ = cache.get_or_build(font, &fonts, &content, Some(60), None, TextAlign::Left);
            }
            assert_eq!(cache.frame_stats().misses, 1);
            assert_eq!(cache.entry_count, 0);
            assert_eq!(cache.alias_count, 0);
            assert_eq!(cache.dynamic_slots.iter().flatten().count(), 1);
        }
        cache.clear();
        assert!(cache.dynamic_slots.iter().all(Option::is_none));
    }

    #[test]
    fn alternating_layout_keys_reuse_their_own_ascii_and_multibyte_entries() {
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let font = &fonts["test"];
        let mut cache = TextLayoutCache::new(128);
        for pass in 0..2 {
            cache.clear();
            cache.begin_frame_stats(true);
            for width in 1..=64 {
                for text in ["A", "AB"] {
                    cache.prewarm_text(&fonts, "test", text, Some(width + pass));
                }
            }
            assert_eq!(cache.frame_stats().misses, 128);
            for width in (1..=64).rev() {
                let key = TextLayoutKey {
                    font_key: font_chain_key(font, &fonts),
                    line_spacing: font.line_spacing,
                    wrap_width_pixels: width + pass,
                };
                for text in ["A", "AB"] {
                    let before = cache.owned_layout(key, text).unwrap() as *const _;
                    let after = cache.get_or_build_owned(key, font, &fonts, text) as *const _;
                    assert_eq!(before, after);
                }
            }
            assert_eq!(cache.frame_stats().owned_hits, 128);
            assert_eq!(cache.bucket_indices.len(), 64);
        }
    }

    #[test]
    fn shared_text_aliases_remain_separate_across_layout_keys() {
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let font = &fonts["test"];
        let default_key = TextLayoutKey {
            font_key: font_chain_key(font, &fonts),
            line_spacing: font.line_spacing,
            wrap_width_pixels: -1,
        };
        let spaced_key = TextLayoutKey {
            line_spacing: font.line_spacing + 3,
            ..default_key
        };
        let text = Arc::<str>::from("AB");
        let mut cache = TextLayoutCache::new(4);
        cache.begin_frame_stats(true);

        let default_layout =
            cache.get_or_build_shared(default_key, font, &fonts, &text) as *const CachedTextLayout;
        let spaced_layout =
            cache.get_or_build_shared(spaced_key, font, &fonts, &text) as *const CachedTextLayout;
        let default_hit =
            cache.get_or_build_shared(default_key, font, &fonts, &text) as *const CachedTextLayout;
        let spaced_hit =
            cache.get_or_build_shared(spaced_key, font, &fonts, &text) as *const CachedTextLayout;

        assert_ne!(default_layout, spaced_layout);
        assert_eq!(default_layout, default_hit);
        assert_eq!(spaced_layout, spaced_hit);
        let stats = cache.frame_stats();
        assert_eq!(stats.shared_hits, 2);
        assert_eq!(stats.misses, 2);
        assert_eq!(stats.shared_aliases, 2);
    }

    #[test]
    fn shared_text_alias_reuses_matching_owned_layout() {
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let font = &fonts["test"];
        let key = TextLayoutKey {
            font_key: font_chain_key(font, &fonts),
            line_spacing: font.line_spacing,
            wrap_width_pixels: -1,
        };
        let text = Arc::<str>::from("AB");
        let mut cache = TextLayoutCache::new(4);
        cache.prewarm_text(&fonts, "test", text.as_ref(), None);
        cache.begin_frame_stats(true);

        let first = cache.get_or_build_shared(key, font, &fonts, &text) as *const CachedTextLayout;
        let second = cache.get_or_build_shared(key, font, &fonts, &text) as *const CachedTextLayout;

        assert_eq!(first, second);
        assert_eq!(cache.layouts.len(), 1);
        let stats = cache.frame_stats();
        assert_eq!(stats.owned_hits, 1);
        assert_eq!(stats.shared_hits, 1);
        assert_eq!(stats.misses, 0);
        assert_eq!(stats.shared_aliases, 1);
    }

    #[test]
    fn text_layout_frame_stats_are_opt_in() {
        let mut cache = TextLayoutCache::new(4);
        let layout = test_layout();

        cache.record_layout_build(&layout);
        assert_eq!(cache.frame_stats().misses, 0);

        cache.begin_frame_stats(true);
        cache.record_layout_build(&layout);
        let stats = cache.frame_stats();
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.built_lines, layout.lines.len() as u32);
        assert_eq!(stats.built_glyphs, layout.glyphs.len() as u32);

        cache.begin_frame_stats(false);
        cache.record_layout_build(&layout);
        assert_eq!(cache.frame_stats().misses, 0);
    }

    #[test]
    fn text_layout_cache_saturates_at_capacity() {
        let key = TextLayoutKey {
            font_key: 7,
            line_spacing: 10,
            wrap_width_pixels: -1,
        };
        let mut cache = TextLayoutCache::new(1);

        assert!(
            cache
                .insert_owned_layout(key, "alpha", Box::new(test_layout()))
                .is_some()
        );
        assert!(
            cache
                .insert_owned_layout(key, "beta", Box::new(test_layout()))
                .is_none()
        );
        assert_eq!(cache.entry_count, 1);
        assert!(cache.owned_layout(key, "alpha").is_some());
        assert!(cache.owned_layout(key, "beta").is_none());
        assert!(cache.uncached_layout.is_some());
    }

    #[test]
    fn recycle_frame_recovers_transient_textured_mesh_vertices() {
        let mut scratch = ComposeScratch::default();
        let mut render = deadlib_render_core::RenderFrame {
            clear_color: [0.0, 0.0, 0.0, 1.0],
            render_targets: Vec::new(),
            cameras: Vec::new(),
            sprite_instances: Vec::new(),
            mesh_vertices: Vec::new(),
            tmesh_instances: Vec::new(),
            tmesh_geometries: vec![deadlib_render_core::TexturedMeshGeometry {
                vertices: deadlib_render_core::TexturedMeshVertices::Transient(vec![
                    TexturedMeshVertex::default();
                    6
                ]),
                cache_key: INVALID_TMESH_CACHE_KEY,
            }],
            ops: Vec::new(),
        };

        scratch.recycle_frame(&mut render);

        assert!(scratch.frame_builder.items.is_empty());
        assert_eq!(scratch.recycled_text_mesh_vertices.len(), 1);
        assert!(scratch.recycled_text_mesh_vertices[0].is_empty());
        assert!(scratch.recycled_text_mesh_vertices[0].capacity() >= 6);
        let storage = scratch.storage_stats();
        let recycle_slot = super::COMPOSE_STORAGE_NAMES
            .iter()
            .position(|name| *name == "text_recycle")
            .expect("text recycle storage slot exists");
        let vertices_slot = super::COMPOSE_STORAGE_NAMES
            .iter()
            .position(|name| *name == "text_vertices")
            .expect("text vertex storage slot exists");
        assert!(storage.capacities[recycle_slot] >= 1);
        assert!(storage.capacities[vertices_slot] >= 6);
    }

    #[test]
    fn working_set_headroom_is_bounded_across_screen_entries() {
        let mut scratch = ComposeScratch::default();
        scratch.frame_builder.items.reserve(8);
        scratch.frame_builder.textured_meshes.reserve(4);
        scratch.sprite_instances.reserve(16);
        scratch.sorted_sprite_instances.reserve(16);
        scratch.sparse_z_keys.reserve(8);
        scratch.texture_cache.entries.reserve(4);
        scratch.retain_working_set_headroom(32, 32, 16, 16);
        let first_entry = scratch.storage_stats();
        for (name, target) in [
            ("draw_items", 64),
            ("tmesh_payloads", 32),
            ("sprite_inst", 64),
            ("sprite_sort", 64),
            ("sparse_z_keys", 32),
            ("texture_lookups", 32),
        ] {
            let slot = super::COMPOSE_STORAGE_NAMES
                .iter()
                .position(|candidate| *candidate == name)
                .expect("working-set storage slot exists");
            assert!(first_entry.capacities[slot] >= target);
        }

        for _ in 0..64 {
            scratch.retain_working_set_headroom(32, 32, 16, 16);
        }
        assert_eq!(scratch.storage_stats(), first_entry);
    }

    #[test]
    fn transient_mesh_shadow_reuses_vertex_buffer() {
        let source = vec![TexturedMeshVertex::default(); 6];
        let mut objects = FrameBuilder::default();
        objects.push(EditableDraw {
            object_type: EditablePayload::TexturedMesh {
                instance: TexturedMeshInstanceRaw::new(
                    Matrix4::IDENTITY,
                    [1.0; 4],
                    [1.0, 1.0],
                    [0.0, 0.0],
                    [0.0, 0.0],
                    false,
                ),
                vertices: deadlib_render_core::TexturedMeshVertices::Transient(source.clone()),
                geom_cache_key: INVALID_TMESH_CACHE_KEY,
                depth_test: false,
                depth_write: false,
                depth_test_on_fail: false,
                clear_depth: false,
                clear_depth_after: false,
                sampler: None,
            },
            texture_handle: 9,
            blend: BlendMode::Alpha,
            z: 0,
            order: 0,
            camera: 0,
        });
        let mut sprite_instances = Vec::new();
        let recycled = Vec::with_capacity(source.len());
        let recycled_ptr = recycled.as_ptr();
        let mut recycled_vertices = vec![recycled];

        push_shadow_objects_for_range(
            &mut objects,
            &mut sprite_instances,
            &mut recycled_vertices,
            0,
            1,
            [2.0, 3.0],
            [0.5; 4],
        );

        assert!(recycled_vertices.is_empty());
        let shadow = objects
            .textured_meshes
            .get(objects.items[1].payload_index as usize)
            .and_then(Option::as_ref)
            .expect("shadow should remain a textured mesh");
        let vertices = &shadow.vertices;
        let super::PayloadVertices::Transient(vertices) = vertices else {
            panic!("transient shadow should keep recyclable ownership");
        };
        assert_eq!(vertices.as_ptr(), recycled_ptr);
        assert_eq!(vertices.len(), source.len());
        assert!(vertices.iter().zip(&source).all(|(actual, expected)| {
            actual.pos == expected.pos
                && actual.uv == expected.uv
                && actual.color == expected.color
                && actual.tex_matrix_scale == expected.tex_matrix_scale
        }));
    }

    #[test]
    fn compact_draw_items_sort_without_moving_payloads() {
        let mut builder = FrameBuilder::default();
        for (z, order) in [(5, 3), (4, 0), (5, 1), (5, 2)] {
            builder.push_mesh(
                deadlib_render_core::INVALID_TEXTURE_HANDLE,
                order,
                z,
                BlendMode::Alpha,
                0,
                super::MeshPayload {
                    transform: Matrix4::IDENTITY,
                    tint: [1.0; 4],
                    vertices: super::MeshVertices::Shared(Arc::from([])),
                },
            );
        }
        let payload_addresses = builder
            .meshes
            .iter()
            .map(|payload| payload.as_ref().expect("live payload") as *const _)
            .collect::<Vec<_>>();
        let mut scratch = ComposeScratch::default();

        sort_draw_items(&mut builder.items, &mut scratch);

        assert_eq!(
            builder
                .items
                .iter()
                .map(|item| (item.z, item.order, item.payload_index))
                .collect::<Vec<_>>(),
            vec![(4, 0, 1), (5, 1, 2), (5, 2, 3), (5, 3, 0)]
        );
        assert_eq!(
            payload_addresses,
            builder
                .meshes
                .iter()
                .map(|payload| payload.as_ref().expect("live payload") as *const _)
                .collect::<Vec<_>>()
        );
        assert_eq!(std::mem::size_of::<DrawItem>(), 24);
        assert!(std::mem::size_of::<DrawItem>() < std::mem::size_of::<EditableDraw>());
    }

    #[test]
    fn compose_frame_stats_report_only_opted_in_sort_fallbacks() {
        let mut high = test_sprite(SpriteSource::Solid);
        let mut low = test_sprite(SpriteSource::Solid);
        let Actor::Sprite { z: high_z, .. } = &mut high else {
            unreachable!();
        };
        let Actor::Sprite { z: low_z, .. } = &mut low else {
            unreachable!();
        };
        *high_z = 2;
        *low_z = 1;
        let actors = [high, low];
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let fonts = font::FontMap::default();
        let mut text_cache = TextLayoutCache::default();
        let mut scratch = ComposeScratch::default();

        scratch.begin_frame_stats(true);
        let mut render = build_screen_cached_with_scratch(
            &actors,
            [0.0; 4],
            &metrics,
            &fonts,
            0.0,
            &mut text_cache,
            &mut scratch,
        );
        assert!(scratch.frame_stats().sort_fallback);
        assert_eq!(render.ops.len(), 2);
        assert_eq!(sprite_run(&render, 0).instance_count, 1);
        assert_eq!(sprite_run(&render, 1).instance_count, 1);

        scratch.recycle_frame(&mut render);
        scratch.begin_frame_stats(false);
        let _ = build_screen_cached_with_scratch(
            &actors,
            [0.0; 4],
            &metrics,
            &fonts,
            0.0,
            &mut text_cache,
            &mut scratch,
        );
        assert_eq!(scratch.frame_stats(), super::ComposeFrameStats::default());
    }

    #[test]
    fn prepared_draw_layers_preserve_order_with_changing_run_lengths() {
        use super::DrawLayerOrder;

        let frame = |lengths: [usize; 5]| {
            [10, -10, 0, 10, -10]
                .into_iter()
                .zip(lengths)
                .flat_map(|(z, len)| std::iter::repeat_n(z, len))
                .enumerate()
                .map(|(index, z)| DrawItem::synthetic(z, index as u32, index as u32))
                .collect::<Vec<_>>()
        };
        let mut plan = DrawLayerOrder::default();
        let mut cold = frame([8; 5]);
        assert!(!plan.apply(&mut cold));
        assert_eq!(cold, frame([8; 5]));

        for lengths in [[8; 5], [23, 1, 15, 24, 6], [1, 20, 30, 40, 50]] {
            let mut draws = frame(lengths);
            draws.reserve(512);
            let capacity = draws.capacity();
            let mut expected = draws.clone();
            sort_composed_draw_items(&mut expected, &mut ComposeScratch::default());
            assert!(plan.apply(&mut draws));
            assert_eq!(draws, expected);
            assert!(draws.capacity() >= capacity);
        }

        let mut inverted = frame([8; 5]);
        // The two runs of Z=10 are sorted individually, but their painter
        // orders overlap. The plan must leave the input for the fallback.
        inverted[24].order = 0;
        let original = inverted.clone();
        assert!(!plan.apply(&mut inverted));
        assert_eq!(inverted, original);
        inverted[24].order = 25;
        inverted[25].order = 24;
        let original = inverted.clone();
        assert!(!plan.apply(&mut inverted));
        assert_eq!(inverted, original);

        let mut heavy = frame([super::MAX_PREPARED_LAYER_ITEMS; 5]);
        assert!(!plan.apply(&mut heavy));
    }

    #[test]
    fn composed_render_sort_preserves_monotonic_draw_order_within_layers() {
        const Z_VALUES: [i16; 7] = [-30_000, -8, 0, 1, 90, 2_101, 32_000];
        let mut items = (0usize..512)
            .map(|index| {
                DrawItem::synthetic(
                    Z_VALUES[index.wrapping_mul(11).wrapping_add(3) % Z_VALUES.len()],
                    index as u32,
                    index as u32,
                )
            })
            .collect::<Vec<_>>();
        let mut expected = items.clone();
        expected.sort_unstable_by_key(|item| item.sort_key());

        sort_composed_draw_items(&mut items, &mut ComposeScratch::default());

        assert_eq!(
            items
                .iter()
                .map(|item| (item.z, item.order, item.payload_index))
                .collect::<Vec<_>>(),
            expected
                .iter()
                .map(|item| (item.z, item.order, item.payload_index))
                .collect::<Vec<_>>()
        );

        let mut shadow_interleaved = [(5, 0), (5, 1), (4, 0), (4, 1), (5, 2), (4, 2)]
            .into_iter()
            .enumerate()
            .map(|(index, (z, order))| DrawItem::synthetic(z, order, index as u32))
            .collect::<Vec<_>>();

        sort_composed_draw_items(&mut shadow_interleaved, &mut ComposeScratch::default());

        assert_eq!(
            shadow_interleaved
                .iter()
                .map(|item| (item.z, item.order))
                .collect::<Vec<_>>(),
            vec![(4, 0), (4, 1), (4, 2), (5, 0), (5, 1), (5, 2)]
        );
    }

    #[test]
    fn composed_render_sort_falls_back_for_wide_or_unordered_layers() {
        fn assert_matches_key_sort(mut items: Vec<DrawItem>) {
            let mut expected = items.clone();
            expected.sort_unstable_by_key(|item| item.sort_key());

            sort_composed_draw_items(&mut items, &mut ComposeScratch::default());

            let fingerprint = |items: &[DrawItem]| {
                items
                    .iter()
                    .map(|item| (item.z, item.order, item.payload_index))
                    .collect::<Vec<_>>()
            };
            assert_eq!(fingerprint(&items), fingerprint(&expected));
        }

        assert_matches_key_sort(
            (0usize..130)
                .map(|index| {
                    DrawItem::synthetic(
                        (index.wrapping_mul(17) % 65) as i16,
                        index as u32,
                        index as u32,
                    )
                })
                .collect(),
        );
        assert_matches_key_sort(
            [(2, 4), (1, 3), (2, 2), (1, 1)]
                .into_iter()
                .enumerate()
                .map(|(index, (z, order))| DrawItem::synthetic(z, order, index as u32))
                .collect(),
        );
    }

    #[test]
    fn shadowed_textured_mesh_keeps_geom_cache_key() {
        const CACHE_KEY: TMeshCacheKey = 77;
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let mesh = Actor::TexturedMesh {
            vertex_color_encoding: Default::default(),
            environment: None,
            align: [0.0, 0.0],
            offset: [10.0, 20.0],
            world_z: 0.0,
            size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            local_transform: Matrix4::IDENTITY,
            texture: "mesh".into(),
            tint: [0.25, 0.5, 0.75, 0.8],
            glow: [1.0, 1.0, 1.0, 0.0],
            vertices: Arc::from(vec![TexturedMeshVertex::default(); 3]),
            geom_cache_key: CACHE_KEY,
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            uv_tex_shift: [0.0, 0.0],
            depth_test: false,
            depth_write: false,
            depth_test_on_fail: false,
            clear_depth: false,
            clear_depth_after: false,
            cull_mode: deadlib_render_core::CullMode::None,
            visible: true,
            blend: BlendMode::Alpha,
            z: 5,
        };
        let actors = [Actor::Shadow {
            len: [4.0, 3.0],
            color: [0.5, 0.25, 0.75, 0.5],
            child: Box::new(mesh),
        }];
        let fonts = font::FontMap::default();
        let render = build_screen(&actors, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);

        assert_eq!(render.ops.len(), 1);
        let (run, shadow_instance, geometry) = tmesh_draw(&render, 0);
        assert_eq!(run.instance_count, 2);
        let original_instance = &render.tmesh_instances[run.instance_start as usize + 1];
        assert_eq!(geometry.cache_key, CACHE_KEY);
        assert_eq!(original_instance.tint, [0.25, 0.5, 0.75, 0.8]);
        assert_eq!(shadow_instance.tint, [0.125, 0.125, 0.5625, 0.4]);
    }

    #[test]
    fn retained_frame_composes_once_then_reuses_compact_output() {
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let sprite = Actor::Sprite {
            vertex_color_encoding: Default::default(),
            align: [0.0, 0.0],
            offset: [12.0, 18.0],
            world_z: 0.0,
            size: [SizeSpec::Px(10.0), SizeSpec::Px(14.0)],
            source: SpriteSource::Solid,
            tint: [0.8, 0.6, 0.4, 0.5],
            glow: [0.0; 4],
            skew: [0.0; 2],
            z: 7,
            cell: None,
            grid: None,
            uv_rect: None,
            visible: true,
            flip_x: false,
            flip_y: false,
            cropleft: 0.0,
            cropright: 0.0,
            croptop: 0.0,
            cropbottom: 0.0,
            fadeleft: 0.0,
            faderight: 0.0,
            fadetop: 0.0,
            fadebottom: 0.0,
            blend: BlendMode::Alpha,
            mask_source: false,
            mask_dest: false,
            rot_x_deg: 0.0,
            rot_y_deg: 0.0,
            rot_z_deg: 0.0,
            local_offset: [0.0, 0.0],
            local_offset_rot_sin_cos: [0.0, 1.0],
            texcoordvelocity: None,
            animate: false,
            state_delay: 0.0,
            scale: [1.0, 1.0],
            shadow_len: [0.0; 2],
            shadow_color: [0.0; 4],
            effect: EffectState::default(),
        };
        let frame = Arc::new(RetainedActorFrame::new(vec![sprite]));
        let actors = [Actor::RetainedFrame {
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            size: [SizeSpec::Fill, SizeSpec::Fill],
            frame,
            z: 3,
            tint: [0.5, 0.25, 1.0, 0.5],
            blend: None,
            visible: true,
        }];
        let fonts = font::FontMap::default();
        let mut text_cache = TextLayoutCache::new(1);
        let mut scratch = ComposeScratch::default();

        let mut first = build_screen_cached_with_scratch(
            &actors,
            [0.0; 4],
            &metrics,
            &fonts,
            0.0,
            &mut text_cache,
            &mut scratch,
        );
        let first_instance = first.sprite_instances[0];
        assert_eq!(sprite_run(&first, 0).instance_count, 1);
        assert_eq!(scratch.retained_frame_stats().misses, 1);
        assert_eq!(scratch.retained_frame_stats().entries, 1);
        scratch.recycle_frame(&mut first);

        let second = build_screen_cached_with_scratch(
            &actors,
            [0.0; 4],
            &metrics,
            &fonts,
            1.0,
            &mut text_cache,
            &mut scratch,
        );
        assert_eq!(second.ops.len(), 1);
        assert_eq!(sprite_run(&second, 0).instance_count, 1);
        assert_eq!(second.sprite_instances, vec![first_instance]);
        assert_eq!(second.sprite_instances[0].tint, [0.4, 0.15, 0.4, 0.25]);
        let stats = scratch.retained_frame_stats();
        assert_eq!(stats.hits, 1);
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.entries, 1);
    }

    #[test]
    fn retained_frame_clear_starts_a_fresh_song_working_set() {
        let mut scratch = ComposeScratch::default();
        scratch.retained_frames.stats.hits = 4;
        scratch.retained_frames.stats.misses = 2;

        scratch.clear_retained_frames();

        assert_eq!(
            scratch.retained_frame_stats(),
            super::RetainedFrameCacheStats::default()
        );
    }

    /// Gives every font page a texture. A frame leaves out draws without one.
    fn handle_font_pages(context: &mut TestTextureContext, fonts: &font::FontMap) {
        let glyphs = fonts.values().flat_map(|font| font.glyph_map.values());
        let pages = glyphs.flat_map(|glyph| {
            std::iter::once(&glyph.texture_key).chain(glyph.stroke_texture_key.as_ref())
        });
        for page in pages {
            let next = 100 + context.handles.len() as deadlib_render_core::TextureHandle;
            context.handles.entry(page.to_string()).or_insert(next);
        }
    }

    fn live_frame_children(value: &str, count: u32, z: i16) -> Vec<Actor> {
        let sprite = |x: f32| {
            let mut actor = test_sprite(SpriteSource::Texture("live_frame_tex".into()));
            let Actor::Sprite { offset, z: own, .. } = &mut actor else {
                unreachable!("test sprite actor remains a sprite");
            };
            *offset = [x, 4.0];
            *own = z;
            actor
        };
        let mut prepared = test_stroked_text_actor();
        let Actor::Text { content, .. } = &mut prepared else {
            unreachable!("test text actor remains text");
        };
        *content = TextContent::frame_inline_slot(
            InlineText::copy_from(value).expect("test value fits inline"),
            3,
        );
        let transient = test_numeric_actor(TextContent::inline_u32(count));
        let camera = Actor::Camera {
            view_proj: Matrix4::from_scale(Vector3::new(0.5, 0.25, 1.0)),
            children: vec![sprite(2.0), transient.clone()],
        };
        vec![sprite(1.0), prepared, transient, camera]
    }

    #[test]
    fn live_retained_frames_compose_like_plain_actors() {
        let fonts = font::FontMap::from_iter([
            ("test", test_font_split_pages()),
            ("numeric", test_numeric_font()),
        ]);
        let metrics = Metrics {
            left: 0.0,
            right: 640.0,
            top: 240.0,
            bottom: -240.0,
        };
        let camera = Matrix4::from_scale(Vector3::new(2.0, 1.0, 1.0));
        let mut texture_ctx = TestTextureContext {
            generation: 1,
            ..TestTextureContext::default()
        };
        texture_ctx.handles.insert("live_frame_tex".into(), 7);
        handle_font_pages(&mut texture_ctx, &fonts);
        // Every step names the content, whether that rebuilds the fragment, the
        // texture generation, and whether the fragment sits under a camera.
        let steps = [
            ("A", 1, true, 1, false),
            ("A", 1, false, 1, false),
            ("A", 1, false, 1, true),
            ("BAB", 1234, true, 1, true),
            ("BAB", 1234, false, 1, false),
            ("BAB", 1234, false, 2, false),
            ("", 0, true, 2, false),
            ("ABBA", 98_765, true, 2, false),
            ("ABBA", 98_765, false, 2, true),
        ];
        // With a nested camera the output is composed again on every frame.
        for nested_camera in [false, true] {
            let mut live = RetainedActorFrame::live();
            let mut live_cache = TextLayoutCache::new(8);
            let mut live_scratch = ComposeScratch::default();
            let mut plain_cache = TextLayoutCache::new(8);
            let mut plain_scratch = ComposeScratch::default();
            let mut composed_generation = 0;
            let mut expected_misses = 0;
            for (value, count, refill, generation, under_camera) in steps {
                let mut children = live_frame_children(value, count, 3);
                if !nested_camera {
                    children.pop();
                }
                if refill {
                    RetainedActorFrame::refill(&mut live, |kept| {
                        kept.clear();
                        kept.extend(children.iter().cloned());
                    });
                }
                expected_misses +=
                    u32::from(refill || nested_camera || generation != composed_generation);
                composed_generation = generation;
                texture_ctx.generation = generation;
                texture_ctx
                    .handles
                    .insert("live_frame_tex".into(), 6 + generation);

                // Other text drawn from the same prepared slot must not reach
                // the retained copy.
                let mut other = live_frame_children("AAB", 5, 1);
                other.truncate(2);
                let screen = |inner: Vec<Actor>| {
                    let mut actors = other.clone();
                    if under_camera {
                        actors.push(Actor::Camera {
                            view_proj: camera,
                            children: inner,
                        });
                    } else {
                        actors.extend(inner);
                    }
                    actors
                };
                let mut actual = build_screen_cached_with_scratch_and_texture_context(
                    &screen(vec![RetainedActorFrame::actor(&live)]),
                    [0.0; 4],
                    &metrics,
                    &fonts,
                    0.0,
                    &mut live_cache,
                    &mut live_scratch,
                    &texture_ctx,
                );
                let mut expected = build_screen_cached_with_scratch_and_texture_context(
                    &screen(children),
                    [0.0; 4],
                    &metrics,
                    &fonts,
                    0.0,
                    &mut plain_cache,
                    &mut plain_scratch,
                    &texture_ctx,
                );
                assert_test_frames_equal(&expected, &actual);
                live_scratch.recycle_frame(&mut actual);
                plain_scratch.recycle_frame(&mut expected);
            }
            let stats = live_scratch.retained_frame_stats();
            assert_eq!(stats.misses, expected_misses);
            assert_eq!(stats.hits + stats.misses, steps.len() as u32);
            assert_eq!(stats.entries, u32::from(!nested_camera));
        }
    }

    #[test]
    fn moving_children_compose_like_plain_actors() {
        let fonts = font::FontMap::from_iter([
            ("test", test_font_split_pages()),
            ("numeric", test_numeric_font()),
        ]);
        let metrics = Metrics {
            left: 0.0,
            right: 640.0,
            top: 240.0,
            bottom: -240.0,
        };
        let mut texture_ctx = TestTextureContext {
            generation: 1,
            ..TestTextureContext::default()
        };
        texture_ctx.handles.insert("live_frame_tex".into(), 7);
        handle_font_pages(&mut texture_ctx, &fonts);
        // The sprite, the text and the mesh each vary how many draws they make.
        let children = |step: usize| {
            let mut children = live_frame_children("BAB", 1234, 3);
            children.pop();
            let phase = step as f32 / 7.0;
            let mut sprite = children[0].clone();
            let Actor::Sprite {
                offset,
                tint,
                shadow_len,
                visible,
                ..
            } = &mut sprite
            else {
                unreachable!("test sprite actor remains a sprite");
            };
            offset[0] = 20.0 * phase;
            tint[3] = phase;
            *visible = step % 3 != 1;
            *shadow_len = [f32::from(step % 2 == 0); 2];
            let text = test_numeric_actor(TextContent::inline_u32(10_u32.pow(step as u32 % 4)));
            let mesh = Actor::Mesh {
                vertex_color_encoding: Default::default(),
                align: [0.0, 0.0],
                offset: [phase, 1.0],
                size: [SizeSpec::Px(1.0), SizeSpec::Px(1.0)],
                tint: [phase, 1.0, 1.0, 1.0],
                vertices: Arc::from(vec![
                    MeshVertex {
                        pos: [0.0, 0.0],
                        color: [0.8, 0.6, 0.4, 0.5],
                    };
                    3 * (step % 3)
                ]),
                visible: true,
                blend: BlendMode::Add,
                z: 3,
            };
            let kept = children.clone();
            children.extend([sprite.clone(), sprite]);
            children.extend(kept);
            children.extend([text, mesh]);
            children
        };
        let moving = [3, 4, 8, 9];
        for (moving, last_kept) in [
            (&moving[..], false),
            (&moving[..], true),
            (&moving[2..3], false),
        ] {
            let build = |step: usize| {
                let mut all = children(0);
                for (index, child) in children(step).into_iter().enumerate() {
                    if moving.contains(&(index as u32)) {
                        all[index] = child;
                    }
                }
                if last_kept {
                    all.push(all[1].clone());
                }
                all
            };
            let mut live = RetainedActorFrame::live();
            RetainedActorFrame::refill_moving(&mut live, |kept, indices| {
                *kept = build(0);
                indices.extend(moving);
            });
            let mut live_cache = TextLayoutCache::new(8);
            let mut live_scratch = ComposeScratch::default();
            let mut plain_cache = TextLayoutCache::new(8);
            let mut plain_scratch = ComposeScratch::default();
            for step in 0..14 {
                let children = build(step);
                RetainedActorFrame::update_moving(&mut live, |position, actor| {
                    *actor = children[moving[position] as usize].clone();
                });
                // The kept part lands behind a varying number of other draws.
                let screen = |inner: Vec<Actor>| {
                    let mut actors = live_frame_children("AAB", 5, 1);
                    actors.truncate(step % 4);
                    actors.extend(inner);
                    actors.extend(live_frame_children("A", 7, 2));
                    actors
                };
                let mut actual = build_screen_cached_with_scratch_and_texture_context(
                    &screen(vec![RetainedActorFrame::actor(&live)]),
                    [0.0; 4],
                    &metrics,
                    &fonts,
                    0.0,
                    &mut live_cache,
                    &mut live_scratch,
                    &texture_ctx,
                );
                let mut expected = build_screen_cached_with_scratch_and_texture_context(
                    &screen(children),
                    [0.0; 4],
                    &metrics,
                    &fonts,
                    0.0,
                    &mut plain_cache,
                    &mut plain_scratch,
                    &texture_ctx,
                );
                assert_test_frames_equal(&expected, &actual);
                live_scratch.recycle_frame(&mut actual);
                plain_scratch.recycle_frame(&mut expected);
            }
            let stats = live_scratch.retained_frame_stats();
            assert_eq!((stats.misses, stats.hits, stats.entries), (1, 13, 1));
        }
    }

    /// A kept fragment lends its text payloads to the frame. Whatever edits them
    /// afterwards must work on a copy.
    #[test]
    fn lent_payloads_survive_shadows_and_color_packing() {
        let fonts = font::FontMap::from_iter([
            ("test", test_font_split_pages()),
            ("numeric", test_numeric_font()),
        ]);
        let metrics = Metrics {
            left: 0.0,
            right: 640.0,
            top: 240.0,
            bottom: -240.0,
        };
        let mut texture_ctx = TestTextureContext::default();
        texture_ctx.handles.insert("live_frame_tex".into(), 7);
        handle_font_pages(&mut texture_ctx, &fonts);
        let mesh = |color: [f32; 4], encoding| Actor::TexturedMesh {
            vertex_color_encoding: encoding,
            environment: None,
            align: [0.0, 0.0],
            offset: [3.0, 5.0],
            world_z: 0.0,
            size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            local_transform: Matrix4::IDENTITY,
            texture: "live_frame_tex".into(),
            tint: [0.7, 0.3, 0.9, 0.5],
            glow: [0.0; 4],
            vertices: Arc::from(vec![
                TexturedMeshVertex {
                    color,
                    ..TexturedMeshVertex::default()
                };
                6
            ]),
            geom_cache_key: 0,
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            uv_tex_shift: [0.0, 0.0],
            depth_test: false,
            depth_write: false,
            depth_test_on_fail: false,
            clear_depth: false,
            clear_depth_after: false,
            cull_mode: deadlib_render_core::CullMode::None,
            visible: true,
            blend: BlendMode::Alpha,
            z: 2,
        };
        use super::actors::VertexColorEncoding as Encoding;
        for encoding in [
            Encoding::Float,
            Encoding::RageVColor,
            Encoding::RageMultiVertex,
        ] {
            let mut children = live_frame_children("BAB", 1234, 3);
            children.pop();
            // Shadows of the texts and the outer one would tie for one place.
            for child in &mut children[1..] {
                let Actor::Text { shadow_len, .. } = child else {
                    unreachable!("text follows the sprite");
                };
                *shadow_len = [0.0; 2];
            }
            children.push(mesh([1.0; 4], encoding));
            children.push(mesh([0.3, 0.6, 0.2, 0.8], encoding));
            let kept = Arc::new(RetainedActorFrame::new(children.clone()));
            // The fragment twice, once with a shadow, next to other text.
            let screen = |inner: &dyn Fn() -> Actor| {
                let mut actors = live_frame_children("AAB", 5, 1);
                actors.truncate(3);
                actors.push(inner());
                actors.push(Actor::Shadow {
                    len: [2.0, 3.0],
                    color: [0.1, 0.2, 0.3, 0.5],
                    child: Box::new(inner()),
                });
                actors
            };
            let mut kept_cache = TextLayoutCache::new(8);
            let mut kept_scratch = ComposeScratch::default();
            let mut plain_cache = TextLayoutCache::new(8);
            let mut plain_scratch = ComposeScratch::default();
            for _ in 0..4 {
                let mut actual = build_screen_cached_with_scratch_and_texture_context(
                    &screen(&|| RetainedActorFrame::actor(&kept)),
                    [0.0; 4],
                    &metrics,
                    &fonts,
                    0.0,
                    &mut kept_cache,
                    &mut kept_scratch,
                    &texture_ctx,
                );
                let mut expected = build_screen_cached_with_scratch_and_texture_context(
                    &screen(&|| Actor::Frame {
                        align: [0.0, 0.0],
                        offset: [0.0, 0.0],
                        size: [SizeSpec::Fill, SizeSpec::Fill],
                        children: children.clone(),
                        background: None,
                        z: 0,
                    }),
                    [0.0; 4],
                    &metrics,
                    &fonts,
                    0.0,
                    &mut plain_cache,
                    &mut plain_scratch,
                    &texture_ctx,
                );
                // Both draws of the kept fragment share one geometry.
                assert_test_frames_semantic(&expected, &actual);
                assert!(actual.tmesh_instances.len() > 8);
                kept_scratch.recycle_frame(&mut actual);
                plain_scratch.recycle_frame(&mut expected);
            }
            assert_eq!(kept_scratch.retained_frame_stats().hits, 7);
        }
    }

    #[test]
    fn updating_a_shared_live_frame_leaves_the_capture_alone() {
        let mut live = RetainedActorFrame::live();
        RetainedActorFrame::refill_moving(&mut live, |children, moving| {
            children.extend([
                test_sprite(SpriteSource::Solid),
                test_sprite(SpriteSource::Solid),
            ]);
            moving.push(1);
        });
        let captured = Arc::clone(&live);
        RetainedActorFrame::update_moving(&mut live, |position, actor| {
            assert_eq!(position, 0);
            let Actor::Sprite { offset, .. } = actor else {
                unreachable!("test sprite actor remains a sprite");
            };
            *offset = [30.0, 40.0];
        });

        let offsets = |frame: &RetainedActorFrame| {
            [0, 1].map(|index| {
                let Actor::Sprite { offset, .. } = frame.children()[index] else {
                    unreachable!("test sprite actor remains a sprite");
                };
                offset
            })
        };
        assert_eq!(offsets(&live)[0], offsets(&captured)[0]);
        assert_eq!(offsets(&live)[1], [30.0, 40.0]);
        assert_ne!(offsets(&captured)[1], [30.0, 40.0]);
        // Moving a child does not make the kept output stale.
        assert_eq!(live.revision(), captured.revision());
    }

    #[test]
    fn a_full_cache_makes_room_for_a_fragment_that_stays() {
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let fonts = font::FontMap::default();
        let limit = super::MAX_RETAINED_FRAME_ENTRIES;
        let fragments: Vec<_> = (0..limit + 2)
            .map(|_| {
                RetainedActorFrame::actor(&Arc::new(RetainedActorFrame::new(vec![test_sprite(
                    SpriteSource::Solid,
                )])))
            })
            .collect();
        let mut text_cache = TextLayoutCache::new(1);
        let mut scratch = ComposeScratch::default();
        let mut hits = |fragments: &[Actor]| {
            let before = scratch.retained_frame_stats().hits;
            let mut frame = build_screen_cached_with_scratch_and_texture_context(
                fragments,
                [0.0; 4],
                &metrics,
                &fonts,
                0.0,
                &mut text_cache,
                &mut scratch,
                &TestTextureContext::default(),
            );
            assert_eq!(frame.sprite_instances.len(), fragments.len());
            scratch.recycle_frame(&mut frame);
            let stats = scratch.retained_frame_stats();
            assert!(stats.entries as usize <= limit);
            stats.hits - before
        };
        let (old, new) = fragments.split_at(limit);
        assert_eq!(hits(old), 0);
        assert_eq!(hits(old), limit as u32);
        // Everything kept was drawn on the last pass, so nothing gives way.
        for _ in 0..3 {
            assert_eq!(hits(&fragments), limit as u32);
        }
        // Without the old ones, both get an entry on the second pass and hit
        // from the third on.
        assert_eq!(hits(new), 0);
        assert_eq!(hits(new), 0);
        assert_eq!(hits(new), 2);
        assert_eq!(hits(new), 2);
        // Only two of the old fragments had to go.
        assert_eq!(hits(old), limit as u32 - 2);
    }

    #[test]
    fn static_retained_frames_outlive_texture_generations() {
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let fonts = font::FontMap::default();
        let actors = [RetainedActorFrame::actor(&Arc::new(
            RetainedActorFrame::new(vec![test_sprite(SpriteSource::Solid)]),
        ))];
        let mut text_cache = TextLayoutCache::new(1);
        let mut scratch = ComposeScratch::default();
        for generation in 1..=3 {
            let mut frame = build_screen_cached_with_scratch_and_texture_context(
                &actors,
                [0.0; 4],
                &metrics,
                &fonts,
                0.0,
                &mut text_cache,
                &mut scratch,
                &TestTextureContext {
                    generation,
                    ..TestTextureContext::default()
                },
            );
            scratch.recycle_frame(&mut frame);
        }
        let stats = scratch.retained_frame_stats();
        assert_eq!((stats.hits, stats.misses, stats.entries), (2, 1, 1));
    }

    #[test]
    fn refilling_a_shared_live_frame_leaves_the_capture_alone() {
        let sprite = || test_sprite(SpriteSource::Solid);
        let mut live = RetainedActorFrame::live();
        RetainedActorFrame::refill(&mut live, |children| children.push(sprite()));
        let captured = Arc::clone(&live);
        RetainedActorFrame::refill(&mut live, |children| {
            assert!(children.is_empty());
            children.extend([sprite(), sprite()]);
        });

        assert_eq!(captured.children().len(), 1);
        assert_eq!(live.children().len(), 2);
        assert_eq!(live.id(), captured.id());
        assert!(live.revision() > captured.revision());
    }

    #[test]
    fn whole_f32_converts_like_a_cast() {
        let edges = [0, 1, -1, 16_777_217, -16_777_219, i32::MIN, i32::MAX];
        for value in edges
            .into_iter()
            .chain((i32::MIN..=i32::MAX).step_by(65_537))
        {
            assert_eq!(super::whole_f32(value).to_bits(), (value as f32).to_bits());
        }
    }

    #[test]
    fn mesh_and_shared_frame_tints_modulate_shared_vertices() {
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let mesh = Actor::Mesh {
            vertex_color_encoding: Default::default(),
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            size: [SizeSpec::Px(1.0), SizeSpec::Px(1.0)],
            tint: [0.5, 0.5, 0.5, 0.5],
            vertices: Arc::from(vec![MeshVertex {
                pos: [0.0, 0.0],
                color: [0.8, 0.6, 0.4, 0.5],
            }]),
            visible: true,
            blend: BlendMode::Alpha,
            z: 0,
        };
        let actors = [Actor::SharedFrame {
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            size: [SizeSpec::Fill, SizeSpec::Fill],
            children: Arc::from(vec![mesh]),
            background: None,
            z: 0,
            tint: [0.5, 0.25, 0.1, 0.5],
            blend: None,
        }];
        let fonts = font::FontMap::default();
        let render = build_screen(&actors, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);

        let run = mesh_run(&render, 0);
        assert_eq!(run.vertex_count, 1);
        assert_eq!(
            render.mesh_vertices[run.vertex_start as usize].color,
            [0.2, 0.075, 0.020_000_001, 0.125]
        );
    }

    #[test]
    fn model_depth_resets() {
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        for alpha in [0.0, 1.0] {
            let mesh = Actor::TexturedMesh {
                vertex_color_encoding: Default::default(),
                environment: None,
                align: [0.0; 2],
                offset: [0.0; 2],
                world_z: 0.0,
                size: [SizeSpec::Px(0.0); 2],
                local_transform: Matrix4::IDENTITY,
                texture: "depth-fixture".into(),
                tint: [1.0, 1.0, 1.0, alpha],
                glow: [1.0; 4],
                vertices: Arc::from([TexturedMeshVertex::default(); 3]),
                geom_cache_key: 0,
                uv_scale: [1.0; 2],
                uv_offset: [0.0; 2],
                uv_tex_shift: [0.0; 2],
                depth_test: true,
                depth_write: true,
                depth_test_on_fail: false,
                clear_depth: true,
                clear_depth_after: true,
                cull_mode: deadlib_render_core::CullMode::Back,
                visible: true,
                blend: BlendMode::Alpha,
                z: 0,
            };
            let mut first = mesh.clone();
            if let Actor::TexturedMesh {
                clear_depth_after, ..
            } = &mut first
            {
                *clear_depth_after = false;
            }
            let mut middle = mesh.clone();
            if let Actor::TexturedMesh { clear_depth, .. } = &mut middle {
                *clear_depth = false;
            }
            let render = build_screen(
                &[first, middle, mesh],
                [0.0; 4],
                &metrics,
                &font::FontMap::default(),
                0.0,
            );
            let passes = if alpha > 0.0 { 2 } else { 1 };
            assert_eq!(render.ops.len(), 2, "glow must not reset its diffuse depth");
            for (i, op) in render.ops.iter().enumerate() {
                let DrawOp::TexturedMesh(run) = op else {
                    panic!("model run")
                };
                assert!(run.depth_test);
                // The pass starts with cleared depth; only the second model resets it.
                assert_eq!(run.clear_depth, i > 0);
                assert_eq!(run.instance_count, if i == 0 { 2 * passes } else { passes });
            }
        }
    }

    #[test]
    fn mesh_batches_preserve_sampler_changes() {
        use deadlib_render_core::{MeshSampler, SamplerFilter, SamplerWrap};
        let nearest = Some(MeshSampler::Override {
            filter: SamplerFilter::Nearest,
            wrap: SamplerWrap::Repeat,
        });
        let linear = Some(MeshSampler::Override {
            filter: SamplerFilter::Linear,
            wrap: SamplerWrap::Repeat,
        });
        let clamp = Some(MeshSampler::Override {
            filter: SamplerFilter::Linear,
            wrap: SamplerWrap::Clamp,
        });
        let vertices: Arc<[TexturedMeshVertex]> = Arc::from([TexturedMeshVertex::default(); 3]);
        let mut builder = FrameBuilder::default();
        for (order, sampler) in [nearest, nearest, linear, clamp, linear, None]
            .into_iter()
            .enumerate()
        {
            builder.push_textured_mesh(
                1,
                order as u32,
                0,
                BlendMode::Alpha,
                0,
                super::TexturedMeshPayload {
                    instance: TexturedMeshInstanceRaw::new(
                        Matrix4::IDENTITY,
                        [1.0; 4],
                        [1.0; 2],
                        [0.0; 2],
                        [0.0; 2],
                        false,
                    ),
                    vertices: super::PayloadVertices::Shared(Arc::clone(&vertices)),
                    geom_cache_key: 7,
                    depth_test: false,
                    depth_write: false,
                    depth_test_on_fail: false,
                    clear_depth: false,
                    clear_depth_after: false,
                    sampler,
                },
            );
        }
        let frame = finish_test_builder(builder, Vec::new());
        let actual = frame
            .ops
            .iter()
            .map(|op| {
                let DrawOp::TexturedMesh(run) = op else {
                    panic!("textured mesh run")
                };
                (run.sampler, run.instance_count)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            actual,
            [
                (nearest, 2),
                (linear, 1),
                (clamp, 1),
                (linear, 1),
                (None, 1)
            ]
        );
    }

    #[test]
    fn depth_resets_follow_depth_writes() {
        use deadlib_render_core::TexturedMeshVertices::{Shared, Transient};
        let mut seed = 0x9e37_79b9_u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let shared: Arc<[TexturedMeshVertex]> = Arc::from([TexturedMeshVertex::default(); 3]);
        for case in 0..2048 {
            let mut builder = FrameBuilder::default();
            let mut sprites = Vec::new();
            // Producers request resets before and after items. Each depth-tested
            // item must see exactly the writes since the last requested reset.
            let mut expected = Vec::new();
            let (mut written, mut reset) = (Vec::new(), false);
            for id in 0..next() % 24 {
                let kind = next() % 6;
                let depth_test = next() % 3 != 0;
                let depth_write = depth_test;
                let depth_test_on_fail = false;
                let clear_depth = next() % 4 == 0;
                let clear_depth_after = next() % 4 == 0;
                let instanced = next() % 2 == 0;
                let (texture_handle, object_type) = if kind == 0 {
                    sprites.push(SpriteInstanceRaw {
                        center: [0.0, 0.0, 0.0, 1.0],
                        size: [1.0; 2],
                        rot_sin_cos: [0.0, 1.0],
                        tint: [1.0; 4],
                        uv_scale: [1.0; 2],
                        uv_offset: [0.0; 2],
                        local_offset: [0.0; 2],
                        local_offset_rot_sin_cos: [0.0, 1.0],
                        edge_fade: [0.0; 4],
                        texture_mask: 0.0,
                    });
                    (1, EditablePayload::Sprite(sprites.len() as u32 - 1))
                } else {
                    // Kind 1 is skipped (empty or untextured); its requests remain.
                    let empty = kind == 1 && next() % 2 == 0;
                    let vertices = if empty {
                        Transient(Vec::new())
                    } else if instanced {
                        Shared(Arc::clone(&shared))
                    } else {
                        Transient(vec![TexturedMeshVertex::default(); 3])
                    };
                    let texture_handle = if kind == 1 && !empty {
                        INVALID_TEXTURE_HANDLE
                    } else {
                        1
                    };
                    let payload = EditablePayload::TexturedMesh {
                        instance: TexturedMeshInstanceRaw::new(
                            Matrix4::from_translation(Vector3::new(id as f32, 0.0, 0.0)),
                            [1.0; 4],
                            [1.0; 2],
                            [0.0; 2],
                            [0.0; 2],
                            false,
                        ),
                        vertices,
                        // Cache keys identify their vertices, so only shared meshes use one.
                        geom_cache_key: if instanced && !empty {
                            7
                        } else {
                            INVALID_TMESH_CACHE_KEY
                        },
                        depth_test,
                        depth_write,
                        depth_test_on_fail,
                        clear_depth,
                        clear_depth_after,
                        sampler: None,
                    };
                    (texture_handle, payload)
                };
                builder.push(EditableDraw {
                    texture_handle,
                    order: id,
                    z: 0,
                    blend: BlendMode::Alpha,
                    camera: 0,
                    object_type,
                });
                if kind == 0 {
                    continue;
                }
                reset |= clear_depth;
                if kind > 1 && depth_test {
                    if std::mem::take(&mut reset) {
                        written.clear();
                    }
                    expected.push((id, written.clone()));
                    written.push(id);
                }
                reset |= clear_depth_after;
            }
            let frame = finish_test_builder(builder, sprites);
            let mut actual = Vec::new();
            let mut written = Vec::new();
            for op in &frame.ops {
                let DrawOp::TexturedMesh(run) = op else {
                    continue;
                };
                if run.clear_depth {
                    assert!(run.depth_test, "case {case}: reset without depth test");
                    assert!(!written.is_empty(), "case {case}: redundant reset");
                    written.clear();
                }
                if !run.depth_test {
                    continue;
                }
                let start = run.instance_start as usize;
                for instance in &frame.tmesh_instances[start..start + run.instance_count as usize] {
                    let id = instance.model_col3[0] as u32;
                    actual.push((id, written.clone()));
                    written.push(id);
                }
            }
            assert_eq!(actual, expected, "case {case}");
        }
    }

    #[test]
    fn reusable_textured_mesh_preserves_shared_vec_storage() {
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let vertices = Arc::new(vec![TexturedMeshVertex::default(); 6]);
        let actor = Actor::ReusableTexturedMesh {
            vertex_color_encoding: Default::default(),
            environment: None,
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            world_z: 0.0,
            size: [SizeSpec::Px(0.0), SizeSpec::Px(0.0)],
            local_transform: Matrix4::IDENTITY,
            texture: "reusable".into(),
            tint: [1.0; 4],
            glow: [1.0, 1.0, 1.0, 0.0],
            vertices: Arc::clone(&vertices),
            geom_cache_key: deadlib_render_core::INVALID_TMESH_CACHE_KEY,
            uv_scale: [1.0; 2],
            uv_offset: [0.0; 2],
            uv_tex_shift: [0.0; 2],
            depth_test: true,
            depth_write: true,
            depth_test_on_fail: false,
            clear_depth: false,
            clear_depth_after: false,
            cull_mode: deadlib_render_core::CullMode::Back,
            visible: true,
            blend: BlendMode::Alpha,
            z: 0,
        };
        let render = build_screen(
            &[actor],
            [0.0, 0.0, 0.0, 1.0],
            &metrics,
            &font::FontMap::default(),
            0.0,
        );

        let (_, instance, geometry) = tmesh_draw(&render, 0);
        assert_eq!(instance.cull_mode, 1.0);
        let deadlib_render_core::TexturedMeshVertices::Reusable(render_vertices) =
            &geometry.vertices
        else {
            panic!("reusable actor should preserve reusable renderer storage");
        };
        assert!(Arc::ptr_eq(render_vertices, &vertices));
    }

    #[test]
    fn flat_reusable_textured_mesh_preserves_shared_vec_storage() {
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let vertices = Arc::new(vec![TexturedMeshVertex::default(); 6]);
        let draws = [FlatDraw::TexturedMesh(FlatTexturedMesh {
            vertex_color_encoding: Default::default(),
            environment: None,
            offset: [0.0, 0.0],
            world_z: 0.0,
            local_transform: Matrix4::IDENTITY,
            direct_affine_placement: true,
            texture: "flat-reusable".into(),
            tint: [1.0; 4],
            glow: [1.0, 1.0, 1.0, 0.0],
            vertices: FlatMeshVertices::Reusable(Arc::clone(&vertices)),
            geom_cache_key: deadlib_render_core::INVALID_TMESH_CACHE_KEY,
            uv_scale: [1.0; 2],
            uv_offset: [0.0; 2],
            uv_tex_shift: [0.0; 2],
            depth_test: true,
            depth_write: true,
            depth_test_on_fail: false,
            clear_depth: false,
            clear_depth_after: false,
            cull_mode: deadlib_render_core::CullMode::Back,
            blend: BlendMode::Alpha,
            z: 0,
        })];
        let resources = ActorResourceArena::new(0);
        let mut text = TextLayoutCache::default();
        let mut scratch = ComposeScratch::default();
        let render =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[ActorSegment::new(&[]).with_flat_draws(&draws, None)],
                [0.0, 0.0, 0.0, 1.0],
                &metrics,
                &font::FontMap::default(),
                0.0,
                &mut text,
                &mut scratch,
                &TestDrawTextureContext,
                &resources,
            );

        let (_, instance, geometry) = tmesh_draw(&render, 0);
        assert_eq!(instance.cull_mode, 1.0);
        let deadlib_render_core::TexturedMeshVertices::Reusable(render_vertices) =
            &geometry.vertices
        else {
            panic!("flat draw should preserve reusable renderer storage");
        };
        assert!(Arc::ptr_eq(render_vertices, &vertices));
    }

    #[test]
    fn translated_segments_move_actor_and_flat_draws() {
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let source = SpriteSource::static_texture("translated-sprite");
        let mut child = test_sprite(source.clone());
        let Actor::Sprite { z, .. } = &mut child else {
            unreachable!()
        };
        *z = 17;
        let actors = [child.clone()];
        let wrapped = [Actor::Frame {
            align: [0.0; 2],
            offset: [10.0, -3.0],
            size: [SizeSpec::Fill; 2],
            children: vec![child.clone(), child],
            background: None,
            z: 0,
        }];
        let draws = [FlatDraw::Sprite(FlatSprite {
            vertex_color_encoding: Default::default(),
            center: [12.0, 24.0],
            world_z: 0.0,
            size: [16.0, 32.0],
            source,
            tint: [0.8, 0.6, 0.4, 1.0],
            glow: [0.0; 4],
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            flip_x: false,
            flip_y: false,
            fade: [0.0; 4],
            blend: BlendMode::Alpha,
            rot_x_deg: 0.0,
            rot_y_deg: 0.0,
            rot_z_deg: 0.0,
            z: 17,
        })];
        let resources = ActorResourceArena::new(0);
        let compose = |segment| {
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[segment],
                [0.0; 4],
                &metrics,
                &font::FontMap::default(),
                0.0,
                &mut TextLayoutCache::default(),
                &mut ComposeScratch::default(),
                &TestDrawTextureContext,
                &resources,
            )
        };
        let expected = compose(ActorSegment::new(&wrapped));
        let actual = compose(
            ActorSegment::new(&actors)
                .with_flat_draws(&draws, None)
                .with_offset([10.0, -3.0]),
        );
        assert_eq!(actual.ops, expected.ops);
        assert_eq!(actual.sprite_instances, expected.sprite_instances);
        assert_eq!(actual.cameras, expected.cameras);
        for segment in [
            ActorSegment::folded(&actors, 0, ActorXFold::new(100.0, 0.75))
                .with_flat_draws(&draws, None),
            ActorSegment::flat_proxy(&draws, [5.0, 7.0], 17, &[1.0; 4], BlendMode::Alpha),
        ] {
            let mut expected = compose(segment);
            for instance in &mut expected.sprite_instances {
                instance.center[0] += 10.0;
                instance.center[1] += 3.0;
            }
            let actual = compose(segment.with_offset([4.0, -1.0]).with_offset([6.0, -2.0]));
            assert_eq!(actual.ops, expected.ops);
            assert_eq!(actual.sprite_instances, expected.sprite_instances);
        }
    }

    #[test]
    fn flat_proxy_matches_normalized_shared_frame_sprite() {
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let source = SpriteSource::static_texture("proxy-sprite");
        let mut child = test_sprite(source.clone());
        let Actor::Sprite { z, .. } = &mut child else {
            unreachable!();
        };
        *z = 0;
        let actor = [Actor::SharedFrame {
            align: [0.0, 0.0],
            offset: [10.0, -3.0],
            size: [SizeSpec::Fill, SizeSpec::Fill],
            children: Arc::from([child]),
            background: None,
            z: 42,
            tint: [0.5, 0.75, 0.25, 0.8],
            blend: Some(BlendMode::Add),
        }];
        let draws = [FlatDraw::Sprite(FlatSprite {
            vertex_color_encoding: Default::default(),
            center: [12.0, 24.0],
            world_z: 0.0,
            size: [16.0, 32.0],
            source,
            tint: [0.8, 0.6, 0.4, 1.0],
            glow: [0.0; 4],
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            flip_x: false,
            flip_y: false,
            fade: [0.0; 4],
            blend: BlendMode::Alpha,
            rot_x_deg: 0.0,
            rot_y_deg: 0.0,
            rot_z_deg: 0.0,
            z: 17,
        })];
        let resources = ActorResourceArena::new(0);
        let mut actor_text = TextLayoutCache::default();
        let mut actor_scratch = ComposeScratch::default();
        let actor_render =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[ActorSegment::new(&actor)],
                [0.0; 4],
                &metrics,
                &font::FontMap::default(),
                0.0,
                &mut actor_text,
                &mut actor_scratch,
                &TestDrawTextureContext,
                &resources,
            );
        let mut direct_text = TextLayoutCache::default();
        let mut direct_scratch = ComposeScratch::default();
        let direct_render =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[ActorSegment::flat_proxy(
                    &draws,
                    [10.0, -3.0],
                    42,
                    &[0.5, 0.75, 0.25, 0.8],
                    BlendMode::Add,
                )],
                [0.0; 4],
                &metrics,
                &font::FontMap::default(),
                0.0,
                &mut direct_text,
                &mut direct_scratch,
                &TestDrawTextureContext,
                &resources,
            );

        assert_eq!(direct_render.ops, actor_render.ops);
        assert_eq!(
            direct_render.sprite_instances,
            actor_render.sprite_instances
        );
        assert_eq!(direct_render.cameras, actor_render.cameras);
    }

    #[test]
    fn flat_proxy_preserves_enclosing_and_source_camera_order() {
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let enclosing = Matrix4::from_rotation_z(0.2);
        let source_camera = Matrix4::from_translation(deadlib_math::Vec3::new(0.125, -0.25, 0.0));
        let source = SpriteSource::static_texture("nested-proxy-sprite");
        let mut child = test_sprite(source.clone());
        let Actor::Sprite { z, .. } = &mut child else {
            unreachable!();
        };
        *z = 0;
        let actor = [Actor::SharedFrame {
            align: [0.0, 0.0],
            offset: [10.0, -3.0],
            size: [SizeSpec::Fill, SizeSpec::Fill],
            children: Arc::from([
                Actor::CameraPush {
                    view_proj: enclosing,
                },
                Actor::CameraPush {
                    view_proj: source_camera,
                },
                child,
                Actor::CameraPop,
                Actor::CameraPop,
            ]),
            background: None,
            z: 42,
            tint: [0.5, 0.75, 0.25, 0.8],
            blend: Some(BlendMode::Add),
        }];
        let draws = [FlatDraw::Sprite(FlatSprite {
            vertex_color_encoding: Default::default(),
            center: [12.0, 24.0],
            world_z: 0.0,
            size: [16.0, 32.0],
            source,
            tint: [0.8, 0.6, 0.4, 1.0],
            glow: [0.0; 4],
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            flip_x: false,
            flip_y: false,
            fade: [0.0; 4],
            blend: BlendMode::Alpha,
            rot_x_deg: 0.0,
            rot_y_deg: 0.0,
            rot_z_deg: 0.0,
            z: 17,
        })];
        let resources = ActorResourceArena::new(0);
        let compose = |segment| {
            let mut text = TextLayoutCache::default();
            let mut scratch = ComposeScratch::default();
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[segment],
                [0.0; 4],
                &metrics,
                &font::FontMap::default(),
                0.0,
                &mut text,
                &mut scratch,
                &TestDrawTextureContext,
                &resources,
            )
        };
        let actor_render = compose(ActorSegment::new(&actor));
        let direct_render = compose(ActorSegment::flat_proxy_with_cameras(
            &draws,
            [10.0, -3.0],
            42,
            &[0.5, 0.75, 0.25, 0.8],
            BlendMode::Add,
            Some(&enclosing),
            Some(&source_camera),
        ));

        assert_eq!(direct_render.ops, actor_render.ops);
        assert_eq!(
            direct_render.sprite_instances,
            actor_render.sprite_instances
        );
        assert_eq!(direct_render.cameras, actor_render.cameras);
    }

    #[test]
    fn flat_proxy_pair_shares_enclosing_camera_across_source_runs() {
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let enclosing = Matrix4::from_rotation_z(0.2);
        let hud_camera = Matrix4::from_translation(deadlib_math::Vec3::new(0.125, -0.25, 0.0));
        let field_camera = Matrix4::from_rotation_x(0.15);
        let source = SpriteSource::static_texture("paired-proxy-sprite");
        let hud_actor = test_sprite(source.clone());
        let mut field_actor = test_sprite(source.clone());
        let Actor::Sprite { offset, z, .. } = &mut field_actor else {
            unreachable!();
        };
        *offset = [20.0, 4.0];
        *z = 9;
        let proxy = Actor::SharedFrame {
            align: [0.0, 0.0],
            offset: [10.0, -3.0],
            size: [SizeSpec::Fill, SizeSpec::Fill],
            children: Arc::from([
                Actor::CameraPush {
                    view_proj: hud_camera,
                },
                hud_actor,
                Actor::CameraPop,
                Actor::CameraPush {
                    view_proj: field_camera,
                },
                field_actor,
                Actor::CameraPop,
            ]),
            background: None,
            z: 0,
            tint: [1.0; 4],
            blend: None,
        };
        let actor = [Actor::SharedFrame {
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            size: [SizeSpec::Fill, SizeSpec::Fill],
            children: Arc::from([
                Actor::CameraPush {
                    view_proj: enclosing,
                },
                proxy,
                Actor::CameraPop,
            ]),
            background: None,
            z: 42,
            tint: [0.5, 0.75, 0.25, 0.8],
            blend: Some(BlendMode::Add),
        }];
        let draw = |center, z| {
            FlatDraw::Sprite(FlatSprite {
                vertex_color_encoding: Default::default(),
                center,
                world_z: 0.0,
                size: [16.0, 32.0],
                source: source.clone(),
                tint: [0.8, 0.6, 0.4, 1.0],
                glow: [0.0; 4],
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                flip_x: false,
                flip_y: false,
                fade: [0.0; 4],
                blend: BlendMode::Alpha,
                rot_x_deg: 0.0,
                rot_y_deg: 0.0,
                rot_z_deg: 0.0,
                z,
            })
        };
        let hud_draws = [draw([12.0, 24.0], 2)];
        let field_draws = [draw([28.0, 20.0], 9)];
        let resources = ActorResourceArena::new(0);
        let compose = |segment| {
            let mut text = TextLayoutCache::default();
            let mut scratch = ComposeScratch::default();
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[segment],
                [0.0; 4],
                &metrics,
                &font::FontMap::default(),
                0.0,
                &mut text,
                &mut scratch,
                &TestDrawTextureContext,
                &resources,
            )
        };
        let actor_render = compose(ActorSegment::new(&actor));
        let direct_render = compose(ActorSegment::flat_proxy_pair(
            &hud_draws,
            &field_draws,
            [10.0, -3.0],
            42,
            &[0.5, 0.75, 0.25, 0.8],
            BlendMode::Add,
            Some(&enclosing),
            [Some(&hud_camera), Some(&field_camera)],
        ));

        assert_eq!(direct_render.ops, actor_render.ops);
        assert_eq!(
            direct_render.sprite_instances,
            actor_render.sprite_instances
        );
        assert_eq!(direct_render.cameras, actor_render.cameras);
    }

    #[test]
    fn flat_proxy_camera_stably_normalizes_local_z_without_source_mutation() {
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let camera = Matrix4::from_translation(deadlib_math::Vec3::new(0.125, -0.25, 0.0));
        let specs = [(0.0, 200), (1.0, 95), (2.0, 196), (3.0, 195), (4.0, 196)];
        let draws = specs.map(|(x, z)| {
            FlatDraw::Sprite(FlatSprite {
                vertex_color_encoding: Default::default(),
                center: [x + 8.0, 24.0],
                world_z: 0.0,
                size: [16.0, 32.0],
                source: SpriteSource::static_texture("proxy-z-sprite"),
                tint: [0.8, 0.6, 0.4, 1.0],
                glow: [0.0; 4],
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                flip_x: false,
                flip_y: false,
                fade: [0.0; 4],
                blend: BlendMode::Alpha,
                rot_x_deg: 0.0,
                rot_y_deg: 0.0,
                rot_z_deg: 0.0,
                z,
            })
        });
        let mut children = Vec::with_capacity(7);
        children.push(Actor::CameraPush { view_proj: camera });
        for index in [1, 3, 2, 4, 0] {
            let mut actor = test_sprite(SpriteSource::static_texture("proxy-z-sprite"));
            let Actor::Sprite { offset, z, .. } = &mut actor else {
                unreachable!();
            };
            *offset = [specs[index].0, 8.0];
            *z = 0;
            children.push(actor);
        }
        children.push(Actor::CameraPop);
        let actor = [Actor::SharedFrame {
            align: [0.0, 0.0],
            offset: [10.0, -3.0],
            size: [SizeSpec::Fill, SizeSpec::Fill],
            children: Arc::from(children),
            background: None,
            z: 42,
            tint: [0.5, 0.75, 0.25, 0.8],
            blend: Some(BlendMode::Add),
        }];
        let resources = ActorResourceArena::new(0);
        let mut actor_text = TextLayoutCache::default();
        let mut actor_scratch = ComposeScratch::default();
        let actor_render =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[ActorSegment::new(&actor)],
                [0.0; 4],
                &metrics,
                &font::FontMap::default(),
                0.0,
                &mut actor_text,
                &mut actor_scratch,
                &TestDrawTextureContext,
                &resources,
            );
        let mut direct_text = TextLayoutCache::default();
        let mut direct_scratch = ComposeScratch::default();
        let direct_render =
            build_screen_segments_cached_with_scratch_and_texture_context_and_actor_resources(
                &[ActorSegment::flat_proxy_with_camera(
                    &draws,
                    [10.0, -3.0],
                    42,
                    &[0.5, 0.75, 0.25, 0.8],
                    BlendMode::Add,
                    Some(&camera),
                )],
                [0.0; 4],
                &metrics,
                &font::FontMap::default(),
                0.0,
                &mut direct_text,
                &mut direct_scratch,
                &TestDrawTextureContext,
                &resources,
            );

        assert_eq!(
            draws.map(|draw| match draw {
                FlatDraw::Sprite(sprite) => sprite.z,
                _ => unreachable!(),
            }),
            [200, 95, 196, 195, 196]
        );
        assert_eq!(
            sprite_painter_stream(&direct_render),
            sprite_painter_stream(&actor_render)
        );
        assert_eq!(direct_render.cameras, actor_render.cameras);
    }

    #[test]
    fn flat_proxy_preserves_reserved_orders_and_shadow_order() {
        let fonts = font::FontMap::from_iter([("numeric", test_numeric_font())]);
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let mesh = FlatTexturedMesh {
            vertex_color_encoding: Default::default(),
            environment: None,
            offset: [0.0; 2],
            world_z: 0.0,
            local_transform: Matrix4::IDENTITY,
            direct_affine_placement: true,
            texture: "proxy-mesh".into(),
            tint: [0.0; 4],
            glow: [0.0; 4],
            vertices: FlatMeshVertices::Shared(Arc::from([TexturedMeshVertex::default(); 3])),
            geom_cache_key: INVALID_TMESH_CACHE_KEY,
            uv_scale: [1.0; 2],
            uv_offset: [0.0; 2],
            uv_tex_shift: [0.0; 2],
            depth_test: false,
            depth_write: false,
            depth_test_on_fail: false,
            clear_depth: false,
            clear_depth_after: false,
            cull_mode: deadlib_render_core::CullMode::None,
            blend: BlendMode::Alpha,
            z: 10,
        };
        let mut draws = [
            // Reserves an order without emitting a draw.
            FlatDraw::TexturedMesh(mesh.clone()),
            FlatDraw::TexturedMesh(FlatTexturedMesh {
                glow: [1.0; 4],
                ..mesh
            }),
            FlatDraw::PreparedU32(FlatPreparedU32 {
                align: [0.0; 2],
                offset: [0.0; 2],
                color: [1.0; 4],
                font: "numeric",
                text: InlineU32Text::new(123),
                slot: 0,
                align_text: TextAlign::Left,
                z: -10,
                scale: [1.0; 2],
                blend: BlendMode::Alpha,
                shadow_len: [2.0; 2],
                shadow_color: [0.5; 4],
            }),
        ];
        let compose = |segment: ActorSegment<'_>, mut order| {
            let mut builder = FrameBuilder::default();
            let mut sprites = Vec::new();
            super::build_flat_draws(
                &mut super::ComposePass {
                    m: &metrics,
                    fonts: &fonts,
                    scratch: &mut ComposeScratch::default(),
                    cameras: &mut Vec::new(),
                    masks: &mut Vec::new(),
                    order_counter: &mut order,
                    out: &mut builder,
                    sprite_instances: &mut sprites,
                    text_cache: &mut TextLayoutCache::default(),
                    texture_cache: &mut TextureLookupCache::default(),
                    texture_ctx: &TestDrawTextureContext,
                    actor_textures: None,
                    actor_meshes: None,
                    total_elapsed: 0.0,
                    last_font: None,
                },
                &segment,
                super::SmRect {
                    x: 0.0,
                    y: 0.0,
                    w: 100.0,
                    h: 100.0,
                },
                &mut super::ActorSequenceState::new(0),
            );
            (builder.items, order)
        };
        // Cover empty output, reserved gaps before the first draw, text-first
        // runs with stroke reservations, and saturation of the order counter.
        for _ in 0..draws.len() {
            for len in 0..=draws.len() {
                for start_order in [0, 37, u32::MAX - 2, u32::MAX] {
                    let draws = &draws[..len];
                    let (mut expected, next_order) = compose(
                        ActorSegment::new(&[]).with_flat_draws(draws, None),
                        start_order,
                    );
                    let first_order = expected
                        .iter()
                        .map(|item| item.order)
                        .min()
                        .unwrap_or(next_order);
                    expected.sort_unstable_by_key(|item| item.sort_key());
                    for (index, item) in expected.iter_mut().enumerate() {
                        item.z = 42;
                        item.order = first_order.saturating_add(index as u32);
                    }
                    let (actual, actual_next_order) = compose(
                        ActorSegment::flat_proxy(draws, [0.0; 2], 42, &[1.0; 4], BlendMode::Alpha),
                        start_order,
                    );
                    assert_eq!(actual, expected);
                    assert_eq!(actual_next_order, next_order);
                }
            }
            draws.rotate_left(1);
        }
    }

    #[test]
    fn shared_frame_tint_modulates_textured_mesh() {
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let mesh = Actor::TexturedMesh {
            vertex_color_encoding: Default::default(),
            environment: None,
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            world_z: 0.0,
            size: [SizeSpec::Px(1.0), SizeSpec::Px(1.0)],
            local_transform: Matrix4::IDENTITY,
            texture: "mesh".into(),
            tint: [0.8, 0.6, 0.4, 0.5],
            glow: [0.5, 0.25, 1.0, 0.4],
            vertices: Arc::from(vec![TexturedMeshVertex::default(); 3]),
            geom_cache_key: INVALID_TMESH_CACHE_KEY,
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            uv_tex_shift: [0.0, 0.0],
            depth_test: false,
            depth_write: false,
            depth_test_on_fail: false,
            clear_depth: false,
            clear_depth_after: false,
            cull_mode: deadlib_render_core::CullMode::None,
            visible: true,
            blend: BlendMode::Alpha,
            z: 0,
        };
        let actors = [Actor::SharedFrame {
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            size: [SizeSpec::Fill, SizeSpec::Fill],
            children: Arc::from(vec![mesh]),
            background: None,
            z: 0,
            tint: [0.5, 0.25, 0.1, 0.5],
            blend: None,
        }];
        let fonts = font::FontMap::default();
        let render = build_screen(&actors, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);

        assert_eq!(render.ops.len(), 1);
        let (run, base, _) = tmesh_draw(&render, 0);
        assert_eq!(run.instance_count, 2);
        let glow = &render.tmesh_instances[run.instance_start as usize + 1];
        assert_eq!(base.tint, [0.4, 0.15, 0.040_000_003, 0.25]);
        assert_eq!(glow.tint, [0.25, 0.0625, 0.1, 0.2]);
    }

    #[test]
    fn shared_frame_tint_modulates_sprite_glow() {
        let metrics = Metrics {
            left: 0.0,
            right: 100.0,
            top: 100.0,
            bottom: 0.0,
        };
        let sprite = Actor::Sprite {
            vertex_color_encoding: Default::default(),
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            world_z: 0.0,
            size: [SizeSpec::Px(10.0), SizeSpec::Px(10.0)],
            source: SpriteSource::Solid,
            tint: [0.8, 0.6, 0.4, 0.5],
            glow: [0.5, 0.25, 1.0, 0.4],
            skew: [0.0; 2],
            z: 0,
            cell: None,
            grid: None,
            uv_rect: None,
            visible: true,
            flip_x: false,
            flip_y: false,
            cropleft: 0.0,
            cropright: 0.0,
            croptop: 0.0,
            cropbottom: 0.0,
            fadeleft: 0.0,
            faderight: 0.0,
            fadetop: 0.0,
            fadebottom: 0.0,
            blend: BlendMode::Alpha,
            mask_source: false,
            mask_dest: false,
            rot_x_deg: 0.0,
            rot_y_deg: 0.0,
            rot_z_deg: 0.0,
            local_offset: [0.0, 0.0],
            local_offset_rot_sin_cos: [0.0, 1.0],
            texcoordvelocity: None,
            animate: false,
            state_delay: 0.0,
            scale: [1.0, 1.0],
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0, 0.0, 0.0, 0.0],
            effect: EffectState::default(),
        };
        let actors = [Actor::SharedFrame {
            align: [0.0, 0.0],
            offset: [0.0, 0.0],
            size: [SizeSpec::Fill, SizeSpec::Fill],
            children: Arc::from(vec![sprite]),
            background: None,
            z: 0,
            tint: [0.5, 0.25, 0.1, 0.5],
            blend: None,
        }];
        let fonts = font::FontMap::default();
        let render = build_screen(&actors, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);

        assert_eq!(render.ops.len(), 1);
        let run = sprite_run(&render, 0);
        assert_eq!(run.instance_count, 2);
        let index = run.instance_start + 1;
        assert_eq!(
            render.sprite_instances[index as usize].tint,
            [0.25, 0.0625, 0.1, 0.2]
        );
    }

    #[test]
    fn simple_left_aligned_text_batches_into_textured_mesh() {
        let metrics = Metrics {
            left: 0.0,
            right: 200.0,
            top: 100.0,
            bottom: 0.0,
        };
        let actors = [Actor::Text {
            align: [0.0, 0.0],
            offset: [10.0, 20.0],
            local_transform: Matrix4::IDENTITY,
            color: [0.5, 0.75, 1.0, 1.0],
            stroke_color: None,
            glow: [0.0; 4],
            font: "test",
            content: TextContent::static_str("AB"),
            attributes: TextAttributes::default(),
            align_text: TextAlign::Left,
            z: 3,
            scale: [1.0, 1.0],
            fit_width: None,
            fit_height: None,
            line_spacing: None,
            wrap_width_pixels: None,
            max_width: None,
            max_height: None,
            max_w_pre_zoom: false,
            max_h_pre_zoom: false,
            jitter: false,
            distortion: 0.0,
            clip: None,
            glyph_crop: [0.0; 2],
            mask_dest: false,
            blend: BlendMode::Alpha,
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0, 0.0, 0.0, 0.5],
            effect: EffectState::default(),
        }];
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let render = build_screen(&actors, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);

        assert_eq!(render.ops.len(), 1);
        let (_, instance, geometry) = tmesh_draw(&render, 0);
        assert_eq!(instance.tint, [0.5, 0.75, 1.0, 1.0]);
        assert_eq!(geometry.vertices.len(), 12);
        assert_ne!(geometry.cache_key, INVALID_TMESH_CACHE_KEY);
    }

    // BitmapText crop hides whole glyphs, counted across lines, and leaves
    // the remaining glyphs where the full text laid them out.
    #[test]
    fn text_glyph_crop_hides_glyphs_without_moving_the_rest() {
        let metrics = Metrics {
            left: 0.0,
            right: 200.0,
            top: 100.0,
            bottom: 0.0,
        };
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let draw = |glyph_crop: [f32; 2]| {
            let actors = [Actor::Text {
                align: [0.5, 0.5],
                offset: [100.0, 50.0],
                local_transform: Matrix4::IDENTITY,
                color: [1.0; 4],
                stroke_color: None,
                glow: [0.0; 4],
                font: "test",
                content: TextContent::static_str("AB\nBA"),
                attributes: TextAttributes::default(),
                align_text: TextAlign::Center,
                z: 0,
                scale: [1.0, 1.0],
                fit_width: None,
                fit_height: None,
                line_spacing: None,
                wrap_width_pixels: None,
                max_width: None,
                max_height: None,
                max_w_pre_zoom: false,
                max_h_pre_zoom: false,
                jitter: false,
                distortion: 0.0,
                clip: None,
                glyph_crop,
                mask_dest: false,
                blend: BlendMode::Alpha,
                shadow_len: [0.0, 0.0],
                shadow_color: [0.0, 0.0, 0.0, 0.5],
                effect: EffectState::default(),
            }];
            let render = build_screen(&actors, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);
            let positions = |index| {
                let (_, _, geometry) = tmesh_draw(&render, index);
                geometry
                    .vertices
                    .iter()
                    .map(|vertex| vertex.pos)
                    .collect::<Vec<_>>()
            };
            (0..render.ops.len()).flat_map(positions).collect::<Vec<_>>()
        };

        let full = draw([0.0, 0.0]);
        assert_eq!(full.len(), 24, "four glyphs, six vertices each");
        // The right half is the second line: a typewriter reveal shows the
        // first line in place before any of the second.
        assert_eq!(draw([0.0, 0.5]), full[..12]);
        assert_eq!(draw([0.5, 0.0]), full[12..]);
        assert_eq!(draw([0.25, 0.25]), full[6..18]);
        // Fractions round to whole glyphs; a crop that leaves less than half
        // a glyph shows none.
        assert_eq!(draw([0.0, 0.7]), full[..6]);
        assert_eq!(draw([0.0, 0.9]), Vec::<[f32; 3]>::new());
        assert_eq!(draw([0.0, 1.0]), Vec::<[f32; 3]>::new());
        assert_eq!(draw([0.6, 0.6]), Vec::<[f32; 3]>::new());
    }

    #[test]
    fn clipped_left_aligned_batched_text_stays_textured_mesh() {
        let metrics = Metrics {
            left: 0.0,
            right: 200.0,
            top: 100.0,
            bottom: 0.0,
        };
        let actors = [Actor::Text {
            align: [0.0, 0.0],
            offset: [10.0, 20.0],
            local_transform: Matrix4::IDENTITY,
            color: [1.0; 4],
            stroke_color: None,
            glow: [0.0; 4],
            font: "test",
            content: TextContent::static_str("AB"),
            attributes: TextAttributes::default(),
            align_text: TextAlign::Left,
            z: 0,
            scale: [1.0, 1.0],
            fit_width: None,
            fit_height: None,
            line_spacing: None,
            wrap_width_pixels: None,
            max_width: None,
            max_height: None,
            max_w_pre_zoom: false,
            max_h_pre_zoom: false,
            jitter: false,
            distortion: 0.0,
            clip: Some([10.0, 20.0, 4.0, 10.0]),
            glyph_crop: [0.0; 2],
            mask_dest: false,
            blend: BlendMode::Alpha,
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0, 0.0, 0.0, 0.5],
            effect: EffectState::default(),
        }];
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let render = build_screen(&actors, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);

        assert_eq!(render.ops.len(), 1);
        let (_, _, geometry) = tmesh_draw(&render, 0);
        assert!(!geometry.vertices.is_empty());
        assert_eq!(geometry.cache_key, INVALID_TMESH_CACHE_KEY);
    }

    #[test]
    fn fully_inside_clipped_text_keeps_cached_mesh() {
        let metrics = Metrics {
            left: 0.0,
            right: 200.0,
            top: 100.0,
            bottom: 0.0,
        };
        let actors = [Actor::Text {
            align: [0.0, 0.0],
            offset: [10.0, 20.0],
            local_transform: Matrix4::IDENTITY,
            color: [1.0; 4],
            stroke_color: None,
            glow: [0.0; 4],
            font: "test",
            content: TextContent::static_str("AB"),
            attributes: TextAttributes::default(),
            align_text: TextAlign::Left,
            z: 0,
            scale: [1.0, 1.0],
            fit_width: None,
            fit_height: None,
            line_spacing: None,
            wrap_width_pixels: None,
            max_width: None,
            max_height: None,
            max_w_pre_zoom: false,
            max_h_pre_zoom: false,
            jitter: false,
            distortion: 0.0,
            clip: Some([0.0, 0.0, 200.0, 100.0]),
            glyph_crop: [0.0; 2],
            mask_dest: false,
            blend: BlendMode::Alpha,
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0, 0.0, 0.0, 0.5],
            effect: EffectState::default(),
        }];
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let render = build_screen(&actors, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);

        assert_eq!(render.ops.len(), 1);
        assert_ne!(tmesh_draw(&render, 0).2.cache_key, INVALID_TMESH_CACHE_KEY);
    }

    #[test]
    fn centered_text_batches_into_textured_mesh() {
        let metrics = Metrics {
            left: 0.0,
            right: 200.0,
            top: 100.0,
            bottom: 0.0,
        };
        let actors = [Actor::Text {
            align: [0.0, 0.0],
            offset: [10.0, 20.0],
            local_transform: Matrix4::IDENTITY,
            color: [1.0; 4],
            stroke_color: None,
            glow: [0.0; 4],
            font: "test",
            content: TextContent::static_str("AB"),
            attributes: TextAttributes::default(),
            align_text: TextAlign::Center,
            z: 0,
            scale: [1.0, 1.0],
            fit_width: None,
            fit_height: None,
            line_spacing: None,
            wrap_width_pixels: None,
            max_width: None,
            max_height: None,
            max_w_pre_zoom: false,
            max_h_pre_zoom: false,
            jitter: false,
            distortion: 0.0,
            clip: None,
            glyph_crop: [0.0; 2],
            mask_dest: false,
            blend: BlendMode::Alpha,
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0, 0.0, 0.0, 0.5],
            effect: EffectState::default(),
        }];
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let render = build_screen(&actors, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);

        assert_eq!(render.ops.len(), 1);
        let (_, _, geometry) = tmesh_draw(&render, 0);
        assert_eq!(geometry.vertices.len(), 12);
        assert_ne!(geometry.cache_key, INVALID_TMESH_CACHE_KEY);
    }

    #[test]
    fn attributed_text_batches_into_transient_textured_mesh() {
        let metrics = Metrics {
            left: 0.0,
            right: 200.0,
            top: 100.0,
            bottom: 0.0,
        };
        let actors = [Actor::Text {
            align: [0.0, 0.0],
            offset: [10.0, 20.0],
            local_transform: Matrix4::IDENTITY,
            color: [1.0; 4],
            stroke_color: None,
            glow: [0.0; 4],
            font: "test",
            content: TextContent::static_str("AB"),
            attributes: vec![TextAttribute {
                start: 1,
                length: 1,
                color: [0.0, 1.0, 0.0, 1.0],
                vertex_colors: None,
                glow: None,
            }]
            .into(),
            align_text: TextAlign::Left,
            z: 0,
            scale: [1.0, 1.0],
            fit_width: None,
            fit_height: None,
            line_spacing: None,
            wrap_width_pixels: None,
            max_width: None,
            max_height: None,
            max_w_pre_zoom: false,
            max_h_pre_zoom: false,
            jitter: false,
            distortion: 0.0,
            clip: None,
            glyph_crop: [0.0; 2],
            mask_dest: false,
            blend: BlendMode::Alpha,
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0, 0.0, 0.0, 0.5],
            effect: EffectState::default(),
        }];
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let render = build_screen(&actors, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);

        assert_eq!(render.ops.len(), 1);
        let (_, _, geometry) = tmesh_draw(&render, 0);
        assert_eq!(geometry.vertices.len(), 12);
        assert_eq!(geometry.cache_key, INVALID_TMESH_CACHE_KEY);
        assert_eq!(geometry.vertices[0].color, [1.0; 4]);
        assert_eq!(geometry.vertices[6].color, [0.0, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn attributed_text_applies_corner_colors_to_glyph_vertices() {
        let metrics = Metrics {
            left: 0.0,
            right: 200.0,
            top: 100.0,
            bottom: 0.0,
        };
        let colors = [
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
            [1.0, 1.0, 0.0, 1.0],
        ];
        let actors = [Actor::Text {
            align: [0.0, 0.0],
            offset: [10.0, 20.0],
            local_transform: Matrix4::IDENTITY,
            color: [1.0; 4],
            stroke_color: None,
            glow: [0.0; 4],
            font: "test",
            content: TextContent::static_str("A"),
            attributes: vec![TextAttribute {
                start: 0,
                length: 1,
                color: colors[0],
                vertex_colors: Some(colors),
                glow: None,
            }]
            .into(),
            align_text: TextAlign::Left,
            z: 0,
            scale: [1.0, 1.0],
            fit_width: None,
            fit_height: None,
            line_spacing: None,
            wrap_width_pixels: None,
            max_width: None,
            max_height: None,
            max_w_pre_zoom: false,
            max_h_pre_zoom: false,
            jitter: false,
            distortion: 0.0,
            clip: None,
            glyph_crop: [0.0; 2],
            mask_dest: false,
            blend: BlendMode::Alpha,
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0, 0.0, 0.0, 0.5],
            effect: EffectState::default(),
        }];
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let render = build_screen(&actors, [1.0; 4], &metrics, &fonts, 0.0);

        let vertices = &tmesh_draw(&render, 0).2.vertices;
        assert_eq!(vertices[0].color, colors[0]);
        assert_eq!(vertices[1].color, colors[2]);
        assert_eq!(vertices[2].color, colors[3]);
        assert_eq!(vertices[3].color, colors[0]);
        assert_eq!(vertices[4].color, colors[3]);
        assert_eq!(vertices[5].color, colors[1]);
    }

    #[test]
    fn jittered_text_uses_transient_offset_vertices() {
        let metrics = Metrics {
            left: 0.0,
            right: 200.0,
            top: 100.0,
            bottom: 0.0,
        };
        let mut actor = Actor::Text {
            align: [0.0, 0.0],
            offset: [10.0, 20.0],
            local_transform: Matrix4::IDENTITY,
            color: [1.0; 4],
            stroke_color: None,
            glow: [0.0; 4],
            font: "test",
            content: TextContent::static_str("A"),
            attributes: TextAttributes::default(),
            align_text: TextAlign::Left,
            z: 0,
            scale: [1.0, 1.0],
            fit_width: None,
            fit_height: None,
            line_spacing: None,
            wrap_width_pixels: None,
            max_width: None,
            max_height: None,
            max_w_pre_zoom: false,
            max_h_pre_zoom: false,
            jitter: false,
            distortion: 0.0,
            clip: None,
            glyph_crop: [0.0; 2],
            mask_dest: false,
            blend: BlendMode::Alpha,
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0, 0.0, 0.0, 0.5],
            effect: EffectState::default(),
        };
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let base = build_screen(&[actor.clone()], [1.0; 4], &metrics, &fonts, 0.25);
        let Actor::Text { jitter, .. } = &mut actor else {
            panic!("expected text actor");
        };
        *jitter = true;
        let jittered = build_screen(&[actor], [1.0; 4], &metrics, &fonts, 0.25);

        let base_vertices = &tmesh_draw(&base, 0).2.vertices;
        let (_, _, jittered_geometry) = tmesh_draw(&jittered, 0);
        let jittered_vertices = &jittered_geometry.vertices;
        assert_eq!(jittered_geometry.cache_key, INVALID_TMESH_CACHE_KEY);
        assert_ne!(jittered_vertices[0].pos, base_vertices[0].pos);
    }

    #[test]
    fn distorted_text_uses_transient_corner_offsets() {
        let metrics = Metrics {
            left: 0.0,
            right: 200.0,
            top: 100.0,
            bottom: 0.0,
        };
        let mut actor = Actor::Text {
            align: [0.0, 0.0],
            offset: [10.0, 20.0],
            local_transform: Matrix4::IDENTITY,
            color: [1.0; 4],
            stroke_color: None,
            glow: [0.0; 4],
            font: "test",
            content: TextContent::static_str("A"),
            attributes: TextAttributes::default(),
            align_text: TextAlign::Left,
            z: 0,
            scale: [1.0, 1.0],
            fit_width: None,
            fit_height: None,
            line_spacing: None,
            wrap_width_pixels: None,
            max_width: None,
            max_height: None,
            max_w_pre_zoom: false,
            max_h_pre_zoom: false,
            jitter: false,
            distortion: 0.0,
            clip: None,
            glyph_crop: [0.0; 2],
            mask_dest: false,
            blend: BlendMode::Alpha,
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0, 0.0, 0.0, 0.5],
            effect: EffectState::default(),
        };
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let base = build_screen(&[actor.clone()], [1.0; 4], &metrics, &fonts, 0.0);
        let Actor::Text { distortion, .. } = &mut actor else {
            panic!("expected text actor");
        };
        *distortion = 0.5;
        let distorted = build_screen(&[actor], [1.0; 4], &metrics, &fonts, 0.0);

        let base_vertices = &tmesh_draw(&base, 0).2.vertices;
        let (_, _, distorted_geometry) = tmesh_draw(&distorted, 0);
        let distorted_vertices = &distorted_geometry.vertices;
        assert_eq!(distorted_geometry.cache_key, INVALID_TMESH_CACHE_KEY);
        assert!(
            base_vertices
                .iter()
                .zip(distorted_vertices.iter())
                .any(|(base, distorted)| base.pos != distorted.pos)
        );
    }

    #[test]
    fn attributed_text_keeps_colors_across_texture_batches() {
        let metrics = Metrics {
            left: 0.0,
            right: 200.0,
            top: 100.0,
            bottom: 0.0,
        };
        let actors = [Actor::Text {
            align: [0.0, 0.0],
            offset: [10.0, 20.0],
            local_transform: Matrix4::IDENTITY,
            color: [1.0; 4],
            stroke_color: None,
            glow: [0.0; 4],
            font: "test",
            content: TextContent::static_str("AB"),
            attributes: vec![TextAttribute {
                start: 1,
                length: 1,
                color: [0.0, 1.0, 0.0, 1.0],
                vertex_colors: None,
                glow: None,
            }]
            .into(),
            align_text: TextAlign::Left,
            z: 0,
            scale: [1.0, 1.0],
            fit_width: None,
            fit_height: None,
            line_spacing: None,
            wrap_width_pixels: None,
            max_width: None,
            max_height: None,
            max_w_pre_zoom: false,
            max_h_pre_zoom: false,
            jitter: false,
            distortion: 0.0,
            clip: None,
            glyph_crop: [0.0; 2],
            mask_dest: false,
            blend: BlendMode::Alpha,
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0, 0.0, 0.0, 0.5],
            effect: EffectState::default(),
        }];
        let fonts = font::FontMap::from_iter([("test", test_font_split_pages())]);
        let render = build_screen(&actors, [0.0, 0.0, 0.0, 1.0], &metrics, &fonts, 0.0);

        assert_eq!(render.ops.len(), 2);
        let (_, _, first) = tmesh_draw(&render, 0);
        let (_, _, second) = tmesh_draw(&render, 1);
        assert_eq!(first.cache_key, INVALID_TMESH_CACHE_KEY);
        assert_eq!(second.cache_key, INVALID_TMESH_CACHE_KEY);
        assert_eq!(first.vertices[0].color, [1.0; 4]);
        assert_eq!(second.vertices[0].color, [0.0, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn append_mesh_vertices_translate_avx_is_bit_exact_with_scalar() {
        let mut transform = Matrix4::IDENTITY;
        transform.y_axis = -super::Vector4::Y;
        let special = [
            0.0f32,
            -0.0,
            1.0,
            -1.0,
            0.125,
            -42.75,
            1e-38,
            -1e-38,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];
        for (tx, ty) in [(0.0f32, 0.0f32), (-0.0, -0.0), (123.5, -456.25), (-0.0, 0.0)] {
            transform.w_axis = super::Vector4::new(tx, ty, 0.0, 1.0);
            for len in 0..=33usize {
                let input: Vec<super::renderer::MeshVertex> = (0..len)
                    .map(|i| super::renderer::MeshVertex {
                        pos: [special[i % special.len()], special[(i * 3 + 1) % special.len()]],
                        color: [
                            special[(i + 2) % special.len()],
                            -0.0,
                            f32::from_bits(0x7fc0_0001 + (i as u32)),
                            1.0,
                        ],
                    })
                    .collect();
                let mut scalar = Vec::new();
                super::append_mesh_vertices::<false>(
                    &mut scalar,
                    &transform,
                    [1.0; 4],
                    super::actors::VertexColorEncoding::Float,
                    &input,
                );
                #[cfg(all(target_arch = "x86_64", not(miri)))]
                if std::arch::is_x86_feature_detected!("avx") {
                    let mut simd = Vec::new();
                    super::append_mesh_vertices::<true>(
                        &mut simd,
                        &transform,
                        [1.0; 4],
                        super::actors::VertexColorEncoding::Float,
                        &input,
                    );
                    assert_eq!(simd.len(), scalar.len());
                    for (idx, (a, b)) in simd.iter().zip(scalar.iter()).enumerate() {
                        assert_eq!(
                            a.pos.map(f32::to_bits),
                            b.pos.map(f32::to_bits),
                            "pos mismatch tx={tx} ty={ty} len={len} idx={idx}"
                        );
                        assert_eq!(
                            a.color.map(f32::to_bits),
                            b.color.map(f32::to_bits),
                            "color mismatch tx={tx} ty={ty} len={len} idx={idx}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn recycled_shared_geometries_reuse_arc_and_clear_unused() {
        let metrics = Metrics {
            left: 0.0,
            right: 200.0,
            top: 100.0,
            bottom: 0.0,
        };
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let mut text_cache = TextLayoutCache::new(64);
        let mut scratch = ComposeScratch::default();
        let mesh_a: Arc<[TexturedMeshVertex]> = Arc::from([
            TexturedMeshVertex {
                pos: [0.0, 0.0, 0.0],
                uv: [0.0, 0.0],
                color: [1.0; 4],
                ..TexturedMeshVertex::default()
            };
            3
        ]);
        let mesh_b: Arc<[TexturedMeshVertex]> = Arc::from([
            TexturedMeshVertex {
                pos: [1.0, 1.0, 0.0],
                uv: [0.0, 0.0],
                color: [1.0; 4],
                ..TexturedMeshVertex::default()
            };
            3
        ]);
        let make_actor = |verts: &Arc<[TexturedMeshVertex]>, key: TMeshCacheKey| Actor::TexturedMesh {
            environment: None,
            align: [0.5, 0.5],
            offset: [10.0, 10.0],
            world_z: 0.0,
            size: [SizeSpec::Px(10.0), SizeSpec::Px(10.0)],
            local_transform: Matrix4::IDENTITY,
            texture: crate::actors::MeshTexture::Key("tex".into()),
            tint: [1.0; 4],
            vertex_color_encoding: crate::actors::VertexColorEncoding::Float,
            glow: [0.0; 4],
            vertices: Arc::clone(verts),
            geom_cache_key: key,
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            uv_tex_shift: [0.0, 0.0],
            depth_test: false,
            depth_write: false,
            depth_test_on_fail: false,
            clear_depth: false,
            clear_depth_after: false,
            cull_mode: deadlib_render_core::CullMode::None,
            visible: true,
            blend: BlendMode::Alpha,
            z: 0,
        };
        let mut frame = build_screen_cached_with_scratch_and_texture_context(
            &[make_actor(&mesh_a, 42), make_actor(&mesh_b, 43)],
            [0.0; 4],
            &metrics,
            &fonts,
            0.0,
            &mut text_cache,
            &mut scratch,
            &TestDrawTextureContext,
        );
        assert_eq!(Arc::strong_count(&mesh_a), 2);
        assert_eq!(Arc::strong_count(&mesh_b), 2);
        scratch.recycle_frame(&mut frame);
        assert_eq!(Arc::strong_count(&mesh_a), 2);
        assert_eq!(Arc::strong_count(&mesh_b), 2);

        // Next frame drops `mesh_b` and keeps `mesh_a`: `mesh_a` is reused,
        // `mesh_b` is cleared by `finish_frame` so no stale Arc leaks.
        let frame2 = build_screen_cached_with_scratch_and_texture_context(
            &[make_actor(&mesh_a, 42)],
            [0.0; 4],
            &metrics,
            &fonts,
            0.0,
            &mut text_cache,
            &mut scratch,
            &TestDrawTextureContext,
        );
        assert_eq!(Arc::strong_count(&mesh_a), 2);
        assert_eq!(Arc::strong_count(&mesh_b), 1);
        assert_eq!(frame2.tmesh_geometries.len(), 1);
        let deadlib_render_core::TexturedMeshVertices::Shared(ref emitted) =
            frame2.tmesh_geometries[0].vertices
        else {
            panic!("expected Shared geometry");
        };
        assert!(Arc::ptr_eq(emitted, &mesh_a));
    }

    #[test]
    fn shadowed_text_same_as_handles_dedup_overflow_and_parent_clip() {
        let metrics = Metrics {
            left: 0.0,
            right: 200.0,
            top: 100.0,
            bottom: 0.0,
        };
        let fonts = font::FontMap::from_iter([("test", test_font())]);

        // 1. Standard shadowed text: shadow + foreground share one geometry entry.
        let shadowed = Actor::Text {
            align: [0.0, 0.0],
            offset: [10.0, 20.0],
            local_transform: Matrix4::IDENTITY,
            color: [1.0, 0.5, 0.25, 1.0],
            stroke_color: None,
            glow: [0.0; 4],
            font: "test",
            content: TextContent::static_str("A"),
            attributes: TextAttributes::default(),
            align_text: TextAlign::Left,
            z: 5,
            scale: [1.0, 1.0],
            fit_width: None,
            fit_height: None,
            line_spacing: None,
            wrap_width_pixels: None,
            max_width: None,
            max_height: None,
            max_w_pre_zoom: false,
            max_h_pre_zoom: false,
            jitter: false,
            distortion: 0.0,
            clip: None,
            glyph_crop: [0.0; 2],
            mask_dest: false,
            blend: BlendMode::Alpha,
            shadow_len: [2.0, 3.0],
            shadow_color: [0.0, 0.0, 0.0, 0.5],
            effect: EffectState::default(),
        };
        let render = build_screen(&[shadowed.clone()], [0.0; 4], &metrics, &fonts, 0.0);
        assert_eq!(render.tmesh_geometries.len(), 1);
        assert_eq!(render.ops.len(), 1);
        let DrawOp::TexturedMesh(run) = render.ops[0] else {
            panic!("expected TexturedMesh op");
        };
        assert_eq!(run.instance_count, 2);
        assert_eq!(
            render.tmesh_instances[run.instance_start as usize].tint,
            [0.0, 0.0, 0.0, 0.5]
        );
        assert_eq!(
            render.tmesh_instances[run.instance_start as usize + 1].tint,
            [1.0, 0.5, 0.25, 1.0]
        );
        assert!(!render.tmesh_geometries[run.geometry as usize].vertices.is_empty());

        // 2. Overflow > FRAME_TMESH_GEOMS_MAX (128) distinct geometries:
        //    both shadow and foreground must still emit valid non-empty geometry.
        let many: Vec<Actor> = (0..132)
            .map(|i| {
                let mut a = shadowed.clone();
                if let Actor::Text { content, z, .. } = &mut a {
                    *content = TextContent::Owned(format!("A{}", "A".repeat(i % 4) + &i.to_string()));
                    *z = (i as i16) * 2 + 2;
                }
                a
            })
            .collect();
        let many_render = build_screen(&many, [0.0; 4], &metrics, &fonts, 0.0);
        assert_eq!(many_render.tmesh_instances.len(), 264);
        let mut total_instances = 0u32;
        for op in &many_render.ops {
            let DrawOp::TexturedMesh(run) = op else {
                panic!("expected TexturedMesh op");
            };
            assert!(
                !many_render.tmesh_geometries[run.geometry as usize]
                    .vertices
                    .is_empty(),
                "empty geometry at geom {}",
                run.geometry
            );
            total_instances += run.instance_count;
        }
        assert_eq!(total_instances, 264);

        // 3. Clipping a range containing a shadowed text (`SameAs`) must
        //    materialize `SameAs` before taking/clipping foreground in place.
        let shared_quad: Arc<[TexturedMeshVertex]> = Arc::from([
            TexturedMeshVertex {
                pos: [-10.0, 10.0, 0.0],
                uv: [0.0, 0.0],
                color: [1.0; 4],
                ..TexturedMeshVertex::default()
            },
            TexturedMeshVertex {
                pos: [10.0, 10.0, 0.0],
                uv: [1.0, 0.0],
                color: [1.0; 4],
                ..TexturedMeshVertex::default()
            },
            TexturedMeshVertex {
                pos: [10.0, -10.0, 0.0],
                uv: [1.0, 1.0],
                color: [1.0; 4],
                ..TexturedMeshVertex::default()
            },
        ]);
        let mut builder = FrameBuilder::default();
        let mut sprites = Vec::new();
        let mut recycled = Vec::new();
        builder.push_textured_mesh(
            7,
            0,
            5,
            BlendMode::Alpha,
            0,
            super::TexturedMeshPayload {
                instance: TexturedMeshInstanceRaw::new(
                    Matrix4::IDENTITY,
                    [1.0; 4],
                    [1.0, 1.0],
                    [0.0, 0.0],
                    [0.0, 0.0],
                    false,
                ),
                vertices: super::PayloadVertices::Shared(Arc::clone(&shared_quad)),
                geom_cache_key: 99,
                depth_test: false,
                depth_write: false,
                depth_test_on_fail: false,
                clear_depth: false,
                clear_depth_after: false,
                sampler: None,
            },
        );
        push_shadow_objects_for_range(
            &mut builder,
            &mut sprites,
            &mut recycled,
            0,
            1,
            [2.0, 3.0],
            [0.0, 0.0, 0.0, 0.5],
        );
        assert!(builder.has_same_as);
        super::clip_objects_range_to_world_rect(
            &mut builder,
            &mut sprites,
            0,
            0,
            WorldRect {
                left: -5.0,
                right: 5.0,
                bottom: -5.0,
                top: 5.0,
            },
            &mut recycled,
        );
        assert_eq!(builder.len(), 2);
    }

    #[test]
    fn clear_recycling_recovers_transient_vertices_on_invalid_texture() {
        let mut builder = FrameBuilder::default();
        let mut buf = Vec::with_capacity(24);
        buf.push(TexturedMeshVertex::default());
        builder.push_textured_mesh(
            INVALID_TEXTURE_HANDLE,
            0,
            0,
            BlendMode::Alpha,
            0,
            super::TexturedMeshPayload {
                instance: TexturedMeshInstanceRaw::new(
                    Matrix4::IDENTITY,
                    [1.0; 4],
                    [1.0, 1.0],
                    [0.0, 0.0],
                    [0.0, 0.0],
                    false,
                ),
                vertices: super::PayloadVertices::Transient(buf),
                geom_cache_key: INVALID_TMESH_CACHE_KEY,
                depth_test: false,
                depth_write: false,
                depth_test_on_fail: false,
                clear_depth: false,
                clear_depth_after: false,
                sampler: None,
            },
        );
        let mut recycled = Vec::new();
        let mut recycled_geometries = super::RecycledGeometryPool::default();
        let mut mesh_vertices = Vec::new();
        let mut tmesh_instances = Vec::new();
        let mut tmesh_geometries = Vec::new();
        let mut ops = Vec::new();
        let mut geometry_index = super::FrameGeometryIndex::default();
        finish_frame(
            false,
            &mut builder,
            None,
            &mut recycled_geometries,
            &mut recycled,
            &mut mesh_vertices,
            &mut tmesh_instances,
            &mut tmesh_geometries,
            &mut ops,
            &mut geometry_index,
        );
        assert!(ops.is_empty());
        assert_eq!(recycled.len(), 1);
        assert!(recycled[0].is_empty());
        assert!(recycled[0].capacity() >= 24);
    }

    #[test]
    fn retained_frame_reusable_geometries_recycle_and_release_on_refill() {
        let metrics = Metrics {
            left: 0.0,
            right: 200.0,
            top: 100.0,
            bottom: 0.0,
        };
        let fonts = font::FontMap::from_iter([("test", test_font())]);
        let mut text_cache = TextLayoutCache::new(64);
        let mut scratch = ComposeScratch::default();
        let mut live = RetainedActorFrame::live();
        let make_text = |s: &'static str| Actor::Text {
            align: [0.0, 0.0],
            offset: [10.0, 20.0],
            local_transform: Matrix4::IDENTITY,
            color: [1.0; 4],
            stroke_color: None,
            glow: [0.0; 4],
            font: "test",
            content: TextContent::static_str(s),
            attributes: vec![TextAttribute {
                start: 0,
                length: 1,
                color: [1.0, 0.5, 0.25, 1.0],
                vertex_colors: None,
                glow: None,
            }]
            .into(),
            align_text: TextAlign::Left,
            z: 0,
            scale: [1.0, 1.0],
            fit_width: None,
            fit_height: None,
            line_spacing: None,
            wrap_width_pixels: None,
            max_width: None,
            max_height: None,
            max_w_pre_zoom: false,
            max_h_pre_zoom: false,
            jitter: false,
            distortion: 0.0,
            clip: None,
            glyph_crop: [0.0; 2],
            mask_dest: false,
            blend: BlendMode::Alpha,
            shadow_len: [0.0, 0.0],
            shadow_color: [0.0; 4],
            effect: EffectState::default(),
        };
        RetainedActorFrame::refill(&mut live, |children| {
            children.clear();
            children.push(make_text("A"));
        });
        let external_reusable: Arc<Vec<TexturedMeshVertex>> =
            Arc::new(vec![TexturedMeshVertex::default(); 3]);
        let make_frame_actors = |live: &Arc<RetainedActorFrame>| {
            [
                Actor::RetainedFrame {
                    align: [0.0, 0.0],
                    offset: [0.0, 0.0],
                    size: [SizeSpec::Fill, SizeSpec::Fill],
                    frame: Arc::clone(live),
                    tint: [1.0; 4],
                    blend: None,
                    visible: true,
                    z: 0,
                },
                Actor::ReusableTexturedMesh {
                    environment: None,
                    align: [0.5, 0.5],
                    offset: [10.0, 10.0],
                    world_z: 0.0,
                    size: [SizeSpec::Px(10.0), SizeSpec::Px(10.0)],
                    local_transform: Matrix4::IDENTITY,
                    texture: crate::actors::MeshTexture::Key("tex".into()),
                    tint: [1.0; 4],
                    vertex_color_encoding: crate::actors::VertexColorEncoding::Float,
                    glow: [0.0; 4],
                    vertices: Arc::clone(&external_reusable),
                    geom_cache_key: INVALID_TMESH_CACHE_KEY,
                    uv_scale: [1.0, 1.0],
                    uv_offset: [0.0, 0.0],
                    uv_tex_shift: [0.0, 0.0],
                    depth_test: false,
                    depth_write: false,
                    depth_test_on_fail: false,
                    clear_depth: false,
                    clear_depth_after: false,
                    cull_mode: deadlib_render_core::CullMode::None,
                    visible: true,
                    blend: BlendMode::Alpha,
                    z: 1,
                },
            ]
        };

        // Frame 1 populates retained cache; Frame 2 hits retained cache and sets mask.
        let mut frame1 = build_screen_cached_with_scratch_and_texture_context(
            &make_frame_actors(&live),
            [0.0; 4],
            &metrics,
            &fonts,
            0.0,
            &mut text_cache,
            &mut scratch,
            &TestDrawTextureContext,
        );
        scratch.recycle_frame(&mut frame1);
        assert_eq!(Arc::strong_count(&external_reusable), 1);

        let mut frame2 = build_screen_cached_with_scratch_and_texture_context(
            &make_frame_actors(&live),
            [0.0; 4],
            &metrics,
            &fonts,
            0.0,
            &mut text_cache,
            &mut scratch,
            &TestDrawTextureContext,
        );
        let retained_ptr_before = match &frame2.tmesh_geometries[0].vertices {
            deadlib_render_core::TexturedMeshVertices::Reusable(arc) => Arc::as_ptr(arc),
            _ => panic!("expected RetainedFrame Reusable geometry"),
        };
        scratch.recycle_frame(&mut frame2);
        // External reusable drops immediately; retained reusable is cached in pool.
        assert_eq!(Arc::strong_count(&external_reusable), 1);
        assert_eq!(scratch.recycled_geometries.reusable.len(), 1);

        // Refilling the live retained frame must clear recycled reusables before
        // `retained_vertex_copy`, reusing the exact same buffer in place!
        RetainedActorFrame::refill(&mut live, |children| {
            children.clear();
            children.push(make_text("A"));
        });
        let mut frame3 = build_screen_cached_with_scratch_and_texture_context(
            &make_frame_actors(&live),
            [0.0; 4],
            &metrics,
            &fonts,
            0.0,
            &mut text_cache,
            &mut scratch,
            &TestDrawTextureContext,
        );
        assert_eq!(scratch.recycled_geometries.reusable.len(), 0);
        scratch.recycle_frame(&mut frame3);
        let frame4 = build_screen_cached_with_scratch_and_texture_context(
            &make_frame_actors(&live),
            [0.0; 4],
            &metrics,
            &fonts,
            0.0,
            &mut text_cache,
            &mut scratch,
            &TestDrawTextureContext,
        );
        let retained_ptr_after = match &frame4.tmesh_geometries[0].vertices {
            deadlib_render_core::TexturedMeshVertices::Reusable(arc) => Arc::as_ptr(arc),
            _ => panic!("expected RetainedFrame Reusable geometry on hit"),
        };
        assert_eq!(retained_ptr_before, retained_ptr_after);
    }
}
