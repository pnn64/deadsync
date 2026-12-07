//! Sequential TAR metadata and physical payload ranges, for validated archive
//! planning without parsing the same headers again during extraction.
//!
//! Supports the old, USTAR, GNU and local PAX headers used by the updater.
//! GNU sparse metadata is validated but sparse entries are not exposed as
//! regular files. Path and installation policy belong to the caller.
// Compatible header and extension semantics adapted from tar-rs 0.4.46.
// See ../LICENSE-tar-MIT.
use std::{
    borrow::Cow,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const BLOCK: usize = 512;
const SKIP: usize = 32 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryType {
    Regular,
    Link,
    Symlink,
    Char,
    Block,
    Directory,
    Fifo,
    Continuous,
    GNULongName,
    GNULongLink,
    GNUSparse,
    XGlobalHeader,
    XHeader,
    #[doc(hidden)]
    __Nonexhaustive(u8),
}

impl EntryType {
    fn from_byte(value: u8) -> Self {
        match value {
            0 | b'0' => Self::Regular,
            b'1' => Self::Link,
            b'2' => Self::Symlink,
            b'3' => Self::Char,
            b'4' => Self::Block,
            b'5' => Self::Directory,
            b'6' => Self::Fifo,
            b'7' => Self::Continuous,
            b'L' => Self::GNULongName,
            b'K' => Self::GNULongLink,
            b'S' => Self::GNUSparse,
            b'g' => Self::XGlobalHeader,
            b'x' => Self::XHeader,
            byte => Self::__Nonexhaustive(byte),
        }
    }
    #[inline]
    pub fn is_file(self) -> bool {
        self == Self::Regular
    }
    #[inline]
    pub fn is_dir(self) -> bool {
        self == Self::Directory
    }
    fn is_extension(self) -> bool {
        matches!(
            self,
            Self::GNULongName | Self::GNULongLink | Self::XHeader | Self::XGlobalHeader
        )
    }
}

/// Physical range and metadata of an entry in the uncompressed TAR stream.
#[derive(Clone, Copy, Debug)]
pub struct EntryData {
    pub kind: EntryType,
    pub offset: u64,
    pub stored_size: u64,
    pub size: u64,
    mode: [u8; 8],
}
impl EntryData {
    /// Unix mode bits, or None for a malformed mode field.
    pub fn mode(self) -> Option<u32> {
        octal(&self.mode).ok().map(|n| n as u32)
    }
}

/// Metadata, not an extraction handle. Only ordinary files have a physical
/// payload that is also the complete logical file.
pub struct Entry {
    name: Vec<u8>,
    data: EntryData,
}
impl Entry {
    pub fn path_bytes(&self) -> &[u8] {
        &self.name
    }
    pub fn data(&self) -> EntryData {
        self.data
    }
    pub fn path(&self) -> io::Result<&Path> {
        path_from_bytes(&self.name)
    }
    pub fn into_parts(self) -> io::Result<(PathBuf, EntryData)> {
        Ok((owned_path(self.name)?, self.data))
    }
}

#[cfg(unix)]
fn path_from_bytes(bytes: &[u8]) -> io::Result<&Path> {
    use std::os::unix::ffi::OsStrExt;
    Ok(Path::new(std::ffi::OsStr::from_bytes(bytes)))
}
#[cfg(unix)]
fn owned_path(bytes: Vec<u8>) -> io::Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}
#[cfg(not(unix))]
fn unicode_error(bytes: &[u8]) -> io::Error {
    io::Error::other(format!(
        "only Unicode paths are supported on Windows: {}",
        String::from_utf8_lossy(bytes)
    ))
}
#[cfg(not(unix))]
fn path_from_bytes(bytes: &[u8]) -> io::Result<&Path> {
    std::str::from_utf8(bytes)
        .map(Path::new)
        .map_err(|_| unicode_error(bytes))
}
#[cfg(not(unix))]
fn owned_path(bytes: Vec<u8>) -> io::Result<PathBuf> {
    String::from_utf8(bytes)
        .map(PathBuf::from)
        .map_err(|e| unicode_error(e.as_bytes()))
}

fn nul_prefix(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(bytes.len())]
}
fn octal(bytes: &[u8]) -> io::Result<u64> {
    let bytes = nul_prefix(bytes);
    let text = std::str::from_utf8(bytes).map_err(|_| {
        io::Error::other(format!(
            "numeric field did not have utf-8 text: {}",
            String::from_utf8_lossy(bytes)
        ))
    })?;
    u64::from_str_radix(text.trim(), 8)
        .map_err(|_| io::Error::other(format!("numeric field was not a number: {text}")))
}
fn number(bytes: &[u8]) -> io::Result<u64> {
    if bytes[0] & 0x80 == 0 {
        return octal(bytes);
    }
    // The 12-byte GNU binary field stores the native u64 in its last eight bytes.
    Ok(u64::from_be_bytes(
        bytes[bytes.len() - 8..].try_into().unwrap(),
    ))
}
fn ustar(header: &[u8; BLOCK]) -> bool {
    &header[257..265] == b"ustar\x0000"
}
fn gnu(header: &[u8; BLOCK]) -> bool {
    &header[257..265] == b"ustar  \0"
}
fn header_path(header: &[u8; BLOCK]) -> Cow<'_, [u8]> {
    let name = nul_prefix(&header[..100]);
    if ustar(header) && header[345] != 0 {
        let prefix = nul_prefix(&header[345..500]);
        let mut path = Vec::with_capacity(prefix.len() + 1 + name.len());
        path.extend_from_slice(prefix);
        path.push(b'/');
        path.extend_from_slice(name);
        Cow::Owned(path)
    } else {
        Cow::Borrowed(name)
    }
}
fn field_error(err: io::Error, field: &str, header: &[u8; BLOCK]) -> io::Error {
    io::Error::new(
        err.kind(),
        format!(
            "{err} when getting {field} for {}",
            String::from_utf8_lossy(&header_path(header))
        ),
    )
}

#[derive(Default)]
struct Pax {
    name: Option<Vec<u8>>,
    size: Option<u64>,
}
impl Pax {
    fn parse(body: &[u8]) -> Self {
        let mut pax = Self::default();
        let mut size_done = false;
        for line in body.split(|&b| b == b'\n') {
            if line.is_empty() {
                break;
            }
            let pair = (|| {
                let space = line.iter().position(|&b| b == b' ')?;
                let len: usize = std::str::from_utf8(&line[..space]).ok()?.parse().ok()?;
                if len != line.len() + 1 {
                    return None;
                }
                let kv = &line[space + 1..];
                let equals = kv.iter().position(|&b| b == b'=')?;
                Some((&kv[..equals], &kv[equals + 1..]))
            })();
            let Some((key, value)) = pair else {
                size_done = true;
                continue;
            };
            if key == b"size" && !size_done {
                size_done = true;
                pax.size = std::str::from_utf8(value).ok().and_then(|s| s.parse().ok());
            }
            if key == b"path" && pax.name.is_none() {
                pax.name = Some(value.to_vec());
            }
        }
        pax
    }
}

struct Raw {
    header: [u8; BLOCK],
    data: EntryData,
}

/// Forward reader over the uncompressed TAR stream. `next_entry` validates
/// headers and advances across stored data and padding. `skip_to` and `Read`
/// also support replaying validated physical ranges without re-parsing them.
pub struct Reader<R> {
    source: R,
    position: u64,
    next_header: u64,
    scratch: Vec<u8>,
    done: bool,
}
impl<R: Read> Reader<R> {
    pub fn new(source: R) -> Self {
        Self {
            source,
            position: 0,
            next_header: 0,
            scratch: Vec::new(),
            done: false,
        }
    }
    pub fn position(&self) -> u64 {
        self.position
    }
    pub fn into_inner(self) -> R {
        self.source
    }

    /// Advance without seeking or assuming that bytes skipped actually exist.
    pub fn skip_to(&mut self, offset: u64) -> io::Result<()> {
        let mut left = offset.checked_sub(self.position).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "tar reader cannot seek backwards",
            )
        })?;
        if left == 0 {
            return Ok(());
        }
        if self.scratch.is_empty() {
            self.scratch.resize(SKIP, 0);
        }
        while left != 0 {
            let requested = left.min(SKIP as u64) as usize;
            let n = self.source.read(&mut self.scratch[..requested])?;
            if n == 0 {
                return Err(io::Error::other("unexpected EOF during skip"));
            }
            self.position += n as u64;
            left -= n as u64;
        }
        Ok(())
    }
    /// Copy up to the given stored byte count, reusing the skip buffer and
    /// issuing larger reads/writes than the general-purpose io::copy fallback.
    /// As with Read::take + io::copy, a short source returns the bytes copied;
    /// the caller's subsequent validated skip detects an incomplete archive.
    pub fn copy_payload<W: Write>(&mut self, count: u64, output: &mut W) -> io::Result<u64> {
        const COPY: usize = 64 * 1024;
        if count == 0 {
            return Ok(0);
        }
        if self.scratch.len() < COPY {
            self.scratch.resize(COPY, 0);
        }
        let mut left = count;
        while left != 0 {
            let requested = left.min(COPY as u64) as usize;
            let n = match self.source.read(&mut self.scratch[..requested]) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                result => result?,
            };
            if n == 0 {
                break;
            }
            self.position = self
                .position
                .checked_add(n as u64)
                .ok_or_else(|| io::Error::other("size overflow"))?;
            output.write_all(&self.scratch[..n])?;
            left -= n as u64;
        }
        Ok(count - left)
    }

    fn block(&mut self, header: &mut [u8; BLOCK]) -> io::Result<bool> {
        let mut n = 0;
        while n != BLOCK {
            let got = self.read(&mut header[n..])?;
            if got == 0 {
                return if n == 0 {
                    Ok(false)
                } else {
                    Err(io::Error::other("failed to read entire block"))
                };
            }
            n += got;
        }
        Ok(true)
    }
    fn raw(&mut self, pax: Option<&Pax>) -> io::Result<Option<Raw>> {
        self.skip_to(self.next_header)?;
        let mut header = [0u8; BLOCK];
        if !self.block(&mut header)? || header.iter().all(|&b| b == 0) {
            return Ok(None);
        }
        let actual = header[..148]
            .iter()
            .chain(&header[156..])
            .map(|&b| u32::from(b))
            .sum::<u32>()
            + 8 * 32;
        let expected =
            octal(&header[148..156]).map_err(|e| field_error(e, "cksum", &header))? as u32;
        if actual != expected {
            return Err(io::Error::other("archive header checksum mismatch"));
        }
        let kind = EntryType::from_byte(header[156]);
        let stored_size = number(&header[124..136]).map_err(|e| field_error(e, "size", &header))?;
        let stored_size = if !kind.is_extension() {
            pax.and_then(|p| p.size).unwrap_or(stored_size)
        } else {
            stored_size
        };
        let padded = stored_size
            .checked_add((BLOCK - 1) as u64)
            .ok_or_else(|| io::Error::other("size overflow"))?
            & !((BLOCK - 1) as u64);
        self.next_header = self
            .position
            .checked_add(padded)
            .ok_or_else(|| io::Error::other("size overflow"))?;
        let data = EntryData {
            kind,
            offset: self.position,
            stored_size,
            size: stored_size,
            mode: header[100..108].try_into().unwrap(),
        };
        Ok(Some(Raw { header, data }))
    }
    fn extension(&mut self, size: u64) -> io::Result<Vec<u8>> {
        let mut body = Vec::with_capacity(size.min(128 * 1024) as usize);
        self.by_ref().take(size).read_to_end(&mut body)?;
        Ok(body)
    }
    /// Return the next logical member, consuming GNU long-name/link and local
    /// PAX extensions. Stops at the first zero block or clean EOF.
    pub fn next_entry(&mut self) -> io::Result<Option<Entry>> {
        if self.done {
            return Ok(None);
        }
        let result = self.next_entry_inner();
        self.done = !matches!(&result, Ok(Some(_)));
        result
    }
    fn next_entry_inner(&mut self) -> io::Result<Option<Entry>> {
        let mut long_name: Option<Vec<u8>> = None;
        let mut long_link = false;
        let mut pax: Option<Pax> = None;
        loop {
            let Some(mut raw) = self.raw(pax.as_ref())? else {
                if long_name.is_some() || long_link || pax.is_some() {
                    return Err(io::Error::other(
                        "members found describing a future member but no future member found",
                    ));
                }
                return Ok(None);
            };
            let recognized = ustar(&raw.header) || gnu(&raw.header);
            if recognized {
                match raw.data.kind {
                    EntryType::GNULongName => {
                        if long_name.is_some() {
                            return Err(io::Error::other(
                                "two long name entries describing the same member",
                            ));
                        }
                        long_name = Some(self.extension(raw.data.stored_size)?);
                        continue;
                    }
                    EntryType::GNULongLink => {
                        if long_link {
                            return Err(io::Error::other(
                                "two long name entries describing the same member",
                            ));
                        }
                        self.extension(raw.data.stored_size)?;
                        long_link = true;
                        continue;
                    }
                    EntryType::XHeader => {
                        if pax.is_some() {
                            return Err(io::Error::other(
                                "two pax extensions entries describing the same member",
                            ));
                        }
                        pax = Some(Pax::parse(&self.extension(raw.data.stored_size)?));
                        continue;
                    }
                    _ => {}
                }
            }
            if raw.data.kind == EntryType::GNUSparse {
                self.sparse(&mut raw)?;
            }
            let name = if let Some(mut name) = long_name {
                if name.last() == Some(&0) {
                    name.pop();
                }
                name
            } else if let Some(name) = pax.and_then(|p| p.name) {
                name
            } else {
                header_path(&raw.header).into_owned()
            };
            return Ok(Some(Entry {
                name,
                data: raw.data,
            }));
        }
    }
    // Validate GNU sparse metadata, even though updater policy rejects sparse
    // entries rather than interpreting them as ordinary files.
    fn sparse(&mut self, raw: &mut Raw) -> io::Result<()> {
        if !gnu(&raw.header) {
            return Err(io::Error::other(
                "sparse entry type listed but not GNU header",
            ));
        }
        let size = raw.data.stored_size;
        let mut remaining = size;
        let mut cur = 0u64;
        let mut add = |block: &[u8]| -> io::Result<()> {
            if block[0] == 0 || block[12] == 0 {
                return Ok(());
            }
            let off = number(&block[..12]).map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!("{e} when getting offset from sparse header"),
                )
            })?;
            let len = number(&block[12..]).map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!("{e} when getting length from sparse header"),
                )
            })?;
            if len != 0 && (size - remaining) % BLOCK as u64 != 0 {
                return Err(io::Error::other(
                    "previous block in sparse file was not aligned to 512-byte boundary",
                ));
            }
            if off < cur {
                return Err(io::Error::other(
                    "out of order or overlapping sparse blocks",
                ));
            }
            cur = off.checked_add(len).ok_or_else(|| {
                io::Error::other("more bytes listed in sparse file than u64 can hold")
            })?;
            remaining = remaining.checked_sub(len).ok_or_else(|| {
                io::Error::other("sparse file consumed more data than the header listed")
            })?;
            Ok(())
        };
        for slot in raw.header[386..482].chunks_exact(24) {
            add(slot)?;
        }
        let mut extended = raw.header[482] == 1;
        while extended {
            let mut block = [0u8; BLOCK];
            if !self.block(&mut block)? {
                return Err(io::Error::other("failed to read extension"));
            }
            self.next_header = self
                .next_header
                .checked_add(BLOCK as u64)
                .ok_or_else(|| io::Error::other("size overflow"))?;
            for slot in block[..504].chunks_exact(24) {
                add(slot)?;
            }
            extended = block[504] == 1;
        }
        let real = number(&raw.header[483..495]).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "{e} when getting real_size for {}:{}",
                    String::from_utf8_lossy(nul_prefix(&raw.header[297..329])),
                    String::from_utf8_lossy(nul_prefix(&raw.header[265..297]))
                ),
            )
        })?;
        if cur != real {
            return Err(io::Error::other(
                "mismatch in sparse file chunks and size in header",
            ));
        }
        if remaining > 0 {
            return Err(io::Error::other(
                "mismatch in sparse file chunks and entry size in header",
            ));
        }
        raw.data.size = cur;
        raw.data.offset = self.position;
        Ok(())
    }
}
impl<R: Read> Read for Reader<R> {
    #[inline]
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let n = self.source.read(buffer)?;
        self.position = self
            .position
            .checked_add(n as u64)
            .ok_or_else(|| io::Error::other("size overflow"))?;
        Ok(n)
    }
}
