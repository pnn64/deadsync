//! Native Vulkan suballocation. Optimal images and buffers never share a
//! block, so bufferImageGranularity cannot force padding across their uses.
//! Allocation/free occur only on resource creation and completion retirement.
use super::context::Result;
use ash::{Device, vk};
use std::ptr::NonNull;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    offset: u64,
    size: u64,
}
#[derive(Debug)]
struct FreeRanges(Vec<Span>);
impl FreeRanges {
    fn new(size: u64) -> Self {
        Self(vec![Span { offset: 0, size }])
    }
    fn take(&mut self, size: u64, alignment: u64) -> Option<u64> {
        for index in 0..self.0.len() {
            let span = self.0[index];
            let start = align_up(span.offset, alignment)?;
            let end = start.checked_add(size)?;
            let limit = span.offset + span.size;
            if end > limit {
                continue;
            }
            let head = start - span.offset;
            let tail = limit - end;
            match (head != 0, tail != 0) {
                (false, false) => {
                    self.0.remove(index);
                }
                (false, true) => {
                    self.0[index] = Span {
                        offset: end,
                        size: tail,
                    }
                }
                (true, false) => self.0[index].size = head,
                (true, true) => {
                    self.0[index].size = head;
                    self.0.insert(
                        index + 1,
                        Span {
                            offset: end,
                            size: tail,
                        },
                    );
                }
            }
            return Some(start);
        }
        None
    }
    fn release(&mut self, offset: u64, size: u64) {
        let mut at = self.0.partition_point(|span| span.offset < offset);
        let mut span = Span { offset, size };
        if at > 0 {
            let prev = self.0[at - 1];
            debug_assert!(prev.offset + prev.size <= offset);
            if prev.offset + prev.size == offset {
                at -= 1;
                self.0.remove(at);
                span.offset = prev.offset;
                span.size += prev.size;
            }
        }
        if let Some(next) = self.0.get(at).copied() {
            debug_assert!(span.offset + span.size <= next.offset);
            if span.offset + span.size == next.offset {
                self.0.remove(at);
                span.size += next.size;
            }
        }
        self.0.insert(at, span);
    }
}
fn align_up(n: u64, alignment: u64) -> Option<u64> {
    debug_assert!(alignment.is_power_of_two());
    n.checked_add(alignment - 1).map(|n| n & !(alignment - 1))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Class {
    Buffer,
    OptimalImage,
}
#[derive(Clone, Copy)]
pub(super) enum Resource {
    Buffer(vk::Buffer),
    Image(vk::Image),
}
#[derive(Clone, Copy)]
pub(super) struct Request {
    pub requirements: vk::MemoryRequirements,
    pub resource: Resource,
    pub dedicated: bool,
    pub required: vk::MemoryPropertyFlags,
    pub preferred: vk::MemoryPropertyFlags,
    pub avoid: vk::MemoryPropertyFlags,
}
impl Request {
    fn class(self) -> Class {
        match self.resource {
            Resource::Buffer(_) => Class::Buffer,
            Resource::Image(_) => Class::OptimalImage,
        }
    }
}
struct Block {
    memory: vk::DeviceMemory,
    // A mapped base address. Access is confined to each owning allocation's
    // disjoint range; storing the address does not allow shared writes.
    mapped: usize,
    size: u64,
    ty: u32,
    class: Class,
    standalone: bool,
    coherent: bool,
    live: usize,
    free: FreeRanges,
}
impl Block {
    fn new(
        device: &Device,
        ty: u32,
        class: Class,
        flags: vk::MemoryPropertyFlags,
        size: u64,
        standalone: bool,
        dedicated: Option<Resource>,
    ) -> Result<Self> {
        let mut info = vk::MemoryAllocateInfo::default()
            .allocation_size(size)
            .memory_type_index(ty);
        let mut dedicated_info = vk::MemoryDedicatedAllocateInfo::default();
        if let Some(resource) = dedicated {
            dedicated_info = match resource {
                Resource::Buffer(raw) => dedicated_info.buffer(raw),
                Resource::Image(raw) => dedicated_info.image(raw),
            };
            info = info.push_next(&mut dedicated_info);
        }
        let memory = unsafe { device.allocate_memory(&info, None)? };
        let mapped =
            if class == Class::Buffer && flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE) {
                match unsafe {
                    device.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
                } {
                    Ok(address) if !address.is_null() => address as usize,
                    Ok(_) => {
                        unsafe {
                            device.unmap_memory(memory);
                            device.free_memory(memory, None);
                        }
                        return Err("Vulkan returned a null mapped block".into());
                    }
                    Err(e) => {
                        unsafe {
                            device.free_memory(memory, None);
                        }
                        return Err(e.into());
                    }
                }
            } else {
                0
            };
        Ok(Self {
            memory,
            mapped,
            size,
            ty,
            class,
            standalone,
            coherent: flags.contains(vk::MemoryPropertyFlags::HOST_COHERENT),
            live: 0,
            free: FreeRanges::new(size),
        })
    }
    fn destroy(self, device: &Device) {
        unsafe {
            if self.mapped != 0 {
                device.unmap_memory(self.memory);
            }
            device.free_memory(self.memory, None);
        }
    }
}
pub(super) struct Allocation {
    block: usize,
    pub(super) memory: vk::DeviceMemory,
    pub(super) offset: u64,
    size: u64,
    pub(super) mapped: Option<NonNull<u8>>,
    pub(super) coherent: bool,
    pub(super) flush_size: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct MemoryStats {
    pub(super) live_allocations: usize,
    pub(super) live_blocks: usize,
    pub(super) peak_blocks: usize,
    pub(super) allocation_calls: u64,
    pub(super) reserved_bytes: u64,
    pub(super) used_bytes: u64,
}
#[derive(Default)]
pub(super) struct Allocator {
    blocks: Vec<Option<Block>>,
    stats: MemoryStats,
}
impl Allocator {
    #[cfg(test)]
    pub(super) fn stats(&self) -> MemoryStats {
        self.stats
    }
    pub(super) fn allocate(
        &mut self,
        device: &Device,
        properties: &vk::PhysicalDeviceMemoryProperties,
        limits: &vk::PhysicalDeviceLimits,
        request: Request,
    ) -> Result<Allocation> {
        // Stable ranking identical to the old memory-type choice, with
        // fallback to other permitted types when a particular heap is full.
        let mut types = [0u32; 32];
        let mut count = 0;
        for (i, ty) in properties.memory_types[..properties.memory_type_count as usize]
            .iter()
            .enumerate()
        {
            if request.requirements.memory_type_bits & (1 << i) != 0
                && ty.property_flags.contains(request.required)
            {
                types[count] = i as u32;
                count += 1;
            }
        }
        types[..count].sort_unstable_by_key(|&index| {
            let flags = properties.memory_types[index as usize].property_flags;
            std::cmp::Reverse((
                !flags.intersects(request.avoid),
                (flags & request.preferred).as_raw().count_ones(),
                index,
            ))
        });
        let mut failure = None;
        for &ty in &types[..count] {
            let memory_type = properties.memory_types[ty as usize];
            let heap = properties.memory_heaps[memory_type.heap_index as usize].size;
            match self.allocate_type(
                device,
                ty,
                memory_type.property_flags,
                heap,
                limits,
                request,
            ) {
                Ok(a) => return Ok(a),
                Err(e) if recoverable(&*e) => failure = Some(e),
                Err(e) => return Err(e),
            }
        }
        Err(failure.unwrap_or_else(|| "no compatible Vulkan resource memory type".into()))
    }
    fn allocate_type(
        &mut self,
        device: &Device,
        ty: u32,
        flags: vk::MemoryPropertyFlags,
        heap: u64,
        limits: &vk::PhysicalDeviceLimits,
        request: Request,
    ) -> Result<Allocation> {
        let class = request.class();
        let req = request.requirements;
        // Noncoherent suballocations must not share an atom: flushing one
        // owner cannot touch any other allocation's host/GPU access range.
        let atom = if class == Class::Buffer
            && flags.contains(vk::MemoryPropertyFlags::HOST_VISIBLE)
            && !flags.contains(vk::MemoryPropertyFlags::HOST_COHERENT)
        {
            limits.non_coherent_atom_size.max(1)
        } else {
            1
        };
        let alignment = req.alignment.max(atom);
        let size = align_up(req.size, atom).ok_or("Vulkan memory size overflow")?;
        let default_size = match class {
            Class::OptimalImage => 32 * 1024 * 1024,
            Class::Buffer => 8 * 1024 * 1024,
        };
        let block_size = default_size.min((heap / 8).max(1024 * 1024));
        let standalone = request.dedicated || size > block_size / 2;
        if !standalone {
            for index in 0..self.blocks.len() {
                let Some(block) = self.blocks[index].as_mut() else {
                    continue;
                };
                if block.ty == ty && block.class == class && !block.standalone {
                    if let Some(offset) = block.free.take(size, alignment) {
                        return Ok(self.issue(index, offset, size));
                    }
                }
            }
        }
        // Required/preferring-dedicated resources must allocate precisely
        // their queried requirement size when chaining dedicated info.
        let (mut bytes, dedicated) = if standalone {
            (req.size, request.dedicated.then_some(request.resource))
        } else {
            (block_size.max(size), None)
        };
        let mut block = match Block::new(device, ty, class, flags, bytes, standalone, dedicated) {
            Ok(block) => block,
            Err(e) if recoverable(&*e) => {
                // Release empty pools before retrying a smaller allocation.
                self.release_empty(device);
                if !standalone {
                    bytes = size;
                }
                Block::new(device, ty, class, flags, bytes, true, dedicated)?
            }
            Err(e) => return Err(e),
        };
        let used = if block.standalone { bytes } else { size };
        let offset = block.free.take(used, 1).expect("new Vulkan memory block");
        self.stats.live_blocks += 1;
        self.stats.peak_blocks = self.stats.peak_blocks.max(self.stats.live_blocks);
        self.stats.allocation_calls += 1;
        self.stats.reserved_bytes += block.size;
        let index = if let Some(i) = self.blocks.iter().position(Option::is_none) {
            self.blocks[i] = Some(block);
            i
        } else {
            self.blocks.push(Some(block));
            self.blocks.len() - 1
        };
        Ok(self.issue(index, offset, used))
    }
    fn issue(&mut self, index: usize, offset: u64, size: u64) -> Allocation {
        let block = self.blocks[index].as_mut().unwrap();
        block.live += 1;
        self.stats.live_allocations += 1;
        self.stats.used_bytes += size;
        Allocation {
            block: index,
            memory: block.memory,
            offset,
            size,
            mapped: if block.mapped == 0 {
                None
            } else {
                NonNull::new((block.mapped + offset as usize) as *mut u8)
            },
            coherent: block.coherent,
            flush_size: if block.standalone {
                vk::WHOLE_SIZE
            } else {
                size
            },
        }
    }
    pub(super) fn release(&mut self, device: &Device, allocation: Allocation) {
        let block = self.blocks[allocation.block]
            .as_mut()
            .expect("live Vulkan allocation");
        debug_assert_eq!(block.memory, allocation.memory);
        debug_assert!(block.live > 0);
        block.live -= 1;
        block.free.release(allocation.offset, allocation.size);
        self.stats.live_allocations -= 1;
        self.stats.used_bytes -= allocation.size;
        if block.live != 0 {
            return;
        }
        let (ty, class, standalone) = (block.ty, block.class, block.standalone);
        if standalone
            || self.blocks.iter().enumerate().any(|(i, block)| {
                i != allocation.block
                    && block.as_ref().is_some_and(|b| {
                        !b.standalone && b.live == 0 && b.ty == ty && b.class == class
                    })
            })
        {
            self.destroy_block(device, allocation.block);
        }
    }
    fn destroy_block(&mut self, device: &Device, index: usize) {
        let block = self.blocks[index].take().unwrap();
        debug_assert_eq!(block.live, 0);
        self.stats.live_blocks -= 1;
        self.stats.reserved_bytes -= block.size;
        block.destroy(device);
    }
    fn release_empty(&mut self, device: &Device) {
        for index in 0..self.blocks.len() {
            if self.blocks[index].as_ref().is_some_and(|b| b.live == 0) {
                self.destroy_block(device, index);
            }
        }
    }
    pub(super) fn destroy(&mut self, device: &Device) {
        debug_assert_eq!(self.stats.live_allocations, 0);
        self.release_empty(device);
        debug_assert_eq!(self.stats.live_blocks, 0);
    }
}
fn recoverable(e: &(dyn std::error::Error + 'static)) -> bool {
    // Do not retry device loss as if it were heap exhaustion. Mapping
    // failure can fall back to another compatible host-visible type.
    e.downcast_ref::<vk::Result>().is_some_and(|&e| {
        matches!(
            e,
            vk::Result::ERROR_OUT_OF_DEVICE_MEMORY
                | vk::Result::ERROR_TOO_MANY_OBJECTS
                | vk::Result::ERROR_MEMORY_MAP_FAILED
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aligned_split_and_merge() {
        let mut f = FreeRanges::new(1024);
        assert_eq!(f.take(17, 1), Some(0));
        assert_eq!(f.take(128, 256), Some(256));
        assert_eq!(f.take(32, 32), Some(32));
        f.release(256, 128);
        f.release(0, 17);
        f.release(32, 32);
        assert_eq!(
            f.0,
            [Span {
                offset: 0,
                size: 1024
            }]
        );
        assert_eq!(f.take(1024, 512), Some(0));
        assert!(f.take(1, 1).is_none());
        f.release(0, 1024);
        assert_eq!(
            f.0,
            [Span {
                offset: 0,
                size: 1024
            }]
        );
    }
    #[test]
    fn randomized_ranges_match_scalar_first_fit() {
        const N: usize = 4096;
        let mut f = FreeRanges::new(N as u64);
        let mut live = Vec::new();
        let mut used = [false; N];
        let mut rng = 0x12345678u32;
        for _ in 0..20000 {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            if rng % 3 == 0 && !live.is_empty() {
                let (offset, size) = live.swap_remove(rng as usize % live.len());
                f.release(offset as u64, size as u64);
                used[offset..offset + size].fill(false);
            } else {
                let size = (rng as usize % 128) + 1;
                let align = 1usize << ((rng >> 16) % 8);
                let expected = (0..=N - size)
                    .step_by(align)
                    .find(|&i| used[i..i + size].iter().all(|&v| !v));
                assert_eq!(
                    f.take(size as u64, align as u64),
                    expected.map(|v| v as u64)
                );
                if let Some(offset) = expected {
                    used[offset..offset + size].fill(true);
                    live.push((offset, size));
                }
            }
        }
        for (offset, size) in live {
            f.release(offset as u64, size as u64);
        }
        assert_eq!(
            f.0,
            [Span {
                offset: 0,
                size: N as u64
            }]
        );
    }
}
