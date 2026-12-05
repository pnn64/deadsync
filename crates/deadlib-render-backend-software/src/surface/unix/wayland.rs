//! Two reusable wl_shm buffers. Wait for the compositor's release event
//! before writing or resizing a buffer; present with full-buffer damage.

use super::{Result, byte_count, invalid_size, pool_size, shared_file};
use deadlib_window::{
    raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle},
    window::Window,
};
use memmap2::MmapMut;
use std::{
    fs::File,
    io,
    num::NonZeroU32,
    os::fd::AsFd,
    slice,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::{Backend, ObjectId},
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_buffer, wl_registry, wl_shm, wl_shm_pool, wl_surface},
};

struct Events;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Size {
    width: i32,
    height: i32,
    stride: i32,
    pixels: usize,
    capacity: i32,
}

impl Size {
    fn new(width: NonZeroU32, height: NonZeroU32) -> Result<Self> {
        let bytes = byte_count(width.get(), height.get())?;
        let width = i32::try_from(width.get()).map_err(|_| invalid_size())?;
        let height = i32::try_from(height.get()).map_err(|_| invalid_size())?;
        let stride = width.checked_mul(4).ok_or_else(invalid_size)?;
        let capacity = i32::try_from(pool_size(bytes)?).map_err(|_| invalid_size())?;
        Ok(Self {
            width,
            height,
            stride,
            pixels: bytes / 4,
            capacity,
        })
    }
}

pub(super) struct Surface {
    buffers: Option<(Buffer, Buffer)>,
    surface: wl_surface::WlSurface,
    shm: wl_shm::WlShm,
    queue: EventQueue<Events>,
    qh: QueueHandle<Events>,
    size: Option<Size>,
    _conn: Connection,
    // Must outlive the foreign surface and display proxies.
    _window: Arc<Window>,
}

impl Surface {
    pub(super) fn new(window: Arc<Window>) -> Result<Self> {
        let RawDisplayHandle::Wayland(display) = window.display_handle()?.as_raw() else {
            return Err(io::Error::other("Wayland display handle required").into());
        };
        let RawWindowHandle::Wayland(handle) = window.window_handle()?.as_raw() else {
            return Err(io::Error::other("Wayland window handle required").into());
        };
        // SAFETY: the owner is retained for all borrowed Wayland proxies.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let (globals, queue) = registry_queue_init::<Events>(&conn)?;
        let qh = queue.handle();
        let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ())?;
        let id = unsafe {
            ObjectId::from_ptr(
                wl_surface::WlSurface::interface(),
                handle.surface.as_ptr().cast(),
            )
        }?;
        let surface = wl_surface::WlSurface::from_id(&conn, id)?;
        Ok(Self {
            buffers: None,
            surface,
            shm,
            queue,
            qh,
            size: None,
            _conn: conn,
            _window: window,
        })
    }

    pub(super) fn resize(&mut self, width: NonZeroU32, height: NonZeroU32) -> Result<()> {
        self.size = Some(Size::new(width, height)?);
        Ok(())
    }

    pub(super) fn buffer_mut(&mut self) -> Result<&mut [u32]> {
        let size = self.size.expect("resize software surface before drawing");
        let (_, back) = match &mut self.buffers {
            Some(pair) => pair,
            slot => slot.insert((
                Buffer::new(&self.shm, size, &self.qh)?,
                Buffer::new(&self.shm, size, &self.qh)?,
            )),
        };
        while !back.released.load(Ordering::Acquire) {
            self.queue.blocking_dispatch(&mut Events)?;
        }
        back.resize(size, &self.qh)?;
        // SAFETY: the compositor released the buffer, so it cannot access
        // the pixels again before the next attach. mmap is page aligned.
        Ok(unsafe { slice::from_raw_parts_mut(back.mapping.as_mut_ptr().cast(), size.pixels) })
    }

    pub(super) fn present(&mut self) -> Result<()> {
        let _ = self.queue.dispatch_pending(&mut Events);
        let (front, back) = self.buffers.as_mut().expect("draw before presenting");
        std::mem::swap(front, back);
        front.released.store(false, Ordering::Release);
        self.surface.attach(Some(&front.buffer), 0, 0);
        if self.surface.version() >= 4 {
            self.surface
                .damage_buffer(0, 0, front.size.width, front.size.height);
        } else {
            self.surface.damage(0, 0, i32::MAX, i32::MAX);
        }
        self.surface.commit();
        // A temporarily full socket is flushed by the next event-loop pass.
        // Do not turn the nonblocking flush into a failed frame.
        let _ = self.queue.flush();
        Ok(())
    }
}

struct Buffer {
    file: File,
    mapping: MmapMut,
    pool: wl_shm_pool::WlShmPool,
    buffer: wl_buffer::WlBuffer,
    size: Size,
    released: Arc<AtomicBool>,
}

impl Buffer {
    fn new(shm: &wl_shm::WlShm, size: Size, qh: &QueueHandle<Events>) -> Result<Self> {
        let file = shared_file()?;
        file.set_len(size.capacity as u64)?;
        let mapping = unsafe { MmapMut::map_mut(&file)? };
        let pool = shm.create_pool(file.as_fd(), size.capacity, qh, ());
        let released = Arc::new(AtomicBool::new(true));
        let buffer = pool.create_buffer(
            0,
            size.width,
            size.height,
            size.stride,
            wl_shm::Format::Xrgb8888,
            qh,
            released.clone(),
        );
        Ok(Self {
            file,
            mapping,
            pool,
            buffer,
            size,
            released,
        })
    }

    fn resize(&mut self, size: Size, qh: &QueueHandle<Events>) -> Result<()> {
        if self.size == size {
            return Ok(());
        }
        debug_assert!(self.released.load(Ordering::Acquire));
        if size.capacity as usize > self.mapping.len() {
            self.file.set_len(size.capacity as u64)?;
            let mapping = unsafe { MmapMut::map_mut(&self.file)? };
            self.pool.resize(size.capacity);
            self.mapping = mapping;
        }
        self.buffer.destroy();
        self.buffer = self.pool.create_buffer(
            0,
            size.width,
            size.height,
            size.stride,
            wl_shm::Format::Xrgb8888,
            qh,
            self.released.clone(),
        );
        self.size = size;
        Ok(())
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Events {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<wl_shm::WlShm, ()> for Events {
    fn event(
        _: &mut Self,
        _: &wl_shm::WlShm,
        _: wl_shm::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<wl_shm_pool::WlShmPool, ()> for Events {
    fn event(
        _: &mut Self,
        _: &wl_shm_pool::WlShmPool,
        _: wl_shm_pool::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<wl_buffer::WlBuffer, Arc<AtomicBool>> for Events {
    fn event(
        _: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        released: &Arc<AtomicBool>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            released.store(true, Ordering::Release);
        }
    }
}
