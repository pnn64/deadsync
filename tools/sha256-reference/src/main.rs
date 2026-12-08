use sha2::{Digest, Sha256};
use std::{
    fs::File,
    hint::black_box,
    io::Read,
    path::Path,
    time::{Duration, Instant},
};

trait Hash: Sized {
    fn new() -> Self;
    fn update(&mut self, bytes: &[u8]);
    fn finish(self) -> [u8; 32];
    fn digest(bytes: &[u8]) -> [u8; 32];
}
struct Reference(Sha256);
impl Hash for Reference {
    fn new() -> Self {
        Self(Sha256::new())
    }
    fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }
    fn finish(self) -> [u8; 32] {
        self.0.finalize().into()
    }
    fn digest(bytes: &[u8]) -> [u8; 32] {
        Sha256::digest(bytes).into()
    }
}
#[cfg(feature = "native")]
struct Native(deadlib_hash::Sha256);
#[cfg(feature = "native")]
impl Hash for Native {
    fn new() -> Self {
        Self(deadlib_hash::Sha256::new())
    }
    fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }
    fn finish(self) -> [u8; 32] {
        self.0.finalize()
    }
    fn digest(bytes: &[u8]) -> [u8; 32] {
        deadlib_hash::sha256(bytes)
    }
}
fn stream<H: Hash>(bytes: &[u8], chunk: usize) -> [u8; 32] {
    let mut hash = H::new();
    for part in bytes.chunks(chunk) {
        hash.update(part);
    }
    hash.finish()
}
fn file<H: Hash>(path: &Path) -> [u8; 32] {
    let mut f = File::open(path).unwrap();
    let mut hash = H::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let n = f.read(&mut buffer).unwrap();
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    hash.finish()
}
fn bytes(n: usize) -> Vec<u8> {
    let mut x = 0x12_3456_789a_bcde_fu64;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}
fn hex(digest: [u8; 32]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}
fn bench(name: &str, len: usize, mut run: impl FnMut() -> [u8; 32]) {
    let expected = run();
    let mut times = Vec::with_capacity(5);
    for _ in 0..5 {
        let start = Instant::now();
        let mut count = 0u64;
        let mut digest = expected;
        while start.elapsed() < Duration::from_millis(100) || count < 3 {
            digest = black_box(run());
            count += 1;
        }
        let time = start.elapsed().as_secs_f64() * 1e9 / count as f64;
        assert_eq!(digest, expected);
        times.push(time);
    }
    times.sort_by(f64::total_cmp);
    println!(
        "case {name} len={len} median_ns={:.2} best={:.2} worst={:.2} digest={}",
        times[2],
        times[0],
        times[4],
        hex(expected)
    );
}
fn run<H: Hash>(data: &[u8], paths: &[String]) {
    for len in [
        0,
        16,
        55,
        56,
        64,
        127,
        128,
        256,
        1024,
        4096,
        65536,
        1024 * 1024,
        16 * 1024 * 1024,
    ] {
        let input = &data[..len];
        bench("digest", len, || H::digest(black_box(input)));
    }
    for &chunk in &[65536, 32767, 17] {
        let len = if chunk == 17 { 65536 } else { 16 * 1024 * 1024 };
        let input = &data[..len];
        bench(&format!("stream-{chunk}"), len, || {
            stream::<H>(black_box(input), chunk)
        });
    }
    for p in paths {
        let path = Path::new(p);
        let len = path.metadata().unwrap().len() as usize;
        bench("file", len, || file::<H>(black_box(path)));
    }
}
#[cfg(feature = "native")]
fn parity(data: &[u8]) {
    for len in 0..=4096 {
        let input = &data[..len];
        let expected = Reference::digest(input);
        assert_eq!(Native::digest(input), expected, "digest {len}");
        for chunk in [1, 3, 17, 55, 63, 64, 65, 127, 128, 257, 1024] {
            assert_eq!(
                stream::<Native>(input, chunk),
                expected,
                "stream {len}/{chunk}"
            );
        }
    }
    for offset in 0..64 {
        let input = &data[offset..offset + 65539];
        let expected = Reference::digest(input);
        assert_eq!(Native::digest(input), expected, "unaligned {offset}");
        assert_eq!(stream::<Native>(input, 32767), expected);
    }
    assert_eq!(Native::digest(data), Reference::digest(data));
    println!("All SHA-256 reference parity checks passed");
}
fn main() {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap_or("reference".into());
    let paths = args.collect::<Vec<_>>();
    let data = bytes(16 * 1024 * 1024);
    match mode.as_str() {
        "reference" => run::<Reference>(&data, &paths),
        #[cfg(feature = "native")]
        "native" => run::<Native>(&data, &paths),
        #[cfg(feature = "native")]
        "parity" => parity(&data),
        _ => panic!("usage: sha256-reference reference|native|parity [files...]"),
    }
}
