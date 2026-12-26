//! Painter-order recorder: state caches apply only actual changes.
use super::*;

#[derive(Default)]
pub(super) struct Bindings {
    kind: Option<usize>,
    ps: Option<usize>,
    blend: Option<usize>,
    depth: Option<usize>,
    camera: Option<(Raw, usize)>,
    vertex: [Raw; 2],
    pub(super) views: [Raw; 3],
    samplers: [Raw; 2],
    yuv: Raw,
    viewport: [u32; 2],
}
pub(super) struct Recorder<'a> {
    ctx: &'a Com,
    context1: Option<&'a Com>,
    programs: &'a Programs,
    slot: &'a SceneSlot,
    textures: &'a Textures,
    targets: &'a [OffscreenTarget],
    retained: &'a [Retained],
    retained_buffer: Raw,
    cache: &'a mut Bindings,
    geometry: Geometry,
}
impl<'a> Recorder<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        ctx: &'a Com,
        context1: Option<&'a Com>,
        programs: &'a Programs,
        slot: &'a SceneSlot,
        textures: &'a Textures,
        targets: &'a [OffscreenTarget],
        retained: &'a [Retained],
        retained_buffer: Raw,
        cache: &'a mut Bindings,
        geometry: Geometry,
    ) -> Self {
        Self {
            ctx,
            context1,
            programs,
            slot,
            textures,
            targets,
            retained,
            retained_buffer,
            cache,
            geometry,
        }
    }
    fn resolve(&self, r: TextureRef) -> Option<Bound<'a>> {
        match r {
            TextureRef::Image(id) => self.textures.get(id).map(Image::bound),
            TextureRef::Target { handle, .. } => self
                .targets
                .iter()
                .find(|t| t.handle == handle)
                .map(OffscreenTarget::bound),
            TextureRef::Missing => None,
        }
    }
    fn kind(&mut self, kind: usize, ps: usize) {
        let ctx = self.ctx;
        if self.cache.kind != Some(kind) {
            call!(ctx,17,(Raw)->(),self.programs.layouts[kind].raw());
            call!(ctx,11,(Raw,*const Raw,u32)->(),self.programs.vs[kind].raw(),ptr::null(),0);
            call!(ctx,24,(u32)->(),if kind==0&&self.geometry==Geometry::Strip{5}else{4});
            self.cache.kind = Some(kind);
            // Only slot 0 changes stride across Sprite/Mesh/Textured; slot 1
            // is exclusive to Textured instances and remains valid on the IA stage.
            self.cache.vertex[0] = ptr::null_mut();
        }
        if self.cache.ps != Some(ps) {
            call!(ctx,9,(Raw,*const Raw,u32)->(),self.programs.ps[ps].raw(),ptr::null(),0);
            self.cache.ps = Some(ps);
        }
    }
    fn blend(&mut self, mode: Blend, alpha: bool) {
        let i = mode as usize + if alpha { 0 } else { 5 };
        if self.cache.blend != Some(i) {
            call!(self.ctx,35,(Raw,*const f32,u32)->(),self.programs.blends[i].raw(),ptr::null(),u32::MAX);
            self.cache.blend = Some(i);
        }
    }
    fn depth(&mut self, mode: Depth) {
        let i = mode as usize;
        if self.cache.depth != Some(i) {
            call!(self.ctx,36,(Raw,u32)->(),self.programs.depth[i].raw(),0);
            self.cache.depth = Some(i);
        }
    }
    fn camera(&mut self, index: usize) {
        let key = self.slot.cameras.key(index);
        if self.cache.camera != Some(key) {
            self.slot.cameras.bind(self.ctx, self.context1, index);
            self.cache.camera = Some(key);
        }
    }
    fn vertex(&mut self, v: Raw, stride: u32, instance: Option<Raw>) {
        if let Some(i) = instance
            && self.cache.vertex[1] != i
        {
            let buffers = [v, i];
            let strides = [stride, size_of::<sc::TexturedInstance>() as u32];
            call!(self.ctx,18,(u32,u32,*const Raw,*const u32,*const u32)->(),
                0,2,buffers.as_ptr(),strides.as_ptr(),[0u32;2].as_ptr());
            self.cache.vertex = buffers;
            return;
        }
        if self.cache.vertex[0] != v {
            call!(self.ctx,18,(u32,u32,*const Raw,*const u32,*const u32)->(),0,1,&v,&stride,&0);
            self.cache.vertex[0] = v;
        }
    }
    fn views(&mut self, views: [Raw; 3]) {
        if self.cache.views != views {
            if self.cache.views[1] == views[1] && self.cache.views[2] == views[2] {
                call!(self.ctx,8,(u32,u32,*const Raw)->(),0,1,views.as_ptr());
            } else {
                call!(self.ctx,8,(u32,u32,*const Raw)->(),0,3,views.as_ptr());
            }
            self.cache.views = views;
        }
    }
    fn sampler(&mut self, slot: usize, s: Sampler) {
        let b = self.programs.samplers[s.slot()].raw();
        if self.cache.samplers[slot] != b {
            call!(self.ctx,10,(u32,u32,*const Raw)->(),slot as u32,1,&b);
            self.cache.samplers[slot] = b;
        }
    }
    fn yuv(&mut self, c: Raw) {
        if self.cache.yuv != c {
            call!(self.ctx,16,(u32,u32,*const Raw)->(),0,1,&c);
            self.cache.yuv = c;
        }
    }
    pub(super) fn begin(
        &mut self,
        rtv: Raw,
        dsv: Raw,
        size: [u32; 2],
        color: Option<[f32; 4]>,
        clear_depth: bool,
        unbind_srvs: bool,
    ) {
        // Offscreen targets may have been sampled by a prior pass. Explicitly
        // unbind SRVs before binding an offscreen RTV; the main backbuffer is
        // never an SRV so its bind preserves cached pixel-shader textures.
        if unbind_srvs {
            self.views([ptr::null_mut(); 3]);
        }
        call!(self.ctx,33,(u32,*const Raw,Raw)->(),1,&rtv,dsv);
        if self.cache.viewport != size {
            let vp = Viewport {
                x: 0.,
                y: 0.,
                w: size[0] as f32,
                h: size[1] as f32,
                min_depth: 0.,
                max_depth: 1.,
            };
            call!(self.ctx,44,(u32,*const Viewport)->(),1,&vp);
            self.cache.viewport = size;
        }
        if let Some(c) = color {
            call!(self.ctx,50,(Raw,*const f32)->(),rtv,c.as_ptr());
        }
        if clear_depth && !dsv.is_null() {
            call!(self.ctx,53,(Raw,u32,f32,u8)->(),dsv,1,1.0,0);
        }
    }
    pub(super) fn record(
        &mut self,
        ops: &[DrawOp],
        camera_base: usize,
        camera_count: usize,
        alpha: bool,
        dsv: Raw,
    ) -> u64 {
        let mut count = 0u64;
        let cam = |id: u8| {
            if (id as usize) < camera_count {
                camera_base + id as usize
            } else {
                0
            }
        };
        for op in ops {
            match *op {
                DrawOp::Sprite(r) => {
                    if r.count == 0 {
                        continue;
                    }
                    let Some(t) = self.resolve(r.texture) else {
                        continue;
                    };
                    self.kind(0, usize::from(t.is_yuv()));
                    self.blend(r.blend, alpha);
                    self.depth(Depth::Off);
                    self.camera(cam(r.camera));
                    self.vertex(
                        self.slot.sprite.buffer.raw(),
                        size_of::<sc::FullSprite>() as u32,
                        None,
                    );
                    self.views(t.views);
                    let sampler = r.texture.sampler(t.sampler, false, MeshSampler::Texture);
                    t.current.set(sampler);
                    self.sampler(0, sampler);
                    if t.is_yuv() {
                        self.yuv(t.yuv);
                    }
                    if self.geometry == Geometry::Indexed {
                        call!(self.ctx,20,(u32,u32,u32,i32,u32)->(),6,r.count,0,0,r.first);
                    } else {
                        call!(self.ctx,21,(u32,u32,u32,u32)->(),4,r.count,0,r.first);
                    }
                    count = count.saturating_add(4 * u64::from(r.count));
                }
                DrawOp::Mesh(r) => {
                    if r.count == 0 {
                        continue;
                    }
                    self.kind(1, 2);
                    self.blend(r.blend, alpha);
                    self.depth(Depth::Off);
                    self.camera(cam(r.camera));
                    self.vertex(
                        self.slot.mesh.raw(),
                        size_of::<sc::MeshVertex>() as u32,
                        None,
                    );
                    call!(self.ctx,13,(u32,u32)->(),r.count,r.first);
                    count = count.saturating_add(u64::from(r.count));
                }
                DrawOp::Textured(r) => {
                    if r.clear_depth && !dsv.is_null() {
                        call!(self.ctx,53,(Raw,u32,f32,u8)->(),dsv,1,1.0,0);
                    }
                    if r.count == 0 {
                        continue;
                    }
                    let (buf, first, n) = match r.geometry {
                        sc::Geometry::Transient { first, count } => {
                            (self.slot.vertices.raw(), first, count)
                        }
                        sc::Geometry::Retained(id) => {
                            let g = &self.retained[id.0 as usize];
                            (self.retained_buffer, g.first, g.count)
                        }
                    };
                    if n == 0 {
                        continue;
                    }
                    let Some(t) = self.resolve(r.texture) else {
                        continue;
                    };
                    let extra = self.resolve(r.additive).unwrap_or(t);
                    self.kind(2, 3);
                    self.blend(r.blend, alpha);
                    self.depth(if dsv.is_null() { Depth::Off } else { r.depth });
                    self.camera(cam(r.camera));
                    self.vertex(
                        buf,
                        size_of::<sc::TexturedVertex>() as u32,
                        Some(self.slot.instances.raw()),
                    );
                    self.views([t.views[0], extra.views[0], ptr::null_mut()]);
                    // Match native GL's persistent image sampler state, including
                    // an additive image that aliases the primary. D3D binds each
                    // slot independently so it must explicitly preserve that policy.
                    let sampler = r.texture.sampler(t.sampler, true, r.sampler);
                    t.current.set(sampler);
                    self.sampler(0, sampler);
                    self.sampler(1, extra.current.get());
                    call!(self.ctx,21,(u32,u32,u32,u32)->(),n,r.count,first,r.first);
                    count = count.saturating_add(u64::from(n / 3) * u64::from(r.count));
                }
            }
        }
        count
    }
}
