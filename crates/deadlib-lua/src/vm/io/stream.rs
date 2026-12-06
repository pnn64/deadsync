//! Buffered native streams. Lua values never contain operating-system handles.
use crate::{
    locale::{ascii_space, is_space},
    memory::{Buffer, bytes::ByteOutput},
    pattern::{find_byte, scan_boundary},
};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
};

pub(in crate::vm) const LINE_BUFFER: usize = if cfg!(windows) { 512 } else { 8192 };
pub(super) const BUFFER: usize = 4096;

#[derive(Debug)]
pub(in crate::vm) enum Resource {
    File(File),
    Input,
    Output,
    Error,
    Pipe(super::process::Pipe),
}
impl Resource {
    fn read_into(&mut self, bytes: &mut [u8]) -> Result<usize, i32> {
        match self {
            Self::File(f) => f.read(bytes),
            Self::Input => super::stdio::read(bytes),
            Self::Pipe(c) => c.read(bytes),
            _ => return Err(9),
        }
        .map_err(errno)
    }
}

pub(in crate::vm) fn errno(error: std::io::Error) -> i32 {
    if error.kind() == std::io::ErrorKind::OutOfMemory {
        return 12;
    }
    #[cfg(windows)]
    {
        match error.raw_os_error() {
            Some(2 | 3 | 15 | 53 | 67 | 161 | 206) => 2,
            Some(5 | 19 | 32 | 33) => 13,
            Some(6) => 9,
            Some(80 | 183) => 17,
            Some(17) => 18,
            Some(145) => 41,
            Some(188..=202) => 8,
            Some(109 | 232) => 32,
            Some(112) => 28,
            Some(4) => 24,
            Some(8 | 14) => 12,
            _ => 22,
        }
    }
    #[cfg(not(windows))]
    {
        error.raw_os_error().unwrap_or(5)
    }
}

#[derive(Debug)]
pub(in crate::vm) struct Stream {
    pub resource: Option<Resource>,
    pub readable: bool,
    pub writable: bool,
    pub text: bool,
    read: Vec<u8>,
    position: usize,
    peek: Option<u8>,
    control_eof: bool,
    eof: bool,
    raw_len: usize,
    lookahead: Option<u8>,
    write: Vec<u8>,
    pub buffering: u8,
    pub size: usize,
}

pub(super) struct BufferedWrite<'a> {
    stream: &'a mut Stream,
    limit: usize,
}

impl BufferedWrite<'_> {
    pub(super) fn attempt(&mut self, parts: impl FnOnce(&mut Self) -> Option<()>) -> bool {
        let start = self.stream.write.len();
        let appended = parts(self).is_some();
        if !appended {
            // No flush or allocation took place. Restore the prefix before
            // ordinary dispatch handles the first failing argument.
            self.stream.write.truncate(start);
        }
        appended
    }

    pub(super) fn append(&mut self, bytes: &[u8]) -> Option<()> {
        let newlines = self.stream.write_newlines(bytes);
        let room = self.limit - self.stream.write.len();
        if bytes.len() > room || newlines > room - bytes.len() {
            return None;
        }
        self.stream.append_write_bytes(bytes, newlines);
        Some(())
    }

    pub(super) fn repeat(&mut self, bytes: &[u8], rows: usize) -> usize {
        if bytes.is_empty() || rows == 0 {
            return rows;
        }
        let start = self.stream.write.len();
        if self.append(bytes).is_none() {
            return 0;
        }
        // The first row already reflects the stream's text-mode conversion.
        let width = self.stream.write.len() - start;
        let rows = rows.min((self.limit - start) / width);
        let mut written = 1;
        while written < rows {
            let copy = written.min(rows - written);
            self.stream
                .write
                .extend_from_within(start..start + copy * width);
            written += copy;
        }
        written
    }
}

impl Stream {
    pub fn new(resource: Resource, readable: bool, writable: bool, text: bool) -> Self {
        let mut file = Self::closed();
        file.resource = Some(resource);
        file.readable = readable;
        file.writable = writable;
        file.text = text;
        file
    }
    pub fn closed() -> Self {
        Self {
            resource: None,
            readable: false,
            writable: false,
            text: false,
            read: Vec::new(),
            position: 0,
            peek: None,
            control_eof: false,
            eof: false,
            raw_len: 0,
            lookahead: None,
            write: Vec::new(),
            buffering: 1,
            size: BUFFER,
        }
    }
    pub fn heap_bytes(&self) -> usize {
        self.read.capacity() + self.write.capacity()
    }

    pub(in crate::vm) fn regular_file_size(&self) -> Option<usize> {
        let Some(Resource::File(file)) = &self.resource else {
            return None;
        };
        let metadata = file.metadata().ok()?;
        if !metadata.is_file() {
            return None;
        }
        usize::try_from(metadata.len()).ok()
    }

    fn regular_file_remaining(&mut self) -> Option<usize> {
        if !self.readable || self.control_eof || (cfg!(windows) && self.text) {
            return None;
        }
        let size = self.regular_file_size()?;
        let Some(Resource::File(file)) = &mut self.resource else {
            return None;
        };
        let position = usize::try_from(file.stream_position().ok()?).ok()?;
        let buffered = self.read.len() - self.position
            + usize::from(self.peek.is_some())
            + usize::from(self.lookahead.is_some());
        Some(size.saturating_sub(position).saturating_add(buffered))
    }

    pub(super) fn reserve_read_hint(&mut self, out: &mut Buffer<u8>, count: usize) {
        const MIN_READ: usize = 8192;
        if (count < MIN_READ || count <= out.capacity().saturating_sub(1))
            || (count == usize::MAX && out.capacity() < MIN_READ)
            || !out.memory().uses_global_allocator()
        {
            return;
        }
        if let Some(size) = self.regular_file_remaining().map(|size| size.min(count))
            && size >= MIN_READ
            && let Some(capacity) = size.checked_add(1)
        {
            // Metadata can be stale. Ordinary reads still check EOF and can
            // grow the buffer when this hint was short or could not allocate.
            let _ = out.try_reserve_exact(capacity);
        }
    }

    pub(in crate::vm) fn reuse_read_buffer(&mut self, spare: &mut Vec<u8>) {
        debug_assert!(self.read.capacity() == 0 && spare.is_empty());
        std::mem::swap(&mut self.read, spare);
    }

    pub(super) fn reuse_file_read_buffer(&mut self, spare: &mut Vec<u8>) {
        if self.read.capacity() == 0
            && self.readable
            && self.buffering != 0
            && self.size == BUFFER
            && matches!(self.resource, Some(Resource::File(_)))
        {
            self.reuse_read_buffer(spare);
        }
    }

    pub(in crate::vm) fn recycle_read_buffer(&mut self, spare: &mut Vec<u8>) {
        if self.read.capacity() == BUFFER && spare.capacity() == 0 {
            std::mem::swap(&mut self.read, spare);
            spare.clear();
        }
    }

    pub(super) fn reuse_file_write_buffer(&mut self, spare: &mut Vec<u8>) {
        if spare.capacity() != 0
            && self.writable
            && matches!(self.resource, Some(Resource::File(_)))
        {
            debug_assert!(spare.is_empty() && self.write.capacity() == 0);
            std::mem::swap(&mut self.write, spare);
        }
    }

    fn raw(&mut self) -> Result<Option<u8>, i32> {
        if !self.readable {
            return Err(9);
        }
        if self.position == self.read.len() {
            if self.control_eof || self.eof {
                return Ok(None);
            }
            let size = if self.buffering == 0 { 1 } else { self.size };
            self.read
                .try_reserve(size.saturating_sub(self.read.len()))
                .map_err(|_| 12)?;
            self.read.resize(size, 0);
            let prefix = if let Some(byte) = self.lookahead.take() {
                self.read[0] = byte;
                1
            } else {
                0
            };
            let count = prefix
                + self
                    .resource
                    .as_mut()
                    .ok_or(9)?
                    .read_into(&mut self.read[prefix..])?;
            self.raw_len = count;
            self.read.truncate(count);
            self.position = 0;
            if count == 0 {
                self.eof = cfg!(all(target_os = "linux", target_env = "gnu"));
                return Ok(None);
            }
            if cfg!(windows) && self.text {
                let mut source = 0;
                let mut destination = 0;
                while source < count {
                    let byte = self.read[source];
                    source += 1;
                    if byte == b'\r' {
                        if source < count && self.read[source] == b'\n' {
                            let pairs = 1 + self.read[source + 1..]
                                .as_chunks::<2>()
                                .0
                                .iter()
                                .take_while(|&&bytes| bytes == *b"\r\n")
                                .count();
                            source += pairs * 2 - 1;
                            self.read[destination..destination + pairs].fill(b'\n');
                            destination += pairs;
                            continue;
                        }
                        if source == count {
                            let mut extra = [0];
                            if self.resource.as_mut().ok_or(9)?.read_into(&mut extra)? != 0 {
                                if extra[0] == b'\n' {
                                    self.raw_len += 1;
                                    self.read[destination] = b'\n';
                                    destination += 1;
                                    continue;
                                }
                                if let Some(Resource::File(f)) = self.resource.as_mut() {
                                    f.seek(SeekFrom::Current(-1)).map_err(errno)?;
                                } else {
                                    self.lookahead = Some(extra[0]);
                                }
                            }
                        }
                    } else if byte == 26 {
                        self.control_eof = true;
                        break;
                    } else if source < count && !matches!(self.read[source], b'\r' | 26) {
                        let start = source - 1;
                        source += scan_boundary(&self.read[source..], |b| (b == b'\r') | (b == 26));
                        if destination != start {
                            self.read.copy_within(start..source, destination);
                        }
                        destination += source - start;
                        continue;
                    }
                    self.read[destination] = byte;
                    destination += 1;
                }
                self.read.truncate(destination);
                if destination == 0 {
                    return Ok(None);
                }
            }
        }
        let byte = self.read[self.position];
        self.position += 1;
        Ok(Some(byte))
    }
    pub fn peek(&mut self) -> Result<Option<u8>, i32> {
        if self.peek.is_none() {
            self.peek = self.raw()?;
        }
        Ok(self.peek)
    }
    pub fn get(&mut self) -> Result<Option<u8>, i32> {
        match self.peek.take() {
            byte @ Some(_) => Ok(byte),
            None => self.raw(),
        }
    }
    pub(super) fn skip_space(&mut self) -> Result<(), i32> {
        while self.peek()?.is_some_and(is_space) {
            self.peek = None;
            let tail = &self.read[self.position..];
            if tail.len() >= 64 && ascii_space(tail[0]) && ascii_space(tail[7]) {
                // Only skip bytes whose classification is independent of LC_CTYPE.
                self.position += scan_boundary(tail, |byte| !ascii_space(byte));
            }
        }
        Ok(())
    }
    pub(super) fn read_digits(
        &mut self,
        out: &mut Buffer<u8>,
        mut digits: i32,
        keep: impl Fn(u8) -> bool,
    ) -> Result<i32, i32> {
        while let Some(byte) = self.peek()?.filter(|&byte| keep(byte)) {
            out.try_push(byte).map_err(|_| 12)?;
            self.peek = None;
            digits += 1;
            let tail = &self.read[self.position..];
            // Keep the same growth points, with the next byte in lookahead
            // if allocation fails. Let the scalar increment handle overflow.
            let count_room = (i64::from(i32::MAX) - i64::from(digits)) as usize;
            let available = tail.len().min(out.capacity() - out.len()).min(count_room);
            if available >= 32 && keep(tail[0]) && keep(tail[7]) {
                let count = scan_boundary(&tail[..available], |byte| !keep(byte));
                out.extend_from_slice(&tail[..count]);
                self.position += count;
                digits += count as i32;
            }
        }
        Ok(digits)
    }
    pub(super) fn read_nan_payload(&mut self, out: &mut Buffer<u8>) -> Result<(), i32> {
        let keep = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
        while let Some(byte) = self.peek()?.filter(|&byte| keep(byte)) {
            out.try_push(byte).map_err(|_| 12)?;
            self.peek = None;
            let tail = &self.read[self.position..];
            // Only copy buffered bytes that fit without growing the output.
            let available = tail.len().min(out.capacity() - out.len());
            if available >= 32 && keep(tail[0]) && keep(tail[7]) {
                let count = scan_boundary(&tail[..available], |byte| !keep(byte));
                out.extend_from_slice(&tail[..count]);
                self.position += count;
            }
        }
        Ok(())
    }
    /// Skip at most `limit` bytes, returning true at a delimiter or EOF.
    /// When `consume` is false, a found delimiter remains in lookahead.
    pub(in crate::vm) fn skip_until(
        &mut self,
        delimiter: u8,
        mut limit: usize,
        consume: bool,
    ) -> Result<bool, i32> {
        while limit != 0 {
            if self.peek.is_none() && self.readable && self.position < self.read.len() {
                let available = &self.read[self.position..];
                let bytes = &available[..available.len().min(limit)];
                if let Some(offset) = find_byte(bytes, delimiter) {
                    self.position += offset + 1;
                    self.peek = (!consume).then_some(delimiter);
                    return Ok(true);
                }
                self.position += bytes.len();
                limit -= bytes.len();
            } else {
                let Some(byte) = self.peek()? else {
                    return Ok(true);
                };
                let matched = byte == delimiter;
                if !matched || consume {
                    self.peek = None;
                }
                if matched {
                    return Ok(true);
                }
                limit -= 1;
            }
        }
        Ok(false)
    }
    pub fn clear_eof(&mut self) {
        self.eof = false;
    }
    #[cfg(windows)]
    pub fn discard_number_sentinel(&mut self) {
        // UCRT's floating-input adapter cannot put back NUL or signed EOF.
        // Only drop existing lookahead; some NaN paths never fetch a suffix.
        if matches!(self.peek, Some(0 | 255)) {
            self.peek = None;
        }
    }
    /// Read an owned, initially untouched Unix source file directly into its
    /// final parser buffer. Headers and binary signatures keep the ordinary
    /// prelude: their first block is restored to the buffered stream.
    #[cfg(not(windows))]
    pub(in crate::vm) fn read_closed_text<const EMBEDDED: bool>(
        &mut self,
        out: &mut Buffer<u8, EMBEDDED>,
    ) -> Result<bool, i32> {
        if !self.readable
            || self.writable
            || !self.read.is_empty()
            || self.position != 0
            || self.peek.is_some()
            || self.lookahead.is_some()
            || self.eof
            || self.control_eof
            || self.buffering != 1
            || self.size != BUFFER
            || !out.is_empty()
            || !out.memory().uses_global_allocator()
        {
            return Ok(false);
        }
        let Some(Resource::File(file)) = &mut self.resource else {
            return Ok(false);
        };
        let mut block = [0; BUFFER];
        let mut filled = file.read(&mut block).map_err(errno)?;
        // A regular file that fits in one read can use existing scoped
        // parser storage directly. Larger files retain the original
        // full-block threshold, including their short streaming tails.
        const MAX_DIRECT: usize = 64 * 1024;
        let scoped = out.capacity() >= BUFFER && out.allocated_capacity() == 0;
        let short = scoped && filled < BUFFER;
        let minimum = if scoped {
            BUFFER + BUFFER / 2
        } else {
            2 * BUFFER
        };
        let size = if filled != 0 && (filled == BUFFER || short) && !matches!(block[0], b'#' | 27) {
            file.metadata()
                .ok()
                .filter(|meta| meta.is_file())
                .and_then(|meta| usize::try_from(meta.len()).ok())
                .filter(|size| (minimum..=MAX_DIRECT).contains(size) || short && *size < BUFFER)
        } else {
            None
        };
        let Some(size) = size else {
            self.read.try_reserve(BUFFER).map_err(|_| 12)?;
            self.read.extend_from_slice(&block[..filled]);
            self.raw_len = filled;
            self.eof = filled == 0;
            return Ok(false);
        };
        // Large sources already use the ordinary streaming size hint.
        // Here the first full block bounds this medium-file reservation.
        let _ = out.try_reserve_exact(size);
        let mut eof = false;
        loop {
            // A short OS read is not necessarily EOF. Fill the block before
            // reserving it, and use exact growth only for the confirmed tail.
            while !eof && filled < BUFFER {
                let count = file.read(&mut block[filled..]).map_err(errno)?;
                if count == 0 {
                    eof = true;
                } else {
                    filled += count;
                }
            }
            if eof {
                out.try_reserve_exact(filled).map_err(|_| 12)?;
            }
            out.try_extend_from_slice(&block[..filled])
                .map_err(|_| 12)?;
            if eof {
                break;
            }
            filled = 0;
        }
        self.eof = true;
        Ok(true)
    }

    pub fn read_chars(&mut self, out: &mut impl ByteOutput, mut count: usize) -> Result<bool, i32> {
        self.flush()?;
        if count == 0 {
            return Ok(self.peek()?.is_some());
        }
        while count != 0 {
            if self.peek.is_none() && self.position < self.read.len() {
                let len = count.min(self.read.len() - self.position);
                out.extend_bytes(&self.read[self.position..self.position + len])
                    .map_err(|_| 12)?;
                self.position += len;
                count -= len;
            } else {
                out.reserve_bytes(1).map_err(|_| 12)?;
                let Some(byte) = self.get()? else {
                    break;
                };
                out.push_byte(byte);
                count -= 1;
            }
        }
        Ok(count == 0 || !out.is_empty())
    }
    pub fn read_line(&mut self, out: &mut impl ByteOutput) -> Result<bool, i32> {
        self.flush()?;
        // fgets followed by strlen is observable for embedded NUL bytes in 5.1.
        let mut chunk = [0; LINE_BUFFER];
        loop {
            let mut len = 0;
            while len + 1 < chunk.len() {
                if self.peek.is_none() && self.readable && self.position < self.read.len() {
                    let room = chunk.len() - 1 - len;
                    let buffered = &self.read[self.position..];
                    let bytes = &buffered[..room.min(buffered.len())];
                    let newline = find_byte(bytes, b'\n');
                    let count = newline.map_or(bytes.len(), |index| index + 1);
                    chunk[len..len + count].copy_from_slice(&bytes[..count]);
                    self.position += count;
                    len += count;
                    if newline.is_some() {
                        break;
                    }
                    continue;
                }
                let Some(byte) = self.get()? else {
                    break;
                };
                chunk[len] = byte;
                len += 1;
                if byte == b'\n' {
                    break;
                }
            }
            if len == 0 {
                return Ok(!out.is_empty());
            }
            let visible = find_byte(&chunk[..len], 0).unwrap_or(len);
            out.reserve_bytes(visible).map_err(|_| 12)?;
            if visible != 0 && chunk[visible - 1] == b'\n' {
                out.extend_bytes(&chunk[..visible - 1]).map_err(|_| 12)?;
                return Ok(true);
            }
            out.extend_bytes(&chunk[..visible]).map_err(|_| 12)?;
        }
    }
    fn reconcile(&mut self) -> Result<(), i32> {
        let consumed = self.position - usize::from(self.peek.is_some());
        let unread = self.read.len() - consumed;
        if unread != 0 {
            match self.resource.as_mut() {
                Some(Resource::File(f)) => {
                    let back = if cfg!(windows) && self.text && self.buffering != 0 {
                        let position = f.stream_position().map_err(errno)?;
                        if position == f.metadata().map_err(errno)?.len() {
                            unread as i64
                                + self.read[consumed..]
                                    .iter()
                                    .filter(|&&b| b == b'\n')
                                    .count() as i64
                                + i64::from(self.control_eof)
                        } else {
                            self.raw_len as i64
                                - consumed as i64
                                - self.read[..consumed]
                                    .iter()
                                    .filter(|&&b| b == b'\n')
                                    .count() as i64
                        }
                    } else {
                        unread as i64
                    };
                    f.seek(SeekFrom::Current(-back)).map_err(errno)?;
                }
                _ => return Err(29),
            }
        }
        self.read.clear();
        self.position = 0;
        self.peek = None;
        self.control_eof = false;
        self.raw_len = 0;
        self.lookahead = None;
        Ok(())
    }
    fn write_newlines(&self, bytes: &[u8]) -> usize {
        if cfg!(windows) && self.text {
            bytes.iter().filter(|&&byte| byte == b'\n').count()
        } else {
            0
        }
    }

    fn append_write_bytes(&mut self, bytes: &[u8], newlines: usize) {
        if newlines > bytes.len() / 8 {
            for &byte in bytes {
                if byte == b'\n' {
                    self.write.push(b'\r');
                }
                self.write.push(byte);
            }
        } else {
            let mut remaining = bytes;
            for _ in 0..newlines {
                let at = find_byte(remaining, b'\n').expect("counted newline in remaining text");
                self.write.extend_from_slice(&remaining[..at]);
                self.write.extend_from_slice(b"\r\n");
                remaining = &remaining[at + 1..];
            }
            self.write.extend_from_slice(remaining);
        }
    }

    pub(super) fn try_write_buffered(
        &mut self,
        parts: impl FnOnce(&mut BufferedWrite<'_>) -> Option<()>,
    ) -> bool {
        if !self.writable
            || self.buffering != 1
            || !matches!(self.resource, Some(Resource::File(_) | Resource::Pipe(_)))
            || !self.read.is_empty()
            || self.position != 0
            || self.peek.is_some()
            || self.control_eof
            || self.raw_len != 0
            || self.lookahead.is_some()
        {
            return false;
        }
        let start = self.write.len();
        let limit = self.write.capacity().min(self.size.saturating_sub(1));
        if start > limit {
            return false;
        }
        BufferedWrite {
            stream: self,
            limit,
        }
        .attempt(parts)
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<(), i32> {
        if bytes.is_empty() {
            return Ok(());
        }
        if !self.writable {
            return Err(9);
        }
        self.reconcile()?;
        if matches!(self.resource, Some(Resource::Output)) {
            return super::stdout_write(bytes).map_err(errno);
        }
        let newlines = self.write_newlines(bytes);
        if bytes.len() >= self.size.max(BUFFER)
            && newlines == 0
            && self.buffering == 1
            && self.write.is_empty()
            && let Some(Resource::File(file)) = self.resource.as_mut()
        {
            // This input is large enough to flush immediately. On error,
            // retain the pending bytes just as a failed buffered flush would.
            if let Err(error) = file.write_all(bytes) {
                self.write.try_reserve(bytes.len()).map_err(|_| 12)?;
                self.write.extend_from_slice(bytes);
                return Err(errno(error));
            }
            return Ok(());
        }
        let additional = bytes.len().checked_add(newlines).ok_or(12)?;
        self.write.try_reserve(additional).map_err(|_| 12)?;
        self.append_write_bytes(bytes, newlines);
        if matches!(self.resource, Some(Resource::Error)) {
            super::stdio::write_all(2, &self.write).map_err(errno)?;
            self.write.clear();
            if self.buffering == 0 {
                self.flush()?;
            }
            return Ok(());
        }
        if self.buffering == 0
            || self.write.len() >= self.size
            || (!cfg!(windows) && self.buffering == 2 && bytes.contains(&b'\n'))
        {
            self.flush()?;
        }
        Ok(())
    }
    pub fn flush(&mut self) -> Result<(), i32> {
        if matches!(self.resource, Some(Resource::Output)) {
            return super::stdout_flush().map_err(errno);
        }
        if !self.write.is_empty() {
            match self.resource.as_mut() {
                Some(Resource::File(f)) => f.write_all(&self.write),
                Some(Resource::Output) => super::stdio::write_all(1, &self.write),
                Some(Resource::Error) => super::stdio::write_all(2, &self.write),
                Some(Resource::Pipe(c)) => c.write_all(&self.write),
                _ => return Err(9),
            }
            .map_err(errno)?;
            self.write.clear();
        }
        match self.resource.as_mut() {
            Some(Resource::File(f)) => f.flush(),
            Some(Resource::Output | Resource::Error) => Ok(()),
            Some(Resource::Pipe(_)) if self.writable => Ok(()),
            _ => Ok(()),
        }
        .map_err(errno)
    }
    pub fn set_buffering(&mut self, mode: u8, size: usize) -> Result<(), i32> {
        self.flush()?;
        if matches!(self.resource, Some(Resource::Output)) {
            super::output::configure(mode, size).map_err(errno)?;
        }
        self.buffering = mode;
        self.size = size;
        Ok(())
    }
    pub fn seek(&mut self, mode: usize, offset: i64) -> Result<i64, i32> {
        self.flush()?;
        self.reconcile()?;
        let Some(Resource::File(f)) = self.resource.as_mut() else {
            return Err(29);
        };
        let position = match mode {
            0 if offset < 0 => return Err(22),
            0 => SeekFrom::Start(offset as u64),
            1 => SeekFrom::Current(offset),
            _ => SeekFrom::End(offset),
        };
        let result = f.seek(position).map_err(errno)?;
        self.eof = false;
        Ok(i64::try_from(result).unwrap_or(-1))
    }
    // std::fs::File::flush is a no-op. With no pending bytes, closing an
    // ordinary File can only release its handle and buffers.
    pub(super) fn close_without_writes(&mut self, read: &mut Vec<u8>) -> bool {
        if !self.write.is_empty() || !matches!(self.resource, Some(Resource::File(_))) {
            return false;
        }
        self.recycle_read_buffer(read);
        let result = self.close();
        debug_assert_eq!(result, Ok(None));
        true
    }

    pub fn close(&mut self) -> Result<Option<i32>, i32> {
        self.close_retaining_buffers(None)
    }

    pub(super) fn close_retaining_buffers(
        &mut self,
        buffers: Option<(&mut Vec<u8>, &mut Vec<u8>)>,
    ) -> Result<Option<i32>, i32> {
        let flush = self.flush();
        let resource = self.resource.take();
        if let Some((read, write)) = buffers
            && matches!(resource, Some(Resource::File(_)))
        {
            self.recycle_read_buffer(read);
            let capacity = self.write.capacity();
            if capacity <= BUFFER && capacity > write.capacity() {
                self.write.clear();
                std::mem::swap(write, &mut self.write);
            }
        }
        self.read = Vec::new();
        self.write = Vec::new();
        self.position = 0;
        self.peek = None;
        if let Some(Resource::Pipe(child)) = resource {
            return child.close().map(Some).map_err(errno);
        }
        flush.map(|_| None)
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        // Standard stdout remains a process resource when its Lua userdata dies.
        if self.resource.is_some() && !matches!(self.resource, Some(Resource::Output)) {
            let _ = self.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::tests::with_memory;

    #[cfg(not(windows))]
    #[test]
    #[allow(unsafe_code)]
    fn closed_text_reads_keep_exact_tails_and_restore_special_prefixes() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        fn source(bytes: &[u8]) -> Stream {
            let path = std::env::temp_dir().join(format!(
                "deadlua-closed-source-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            let mut file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&path)
                .unwrap();
            file.write_all(bytes).unwrap();
            file.seek(SeekFrom::Start(0)).unwrap();
            std::fs::remove_file(path).unwrap();
            Stream::new(Resource::File(file), true, false, true)
        }
        for length in [
            0,
            1,
            BUFFER,
            BUFFER + 1,
            2 * BUFFER,
            2 * BUFFER + 7,
            64 * 1024 + 7,
        ] {
            let bytes = vec![b'a'; length];
            let mut stream = source(&bytes);
            let mut output = Buffer::default();
            let direct = (2 * BUFFER..=64 * 1024).contains(&length);
            assert_eq!(stream.read_closed_text(&mut output), Ok(direct));
            if direct {
                assert_eq!(output.capacity(), length);
                assert!(stream.read.is_empty());
            } else {
                assert!(output.is_empty());
                stream.read_chars(&mut output, length).unwrap();
            }
            assert_eq!(&*output, bytes.as_slice());
            assert_eq!(stream.get(), Ok(None));
        }
        {
            let bytes = vec![b'a'; BUFFER + BUFFER / 2 - 1];
            let mut stream = source(&bytes);
            let mut storage = [std::mem::MaybeUninit::<u8>::uninit(); 16 * 1024];
            let mut output = Buffer::<u8, true>::from_owned_bytes(Buffer::default());
            // SAFETY: output is dropped before its exclusive stack storage.
            unsafe {
                output.attach(
                    std::ptr::NonNull::new(storage.as_mut_ptr().cast()).unwrap(),
                    storage.len(),
                );
            }
            assert_eq!(stream.read_closed_text(&mut output), Ok(false));
            assert!(output.is_empty());
            stream.read_chars(&mut output, bytes.len()).unwrap();
            assert_eq!(&*output, bytes.as_slice());
        }
        for length in [
            1,
            BUFFER - 1,
            BUFFER + BUFFER / 2 + 7,
            2 * BUFFER + 7,
            32 * 1024 + 7,
        ] {
            let bytes = vec![b'a'; length];
            let mut stream = source(&bytes);
            let mut storage = [std::mem::MaybeUninit::<u8>::uninit(); 16 * 1024];
            let mut output = Buffer::<u8, true>::from_owned_bytes(Buffer::default());
            // SAFETY: output is dropped or detached before its exclusive stack storage.
            unsafe {
                output.attach(
                    std::ptr::NonNull::new(storage.as_mut_ptr().cast()).unwrap(),
                    storage.len(),
                );
            }
            assert_eq!(stream.read_closed_text(&mut output), Ok(true));
            assert_eq!(&*output, bytes.as_slice());
            if length <= storage.len() {
                assert_eq!(output.allocated_capacity(), 0);
            } else {
                assert!(output.allocated_capacity() >= length);
            }
            output.own_bytes().unwrap();
            let owned = output.into_owned_bytes();
            assert_eq!(&*owned, bytes.as_slice());
        }
        for prefix in [b'#', 27] {
            let mut bytes = vec![b'x'; BUFFER + 11];
            bytes[0] = prefix;
            let mut stream = source(&bytes);
            let mut output = Buffer::default();
            assert_eq!(stream.read_closed_text(&mut output), Ok(false));
            assert!(output.is_empty());
            assert_eq!(stream.peek(), Ok(Some(prefix)));
            assert_eq!(stream.read_chars(&mut output, bytes.len()), Ok(true));
            assert_eq!(&*output, bytes.as_slice());
        }
    }

    #[test]
    fn numeric_run_leaves_the_first_uncopied_byte_on_growth_failure() {
        with_memory(|memory, attempts, reject| {
            let mut file = Stream::closed();
            file.readable = true;
            file.read = vec![b'1'; 64];
            file.read.extend_from_slice(b"2;");
            let mut bytes = Buffer::new_in(memory.clone());
            bytes.try_reserve_exact(64).unwrap();
            reject.set(attempts.get() + 1);
            let digit = |byte: u8| byte.is_ascii_digit();

            assert_eq!(file.read_digits(&mut bytes, 0, digit), Err(12));
            assert_eq!(&*bytes, &file.read[..64]);
            assert_eq!(file.position, 65);
            assert_eq!(file.peek(), Ok(Some(b'2')));

            reject.set(0);
            assert_eq!(file.read_digits(&mut bytes, 0, digit), Ok(1));
            assert_eq!(&*bytes, &file.read[..65]);
            assert_eq!(file.get(), Ok(Some(b';')));
        });
    }
}
