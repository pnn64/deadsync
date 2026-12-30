//! Persistent shaders, state objects, images and attachment allocations.
use super::*;

fn shader(device: &Com, vertex: bool, code: &[u8]) -> Result<Com> {
    Com::make(
        if vertex {
            "CreateVertexShader"
        } else {
            "CreatePixelShader"
        },
        |out| {
            call!(device,if vertex{12}else{15},(*const c_void,usize,Raw,*mut Raw)->Hr,
            code.as_ptr().cast(),code.len(),ptr::null_mut(),out)
        },
    )
}
fn layout(device: &Com, code: &[u8], attrs: &[InputElement]) -> Result<Com> {
    Com::make("CreateInputLayout", |out| {
        call!(device,11,(*const InputElement,u32,*const c_void,usize,*mut Raw)->Hr,
            attrs.as_ptr(),attrs.len() as u32,code.as_ptr().cast(),code.len(),out)
    })
}
fn elem(
    name: &'static std::ffi::CStr,
    index: u32,
    format: u32,
    offset: u32,
    slot: u32,
    instance: bool,
) -> InputElement {
    InputElement {
        semantic: name.as_ptr(),
        semantic_index: index,
        format,
        slot,
        offset,
        class: u32::from(instance),
        step: u32::from(instance),
    }
}
pub(super) struct Programs {
    pub(super) vs: [Com; 3],
    pub(super) ps: [Com; 4],
    pub(super) layouts: [Com; 3],
    pub(super) blends: Vec<Com>,
    pub(super) depth: Vec<Com>,
    pub(super) samplers: Vec<Com>,
    _raster: Com,
    _indices: Option<Com>,
}
impl Programs {
    pub(super) fn new(device: &Com, ctx: &Com, c: Config) -> Result<Self> {
        let spr = if c.geometry == Geometry::Indexed {
            include_bytes!("../../shaders/vs_sprite.dxbc").as_slice()
        } else {
            include_bytes!("../../shaders/vs_sprite_strip.dxbc").as_slice()
        };
        let mesh = include_bytes!("../../shaders/vs_mesh.dxbc");
        let model = include_bytes!("../../shaders/vs_model.dxbc");
        let a = |n, f, o| elem(n, 0, f, o, 0, true);
        let attrs = [
            a(c"CENTER", 2, 0),
            a(c"SIZE_ROT", 2, 16),
            a(c"COLOR", 2, 32),
            a(c"TEXCOORD", 2, 48),
            a(c"OFFSET_ROT", 2, 64),
            a(c"EDGE", 2, 80),
            a(c"MASK", 41, 96),
        ];
        let m = [
            elem(c"POSITION", 0, 16, 0, 0, false),
            elem(c"COLOR", 0, 2, 8, 0, false),
        ];
        let v = |n, f, o| elem(n, 0, f, o, 0, false);
        let i = |n, k, o| elem(n, k, 2, o, 1, true);
        let model_attrs = [
            v(c"NORMAL", 2, 0),
            v(c"POSITION", 6, 16),
            v(c"TEXCOORD", 16, 28),
            v(c"COLOR", 2, 36),
            v(c"TEXMATRIX", 16, 52),
            i(c"MODEL", 0, 0),
            i(c"MODEL", 1, 16),
            i(c"MODEL", 2, 32),
            i(c"MODEL", 3, 48),
            i(c"COLOR", 1, 64),
            i(c"TEXCOORD", 1, 80),
            i(c"FLAGS", 0, 96),
            i(c"SPHERE", 0, 112),
            i(c"SPHERE", 1, 128),
            i(c"SPHERE", 2, 144),
            i(c"TEXCOORD", 2, 160),
        ];
        let layouts = [
            layout(device, spr, &attrs)?,
            layout(device, mesh, &m)?,
            layout(device, model, &model_attrs)?,
        ];
        let vs = [
            shader(device, true, spr)?,
            shader(device, true, mesh)?,
            shader(device, true, model)?,
        ];
        let ps = [
            shader(
                device,
                false,
                include_bytes!("../../shaders/ps_sprite.dxbc"),
            )?,
            shader(device, false, include_bytes!("../../shaders/ps_yuv.dxbc"))?,
            shader(device, false, include_bytes!("../../shaders/ps_mesh.dxbc"))?,
            shader(device, false, include_bytes!("../../shaders/ps_model.dxbc"))?,
        ];
        let mut blends = Vec::with_capacity(10);
        for alpha in [true, false] {
            for mode in Blend::ALL {
                let (src, dst) = match mode {
                    Blend::Alpha | Blend::Subtract => (5, 6),
                    Blend::Add => (5, 2),
                    Blend::Multiply => (9, 1),
                    Blend::NoEffect => (1, 2),
                };
                let op = if mode == Blend::Subtract { 3 } else { 1 };
                let (sa, da) = if mode == Blend::NoEffect {
                    (1, 2)
                } else {
                    (2, 6)
                };
                let mut desc = BlendDesc {
                    alpha_to_coverage: 0,
                    independent: 0,
                    targets: [BlendTarget::default(); 8],
                };
                desc.targets[0] = BlendTarget {
                    enabled: 1,
                    src,
                    dst,
                    op,
                    src_alpha: sa,
                    dst_alpha: da,
                    op_alpha: op,
                    mask: if alpha { 15 } else { 7 },
                    _pad: [0; 3],
                };
                blends.push(Com::make(
                    "CreateBlendState",
                    |out| call!(device,20,(*const BlendDesc,*mut Raw)->Hr,&desc,out),
                )?);
            }
        }
        let mut depth = Vec::with_capacity(6);
        for mode in Depth::ALL {
            let desc = DepthStencilDesc {
                enable: i32::from(mode != Depth::Off),
                write: u32::from(mode.writes()),
                compare: match mode {
                    Depth::Off | Depth::Write => 8,
                    Depth::Test | Depth::TestWrite => 4,
                    _ => 5,
                },
                stencil_enable: 0,
                read_mask: 255,
                write_mask: 255,
                pad: [0; 2],
                front: [1, 1, 1, 8],
                back: [1, 1, 1, 8],
            };
            depth.push(Com::make(
                "CreateDepthStencilState",
                |out| call!(device,21,(*const DepthStencilDesc,*mut Raw)->Hr,&desc,out),
            )?);
        }
        let mut samplers = Vec::with_capacity(8);
        for mipmaps in [false, true] {
            for wrap in [Wrap::Clamp, Wrap::Repeat] {
                for filter in [Filter::Linear, Filter::Nearest] {
                    let address = if wrap == Wrap::Clamp { 3 } else { 1 };
                    let desc = SamplerDesc {
                        filter: if filter == Filter::Nearest {
                            0
                        } else if mipmaps {
                            0x15
                        } else {
                            0x14
                        },
                        u: address,
                        v: address,
                        w: address,
                        mip_bias: 0.,
                        anisotropy: 1,
                        compare: 8,
                        border: [0.; 4],
                        min_lod: 0.,
                        max_lod: if mipmaps && filter == Filter::Linear {
                            f32::MAX
                        } else {
                            0.
                        },
                    };
                    samplers.push(Com::make(
                        "CreateSamplerState",
                        |out| call!(device,23,(*const SamplerDesc,*mut Raw)->Hr,&desc,out),
                    )?);
                }
            }
        }
        let desc = RasterizerDesc {
            fill: 3,
            cull: 1,
            ccw: 1,
            bias: 0,
            bias_clamp: 0.,
            slope_bias: 0.,
            depth_clip: 1,
            scissor: 0,
            multisample: 0,
            aa_line: 0,
        };
        let raster = Com::make(
            "CreateRasterizerState",
            |out| call!(device,22,(*const RasterizerDesc,*mut Raw)->Hr,&desc,out),
        )?;
        call!(ctx,43,(Raw)->(),raster.raw());
        let indices = if c.geometry == Geometry::Indexed {
            let index = buffer(
                device,
                size_of_val(&INDICES) as u32,
                USAGE_IMMUTABLE,
                BIND_INDEX,
                0,
                Some(&SubresourceData {
                    data: INDICES.as_ptr().cast(),
                    pitch: 0,
                    slice_pitch: 0,
                }),
            )?;
            call!(ctx,19,(Raw,u32,u32)->(),index.raw(),57,0);
            Some(index)
        } else {
            None
        };
        Ok(Self {
            vs,
            ps,
            layouts,
            blends,
            depth,
            samplers,
            _raster: raster,
            _indices: indices,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Bound<'a> {
    pub(super) views: [Raw; 3],
    pub(super) sampler: Sampler,
    pub(super) current: &'a std::cell::Cell<Sampler>,
    pub(super) yuv: Raw,
}
impl Bound<'_> {
    pub(super) fn is_yuv(self) -> bool {
        !self.yuv.is_null()
    }
}
struct Plane {
    texture: Com,
    view: Com,
}
impl Plane {
    fn new(device: &Com, w: u32, h: u32, format: u32, mips: bool) -> Result<Self> {
        let mut d = TextureDesc::rgba(w, h, USAGE_DEFAULT, BIND_SHADER_RESOURCE, 0);
        d.format = format;
        if mips {
            d.mip_levels = 0;
            d.misc = GEN_MIPS;
            d.bind |= BIND_RENDER_TARGET;
        }
        let t = texture(device, &d, None)?;
        let view = Com::make(
            "CreateShaderResourceView",
            |out| call!(device,7,(Raw,*const c_void,*mut Raw)->Hr,t.raw(),ptr::null(),out),
        )?;
        Ok(Self { texture: t, view })
    }
    fn upload(&self, ctx: &Com, data: &[u8], row: u32) {
        call!(ctx,48,(Raw,u32,*const Box3D,*const c_void,u32,u32)->(),self.texture.raw(),0,
            ptr::null(),data.as_ptr().cast(),row,0);
    }
}
pub(super) struct Image {
    planes: [Option<Plane>; 3],
    pub(super) shape: sc::Shape,
    sampler: Sampler,
    current: std::cell::Cell<Sampler>,
    yuv: Option<Com>,
    yuv_params: std::cell::Cell<[[f32; 4]; 2]>,
}
impl Image {
    pub(super) fn new(device: &Com, shape: sc::Shape, mut sampler: Sampler) -> Result<Self> {
        if shape.yuv {
            sampler.mipmaps = false;
        }
        let p = if shape.yuv {
            [
                Some(Plane::new(device, shape.width, shape.height, R8, false)?),
                Some(Plane::new(
                    device,
                    shape.width / 2,
                    shape.height / 2,
                    R8,
                    false,
                )?),
                Some(Plane::new(
                    device,
                    shape.width / 2,
                    shape.height / 2,
                    R8,
                    false,
                )?),
            ]
        } else {
            [
                Some(Plane::new(
                    device,
                    shape.width,
                    shape.height,
                    RGBA8,
                    sampler.mipmaps,
                )?),
                None,
                None,
            ]
        };
        let yuv = if shape.yuv {
            Some(buffer(device, 32, USAGE_DEFAULT, BIND_CONSTANT, 0, None)?)
        } else {
            None
        };
        Ok(Self {
            planes: p,
            shape,
            sampler,
            current: std::cell::Cell::new(sampler),
            yuv,
            yuv_params: std::cell::Cell::new([[f32::NAN; 4]; 2]),
        })
    }
    pub(super) fn bound(&self) -> Bound<'_> {
        Bound {
            views: self
                .planes
                .each_ref()
                .map(|p| p.as_ref().map_or(ptr::null_mut(), |p| p.view.raw())),
            sampler: self.sampler,
            current: &self.current,
            yuv: self.yuv.as_ref().map_or(ptr::null_mut(), Com::raw),
        }
    }
    pub(super) fn upload(&self, ctx: &Com, data: TextureData<'_>) {
        match data {
            TextureData::Rgba { width, pixels, .. } => {
                let p = self.planes[0].as_ref().unwrap();
                p.upload(ctx, pixels, width * 4);
                if self.sampler.mipmaps {
                    call!(ctx,54,(Raw)->(),p.view.raw());
                }
            }
            TextureData::Yuv420 {
                width,
                y,
                u,
                v,
                levels,
                coeffs,
                ..
            } => {
                for (p, bytes, row) in [(0, y, width), (1, u, width / 2), (2, v, width / 2)] {
                    self.planes[p].as_ref().unwrap().upload(ctx, bytes, row);
                }
                let constants = [levels, coeffs];
                if self.yuv_params.get() != constants {
                    call!(ctx,48,(Raw,u32,*const Box3D,*const c_void,u32,u32)->(),
                        self.yuv.as_ref().unwrap().raw(),0,ptr::null(),constants.as_ptr().cast(),0,0);
                    self.yuv_params.set(constants);
                }
            }
        }
    }
}
struct Cell {
    generation: u32,
    image: Option<Image>,
}
pub(super) struct Textures {
    cells: Vec<Cell>,
    free: Vec<u32>,
    max: usize,
}
impl Textures {
    pub(super) fn new(max: usize) -> Self {
        Self {
            cells: Vec::with_capacity(max),
            free: Vec::with_capacity(max),
            max,
        }
    }
    pub(super) fn reserve_slots(&mut self, additional: usize) -> Result<usize> {
        let needed = self
            .cells
            .len()
            .checked_add(additional.saturating_sub(self.free.len()))
            .filter(|&n| n <= u32::MAX as usize)
            .ok_or(Error::Invalid("texture capacity"))?;
        if needed > self.max {
            let max = self
                .max
                .saturating_mul(2)
                .max(needed)
                .min(u32::MAX as usize);
            self.cells
                .try_reserve_exact(max - self.cells.len())
                .map_err(|_| Error::Unavailable("texture slot allocation"))?;
            self.free
                .try_reserve_exact(max - self.free.len())
                .map_err(|_| Error::Unavailable("texture free list allocation"))?;
            self.max = max;
        }
        Ok(self.max)
    }
    pub(super) fn has_capacity(&self) -> bool {
        self.cells.len() < self.max || !self.free.is_empty()
    }
    pub(super) fn get(&self, id: TextureId) -> Option<&Image> {
        let c = self.cells.get(id.index as usize)?;
        if c.generation == id.generation {
            c.image.as_ref()
        } else {
            None
        }
    }
    pub(super) fn insert(&mut self, image: Image) -> Result<TextureId> {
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
        self.cells.push(Cell {
            generation: 1,
            image: Some(image),
        });
        Ok(TextureId {
            index,
            generation: 1,
        })
    }
    pub(super) fn delete(&mut self, id: TextureId) -> Result<()> {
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
pub(super) fn depth_view(device: &Com, w: u32, h: u32, format: u32) -> Result<Com> {
    let mut desc = TextureDesc::rgba(w.max(1), h.max(1), USAGE_DEFAULT, BIND_DEPTH, 0);
    desc.format = format;
    let t = texture(device, &desc, None)?;
    Com::make(
        "CreateDepthStencilView",
        |out| call!(device,10,(Raw,*const c_void,*mut Raw)->Hr,t.raw(),ptr::null(),out),
    )
}
pub(super) struct OffscreenTarget {
    pub(super) handle: u64,
    pub(super) w: u32,
    pub(super) h: u32,
    float_color: bool,
    current: std::cell::Cell<Sampler>,
    plane: Plane,
    pub(super) rtv: Com,
    pub(super) dsv: Option<Com>,
    pub(super) initialized: bool,
}
impl OffscreenTarget {
    pub(super) fn new(device: &Com, ctx: &Com, p: &OffscreenPass<'_>) -> Result<Self> {
        let mut desc = TextureDesc::rgba(
            p.width.max(1),
            p.height.max(1),
            USAGE_DEFAULT,
            BIND_SHADER_RESOURCE | BIND_RENDER_TARGET,
            0,
        );
        desc.format = if p.float_color { RGBA16F } else { RGBA8 };
        let t = texture(device, &desc, None)?;
        let rtv = Com::make(
            "CreateRenderTargetView",
            |out| call!(device,9,(Raw,*const c_void,*mut Raw)->Hr,t.raw(),ptr::null(),out),
        )?;
        let view = Com::make(
            "CreateShaderResourceView",
            |out| call!(device,7,(Raw,*const c_void,*mut Raw)->Hr,t.raw(),ptr::null(),out),
        )?;
        let dsv = p
            .depth
            .then(|| depth_view(device, p.width, p.height, D16))
            .transpose()?;
        // Defined transparent initialization for later-in-order sampling.
        call!(ctx,50,(Raw,*const f32)->(),rtv.raw(),[0f32;4].as_ptr());
        if let Some(d) = &dsv {
            call!(ctx,53,(Raw,u32,f32,u8)->(),d.raw(),1,1.0,0);
        }
        Ok(Self {
            handle: p.handle,
            w: desc.width,
            h: desc.height,
            float_color: p.float_color,
            current: std::cell::Cell::new(Sampler::default()),
            plane: Plane { texture: t, view },
            rtv,
            dsv,
            initialized: false,
        })
    }
    pub(super) fn matches(&self, p: &OffscreenPass<'_>) -> bool {
        self.handle == p.handle
            && self.w == p.width.max(1)
            && self.h == p.height.max(1)
            && self.float_color == p.float_color
            && self.dsv.is_some() == p.depth
    }
    pub(super) fn bound(&self) -> Bound<'_> {
        Bound {
            views: [self.plane.view.raw(), ptr::null_mut(), ptr::null_mut()],
            sampler: Sampler::default(),
            current: &self.current,
            yuv: ptr::null_mut(),
        }
    }
}
