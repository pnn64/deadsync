use super::*;
use crate::Matrix;
use crate::scene::{
    self as sc, Depth, DrawOp, GeometryId, MeshSampler, OffscreenPass, Sampler, SceneConfig,
    SceneFrame, TextureData, TextureId, TextureRef,
};
const DEPTH32: usize = 252;
const R8: usize = 10;
const SCENE_SHADER: &str = concat!(
    include_str!("../shaders/sprite.metal"),
    "\n",
    include_str!("../shaders/scene.metal")
);

selectors! {
    set_depth:c"setDepthStencilState:", depth_attachment:c"depthAttachment", load:c"setLoadAction:",
    fbytes:c"setFragmentBytes:length:atIndex:", mipmaps:c"generateMipmapsForTexture:",
}

struct Images {
    planes: [Option<Obj>; 3],
    shape: sc::Shape,
    sampler: Sampler,
    levels: [f32; 4],
    coeffs: [f32; 4],
}
#[derive(Clone, Copy)]
struct Bound {
    planes: [Id; 3],
    sampler: Sampler,
    levels: [f32; 4],
    coeffs: [f32; 4],
}
impl Bound {
    fn yuv(self) -> bool {
        !self.planes[1].is_null()
    }
}
impl Images {
    fn bound(&self) -> Bound {
        Bound {
            planes: self
                .planes
                .each_ref()
                .map(|p| p.as_ref().map_or(ptr::null_mut(), Obj::id)),
            sampler: self.sampler,
            levels: self.levels,
            coeffs: self.coeffs,
        }
    }
    fn new(device: Id, shape: sc::Shape, mut sampler: Sampler) -> Result<Self> {
        if shape.yuv {
            sampler.mipmaps = false;
        }
        let image = |w: u32, h: u32, fmt: usize, mips: bool| -> Result<Obj> {
            if !mips {
                return new_texture(device, w, h, fmt, SHADER_READ);
            }
            unsafe {
                let d: Id = send4(
                    objc::class(c"MTLTextureDescriptor")?,
                    objc::sel(c"texture2DDescriptorWithPixelFormat:width:height:mipmapped:"),
                    fmt,
                    w as usize,
                    h as usize,
                    1u8,
                );
                if d.is_null() {
                    return Err(Error::Unavailable("texture descriptor"));
                }
                send1::<(), _>(d, objc::sel(c"setStorageMode:"), PRIVATE);
                send1::<(), _>(d, objc::sel(c"setUsage:"), SHADER_READ);
                Obj::owned(
                    send1(device, objc::sel(c"newTextureWithDescriptor:"), d),
                    "mipmapped image",
                )
            }
        };
        let planes = if shape.yuv {
            [
                Some(image(shape.width, shape.height, R8, false)?),
                Some(image(shape.width / 2, shape.height / 2, R8, false)?),
                Some(image(shape.width / 2, shape.height / 2, R8, false)?),
            ]
        } else {
            [
                Some(image(shape.width, shape.height, RGBA8, sampler.mipmaps)?),
                None,
                None,
            ]
        };
        Ok(Self {
            planes,
            shape,
            sampler,
            levels: [0.; 4],
            coeffs: [0.; 4],
        })
    }
}
struct TextureCell {
    generation: u32,
    image: Option<Images>,
}
struct Textures {
    cells: Vec<TextureCell>,
    free: Vec<u32>,
    max: usize,
}
impl Textures {
    fn new(max: usize) -> Self {
        Self {
            cells: Vec::with_capacity(max),
            free: Vec::with_capacity(max),
            max,
        }
    }
    fn has_capacity(&self) -> bool {
        self.cells.len() < self.max || !self.free.is_empty()
    }
    fn reserve(&mut self, additional: usize) -> Result<()> {
        let wanted = self
            .cells
            .len()
            .checked_add(additional.saturating_sub(self.free.len()))
            .ok_or(Error::Invalid("texture capacity"))?;
        if wanted > self.max {
            let max = growth(wanted)?;
            self.cells
                .try_reserve_exact(max - self.cells.len())
                .map_err(|_| Error::Unavailable("texture arena"))?;
            self.free
                .try_reserve_exact(max - self.free.len())
                .map_err(|_| Error::Unavailable("texture arena"))?;
            self.max = max;
        }
        Ok(())
    }
    fn get(&self, id: TextureId) -> Option<&Images> {
        let c = self.cells.get(id.index as usize)?;
        if c.generation == id.generation {
            c.image.as_ref()
        } else {
            None
        }
    }
    fn get_mut(&mut self, id: TextureId) -> Option<&mut Images> {
        let c = self.cells.get_mut(id.index as usize)?;
        if c.generation == id.generation {
            c.image.as_mut()
        } else {
            None
        }
    }
    fn insert(&mut self, image: Images) -> Result<TextureId> {
        if let Some(index) = self.free.pop() {
            let c = &mut self.cells[index as usize];
            c.image = Some(image);
            return Ok(TextureId {
                index,
                generation: c.generation,
            });
        }
        if self.cells.len() >= self.max {
            return Err(Error::Invalid("texture capacity"));
        }
        let index = self.cells.len() as u32;
        self.cells.push(TextureCell {
            generation: 1,
            image: Some(image),
        });
        Ok(TextureId {
            index,
            generation: 1,
        })
    }
    fn delete(&mut self, id: TextureId) -> Result<()> {
        let c = self
            .cells
            .get_mut(id.index as usize)
            .filter(|c| c.generation == id.generation && c.image.is_some())
            .ok_or(Error::Invalid("stale texture ID"))?;
        c.image = None;
        c.generation = c.generation.saturating_add(1);
        if c.generation != u32::MAX {
            self.free.push(id.index);
        }
        Ok(())
    }
}
#[allow(clippy::too_many_arguments)]
fn upload_plane(
    blit: Id,
    s: &super::Sels,
    store: &Store,
    offset: &mut usize,
    texture: Id,
    extent: [u32; 2],
    data: &[u8],
    bpp: usize,
    copy: bool,
) {
    let base = (*offset + 3) & !3;
    let row = extent[0] as usize * bpp;
    // All shape/range checks precede recording. Metal accepts pixel-aligned
    // tight rows; the same ordered queue guards GPU reads of private images.
    unsafe {
        if copy {
            ptr::copy_nonoverlapping(data.as_ptr(), store.contents.add(base), data.len());
        }
        send9::<(), _, _, _, _, _, _, _, _, _>(
            blit,
            s.write,
            store.buffer.id(),
            base,
            row,
            data.len(),
            size(extent[0], extent[1]),
            texture,
            0usize,
            0usize,
            ORIGIN,
        );
    }
    *offset = base + data.len();
}
#[allow(clippy::too_many_arguments)]
fn upload_image(
    blit: Id,
    s: &super::Sels,
    ss: &Sels,
    store: &Store,
    offset: &mut usize,
    image: &mut Images,
    data: TextureData<'_>,
    copy: bool,
) {
    let b = image.bound();
    match data {
        TextureData::Rgba {
            width,
            height,
            pixels,
        } => {
            upload_plane(
                blit,
                s,
                store,
                offset,
                b.planes[0],
                [width, height],
                pixels,
                4,
                copy,
            );
            if image.sampler.mipmaps {
                unsafe {
                    send1::<(), _>(blit, ss.mipmaps, b.planes[0]);
                }
            }
        }
        TextureData::Yuv420 {
            width,
            height,
            y,
            u,
            v,
            levels,
            coeffs,
        } => {
            upload_plane(
                blit,
                s,
                store,
                offset,
                b.planes[0],
                [width, height],
                y,
                1,
                copy,
            );
            upload_plane(
                blit,
                s,
                store,
                offset,
                b.planes[1],
                [width / 2, height / 2],
                u,
                1,
                copy,
            );
            upload_plane(
                blit,
                s,
                store,
                offset,
                b.planes[2],
                [width / 2, height / 2],
                v,
                1,
                copy,
            );
            image.levels = levels;
            image.coeffs = coeffs;
        }
    }
}
// Updates arriving before a RenderFrame own their bytes immediately. Each
// submitted command takes the staging allocation; a retired slot supplies
// the next reusable allocation. Deferred draws never lose pending updates.
struct PendingImage {
    id: TextureId,
    shape: sc::Shape,
    offset: usize,
    levels: [f32; 4],
    coeffs: [f32; 4],
}
#[derive(Default)]
struct PendingUploads {
    store: Option<Store>,
    records: Vec<PendingImage>,
    used: usize,
}
impl PendingUploads {
    fn queue(
        &mut self,
        device: Id,
        s: &super::Sels,
        update: sc::TextureUpdate<'_>,
        shape: sc::Shape,
    ) -> Result<()> {
        let existing = self.records.iter().position(|r| r.id == update.texture);
        let offset = existing.map_or(self.used, |i| self.records[i].offset);
        let end = update.data.upload_end(offset)?;
        if self.store.as_ref().is_none_or(|store| store.capacity < end) {
            let capacity = end
                .max(4096)
                .checked_next_power_of_two()
                .filter(|&n| n <= isize::MAX as usize)
                .ok_or(Error::Invalid("pending upload size"))?;
            let _pool = Pool::new();
            let new = Store::new(device, capacity, s)?;
            if let Some(old) = &self.store {
                unsafe {
                    ptr::copy_nonoverlapping(old.contents, new.contents, self.used);
                }
            }
            self.store = Some(new);
        }
        let store = self.store.as_ref().unwrap();
        let mut at = offset;
        let mut copy = |data: &[u8]| {
            at = (at + 3) & !3;
            unsafe {
                ptr::copy_nonoverlapping(data.as_ptr(), store.contents.add(at), data.len());
            }
            at += data.len();
        };
        let (levels, coeffs) = match update.data {
            TextureData::Rgba { pixels, .. } => {
                copy(pixels);
                ([0.; 4], [0.; 4])
            }
            TextureData::Yuv420 {
                y,
                u,
                v,
                levels,
                coeffs,
                ..
            } => {
                copy(y);
                copy(u);
                copy(v);
                (levels, coeffs)
            }
        };
        let record = PendingImage {
            id: update.texture,
            shape,
            offset,
            levels,
            coeffs,
        };
        if let Some(i) = existing {
            self.records[i] = record;
        } else {
            self.records.push(record);
            self.used = end;
        }
        Ok(())
    }
    fn encode(&self, blit: Id, s: &super::Sels, ss: &Sels, textures: &mut Textures) {
        let Some(store) = &self.store else {
            return;
        };
        for r in &self.records {
            let mut at = r.offset;
            // Shape and alignment were checked at enqueue. The buffer is
            // not mutated here and remains owned through command completion.
            let mut plane = |n: usize| {
                at = (at + 3) & !3;
                let bytes = unsafe { std::slice::from_raw_parts(store.contents.add(at), n) };
                at += n;
                bytes
            };
            let sc::Shape { width, height, yuv } = r.shape;
            let n = width as usize * height as usize;
            let data = if yuv {
                TextureData::Yuv420 {
                    width,
                    height,
                    y: plane(n),
                    u: plane(n / 4),
                    v: plane(n / 4),
                    levels: r.levels,
                    coeffs: r.coeffs,
                }
            } else {
                TextureData::Rgba {
                    width,
                    height,
                    pixels: plane(n * 4),
                }
            };
            upload_image(
                blit,
                s,
                ss,
                store,
                &mut { r.offset },
                textures.get_mut(r.id).expect("queued texture"),
                data,
                false,
            );
        }
    }
    fn clear(&mut self) {
        self.records.clear();
        self.used = 0;
    }
    fn remove(&mut self, id: TextureId) {
        self.records.retain(|r| r.id != id);
        if self.records.is_empty() {
            self.used = 0;
        }
    }
}
fn growth(count: usize) -> Result<usize> {
    count
        .checked_next_power_of_two()
        .filter(|&n| n <= u32::MAX as usize)
        .ok_or(Error::Invalid("scene capacity"))
}
struct Target {
    handle: u64,
    width: u32,
    height: u32,
    color: Obj,
    depth: Obj,
    initialized: bool,
}
impl Target {
    fn new(device: Id, t: &OffscreenPass<'_>) -> Result<Self> {
        let (width, height) = (t.width.max(1), t.height.max(1));
        Ok(Self {
            handle: t.handle,
            width,
            height,
            color: new_texture(device, width, height, BGRA8, RENDER_TARGET | SHADER_READ)?,
            depth: new_texture(device, width, height, DEPTH32, RENDER_TARGET)?,
            initialized: false,
        })
    }
    fn bound(&self) -> Bound {
        Bound {
            planes: [self.color.id(), ptr::null_mut(), ptr::null_mut()],
            sampler: Sampler::default(),
            levels: [0.; 4],
            coeffs: [0.; 4],
        }
    }
}
fn samples_target(ops: &[DrawOp], handle: u64) -> bool {
    let matches_target = |r| matches!(r,TextureRef::Target{handle:h,..} if h==handle);
    ops.iter().any(|op| match *op {
        DrawOp::Sprite(r) => matches_target(r.texture),
        DrawOp::Textured(r) => matches_target(r.texture) || matches_target(r.additive),
        DrawOp::Mesh(_) => false,
    })
}
struct Retained {
    store: Store,
    count: u32,
}
fn bytes<T>(count: usize) -> Result<usize> {
    count
        .checked_mul(size_of::<T>())
        .filter(|&n| count <= u32::MAX as usize && n <= isize::MAX as usize)
        .map(|n| n.max(4))
        .ok_or(Error::Invalid("scene capacity"))
}
struct Streams {
    sprites: Store,
    mesh: Store,
    vertices: Store,
    instances: Store,
    staging: Store,
}
impl Streams {
    fn new(d: Id, c: SceneConfig, s: &super::Sels) -> Result<Self> {
        Ok(Self {
            sprites: Store::new(d, bytes::<Sprite>(c.surface.max_sprites)?, s)?,
            mesh: Store::new(d, bytes::<sc::MeshVertex>(c.max_mesh_vertices)?, s)?,
            vertices: Store::new(d, bytes::<sc::TexturedVertex>(c.max_textured_vertices)?, s)?,
            instances: Store::new(
                d,
                bytes::<sc::TexturedInstance>(c.max_textured_instances)?,
                s,
            )?,
            staging: Store::new(d, c.max_upload_bytes.max(4), s)?,
        })
    }
    fn upload(&self, f: &SceneFrame<'_>) {
        // These streams contain only initialized repr(C) fields. Count limits
        // were checked before slot acquisition; command completion guards reuse.
        fn copy<T>(dst: &Store, data: &[T]) {
            unsafe {
                ptr::copy_nonoverlapping(
                    data.as_ptr().cast::<u8>(),
                    dst.contents,
                    size_of_val(data),
                );
            }
        }
        copy(&self.sprites, f.sprites);
        copy(&self.mesh, f.mesh);
        copy(&self.vertices, f.textured_vertices);
        copy(&self.instances, f.textured_instances);
    }
}
struct SceneSlot {
    streams: Streams,
    pending_staging: Option<Store>,
    color: Option<Obj>,
    depth: Option<Obj>,
    command: Option<Obj>,
    serial: u64,
}
fn attachments(d: Id, w: u32, h: u32, offscreen: bool) -> Result<(Option<Obj>, Option<Obj>)> {
    if w == 0 || h == 0 {
        return Ok((None, None));
    }
    Ok((
        if offscreen {
            Some(new_texture(d, w, h, BGRA8, RENDER_TARGET)?)
        } else {
            None
        },
        Some(new_texture(d, w, h, DEPTH32, RENDER_TARGET)?),
    ))
}
struct ScenePass {
    pass: Pass,
    depth: Id,
}
impl ScenePass {
    fn new(ss: &Sels) -> Result<Self> {
        let pass = Pass::new()?;
        let depth: Id = unsafe { send0(pass.descriptor.id(), ss.depth_attachment) };
        if depth.is_null() {
            return Err(Error::Unavailable("depth attachment"));
        }
        unsafe {
            send1::<(), _>(depth, ss.load, 2usize);
            send1::<(), _>(depth, objc::sel(c"setStoreAction:"), 0usize);
            send1::<(), _>(depth, objc::sel(c"setClearDepth:"), 1.0f64);
        }
        Ok(Self { pass, depth })
    }
    #[allow(clippy::too_many_arguments)]
    fn begin(
        &self,
        cmd: Id,
        color: Id,
        depth: Id,
        clear: [f32; 4],
        load: bool,
        s: &super::Sels,
        ss: &Sels,
    ) -> Result<Id> {
        unsafe {
            let p = self.pass.color;
            send1::<(), _>(p, s.set_texture, color);
            send1::<(), _>(p, ss.load, if load { 1usize } else { 2usize });
            send1::<(), _>(
                p,
                s.clear,
                Clear {
                    red: clear[0] as f64,
                    green: clear[1] as f64,
                    blue: clear[2] as f64,
                    alpha: clear[3] as f64,
                },
            );
            send1::<(), _>(self.depth, s.set_texture, depth);
            let enc: Id = send1(cmd, s.encode, self.pass.descriptor.id());
            send1::<(), _>(p, s.set_texture, ptr::null_mut::<c_void>());
            send1::<(), _>(self.depth, s.set_texture, ptr::null_mut::<c_void>());
            if enc.is_null() {
                return Err(Error::Unavailable("scene encoder"));
            }
            send1::<(), _>(enc, s.winding, 1usize);
            Ok(enc)
        }
    }
}
struct Pipelines {
    states: [Obj; 40],
    indexed_sprites: Option<Box<[Obj; 20]>>,
    depth: [Obj; 6],
    clear: Obj,
    samplers: [Obj; 8],
    indices: Option<Obj>,
}
impl Pipelines {
    fn new(device: Id, geometry: Geometry, adaptive: bool) -> Result<Self> {
        let options = objc::new_object(c"MTLCompileOptions")?;
        let mut e = ptr::null_mut::<c_void>();
        let lib: Id = unsafe {
            send3(
                device,
                objc::sel(c"newLibraryWithSource:options:error:"),
                objc::string(SCENE_SHADER)?,
                options.id(),
                &mut e as *mut Id,
            )
        };
        if lib.is_null() {
            return Err(objc::error(e));
        }
        let lib = unsafe { Obj::owned(lib, "scene library")? };
        let function = |name: &str| unsafe {
            Obj::owned(
                send1(
                    lib.id(),
                    objc::sel(c"newFunctionWithName:"),
                    objc::string(name)?,
                ),
                "scene shader function",
            )
        };
        let v = function(if !adaptive && geometry == Geometry::Indexed {
            "sprite_indexed_vertex"
        } else {
            "sprite_native_vertex"
        })?;
        let rgba = function("sprite_fragment")?;
        let yuv = function("sprite_yuv_fragment")?;
        let mv = function("mesh_vertex")?;
        let mf = function("mesh_fragment")?;
        let tv = function("textured_mesh_vertex")?;
        let tf = function("textured_mesh_fragment")?;
        // Precompile all blend and alpha families before timing starts.
        let mut states = Vec::with_capacity(40);
        for alpha in [true, false] {
            for (vertex, fragment) in [
                (v.id(), rgba.id()),
                (v.id(), yuv.id()),
                (mv.id(), mf.id()),
                (tv.id(), tf.id()),
            ] {
                for blend in Blend::ALL {
                    states.push(pipeline_variant(
                        device,
                        vertex,
                        fragment,
                        Some(blend),
                        true,
                        alpha,
                    )?);
                }
            }
        }
        let indexed_sprites = if adaptive {
            let indexed = function("sprite_indexed_vertex")?;
            let mut extra = Vec::with_capacity(20);
            for alpha in [true, false] {
                for fragment in [rgba.id(), yuv.id()] {
                    for blend in Blend::ALL {
                        extra.push(pipeline_variant(
                            device,
                            indexed.id(),
                            fragment,
                            Some(blend),
                            true,
                            alpha,
                        )?);
                    }
                }
            }
            Some(Box::new(
                extra.try_into().ok().expect("20 indexed sprite pipelines"),
            ))
        } else {
            None
        };
        let clear = pipeline_variant(
            device,
            function("depth_clear_vertex")?.id(),
            ptr::null_mut(),
            None,
            true,
            false,
        )?;
        let mut depth = Vec::with_capacity(6);
        for mode in Depth::ALL {
            let d = objc::new_object(c"MTLDepthStencilDescriptor")?;
            unsafe {
                send1::<(), _>(
                    d.id(),
                    objc::sel(c"setDepthCompareFunction:"),
                    if mode.on_fail() {
                        4usize
                    } else if mode.tests() {
                        3
                    } else {
                        7
                    },
                );
                send1::<(), _>(
                    d.id(),
                    objc::sel(c"setDepthWriteEnabled:"),
                    u8::from(mode.writes()),
                );
                depth.push(Obj::owned(
                    send1(
                        device,
                        objc::sel(c"newDepthStencilStateWithDescriptor:"),
                        d.id(),
                    ),
                    "depth state",
                )?);
            }
        }
        let mut samplers = Vec::with_capacity(8);
        for i in 0..8 {
            let d = objc::new_object(c"MTLSamplerDescriptor")?;
            let filter = if i & 1 == 0 { 1usize } else { 0 };
            let wrap = if i & 2 == 0 { 0usize } else { 2 };
            unsafe {
                for (sel, value) in [
                    (c"setMinFilter:", filter),
                    (c"setMagFilter:", filter),
                    (c"setMipFilter:", if i & 4 != 0 { 2 } else { 0 }),
                    (c"setSAddressMode:", wrap),
                    (c"setTAddressMode:", wrap),
                ] {
                    send1::<(), _>(d.id(), objc::sel(sel), value);
                }
                samplers.push(Obj::owned(
                    send1(device, objc::sel(c"newSamplerStateWithDescriptor:"), d.id()),
                    "scene sampler",
                )?);
            }
        }
        let indices = if adaptive || geometry == Geometry::Indexed {
            Some(unsafe {
                Obj::owned(
                    send3(
                        device,
                        objc::sel(c"newBufferWithBytes:length:options:"),
                        INDEX.as_ptr().cast::<c_void>(),
                        size_of_val(&INDEX),
                        SHARED,
                    ),
                    "quad indices",
                )?
            })
        } else {
            None
        };
        Ok(Self {
            states: states.try_into().ok().expect("40 pipelines"),
            indexed_sprites,
            depth: depth.try_into().ok().expect("6 states"),
            clear,
            samplers: samplers.try_into().ok().expect("8 samplers"),
            indices,
        })
    }
    fn pipeline(&self, kind: usize, blend: Blend, alpha: bool) -> Id {
        self.states[usize::from(!alpha) * 20 + kind * 5 + blend as usize].id()
    }
    fn sprite_pipeline(&self, yuv: bool, blend: Blend, alpha: bool, indexed: bool) -> Id {
        if indexed && let Some(p) = &self.indexed_sprites {
            p[usize::from(!alpha) * 10 + usize::from(yuv) * 5 + blend as usize].id()
        } else {
            self.pipeline(usize::from(yuv), blend, alpha)
        }
    }
}
/// Cached encoder-local bindings. A vertex-bytes assignment invalidates
/// that buffer index; fragment slots are independent across kinds.
struct Bindings {
    pipeline: Id,
    depth: Option<Depth>,
    cull: usize,
    buffers: [(Id, usize); 2],
    camera: Option<(usize, usize)>,
    textures: [Id; 3],
    samplers: [Id; 2],
    yuv: Id,
}
impl Default for Bindings {
    fn default() -> Self {
        Self {
            pipeline: ptr::null_mut(),
            depth: None,
            cull: usize::MAX,
            buffers: [(ptr::null_mut(), 0); 2],
            camera: None,
            textures: [ptr::null_mut(); 3],
            samplers: [ptr::null_mut(); 2],
            yuv: ptr::null_mut(),
        }
    }
}
struct Recorder<'a> {
    enc: Id,
    s: &'a super::Sels,
    ss: &'a Sels,
    p: &'a Pipelines,
    streams: &'a Streams,
    textures: &'a Textures,
    targets: &'a [Target],
    retained: &'a [Retained],
    cameras: &'a [Matrix],
    projection: &'a Matrix,
    alpha: bool,
    indexed: bool,
    cache: Bindings,
}
impl Recorder<'_> {
    fn resolve(&self, r: TextureRef) -> Option<Bound> {
        match r {
            TextureRef::Image(id) => self.textures.get(id).map(Images::bound),
            TextureRef::Target { handle, .. } => self
                .targets
                .iter()
                .find(|t| t.handle == handle)
                .map(Target::bound),
            TextureRef::Missing => None,
        }
    }
    #[inline]
    fn pipeline(&mut self, p: Id) {
        if self.cache.pipeline != p {
            unsafe {
                send1::<(), _>(self.enc, self.s.pipeline, p);
            }
            self.cache.pipeline = p;
        }
    }
    #[inline]
    fn depth(&mut self, d: Depth) {
        if self.cache.depth != Some(d) {
            unsafe {
                send1::<(), _>(self.enc, self.ss.set_depth, self.p.depth[d as usize].id());
            }
            self.cache.depth = Some(d);
        }
    }
    #[inline]
    fn cull(&mut self, c: usize) {
        if self.cache.cull != c {
            unsafe {
                send1::<(), _>(self.enc, self.s.cull, c);
            }
            self.cache.cull = c;
        }
    }
    #[inline]
    fn buffer(&mut self, index: usize, buffer: Id, offset: usize) {
        let (previous, old) = self.cache.buffers[index];
        unsafe {
            if previous != buffer {
                send3::<(), _, _, _>(self.enc, self.s.vbuffer, buffer, offset, index);
            } else if old != offset {
                send2::<(), _, _>(self.enc, self.s.offset, offset, index);
            }
        }
        self.cache.buffers[index] = (buffer, offset);
        if self.cache.camera.is_some_and(|(i, _)| i == index) {
            self.cache.camera = None;
        }
    }
    #[inline]
    fn camera(&mut self, index: usize, camera: u8) {
        let i = if (camera as usize) < self.cameras.len() {
            camera as usize
        } else {
            usize::MAX
        };
        if self.cache.camera != Some((index, i)) {
            let m = self.cameras.get(i).unwrap_or(self.projection);
            unsafe {
                send3::<(), _, _, _>(
                    self.enc,
                    self.s.vbytes,
                    m.as_ptr().cast::<c_void>(),
                    size_of_val(m),
                    index,
                );
            }
            self.cache.camera = Some((index, i));
            if index < 2 {
                self.cache.buffers[index] = (ptr::null_mut(), 0);
            }
        }
    }
    #[inline]
    fn texture(&mut self, index: usize, id: Id) {
        if self.cache.textures[index] != id {
            unsafe {
                send2::<(), _, _>(self.enc, self.s.ftexture, id, index);
            }
            self.cache.textures[index] = id;
        }
    }
    #[inline]
    fn sampler(&mut self, index: usize, sampler: Sampler) {
        let id = self.p.samplers[sampler.slot()].id();
        if self.cache.samplers[index] != id {
            unsafe {
                send2::<(), _, _>(self.enc, self.s.fsampler, id, index);
            }
            self.cache.samplers[index] = id;
        }
    }
    #[inline]
    fn draw(&self, start: u32, count: u32, instances: u32) {
        unsafe {
            send4::<(), _, _, _, _>(
                self.enc,
                self.s.draw,
                TRIANGLE,
                start as usize,
                count as usize,
                instances as usize,
            );
        }
    }
    fn record(mut self, ops: &[DrawOp]) -> u64 {
        let mut vertices = 0u64;
        for op in ops {
            match *op {
                DrawOp::Sprite(r) => {
                    if r.count == 0 {
                        continue;
                    }
                    let Some(t) = self.resolve(r.texture) else {
                        continue;
                    };
                    vertices = vertices.saturating_add(4 * u64::from(r.count));
                    self.pipeline(self.p.sprite_pipeline(
                        t.yuv(),
                        r.blend,
                        self.alpha,
                        self.indexed,
                    ));
                    self.depth(Depth::Off);
                    self.cull(2);
                    self.buffer(
                        0,
                        self.streams.sprites.buffer.id(),
                        r.first as usize * size_of::<Sprite>(),
                    );
                    self.camera(1, r.camera);
                    self.texture(0, t.planes[0]);
                    if t.yuv() {
                        self.texture(1, t.planes[1]);
                        self.texture(2, t.planes[2]);
                        if self.cache.yuv != t.planes[0] {
                            unsafe {
                                send3::<(), _, _, _>(
                                    self.enc,
                                    self.ss.fbytes,
                                    t.levels.as_ptr().cast::<c_void>(),
                                    size_of_val(&t.levels),
                                    0usize,
                                );
                                send3::<(), _, _, _>(
                                    self.enc,
                                    self.ss.fbytes,
                                    t.coeffs.as_ptr().cast::<c_void>(),
                                    size_of_val(&t.coeffs),
                                    1usize,
                                );
                            }
                            self.cache.yuv = t.planes[0];
                        }
                    }
                    self.sampler(0, r.texture.sampler(t.sampler, false, MeshSampler::Texture));
                    if self.indexed {
                        let i = self.p.indices.as_ref().expect("indexed sprite buffer");
                        unsafe {
                            send6::<(), _, _, _, _, _, _>(
                                self.enc,
                                self.s.indexed,
                                TRIANGLE,
                                6usize,
                                UINT16,
                                i.id(),
                                0usize,
                                r.count as usize,
                            );
                        }
                    } else {
                        self.draw(0, 6, r.count);
                    }
                }
                DrawOp::Mesh(r) => {
                    if r.count == 0 {
                        continue;
                    }
                    vertices = vertices.saturating_add(u64::from(r.count));
                    self.pipeline(self.p.pipeline(2, r.blend, self.alpha));
                    self.depth(Depth::Off);
                    self.cull(0);
                    self.buffer(0, self.streams.mesh.buffer.id(), 0);
                    self.camera(1, r.camera);
                    self.draw(r.first, r.count, 1);
                }
                DrawOp::Textured(r) => {
                    if r.clear_depth {
                        self.pipeline(self.p.clear.id());
                        self.depth(Depth::Write);
                        self.cull(0);
                        self.draw(0, 3, 1);
                    }
                    let (buffer, start, count) = match r.geometry {
                        sc::Geometry::Transient { first, count } => {
                            (self.streams.vertices.buffer.id(), first, count)
                        }
                        sc::Geometry::Retained(id) => {
                            let g = &self.retained[id.0 as usize];
                            (g.store.buffer.id(), 0, g.count)
                        }
                    };
                    if r.count == 0 || count == 0 {
                        continue;
                    }
                    let Some(t) = self.resolve(r.texture) else {
                        continue;
                    };
                    let additive = self.resolve(r.additive).unwrap_or(t);
                    self.pipeline(self.p.pipeline(3, r.blend, self.alpha));
                    self.depth(r.depth);
                    self.cull(if r.depth.tests() { 2 } else { 0 });
                    self.buffer(0, buffer, 0);
                    self.buffer(
                        1,
                        self.streams.instances.buffer.id(),
                        r.first as usize * size_of::<sc::TexturedInstance>(),
                    );
                    self.camera(2, r.camera);
                    self.texture(0, t.planes[0]);
                    self.texture(1, additive.planes[0]);
                    self.sampler(0, r.texture.sampler(t.sampler, true, r.sampler));
                    self.sampler(
                        1,
                        r.additive
                            .sampler(additive.sampler, true, MeshSampler::DefaultRepeat),
                    );
                    self.draw(start, count, r.count);
                    vertices = vertices.saturating_add(u64::from(count / 3) * u64::from(r.count));
                }
            }
        }
        unsafe {
            send0::<()>(self.enc, self.s.end);
        }
        vertices
    }
}
/// Complete ordered Metal scene path. Independent of the compact atlas
/// renderer, but shares its native ABI, synchronization and surface helpers.
pub struct SceneRenderer {
    surface: Surface,
    device: Obj,
    queue: Obj,
    s: super::Sels,
    ss: Sels,
    config: SceneConfig,
    name: String,
    pipelines: Pipelines,
    pass: ScenePass,
    slots: Vec<SceneSlot>,
    textures: Textures,
    pending: PendingUploads,
    targets: Vec<Target>,
    retained: Vec<Retained>,
    retained_bytes: usize,
    next: usize,
    serial: u64,
    completed_serial: u64,
    capture: Option<Capture>,
    poisoned: bool,
    _thread: PhantomData<Rc<()>>,
}
impl SceneRenderer {
    pub fn new_offscreen(config: SceneConfig) -> Result<Self> {
        Self::new(config, None)
    }
    /// # Safety
    /// View must be a live, dedicated NSView on the AppKit main thread. Keep
    /// its enclosing window alive and pump AppKit until this renderer drops.
    pub unsafe fn new_view(view: *mut c_void, scale: f64, config: SceneConfig) -> Result<Self> {
        Self::new(config, Some((view, scale)))
    }
    fn new(c: SceneConfig, view: Option<(Id, f64)>) -> Result<Self> {
        let _ = validate_config(
            c.surface,
            &Atlas {
                width: 1,
                height: 1,
                rgba: &[255; 4],
            },
        )?;
        for n in [c.max_targets, c.max_textures, c.max_retained_geometries] {
            if n > u32::MAX as usize {
                return Err(Error::Invalid("resource count"));
            }
        }
        if c.max_upload_bytes > isize::MAX as usize {
            return Err(Error::Invalid("upload capacity"));
        }
        let _pool = Pool::new();
        let s = super::Sels::new();
        let ss = Sels::new();
        let device = unsafe { Obj::owned(MTLCreateSystemDefaultDevice(), "Metal device")? };
        let d = device.id();
        let name = objc::describe(unsafe { send0(d, objc::sel(c"name")) });
        let queue = unsafe {
            Obj::owned(
                send1(
                    d,
                    objc::sel(c"newCommandQueueWithMaxCommandBufferCount:"),
                    c.surface.slots,
                ),
                "scene command queue",
            )?
        };
        let pipelines = Pipelines::new(d, c.surface.geometry, c.adaptive_geometry)?;
        let pass = ScenePass::new(&ss)?;
        let surface = if let Some((view, scale)) = view {
            attach(d, view, scale, c.surface, &s)?
        } else {
            Surface::Offscreen
        };
        let mut slots = Vec::with_capacity(c.surface.slots);
        for _ in 0..c.surface.slots {
            let (color, depth) = attachments(
                d,
                c.surface.width,
                c.surface.height,
                surface.layer().is_none(),
            )?;
            slots.push(SceneSlot {
                streams: Streams::new(d, c, &s)?,
                pending_staging: None,
                color,
                depth,
                command: None,
                serial: 0,
            });
        }
        Ok(Self {
            surface,
            device,
            queue,
            s,
            ss,
            config: c,
            name,
            pipelines,
            pass,
            slots,
            textures: Textures::new(c.max_textures),
            pending: PendingUploads::default(),
            targets: Vec::with_capacity(c.max_targets),
            retained: Vec::with_capacity(c.max_retained_geometries),
            retained_bytes: 0,
            next: 0,
            serial: 0,
            completed_serial: 0,
            capture: None,
            poisoned: false,
            _thread: PhantomData,
        })
    }
    pub fn completed_serial(&self) -> u64 {
        self.completed_serial
    }
    pub fn submitted_serial(&self) -> u64 {
        self.serial
    }
    pub fn device(&self) -> &str {
        &self.name
    }
    pub fn acquire_stats(&self) -> AcquireStats {
        self.surface.acquire_stats()
    }
    /// Optional late preflight, independent of scene generation or audio.
    /// At most one worker acquire is in flight; direct/offscreen/suspended
    /// rendering does not wait here.
    pub fn prepare_drawable(&self) {
        if self.config.surface.width != 0
            && self.config.surface.height != 0
            && !self.poisoned
            && self.surface.has_worker()
            && self.slots[self.next]
                .command
                .as_ref()
                .is_none_or(|cmd| unsafe { send0::<usize>(cmd.id(), self.s.status) } == COMPLETED)
        {
            self.surface.begin_acquire();
        }
    }
    pub fn poll_presented(&self, out: &mut [PresentedSample]) -> PresentationStats {
        self.surface.poll_presented(out)
    }
    pub fn take_capture(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        self.capture.take().map(|x| (x.width, x.height, x.rgba))
    }
    pub fn create_texture(&mut self, data: TextureData<'_>, sampler: Sampler) -> Result<TextureId> {
        let shape = data.shape()?;
        let n = data.upload_end(0)?;
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        if !self.textures.has_capacity() {
            return Err(Error::Invalid("texture capacity"));
        }
        let _pool = Pool::new();
        let d = self.device.id();
        let s = &self.s;
        // Cold resource admission. Frame updates instead reuse each slot's
        // persistent staging allocation in the same render command.
        let mut image = Images::new(d, shape, sampler)?;
        let store = Store::new(d, n.max(4), s)?;
        let cmd = command(self.queue.id(), s)?;
        let blit = encoder(cmd, s)?;
        upload_image(blit, s, &self.ss, &store, &mut 0, &mut image, data, true);
        unsafe {
            send0::<()>(blit, s.end);
            send0::<()>(cmd, s.commit);
            send0::<()>(cmd, s.wait);
        }
        check_command(cmd, s)?;
        self.textures.insert(image)
    }
    /// Grow at the high-water mark, without modifying in-flight allocations.
    /// Metal commands retain their old buffers until retirement.
    pub fn reserve_frame(
        &mut self,
        sprites: usize,
        mesh: usize,
        vertices: usize,
        instances: usize,
        targets: usize,
    ) -> Result<()> {
        if sprites <= self.config.surface.max_sprites
            && mesh <= self.config.max_mesh_vertices
            && vertices <= self.config.max_textured_vertices
            && instances <= self.config.max_textured_instances
            && targets <= self.config.max_targets
        {
            return Ok(());
        }
        let _pool = Pool::new();
        macro_rules! grow {
            ($n:expr,$limit:expr,$field:ident,$ty:ty) => {
                if $n > $limit {
                    let capacity = growth($n)?;
                    let size = bytes::<$ty>(capacity)?;
                    for slot in &mut self.slots {
                        if slot.streams.$field.capacity < size {
                            slot.streams.$field = Store::new(self.device.id(), size, &self.s)?;
                        }
                    }
                    $limit = capacity;
                }
            };
        }
        grow!(sprites, self.config.surface.max_sprites, sprites, Sprite);
        grow!(mesh, self.config.max_mesh_vertices, mesh, sc::MeshVertex);
        grow!(
            vertices,
            self.config.max_textured_vertices,
            vertices,
            sc::TexturedVertex
        );
        grow!(
            instances,
            self.config.max_textured_instances,
            instances,
            sc::TexturedInstance
        );
        if targets > self.config.max_targets {
            let n = growth(targets)?;
            self.targets
                .try_reserve_exact(n - self.targets.len())
                .map_err(|_| Error::Unavailable("target arena"))?;
            self.config.max_targets = n;
        }
        Ok(())
    }
    pub fn reserve_texture_slots(&mut self, additional: usize) -> Result<()> {
        self.textures.reserve(additional)
    }
    /// Stage an update once; it will be applied before the next accepted draw.
    pub fn queue_texture_update(&mut self, update: sc::TextureUpdate<'_>) -> Result<()> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        let shape = update.data.shape()?;
        if self
            .textures
            .get(update.texture)
            .ok_or(Error::Invalid("stale update texture"))?
            .shape
            != shape
        {
            return Err(Error::Invalid("update shape mismatch"));
        }
        self.pending.queue(self.device.id(), &self.s, update, shape)
    }
    /// Initial asset admission uses the same batched transfer path as updates.
    /// The next accepted frame consumes the batch without per-image waits.
    pub fn create_texture_deferred(
        &mut self,
        data: TextureData<'_>,
        sampler: Sampler,
    ) -> Result<TextureId> {
        let shape = data.shape()?;
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        if !self.textures.has_capacity() {
            return Err(Error::Invalid("texture capacity"));
        }
        if self.serial == 0
            && self.pending.used != 0
            && data.upload_end(self.pending.used)? > 16 * 1024 * 1024
        {
            self.flush_pending()?;
        }
        let _pool = Pool::new();
        let image = Images::new(self.device.id(), shape, sampler)?;
        let id = self.textures.insert(image)?;
        if let Err(e) = self.queue_texture_update(sc::TextureUpdate { texture: id, data }) {
            self.textures.delete(id)?;
            return Err(e);
        }
        Ok(id)
    }
    pub fn delete_texture(&mut self, id: TextureId) -> Result<()> {
        self.textures.delete(id)?;
        self.pending.remove(id);
        Ok(())
    }
    pub fn retain_geometry(&mut self, v: &[sc::TexturedVertex]) -> Result<GeometryId> {
        let n = bytes::<sc::TexturedVertex>(v.len())?;
        let total = self
            .retained_bytes
            .checked_add(n)
            .ok_or(Error::Invalid("geometry size"))?;
        if self.retained.len() >= self.config.max_retained_geometries
            || total > self.config.max_retained_bytes
        {
            return Err(Error::Invalid("retained geometry capacity"));
        }
        let _pool = Pool::new();
        let store = Store::new(self.device.id(), n, &self.s)?;
        unsafe {
            ptr::copy_nonoverlapping(v.as_ptr().cast::<u8>(), store.contents, size_of_val(v));
        }
        let id = GeometryId(self.retained.len() as u32);
        self.retained.push(Retained {
            store,
            count: v.len() as u32,
        });
        self.retained_bytes = total;
        Ok(id)
    }
    pub fn wait_idle(&mut self) -> Result<()> {
        let _pool = Pool::new();
        let mut result = Ok(());
        for slot in &mut self.slots {
            if let Some(c) = slot.command.take() {
                unsafe {
                    send0::<()>(c.id(), self.s.wait);
                }
                if let Err(e) = check_command(c.id(), &self.s) {
                    self.poisoned = true;
                    if result.is_ok() {
                        result = Err(e);
                    }
                } else {
                    self.completed_serial = self.completed_serial.max(slot.serial);
                }
            }
        }
        self.surface.quiesce();
        result?;
        if !self.poisoned {
            self.flush_pending()?;
        }
        Ok(())
    }
    // Cold asset admission and explicit idle calls can drain a batch.
    // Live frame updates instead ride the next render command.
    fn flush_pending(&mut self) -> Result<()> {
        if self.pending.records.is_empty() {
            return Ok(());
        }
        let _pool = Pool::new();
        self.poisoned = true;
        let cmd = command(self.queue.id(), &self.s)?;
        let blit = encoder(cmd, &self.s)?;
        self.pending
            .encode(blit, &self.s, &self.ss, &mut self.textures);
        unsafe {
            send0::<()>(blit, self.s.end);
            send0::<()>(cmd, self.s.commit);
            send0::<()>(cmd, self.s.wait);
        }
        check_command(cmd, &self.s)?;
        self.pending.clear();
        self.poisoned = false;
        Ok(())
    }
    pub fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        if extent_bytes(w, h).is_none() {
            return Err(Error::Invalid("extent"));
        }
        if (w, h) == (self.config.surface.width, self.config.surface.height) {
            return Ok(());
        }
        self.wait_idle()?;
        let _pool = Pool::new();
        let a = (0..self.slots.len())
            .map(|_| attachments(self.device.id(), w, h, self.surface.layer().is_none()))
            .collect::<Result<Vec<_>>>()?;
        for (slot, (color, depth)) in self.slots.iter_mut().zip(a) {
            slot.color = color;
            slot.depth = depth;
        }
        self.surface.set_size(w, h, &self.s);
        self.config.surface.width = w;
        self.config.surface.height = h;
        Ok(())
    }
    /// Update the view's backing scale on a monitor/DPI change. Reapply the
    /// requested drawable pixels rather than accepting a new implicit extent.
    pub fn set_view_scale(&mut self, scale: f64) -> Result<()> {
        if !scale.is_finite() || scale <= 0. {
            return Err(Error::Invalid("view scale"));
        }
        if let Some(layer) = self.surface.layer() {
            self.surface.quiesce();
            unsafe {
                send1::<(), _>(layer, objc::sel(c"setContentsScale:"), scale);
            }
            self.surface.set_size(
                self.config.surface.width,
                self.config.surface.height,
                &self.s,
            );
        }
        Ok(())
    }
    pub fn set_vsync(&mut self, enabled: bool) -> Result<()> {
        if enabled == self.config.surface.vsync {
            return Ok(());
        }
        if let Some(l) = self.surface.layer() {
            if !objc::responds(l, self.s.vsync) {
                return Err(Error::Unavailable("Metal VSync"));
            }
            self.surface.quiesce();
            unsafe {
                send1::<(), _>(l, self.s.vsync, u8::from(enabled));
            }
        }
        self.config.surface.vsync = enabled;
        Ok(())
    }
    fn targets_match(&self, targets: &[OffscreenPass<'_>]) -> bool {
        self.targets.len() == targets.len()
            && self.targets.iter().zip(targets).all(|(a, b)| {
                a.handle == b.handle && a.width == b.width.max(1) && a.height == b.height.max(1)
            })
    }
    fn validate_targets(&self, targets: &[OffscreenPass<'_>]) -> Result<()> {
        // An identical ordered set has already passed uniqueness and extent
        // checks. No quadratic duplicate scan in steady-state graph draws.
        if self.targets_match(targets) {
            return Ok(());
        }
        if targets.len() > self.config.max_targets {
            return Err(Error::Invalid("target capacity"));
        }
        for (i, t) in targets.iter().enumerate() {
            if t.handle == 0
                || extent_bytes(t.width.max(1), t.height.max(1)).is_none()
                || targets[..i].iter().any(|p| p.handle == t.handle)
            {
                return Err(Error::Invalid("target handle or extent"));
            }
        }
        Ok(())
    }
    fn ensure_targets(&mut self, targets: &[OffscreenPass<'_>]) -> Result<()> {
        if self.targets_match(targets) {
            return Ok(());
        }
        // Reuse surviving targets with matching handle and extent, allocating
        // only newly added or resized targets. Metal command buffers retain
        // dropped targets through completion without a render-thread wait.
        let mut old = std::mem::take(&mut self.targets);
        let mut new = Vec::with_capacity(self.config.max_targets);
        for t in targets {
            let (w, h) = (t.width.max(1), t.height.max(1));
            if let Some(pos) = old
                .iter()
                .position(|existing| existing.handle == t.handle && existing.width == w && existing.height == h)
            {
                new.push(old.swap_remove(pos));
            } else {
                new.push(Target::new(self.device.id(), t)?);
            }
        }
        self.targets = new;
        Ok(())
    }
    pub fn prepare_targets(&mut self, targets: &[OffscreenPass<'_>]) -> Result<()> {
        self.validate_targets(targets)?;
        let _pool = Pool::new();
        self.ensure_targets(targets)
    }
    fn validate(&self, f: &SceneFrame<'_>) -> Result<u64> {
        let c = self.config;
        if f.sprites.len() > c.surface.max_sprites
            || f.mesh.len() > c.max_mesh_vertices
            || f.textured_vertices.len() > c.max_textured_vertices
            || f.textured_instances.len() > c.max_textured_instances
        {
            return Err(Error::Invalid("scene stream capacity"));
        }
        self.validate_targets(f.targets)?;
        let mut end = 0;
        for u in f.updates {
            let t = self
                .textures
                .get(u.texture)
                .ok_or(Error::Invalid("stale update texture"))?;
            if t.shape != u.data.shape()? {
                return Err(Error::Invalid("update shape mismatch"));
            }
            end = u.data.upload_end(end)?;
        }
        if end > c.max_upload_bytes {
            return Err(Error::Invalid("texture staging capacity"));
        }
        let mut sprites = 0u64;
        let check_ref = |r: TextureRef, target: u64| -> Result<()> {
            match r {
                TextureRef::Image(id) if self.textures.get(id).is_none() => {
                    Err(Error::Invalid("stale draw texture"))
                }
                TextureRef::Target { handle, .. } if handle == target => {
                    Err(Error::Invalid("target self sampling"))
                }
                _ => Ok(()),
            }
        };
        for (ops, target) in f
            .targets
            .iter()
            .map(|t| (t.ops, t.handle))
            .chain(std::iter::once((f.ops, 0)))
        {
            for op in ops {
                match *op {
                    DrawOp::Sprite(r) => {
                        if !sc::valid_range(r.first, r.count, f.sprites.len()) {
                            return Err(Error::Invalid("sprite run range"));
                        }
                        check_ref(r.texture, target)?;
                        sprites = sprites.saturating_add(u64::from(r.count));
                    }
                    DrawOp::Mesh(r) => {
                        if !sc::valid_range(r.first, r.count, f.mesh.len()) {
                            return Err(Error::Invalid("mesh range"));
                        }
                    }
                    DrawOp::Textured(r) => {
                        if !sc::valid_range(r.first, r.count, f.textured_instances.len()) {
                            return Err(Error::Invalid("model instance range"));
                        }
                        match r.geometry {
                            sc::Geometry::Transient { first, count }
                                if !sc::valid_range(first, count, f.textured_vertices.len()) =>
                            {
                                return Err(Error::Invalid("model vertex range"));
                            }
                            sc::Geometry::Retained(id) if id.0 as usize >= self.retained.len() => {
                                return Err(Error::Invalid("retained geometry ID"));
                            }
                            _ => {}
                        }
                        check_ref(r.texture, target)?;
                        check_ref(r.additive, target)?;
                    }
                }
            }
        }
        Ok(sprites)
    }
    /// Submit the current ordered scene if its upload slot is available by
    /// the caller's deadline. This bounds slot reuse and worker acquisition,
    /// not arbitrary driver or compositor calls. Deferred submissions consume no image
    /// updates. Callers sample current song time on each new attempt.
    /// Synchronous capture is a diagnostic operation, not the hot path.
    pub fn draw(
        &mut self,
        f: &SceneFrame<'_>,
        deadline: Instant,
        capture: bool,
    ) -> Result<FrameOutcome> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        let count = self.validate(f)?;
        if capture && self.surface.layer().is_some() && !self.config.surface.capture {
            return Err(Error::Invalid("capture not enabled"));
        }
        if self.config.surface.width == 0 || self.config.surface.height == 0 {
            return Ok(FrameOutcome::Deferred {
                reason: DeferredReason::Suspended,
                wait_ns: 0,
                acquire_ns: 0,
            });
        }
        let _pool = Pool::new();
        let i = self.next;
        let start = Instant::now();
        let mut retired_serial = None;
        let mut retired_gpu_ns = None;
        if let Some(cmd) = &self.slots[i].command {
            match retire(cmd.id(), &self.s, deadline, self.config.surface.wait) {
                Ok(true) => {}
                Ok(false) => {
                    return Ok(FrameOutcome::Deferred {
                        reason: DeferredReason::GpuBusy,
                        wait_ns: ns(start.elapsed()),
                        acquire_ns: 0,
                    });
                }
                Err(e) => {
                    self.poisoned = true;
                    return Err(e);
                }
            }
            if self.config.surface.gpu_timing
                && objc::responds(cmd.id(), self.s.gpu_start)
                && objc::responds(cmd.id(), self.s.gpu_end)
            {
                let a: f64 = unsafe { send0(cmd.id(), self.s.gpu_start) };
                let b: f64 = unsafe { send0(cmd.id(), self.s.gpu_end) };
                if a > 0. && b >= a {
                    retired_gpu_ns = Some(((b - a) * 1e9) as u64);
                }
            }
            retired_serial = Some(self.slots[i].serial);
            self.completed_serial = self.completed_serial.max(self.slots[i].serial);
            self.slots[i].command = None;
        }
        let wait_ns = ns(start.elapsed());
        self.surface.begin_acquire();
        let start = Instant::now();
        self.slots[i].streams.upload(f);
        let upload_ns = ns(start.elapsed());
        let start = Instant::now();
        let lease = match self
            .surface
            .acquire(deadline, self.config.surface.wait, &self.s)
        {
            Ok(lease) => lease,
            Err(reason) => {
                return Ok(FrameOutcome::Deferred {
                    reason,
                    wait_ns,
                    acquire_ns: ns(start.elapsed()),
                });
            }
        };
        let drawable = lease.id();
        let drawable_worker_ns = lease.worker_ns;
        let drawable_held_ns = lease.held_ns;
        let color: Id = if drawable.is_null() {
            self.slots[i]
                .color
                .as_ref()
                .ok_or(Error::Unavailable("offscreen color"))?
                .id()
        } else {
            unsafe { send0(drawable, self.s.texture) }
        };
        if color.is_null() {
            return Err(Error::Unavailable("drawable texture"));
        }
        // The native layer can briefly return an old-size drawable during a
        // resize or backing-scale change. Do not pair it with the new depth
        // allocation, and do not consume texture updates on a deferred draw.
        let extent = if drawable.is_null() {
            (
                self.config.surface.width as usize,
                self.config.surface.height as usize,
            )
        } else {
            unsafe {
                (
                    send0::<usize>(color, self.s.width),
                    send0::<usize>(color, self.s.height),
                )
            }
        };
        if extent
            != (
                self.config.surface.width as usize,
                self.config.surface.height as usize,
            )
        {
            return Ok(FrameOutcome::Deferred {
                reason: DeferredReason::DrawableUnavailable,
                wait_ns,
                acquire_ns: ns(start.elapsed()),
            });
        }
        let acquire_ns = ns(start.elapsed());
        let start = Instant::now();
        self.ensure_targets(f.targets)?;
        // If recording fails after a CPU metadata change, this stream is no
        // longer recoverable without reinitializing. Successful commit clears
        // the guard; invalid/deferred frames above never touch image metadata.
        self.poisoned = true;
        let s = &self.s;
        let ss = &self.ss;
        let streams = &self.slots[i].streams;
        let indexed = if self.config.adaptive_geometry {
            !f.targets.is_empty()
        } else {
            self.config.surface.geometry == Geometry::Indexed
        };
        let cmd = command(self.queue.id(), s)?;
        if !f.updates.is_empty() || !self.pending.records.is_empty() {
            let blit = encoder(cmd, s)?;
            self.pending.encode(blit, s, ss, &mut self.textures);
            let mut offset = 0;
            for u in f.updates {
                upload_image(
                    blit,
                    s,
                    ss,
                    &streams.staging,
                    &mut offset,
                    self.textures.get_mut(u.texture).expect("validated update"),
                    u.data,
                    true,
                );
            }
            unsafe {
                send0::<()>(blit, s.end);
            }
        }
        // Native Metal allocates private targets without initialization.
        // A forward reference during the first frame of a new ordered target
        // set can otherwise sample unspecified allocation contents. Clear
        // only new targets which will actually be read before their first
        // pass; ordinary ordered chains incur no extra GPU pass.
        for (j, t) in f.targets.iter().enumerate() {
            if !self.targets[j].initialized
                && f.targets[..j]
                    .iter()
                    .any(|p| samples_target(p.ops, t.handle))
            {
                let target = &self.targets[j];
                let enc = self.pass.begin(
                    cmd,
                    target.color.id(),
                    target.depth.id(),
                    [0., 0., 0., f32::from(!t.alpha)],
                    false,
                    s,
                    ss,
                )?;
                unsafe {
                    send0::<()>(enc, s.end);
                }
                self.targets[j].initialized = true;
            }
        }
        let mut vertices = 0u64;
        for (j, t) in f.targets.iter().enumerate() {
            let target = &self.targets[j];
            let enc = self.pass.begin(
                cmd,
                target.color.id(),
                target.depth.id(),
                [0., 0., 0., f32::from(!t.alpha)],
                t.preserve && target.initialized,
                s,
                ss,
            )?;
            vertices = vertices.saturating_add(
                Recorder {
                    enc,
                    s,
                    ss,
                    p: &self.pipelines,
                    streams,
                    textures: &self.textures,
                    targets: &self.targets,
                    retained: &self.retained,
                    cameras: t.cameras,
                    projection: &f.projection,
                    alpha: t.alpha,
                    indexed,
                    cache: Bindings::default(),
                }
                .record(t.ops),
            );
            self.targets[j].initialized = true;
        }
        let enc = self.pass.begin(
            cmd,
            color,
            self.slots[i]
                .depth
                .as_ref()
                .ok_or(Error::Unavailable("depth target"))?
                .id(),
            f.clear_color,
            false,
            s,
            ss,
        )?;
        vertices = vertices.saturating_add(
            Recorder {
                enc,
                s,
                ss,
                p: &self.pipelines,
                streams,
                textures: &self.textures,
                targets: &self.targets,
                retained: &self.retained,
                cameras: f.cameras,
                projection: &f.projection,
                alpha: true,
                indexed,
                cache: Bindings::default(),
            }
            .record(f.ops),
        );
        let screenshot = if capture {
            let w = u32::try_from(extent.0).map_err(|_| Error::Invalid("capture extent"))?;
            let h = u32::try_from(extent.1).map_err(|_| Error::Invalid("capture extent"))?;
            let row = row_bytes(w)?;
            let n = row
                .checked_mul(h as usize)
                .filter(|&n| n <= isize::MAX as usize)
                .ok_or(Error::Invalid("capture size"))?;
            let staging = Store::new(self.device.id(), n, s)?;
            let blit = encoder(cmd, s)?;
            unsafe {
                send9::<(), _, _, _, _, _, _, _, _, _>(
                    blit,
                    s.read,
                    color,
                    0usize,
                    0usize,
                    ORIGIN,
                    size(w, h),
                    staging.buffer.id(),
                    0usize,
                    row,
                    n,
                );
                send0::<()>(blit, s.end);
            }
            Some((staging, w, h, row))
        } else {
            None
        };
        let record_ns = ns(start.elapsed());
        let start = Instant::now();
        let serial = self
            .serial
            .checked_add(1)
            .ok_or(Error::Invalid("serial overflow"))?;
        let retained = unsafe { Obj::retained(cmd, "scene in-flight command")? };
        if !drawable.is_null() {
            self.surface.register_present(drawable, serial);
        }
        unsafe {
            if !drawable.is_null() {
                send1::<(), _>(cmd, s.present, drawable);
            }
            send0::<()>(cmd, s.commit);
        }
        if !self.pending.records.is_empty() {
            std::mem::swap(&mut self.pending.store, &mut self.slots[i].pending_staging);
            self.pending.clear();
        }
        self.slots[i].command = Some(retained);
        self.slots[i].serial = serial;
        self.serial = serial;
        self.next = (i + 1) % self.slots.len();
        self.poisoned = false;
        drop(lease);
        let submit_ns = ns(start.elapsed());
        if let Some((staging, w, h, row)) = screenshot {
            unsafe {
                send0::<()>(cmd, s.wait);
            }
            if let Err(e) = check_command(cmd, s) {
                self.poisoned = true;
                return Err(e);
            }
            let mut rgba = vec![0; extent_bytes(w, h).ok_or(Error::Invalid("capture extent"))?];
            for y in 0..h as usize {
                let src = unsafe {
                    std::slice::from_raw_parts(staging.contents.add(y * row), w as usize * 4)
                };
                let dst = &mut rgba[y * w as usize * 4..(y + 1) * w as usize * 4];
                for (p, d) in src
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst.as_chunks_mut::<4>().0)
                {
                    *d = [p[2], p[1], p[0], p[3]];
                }
            }
            self.capture = Some(Capture {
                width: w,
                height: h,
                rgba,
            });
        }
        Ok(FrameOutcome::Submitted(FrameReport {
            serial,
            slot: i,
            sprites: count,
            vertices,
            wait_ns,
            upload_ns,
            acquire_ns,
            drawable_worker_ns,
            drawable_held_ns,
            record_ns,
            submit_ns,
            retired_serial,
            retired_gpu_ns,
        }))
    }
}
impl Drop for SceneRenderer {
    fn drop(&mut self) {
        let _ = self.wait_idle();
    }
}
