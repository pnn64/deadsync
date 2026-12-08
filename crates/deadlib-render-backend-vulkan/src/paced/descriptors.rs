//! Texture descriptor slabs. All sets have the same descriptor counts;
//! retire individual groups only after their queue value completes.
use super::context::{Context, Result};
use ash::vk;
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    sync::Arc,
};

const SETS: u32 = 384; // 64 textures with all six sampling variants.
struct Pool {
    ctx: Arc<Context>,
    raw: vk::DescriptorPool,
    live: Cell<u32>,
    allocated: Cell<u32>,
    retired: RefCell<Vec<vk::DescriptorSet>>,
}
impl Pool {
    fn new(ctx: Arc<Context>) -> Result<Self> {
        let sizes = [
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::SAMPLER)
                .descriptor_count(SETS),
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(SETS * 3),
            vk::DescriptorPoolSize::default()
                .ty(vk::DescriptorType::UNIFORM_BUFFER)
                .descriptor_count(SETS),
        ];
        let raw = unsafe {
            ctx.device().create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .flags(vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET)
                    .max_sets(SETS)
                    .pool_sizes(&sizes),
                None,
            )?
        };
        Ok(Self {
            ctx,
            raw,
            live: Cell::new(0),
            allocated: Cell::new(0),
            retired: RefCell::new(Vec::with_capacity(SETS as usize)),
        })
    }
    fn allocate(
        &self,
        layout: vk::DescriptorSetLayout,
        count: usize,
    ) -> Result<Option<Vec<vk::DescriptorSet>>> {
        if self.live.get() + count as u32 > SETS {
            return Ok(None);
        }
        // Reclaim retired sets in batches, not a driver call per texture.
        // Unused slots are cheaper than immediate frees on a loading burst.
        if self.live.get() == 0 && self.allocated.get() != 0 {
            unsafe {
                self.ctx
                    .device()
                    .reset_descriptor_pool(self.raw, vk::DescriptorPoolResetFlags::empty())?;
            }
            self.allocated.set(0);
            self.retired.borrow_mut().clear();
        } else if self.allocated.get() + count as u32 > SETS {
            let mut retired = self.retired.borrow_mut();
            unsafe {
                self.ctx.device().free_descriptor_sets(self.raw, &retired)?;
            }
            self.allocated
                .set(self.allocated.get() - retired.len() as u32);
            retired.clear();
        }
        let layouts = [layout; 8];
        match unsafe {
            self.ctx.device().allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(self.raw)
                    .set_layouts(&layouts[..count]),
            )
        } {
            Ok(sets) => {
                self.live.set(self.live.get() + count as u32);
                self.allocated.set(self.allocated.get() + count as u32);
                Ok(Some(sets))
            }
            Err(vk::Result::ERROR_OUT_OF_POOL_MEMORY | vk::Result::ERROR_FRAGMENTED_POOL) => {
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }
}
impl Drop for Pool {
    fn drop(&mut self) {
        debug_assert_eq!(self.live.get(), 0);
        unsafe {
            self.ctx.device().destroy_descriptor_pool(self.raw, None);
        }
    }
}
pub(super) struct Sets {
    pool: Rc<Pool>,
    raw: Vec<vk::DescriptorSet>,
}
impl Sets {
    pub(super) fn raw(&self) -> &[vk::DescriptorSet] {
        &self.raw
    }
}
impl Drop for Sets {
    fn drop(&mut self) {
        // The resource owner is destroyed only after queue completion.
        // Keep the handles for a future batched free or whole-slab reset.
        self.pool.retired.borrow_mut().extend_from_slice(&self.raw);
        self.pool
            .live
            .set(self.pool.live.get() - self.raw.len() as u32);
    }
}
pub(super) struct Pools {
    ctx: Arc<Context>,
    // Retain the current slab for reuse. Older slabs are weakly indexed
    // and automatically destroyed as their last live binding retires.
    current: Option<Rc<Pool>>,
    slabs: Vec<Weak<Pool>>,
}
impl Pools {
    pub(super) fn new(ctx: Arc<Context>) -> Self {
        Self {
            ctx,
            current: None,
            slabs: Vec::new(),
        }
    }
    pub(super) fn allocate(
        &mut self,
        layout: vk::DescriptorSetLayout,
        count: usize,
    ) -> Result<Sets> {
        assert!((1..=8).contains(&count));
        if let Some(pool) = &self.current {
            if let Some(raw) = pool.allocate(layout, count)? {
                return Ok(Sets {
                    pool: Rc::clone(pool),
                    raw,
                });
            }
        }
        self.slabs.retain(|pool| pool.strong_count() != 0);
        for pool in &self.slabs {
            let Some(pool) = pool.upgrade() else {
                continue;
            };
            if self
                .current
                .as_ref()
                .is_some_and(|current| Rc::ptr_eq(current, &pool))
            {
                continue;
            }
            if let Some(raw) = pool.allocate(layout, count)? {
                self.current = Some(Rc::clone(&pool));
                return Ok(Sets { pool, raw });
            }
        }
        let pool = Rc::new(Pool::new(Arc::clone(&self.ctx))?);
        let raw = pool
            .allocate(layout, count)?
            .ok_or("empty Vulkan descriptor slab rejected valid allocation")?;
        self.slabs.push(Rc::downgrade(&pool));
        self.current = Some(Rc::clone(&pool));
        Ok(Sets { pool, raw })
    }
    pub(super) fn clear(&mut self) {
        self.current.take();
        self.slabs.clear();
    }
    #[cfg(test)]
    pub(super) fn live_slabs(&self) -> usize {
        self.slabs
            .iter()
            .filter(|pool| pool.strong_count() != 0)
            .count()
    }
}
