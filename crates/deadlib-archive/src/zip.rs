//! Indexed ZIP reader for stored and raw DEFLATE entries (including ZIP64).
//! Payloads are bounded by the central-directory sizes and checked on EOF.
//! Compatibility semantics were checked against zip-rs (see LICENSE-zip-MIT).
use deadlib_compress::{
    checksum::{Crc32, crc32},
    raw,
};
use std::{
    borrow::Cow,
    collections::{HashMap, hash_map::Entry},
    fmt,
    io::{self, BufReader, Read, Seek, SeekFrom, Take},
    path::PathBuf,
};

#[derive(Debug)]
pub enum ZipError {
    Io(io::Error),
    InvalidArchive(&'static str),
    UnsupportedArchive(&'static str),
    FileNotFound,
    CompressionMethodNotSupported(u16),
}

impl fmt::Display for ZipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "i/o error: {e}"),
            Self::InvalidArchive(e) => write!(f, "invalid Zip archive: {e}"),
            Self::UnsupportedArchive(e) => write!(f, "unsupported Zip archive: {e}"),
            Self::FileNotFound => f.write_str("specified file not found in archive"),
            Self::CompressionMethodNotSupported(id) => {
                write!(f, "compression method not supported: {id}")
            }
        }
    }
}
impl std::error::Error for ZipError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}
impl From<io::Error> for ZipError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
type Result<T> = std::result::Result<T, ZipError>;

#[derive(Clone, Copy, Default)]
pub enum ArchiveOffset {
    #[default]
    Detect,
    Known(u64),
}
#[derive(Clone, Copy, Default)]
pub struct Config {
    pub archive_offset: ArchiveOffset,
}

const END: u32 = 0x06054b50;
const END64: u32 = 0x06064b50;
const LOCATOR64: u32 = 0x07064b50;
const CENTRAL: u32 = 0x02014b50;
const LOCAL: u32 = 0x04034b50;
const MULTIDISK: ZipError =
    ZipError::UnsupportedArchive("Support for multi-disk files is not implemented");
const NO_END: ZipError = ZipError::InvalidArchive("Could not find central directory end");
const BAD_DIRECTORY: ZipError =
    ZipError::InvalidArchive("Invalid central directory size or offset");

#[inline]
fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}
#[inline]
fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}
#[inline]
fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}
fn read_at<const N: usize>(r: &mut (impl Read + Seek), pos: u64) -> Result<[u8; N]> {
    let mut buf = [0; N];
    r.seek(SeekFrom::Start(pos))?;
    r.read_exact(&mut buf)?;
    Ok(buf)
}

struct Directory {
    start: u64,
    size: u64,
    count: usize,
    offset: u64,
}

// Read the ordinary footer directly, only searching the comment window when
// needed. HTTP range-backed readers need not fetch any payload bytes here.
fn end_record(r: &mut (impl Read + Seek), len: u64) -> Result<(u64, [u8; 22])> {
    let pos = len.checked_sub(22).ok_or(NO_END)?;
    let end = read_at::<22>(r, pos)?;
    if u32_at(&end, 0) == END && u16_at(&end, 20) == 0 {
        return Ok((pos, end));
    }
    let mut window = 1024u64.min(len);
    loop {
        let start = len - window;
        let mut tail = vec![0; window as usize];
        r.seek(SeekFrom::Start(start))?;
        r.read_exact(&mut tail)?;
        if let Some(i) = (0..=tail.len() - 22).rev().find(|&i| {
            u32_at(&tail, i) == END && i + 22 + usize::from(u16_at(&tail, i + 20)) <= tail.len()
        }) {
            return Ok((start + i as u64, tail[i..i + 22].try_into().unwrap()));
        }
        let max = len.min(65_557);
        if window == max {
            return Err(NO_END);
        }
        window = (window * 4).min(max);
    }
}

// ZIP64's footer can include an extensible sector. Its locator points
// directly at the record for ordinary ZIPs; a prepended archive may need
// to resolve that relative pointer against the actual end of the sector.
fn valid_zip64_footer(record: &[u8; 56], at: u64, locator: u64) -> bool {
    u32_at(record, 0) == END64
        && u64_at(record, 4) >= 44
        && at
            .checked_add(12)
            .and_then(|pos| pos.checked_add(u64_at(record, 4)))
            == Some(locator)
}

fn zip64_footer(
    r: &mut (impl Read + Seek),
    pointer: u64,
    locator: u64,
    detect: bool,
) -> Result<(u64, [u8; 56])> {
    let standard = locator.checked_sub(56).ok_or(BAD_DIRECTORY)?;
    if pointer > standard {
        return Err(BAD_DIRECTORY);
    }
    if detect && pointer != standard {
        let record = read_at::<56>(r, standard)?;
        if valid_zip64_footer(&record, standard, locator) {
            return Ok((standard, record));
        }
    }
    let record = read_at::<56>(r, pointer)?;
    if valid_zip64_footer(&record, pointer, locator) {
        return Ok((pointer, record));
    }
    if !detect {
        return Err(BAD_DIRECTORY);
    }
    // Rare: relative offsets with a nonempty extensible sector. Look for
    // its footer using bounded memory, including records crossing chunks.
    let mut window = vec![0; 64 * 1024];
    let mut right = locator;
    while right >= pointer + 56 {
        let left = right.saturating_sub(window.len() as u64).max(pointer);
        let bytes = &mut window[..(right - left) as usize];
        r.seek(SeekFrom::Start(left))?;
        r.read_exact(bytes)?;
        for i in (0..=bytes.len() - 56).rev() {
            if u32_at(bytes, i) == END64 {
                let record = bytes[i..i + 56].try_into().unwrap();
                let at = left + i as u64;
                if valid_zip64_footer(&record, at, locator) {
                    return Ok((at, record));
                }
            }
        }
        if left == pointer {
            break;
        }
        right = left + 55;
    }
    Err(BAD_DIRECTORY)
}

fn directory(r: &mut (impl Read + Seek), config: Config) -> Result<Directory> {
    let len = r.seek(SeekFrom::End(0))?;
    let (end_pos, end) = end_record(r, len)?;
    let mut boundary = end_pos;
    let mut zip64_offset = None;
    let mut size = u64::from(u32_at(&end, 12));
    let mut start = u64::from(u32_at(&end, 16));
    let mut count = u64::from(u16_at(&end, 10));
    if u16_at(&end, 4) != 0 || u16_at(&end, 6) != 0 || u16_at(&end, 8) != u16_at(&end, 10) {
        return Err(MULTIDISK);
    }
    if let Some(locator_pos) = end_pos.checked_sub(20) {
        let locator = read_at::<20>(r, locator_pos)?;
        if u32_at(&locator, 0) == LOCATOR64 {
            if u32_at(&locator, 4) != 0 || u32_at(&locator, 16) != 1 {
                return Err(MULTIDISK);
            }
            let declared = u64_at(&locator, 8);
            let pointer = match config.archive_offset {
                ArchiveOffset::Known(offset) => {
                    declared.checked_add(offset).ok_or(BAD_DIRECTORY)?
                }
                ArchiveOffset::Detect => declared,
            };
            let (actual, record) = zip64_footer(
                r,
                pointer,
                locator_pos,
                matches!(config.archive_offset, ArchiveOffset::Detect),
            )?;
            if u32_at(&record, 16) != 0
                || u32_at(&record, 20) != 0
                || u64_at(&record, 24) != u64_at(&record, 32)
            {
                return Err(MULTIDISK);
            }
            boundary = actual;
            zip64_offset = actual.checked_sub(declared);
            count = u64_at(&record, 32);
            size = u64_at(&record, 40);
            start = u64_at(&record, 48);
        }
    }
    let offset = match config.archive_offset {
        ArchiveOffset::Known(offset) => offset,
        ArchiveOffset::Detect => match zip64_offset {
            Some(offset) => offset,
            None => boundary
                .checked_sub(size)
                .and_then(|n| n.checked_sub(start))
                .ok_or(BAD_DIRECTORY)?,
        },
    };
    let start = start.checked_add(offset).ok_or(BAD_DIRECTORY)?;
    if start.checked_add(size).is_none_or(|end| end > boundary) || count > size / 46 {
        return Err(BAD_DIRECTORY);
    }
    let count = usize::try_from(count).map_err(|_| BAD_DIRECTORY)?;
    Ok(Directory {
        start,
        size,
        count,
        offset,
    })
}

struct Metadata {
    name: Vec<u8>,
    header_start: u64,
    data_start: Option<u64>,
    compressed: u64,
    size: u64,
    crc: u32,
    flags: u16,
    method: u16,
    mode: Option<u32>,
}

fn unix_mode(system: u8, attrs: u32) -> Option<u32> {
    if attrs == 0 {
        return None;
    }
    let high = attrs >> 16;
    match system {
        0 => {
            let mode = if attrs & 0x10 != 0 {
                0o040775
            } else {
                0o100664
            };
            Some(if attrs & 1 != 0 { mode & !0o222 } else { mode })
        }
        3 => Some(high & !0o7000),
        _ => (high != 0).then_some(high & !0o7000),
    }
}

fn extra_fields(meta: &mut Metadata, name: &mut Vec<u8>, mut bytes: &[u8]) -> Result<()> {
    const BAD_EXTRA: ZipError = ZipError::InvalidArchive("Invalid extra field");
    let mut name_crc = None;
    while bytes.len() >= 4 {
        let id = u16_at(bytes, 0);
        let len = usize::from(u16_at(bytes, 2));
        let data = bytes.get(4..4 + len).ok_or(BAD_EXTRA)?;
        bytes = &bytes[4 + len..];
        match id {
            1 => {
                let mut data = data;
                let mut next = || {
                    let (word, rest) = data.split_first_chunk::<8>().ok_or(BAD_EXTRA)?;
                    data = rest;
                    Ok::<_, ZipError>(u64::from_le_bytes(*word))
                };
                if meta.size == u64::from(u32::MAX) {
                    meta.size = next()?;
                }
                if meta.compressed == u64::from(u32::MAX) {
                    meta.compressed = next()?;
                }
                if meta.header_start == u64::from(u32::MAX) {
                    meta.header_start = next()?;
                }
            }
            0x5455 if data.is_empty() => {
                return Err(ZipError::InvalidArchive(
                    "Extended timestamp field is empty",
                ));
            }
            0x6375 if data.len() < 5 => return Err(BAD_EXTRA),
            0x7075 => {
                if data.len() < 5 {
                    return Err(BAD_EXTRA);
                }
                if u32_at(data, 1) == *name_crc.get_or_insert_with(|| crc32(name))
                    && std::str::from_utf8(&data[5..]).is_ok()
                {
                    name.clear();
                    name.extend_from_slice(&data[5..]);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn reserve<T>(v: &mut Vec<T>, n: usize) -> Result<()> {
    v.try_reserve(n)
        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory).into())
}

fn entries(r: &mut (impl Read + Seek), dir: Directory) -> Result<Vec<Metadata>> {
    r.seek(SeekFrom::Start(dir.start))?;
    let mut r = BufReader::with_capacity(dir.size.min(128 * 1024) as usize, r.take(dir.size));
    // Do not preallocate an unbounded amount from an untrusted count.
    let initial = dir.count.min(65536);
    let mut entries = Vec::new();
    reserve(&mut entries, initial)?;
    let mut names = HashMap::new();
    names
        .try_reserve(initial)
        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
    let mut scratch = Vec::new();
    for _ in 0..dir.count {
        let mut fixed = [0; 46];
        r.read_exact(&mut fixed)?;
        if u32_at(&fixed, 0) != CENTRAL {
            return Err(ZipError::InvalidArchive("Invalid Central Directory header"));
        }
        if u16_at(&fixed, 34) != 0 && u16_at(&fixed, 34) != u16::MAX {
            return Err(MULTIDISK);
        }
        let mut meta = Metadata {
            name: Vec::new(),
            size: u32_at(&fixed, 24) as u64,
            compressed: u32_at(&fixed, 20) as u64,
            header_start: u32_at(&fixed, 42) as u64,
            data_start: None,
            crc: u32_at(&fixed, 16),
            flags: u16_at(&fixed, 8),
            method: u16_at(&fixed, 10),
            mode: unix_mode(fixed[5], u32_at(&fixed, 38)),
        };
        let mut name = vec![0; usize::from(u16_at(&fixed, 28))];
        r.read_exact(&mut name)?;
        let extra = usize::from(u16_at(&fixed, 30));
        scratch.resize(extra + usize::from(u16_at(&fixed, 32)), 0);
        r.read_exact(&mut scratch)?;
        extra_fields(&mut meta, &mut name, &scratch[..extra])?;
        meta.header_start = meta
            .header_start
            .checked_add(dir.offset)
            .ok_or(BAD_DIRECTORY)?;
        // One owned copy of each effective raw name. Duplicates retain the
        // first slot, using the last directory record's metadata.
        match names.entry(name) {
            Entry::Occupied(e) => entries[*e.get()] = meta,
            Entry::Vacant(e) => {
                e.insert(entries.len());
                entries.push(meta);
            }
        }
    }
    for (name, i) in names {
        entries[i].name = name;
    }
    Ok(entries)
}

fn data_start(reader: &mut (impl Read + Seek), meta: &mut Metadata) -> Result<u64> {
    let start = if let Some(pos) = meta.data_start {
        pos
    } else {
        let header = read_at::<30>(reader, meta.header_start)?;
        if u32_at(&header, 0) != LOCAL {
            return Err(ZipError::InvalidArchive("Invalid local file header"));
        }
        let pos = meta
            .header_start
            .checked_add(30 + u64::from(u16_at(&header, 26)) + u64::from(u16_at(&header, 28)))
            .ok_or(ZipError::InvalidArchive(
                "Local header end offset overflows u64",
            ))?;
        pos.checked_add(meta.compressed)
            .ok_or(ZipError::InvalidArchive(
                "File data end offset overflows u64",
            ))?;
        meta.data_start = Some(pos);
        pos
    };
    Ok(start)
}

pub struct ZipArchive<R> {
    reader: R,
    entries: Vec<Metadata>,
    scratch: raw::Scratch,
}
impl<R: Read + Seek> ZipArchive<R> {
    pub fn new(reader: R) -> Result<Self> {
        Self::with_config(Config::default(), reader)
    }
    pub fn with_config(config: Config, mut reader: R) -> Result<Self> {
        let dir = directory(&mut reader, config)?;
        let entries = entries(&mut reader, dir)?;
        Ok(Self {
            reader,
            entries,
            scratch: raw::Scratch::default(),
        })
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn file_names(&self) -> impl Iterator<Item = Result<Cow<'_, str>>> {
        self.entries.iter().map(|e| Ok(decode_name(&e.name)))
    }
    /// Resolve every local header before writing any files. No payload
    /// reads or redundant seeks to the payload positions are necessary.
    pub fn validate_headers(&mut self) -> Result<()> {
        for meta in &mut self.entries {
            data_start(&mut self.reader, meta)?;
        }
        Ok(())
    }
    pub fn by_index(&mut self, i: usize) -> Result<ZipFile<'_, R>> {
        self.open(i, false)
    }
    pub fn by_index_raw(&mut self, i: usize) -> Result<ZipFile<'_, R>> {
        self.open(i, true)
    }
    fn open(&mut self, i: usize, raw_only: bool) -> Result<ZipFile<'_, R>> {
        let meta = self.entries.get_mut(i).ok_or(ZipError::FileNotFound)?;
        let start = data_start(&mut self.reader, meta)?;
        self.reader.seek(SeekFrom::Start(start))?;
        let source = (&mut self.reader).take(meta.compressed);
        let payload = if raw_only {
            Payload::Raw(source)
        } else {
            if meta.flags & 1 != 0 {
                return Err(ZipError::UnsupportedArchive(
                    "Password required to decrypt file",
                ));
            }
            match meta.method {
                0 => Payload::Stored(source),
                8 => Payload::Deflated(self.scratch.reader(source)),
                method => return Err(ZipError::CompressionMethodNotSupported(method)),
            }
        };
        Ok(ZipFile {
            meta,
            payload,
            crc: Crc32::new(),
            count: 0,
        })
    }
}

enum Payload<'a, R> {
    Raw(Take<&'a mut R>),
    Stored(Take<&'a mut R>),
    Deflated(raw::Reader<'a, Take<&'a mut R>>),
}
impl<R: Read> Read for Payload<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Raw(r) | Self::Stored(r) => r.read(buf),
            Self::Deflated(r) => r.read(buf),
        }
    }
}

pub struct ZipFile<'a, R> {
    meta: &'a Metadata,
    payload: Payload<'a, R>,
    crc: Crc32,
    count: u64,
}
impl<R> ZipFile<'_, R> {
    pub fn name(&self) -> Result<Cow<'_, str>> {
        Ok(decode_name(&self.meta.name))
    }
    pub fn header_start(&self) -> u64 {
        self.meta.header_start
    }
    pub fn compressed_size(&self) -> u64 {
        self.meta.compressed
    }
    pub fn size(&self) -> u64 {
        self.meta.size
    }
    pub fn crc32(&self) -> u32 {
        self.meta.crc
    }
    pub fn is_dir(&self) -> bool {
        matches!(self.meta.name.last(), Some(b'/' | b'\\'))
    }
    pub fn unix_mode(&self) -> Option<u32> {
        self.meta.mode
    }
    pub fn is_symlink(&self) -> bool {
        self.unix_mode()
            .is_some_and(|mode| mode & 0o120000 == 0o120000)
    }
    pub fn is_file(&self) -> bool {
        !self.is_dir() && !self.is_symlink()
    }
    pub fn enclosed_name(&self) -> Option<PathBuf> {
        enclosed_name(&self.name().ok()?)
    }
}
impl<R: Read> Read for ZipFile<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.payload.read(buf)?;
        if !matches!(self.payload, Payload::Raw(_)) {
            self.count = self.count.saturating_add(n as u64);
            if self.count > self.meta.size {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "File is larger than its declared uncompressed size",
                ));
            }
            self.crc.update(&buf[..n]);
            if n == 0 && !buf.is_empty() && self.crc.finish() != self.meta.crc {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Invalid checksum",
                ));
            }
        }
        Ok(n)
    }
    fn read_to_end(&mut self, buf: &mut Vec<u8>) -> io::Result<usize> {
        if matches!(self.payload, Payload::Raw(_)) {
            return self.payload.read_to_end(buf);
        }
        let start = buf.len();
        let limit = self.meta.size.saturating_sub(self.count).saturating_add(1);
        let n = (&mut self.payload).take(limit).read_to_end(buf)?;
        self.count = self.count.saturating_add(n as u64);
        if self.count > self.meta.size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "File is larger than its declared uncompressed size",
            ));
        }
        self.crc.update(&buf[start..]);
        if self.crc.finish() != self.meta.crc {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid checksum",
            ));
        }
        Ok(n)
    }
}

fn decode_name(bytes: &[u8]) -> Cow<'_, str> {
    if let Ok(name) = std::str::from_utf8(bytes) {
        return Cow::Borrowed(name);
    }
    Cow::Owned(
        bytes
            .iter()
            .map(|&b| {
                if b < 128 {
                    b as char
                } else {
                    CP437[usize::from(b - 128)]
                }
            })
            .collect(),
    )
}

fn enclosed_name(name: &str) -> Option<PathBuf> {
    if name.contains('\0') {
        return None;
    }
    let mut path = PathBuf::new();
    #[cfg(windows)]
    {
        use std::path::{Component, Path};
        for component in Path::new(name).components() {
            match component {
                Component::Prefix(_) | Component::RootDir => {
                    if !path.as_os_str().is_empty() {
                        return None;
                    }
                }
                Component::CurDir => (),
                Component::ParentDir => append_component(&mut path, "..")?,
                Component::Normal(part) => append_component(&mut path, part.to_str()?)?,
            }
        }
    }
    #[cfg(not(windows))]
    {
        // ZIP paths have Windows separators even on Unix. Drop an ordinary
        // leading network root just as we drop a drive or local root; special
        // namespaces are not portable archive paths.
        let mut parts = name.split(['/', '\\']).filter(|p| !p.is_empty());
        if name.starts_with("\\\\") || name.starts_with("//") {
            let server = parts.next()?;
            if matches!(server, "?" | ".") {
                return None;
            }
            parts.next()?;
        }
        for part in parts {
            append_component(&mut path, part)?;
        }
    }
    Some(path)
}

fn append_component(path: &mut PathBuf, mut part: &str) -> Option<()> {
    // A drive prefix can occur after a root or after components cancelled by
    // parent normalization. It is never permitted to replace a nonempty path.
    while let [drive, b':', ..] = part.as_bytes() {
        if !drive.is_ascii_alphabetic() {
            break;
        }
        if !path.as_os_str().is_empty() {
            return None;
        }
        part = &part[2..];
    }
    match part {
        "" | "." => (),
        ".." => {
            if !path.pop() {
                return None;
            }
        }
        part => {
            if part.contains(['/', '\\']) {
                return None;
            }
            #[cfg(windows)]
            if invalid_windows_component(part) {
                return None;
            }
            path.push(part);
        }
    }
    Some(())
}

#[cfg(windows)]
fn invalid_windows_component(part: &str) -> bool {
    if part.contains(['<', '>', ':', '"', '|', '?', '*'])
        || part.bytes().any(|b| b.is_ascii_control())
        || part.ends_with(['.', ' '])
        || part.encode_utf16().count() > 255
    {
        return true;
    }
    let stem = part.split('.').next().unwrap().trim_end_matches([' ', '.']);
    if [
        "CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "CLOCK$", "CONFIG$",
    ]
    .iter()
    .any(|s| stem.eq_ignore_ascii_case(s))
    {
        return true;
    }
    if let Some(prefix) = stem.get(..3) {
        let rest = &stem[3..];
        if prefix.eq_ignore_ascii_case("COM") || prefix.eq_ignore_ascii_case("LPT") {
            return matches!(
                rest,
                "1" | "2"
                    | "3"
                    | "4"
                    | "5"
                    | "6"
                    | "7"
                    | "8"
                    | "9"
                    | "\u{b9}"
                    | "\u{b2}"
                    | "\u{b3}"
                    | "\u{2074}"
                    | "\u{2075}"
                    | "\u{2076}"
                    | "\u{2077}"
                    | "\u{2078}"
                    | "\u{2079}"
            );
        }
    }
    false
}

const CP437: [char; 128] = [
    '\u{c7}', '\u{fc}', '\u{e9}', '\u{e2}', '\u{e4}', '\u{e0}', '\u{e5}', '\u{e7}', '\u{ea}',
    '\u{eb}', '\u{e8}', '\u{ef}', '\u{ee}', '\u{ec}', '\u{c4}', '\u{c5}', '\u{c9}', '\u{e6}',
    '\u{c6}', '\u{f4}', '\u{f6}', '\u{f2}', '\u{fb}', '\u{f9}', '\u{ff}', '\u{d6}', '\u{dc}',
    '\u{a2}', '\u{a3}', '\u{a5}', '\u{20a7}', '\u{192}', '\u{e1}', '\u{ed}', '\u{f3}', '\u{fa}',
    '\u{f1}', '\u{d1}', '\u{aa}', '\u{ba}', '\u{bf}', '\u{2310}', '\u{ac}', '\u{bd}', '\u{bc}',
    '\u{a1}', '\u{ab}', '\u{bb}', '\u{2591}', '\u{2592}', '\u{2593}', '\u{2502}', '\u{2524}',
    '\u{2561}', '\u{2562}', '\u{2556}', '\u{2555}', '\u{2563}', '\u{2551}', '\u{2557}', '\u{255d}',
    '\u{255c}', '\u{255b}', '\u{2510}', '\u{2514}', '\u{2534}', '\u{252c}', '\u{251c}', '\u{2500}',
    '\u{253c}', '\u{255e}', '\u{255f}', '\u{255a}', '\u{2554}', '\u{2569}', '\u{2566}', '\u{2560}',
    '\u{2550}', '\u{256c}', '\u{2567}', '\u{2568}', '\u{2564}', '\u{2565}', '\u{2559}', '\u{2558}',
    '\u{2552}', '\u{2553}', '\u{256b}', '\u{256a}', '\u{2518}', '\u{250c}', '\u{2588}', '\u{2584}',
    '\u{258c}', '\u{2590}', '\u{2580}', '\u{3b1}', '\u{df}', '\u{393}', '\u{3c0}', '\u{3a3}',
    '\u{3c3}', '\u{b5}', '\u{3c4}', '\u{3a6}', '\u{398}', '\u{3a9}', '\u{3b4}', '\u{221e}',
    '\u{3c6}', '\u{3b5}', '\u{2229}', '\u{2261}', '\u{b1}', '\u{2265}', '\u{2264}', '\u{2320}',
    '\u{2321}', '\u{f7}', '\u{2248}', '\u{b0}', '\u{2219}', '\u{b7}', '\u{221a}', '\u{207f}',
    '\u{b2}', '\u{25a0}', '\u{a0}',
];
