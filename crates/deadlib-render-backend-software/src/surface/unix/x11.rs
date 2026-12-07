//! X11 presentation via MIT-SHM, with the existing wire-image fallback for
//! remote or non-SHM servers. A reply fence protects shared pixel storage.

use super::{Result, byte_count, invalid_size, pool_size, shared_file};
use as_raw_xcb_connection::AsRawXcbConnection;
use deadlib_window::{
    raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle},
    window::Window,
};
use memmap2::MmapMut;
use std::{io, num::NonZeroU32, os::fd::AsFd, slice, sync::Arc};
use x11rb::{
    connection::{Connection, SequenceNumber},
    cookie::Cookie,
    protocol::{
        shm::{self, ConnectionExt as _},
        xproto::{self, ConnectionExt as _, ImageOrder, VisualClass},
    },
    xcb_ffi::XCBConnection,
};

struct Segment {
    id: shm::Seg,
    mapping: MmapMut,
}

enum Buffer {
    Shared {
        segment: Option<Segment>,
        pending: Fence,
    },
    Wire(Vec<u32>),
}

enum Fence {
    Idle,
    Pending(SequenceNumber),
    // A request or reply failed after a possible put-image. Do not expose
    // the mapped pixels again without proof that the server has finished.
    Lost,
}

pub(super) struct Surface {
    conn: XCBConnection,
    window: xproto::Window,
    gc: xproto::Gcontext,
    depth: u8,
    size: Option<(u16, u16)>,
    buffer: Buffer,
    // xlib/wayland owners must outlive borrowed native connections.
    _window: Arc<Window>,
}

impl Surface {
    pub(super) fn new(window: Arc<Window>) -> Result<Self> {
        let raw_connection = match window.display_handle()?.as_raw() {
            RawDisplayHandle::Xcb(handle) => handle.connection.map(|p| p.as_ptr()),
            RawDisplayHandle::Xlib(handle) => handle.display.map(|p| unsafe {
                tiny_xlib::Display::from_ptr(p.as_ptr())
                    .as_raw_xcb_connection()
                    .cast()
            }),
            _ => return Err(io::Error::other("X11 display handle required").into()),
        };
        // SAFETY: _window keeps a borrowed XCB connection alive. If no
        // connection was supplied, XCBConnection owns its new connection.
        let conn = match raw_connection {
            Some(p) if !p.is_null() => unsafe { XCBConnection::from_raw_xcb_connection(p, false)? },
            _ => XCBConnection::connect(None)?.0,
        };
        let (xid, visual) = match window.window_handle()?.as_raw() {
            RawWindowHandle::Xcb(handle) => {
                (handle.window.get(), handle.visual_id.map(NonZeroU32::get))
            }
            RawWindowHandle::Xlib(handle) => (
                u32::try_from(handle.window)?,
                u32::try_from(handle.visual_id).ok().filter(|&n| n != 0),
            ),
            _ => return Err(io::Error::other("X11 window handle required").into()),
        };
        let shared = shm_available(&conn);
        let gc = conn.generate_id()?;
        let (depth, visual) = {
            let geometry = conn.get_geometry(xid)?;
            let attributes = if visual.is_none() {
                Some(conn.get_window_attributes(xid)?)
            } else {
                None
            };
            // Pipeline the GC creation with the geometry/visual requests,
            // avoiding an additional startup round trip.
            conn.create_gc(gc, xid, &xproto::CreateGCAux::new().graphics_exposures(0))?
                .check()?;
            let depth = geometry.reply()?.depth;
            let visual = match attributes {
                Some(cookie) => cookie.reply()?.visual,
                None => visual.unwrap(),
            };
            (depth, visual)
        };
        if !supported_visual(&conn, depth, visual) {
            if let Ok(cookie) = conn.free_gc(gc) {
                cookie.ignore_error();
            }
            return Err(
                io::Error::other(format!("unsupported X11 pixel visual 0x{visual:x}")).into(),
            );
        }
        let buffer = if shared {
            Buffer::Shared {
                segment: None,
                pending: Fence::Idle,
            }
        } else {
            deadlib_log::warn!("X11 shared memory unavailable; using wire framebuffer");
            Buffer::Wire(Vec::new())
        };
        Ok(Self {
            conn,
            window: xid,
            gc,
            depth,
            size: None,
            buffer,
            _window: window,
        })
    }

    pub(super) fn resize(&mut self, width: NonZeroU32, height: NonZeroU32) -> Result<()> {
        let w = u16::try_from(width.get()).map_err(|_| invalid_size())?;
        let h = u16::try_from(height.get()).map_err(|_| invalid_size())?;
        if self.size == Some((w, h)) {
            return Ok(());
        }
        let bytes = byte_count(width.get(), height.get())?;
        match &mut self.buffer {
            Buffer::Wire(pixels) => pixels.resize(bytes / 4, 0),
            Buffer::Shared { segment, pending } => {
                let capacity = pool_size(bytes)?;
                if segment.as_ref().is_none_or(|s| s.mapping.len() < capacity) {
                    finish_wait(&self.conn, pending)?;
                    let file = shared_file()?;
                    file.set_len(capacity as u64)?;
                    // SAFETY: the fd is private until attached read-only to X.
                    let mapping = unsafe { MmapMut::map_mut(&file)? };
                    let id = self.conn.generate_id()?;
                    self.conn
                        .shm_attach_fd(id, file.as_fd().try_clone_to_owned()?, true)?
                        .ignore_error();
                    if let Some(old) = segment.replace(Segment { id, mapping }) {
                        self.conn.shm_detach(old.id)?.ignore_error();
                    }
                }
            }
        }
        self.size = Some((w, h));
        Ok(())
    }

    #[inline]
    pub(super) fn buffer_mut(&mut self) -> Result<&mut [u32]> {
        let (w, h) = self.size.expect("resize software surface before drawing");
        match &mut self.buffer {
            Buffer::Wire(pixels) => Ok(pixels),
            Buffer::Shared { segment, pending } => {
                finish_wait(&self.conn, pending)?;
                let segment = segment.as_mut().unwrap();
                // SAFETY: the server processed the previous put-image request;
                // mapping is page aligned, sized at resize, and exclusively ours.
                Ok(unsafe {
                    slice::from_raw_parts_mut(
                        segment.mapping.as_mut_ptr().cast(),
                        usize::from(w) * usize::from(h),
                    )
                })
            }
        }
    }

    pub(super) fn present(&mut self) -> Result<()> {
        let (w, h) = self
            .size
            .expect("resize software surface before presenting");
        match &mut self.buffer {
            Buffer::Wire(pixels) => {
                // SAFETY: initialized u32 pixels are valid as native-endian bytes.
                let bytes =
                    unsafe { slice::from_raw_parts(pixels.as_ptr().cast(), pixels.len() * 4) };
                self.conn
                    .put_image(
                        xproto::ImageFormat::Z_PIXMAP,
                        self.window,
                        self.gc,
                        w,
                        h,
                        0,
                        0,
                        0,
                        self.depth,
                        bytes,
                    )?
                    .ignore_error();
            }
            Buffer::Shared { segment, pending } => {
                finish_wait(&self.conn, pending)?;
                let id = segment.as_ref().unwrap().id;
                *pending = Fence::Lost;
                self.conn
                    .shm_put_image(
                        self.window,
                        self.gc,
                        w,
                        h,
                        0,
                        0,
                        w,
                        h,
                        0,
                        0,
                        self.depth,
                        xproto::ImageFormat::Z_PIXMAP.into(),
                        false,
                        id,
                        0,
                    )?
                    .ignore_error();
                // Requests on this connection are processed in order. The
                // next buffer access must wait for this small reply.
                *pending = Fence::Pending(self.conn.get_input_focus()?.sequence_number());
            }
        }
        Ok(())
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        if let Buffer::Shared { segment, pending } = &mut self.buffer {
            let _ = finish_wait(&self.conn, pending);
            if let Some(segment) = segment.take() {
                if let Ok(cookie) = self.conn.shm_detach(segment.id) {
                    cookie.ignore_error();
                }
            }
        }
        if let Ok(cookie) = self.conn.free_gc(self.gc) {
            cookie.ignore_error();
        }
    }
}

#[inline]
fn finish_wait(conn: &XCBConnection, pending: &mut Fence) -> Result<()> {
    match std::mem::replace(pending, Fence::Lost) {
        Fence::Idle => {}
        Fence::Pending(sequence) => {
            Cookie::<_, xproto::GetInputFocusReply>::new(conn, sequence).reply()?;
        }
        Fence::Lost => return Err(io::Error::other("X11 buffer synchronization failed").into()),
    }
    *pending = Fence::Idle;
    Ok(())
}

fn shm_available(conn: &XCBConnection) -> bool {
    fn probe(conn: &XCBConnection) -> Result<bool> {
        let file = shared_file()?;
        file.set_len(4096)?;
        let id = conn.generate_id()?;
        let attach = conn.shm_attach_fd(id, file.as_fd().try_clone_to_owned()?, false)?;
        let detach = conn.shm_detach(id)?;
        Ok(matches!((attach.check(), detach.check()), (Ok(()), Ok(()))))
    }
    probe(conn).unwrap_or(false)
}

fn supported_visual(conn: &XCBConnection, depth: u8, visual_id: u32) -> bool {
    if !matches!(depth, 24 | 32)
        || !conn
            .setup()
            .pixmap_formats
            .iter()
            .any(|f| f.depth == depth && f.bits_per_pixel == 32)
    {
        return false;
    }
    let own_order = if cfg!(target_endian = "little") {
        ImageOrder::LSB_FIRST
    } else {
        ImageOrder::MSB_FIRST
    };
    let masks = if conn.setup().image_byte_order == own_order {
        (0xff0000, 0xff00, 0xff)
    } else {
        (0xff00, 0xff0000, 0xff000000)
    };
    conn.setup()
        .roots
        .iter()
        .flat_map(|s| &s.allowed_depths)
        .filter(|d| d.depth == depth)
        .flat_map(|d| &d.visuals)
        .any(|v| {
            v.visual_id == visual_id
                && matches!(v.class, VisualClass::TRUE_COLOR | VisualClass::DIRECT_COLOR)
                && (v.red_mask, v.green_mask, v.blue_mask) == masks
        })
}
