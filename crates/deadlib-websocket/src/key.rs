//! RFC 6455 handshake and client mask keys. Use fresh OS entropy for every
//! handshake and batch independent mask bytes to amortize system calls.
use std::io;

#[cfg(windows)]
fn fill(data: &mut [u8]) -> io::Result<()> {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(
            algorithm: *mut std::ffi::c_void,
            data: *mut u8,
            len: u32,
            flags: u32,
        ) -> i32;
    }
    const SYSTEM_PREFERRED: u32 = 2;
    let len = u32::try_from(data.len()).unwrap();
    // SAFETY: the system provider accepts a null handle with this flag.
    // The full output slice is writable for the duration of the call.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            data.as_mut_ptr(),
            len,
            SYSTEM_PREFERRED,
        )
    };
    if status < 0 {
        return Err(io::Error::other("WebSocket random bytes unavailable"));
    }
    Ok(())
}

#[cfg(unix)]
fn fill(data: &mut [u8]) -> io::Result<()> {
    use std::{fs::File, io::Read, sync::OnceLock};
    static RANDOM: OnceLock<File> = OnceLock::new();
    if RANDOM.get().is_none() {
        let _ = RANDOM.set(File::open("/dev/urandom")?);
    }
    let mut device = RANDOM.get().unwrap();
    device.read_exact(data)
}

pub(crate) struct Masks {
    bytes: [u8; 1024],
    left: usize,
}

impl Masks {
    pub fn new() -> Self {
        Self {
            bytes: [0; 1024],
            left: 0,
        }
    }
    #[inline]
    pub fn next(&mut self) -> io::Result<[u8; 4]> {
        if self.left == 0 {
            fill(&mut self.bytes)?;
            self.left = self.bytes.len();
        }
        self.left -= 4;
        Ok(self.bytes[self.left..self.left + 4].try_into().unwrap())
    }
}

pub fn nonce() -> io::Result<[u8; 24]> {
    let mut random = [0; 16];
    fill(&mut random)?;
    Ok(base64(&random))
}

fn base64<const N: usize>(bytes: &[u8]) -> [u8; N] {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = [b'='; N];
    for (input, group) in bytes.chunks(3).zip(out.as_chunks_mut::<4>().0.iter_mut()) {
        let a = input[0] as usize;
        let b = input.get(1).copied().unwrap_or(0) as usize;
        let c = input.get(2).copied().unwrap_or(0) as usize;
        group[0] = ALPHABET[a >> 2];
        group[1] = ALPHABET[(a & 3) << 4 | b >> 4];
        if input.len() > 1 {
            group[2] = ALPHABET[(b & 15) << 2 | c >> 6];
        }
        if input.len() > 2 {
            group[3] = ALPHABET[c & 63];
        }
    }
    out
}

/// The 24-byte base64 nonce plus the WebSocket GUID always occupy exactly
/// 60 bytes. SHA-1 padding fills two blocks, including the 480-bit length.
pub fn accept_key(nonce: &[u8; 24]) -> [u8; 28] {
    let mut input = [0u8; 128];
    input[..24].copy_from_slice(nonce);
    input[24..60].copy_from_slice(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    input[60] = 0x80;
    input[126..].copy_from_slice(&480u16.to_be_bytes());
    let mut state = [
        0x67452301u32,
        0xefcdab89,
        0x98badcfe,
        0x10325476,
        0xc3d2e1f0,
    ];
    for block in input.as_chunks::<64>().0 {
        let mut words = [0; 80];
        for (out, bytes) in words.iter_mut().zip(block.as_chunks::<4>().0) {
            *out = u32::from_be_bytes(*bytes);
        }
        for i in 16..80 {
            words[i] = (words[i - 3] ^ words[i - 8] ^ words[i - 14] ^ words[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (i, w) in words.into_iter().enumerate() {
            let (f, k) = match i {
                0..20 => (d ^ (b & (c ^ d)), 0x5a827999),
                20..40 => (b ^ c ^ d, 0x6ed9eba1),
                40..60 => ((b & c) | (d & (b | c)), 0x8f1bbcdc),
                _ => (b ^ c ^ d, 0xca62c1d6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(w);
            (a, b, c, d, e) = (next, a, b.rotate_left(30), c, d);
        }
        for (v, w) in state.iter_mut().zip([a, b, c, d, e]) {
            *v = v.wrapping_add(w);
        }
    }
    let mut digest = [0; 20];
    for (bytes, w) in digest.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *bytes = w.to_be_bytes();
    }
    base64(&digest)
}
