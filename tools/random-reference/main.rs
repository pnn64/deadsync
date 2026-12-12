#[cfg(feature = "allocations")]
mod allocations;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;
use std::hint::black_box;

#[cfg(not(feature = "baseline"))]
#[path = "native/lib.rs"]
mod native;
#[cfg(feature = "baseline")]
use old as native;

mod old {
    use rand::{Rng, RngExt, seq::SliceRandom};
    use std::fmt::Write;

    pub fn random_u16() -> u16 {
        rand::random()
    }
    pub fn random_u32() -> u32 {
        rand::random()
    }
    pub fn random_u64() -> u64 {
        rand::random()
    }
    pub fn shuffle<T>(values: &mut [T]) {
        values.shuffle(&mut rand::rng());
    }
    pub fn nick() -> String {
        let nick = format!("justinfan{}", rand::random::<u32>());
        format!("NICK {nick}\r\n")
    }
    pub fn temporary_name(prefix: &str) -> String {
        match prefix {
            ".workshop-" => format!(".workshop-{:016x}", rand::random::<u64>()),
            _ => format!(".workshop-backup-{:016x}", rand::random::<u64>()),
        }
    }
    pub fn hex_lower() -> String {
        let mut bytes = [0u8; 16];
        rand::rng().fill(&mut bytes);
        let mut s = String::with_capacity(32);
        for b in &bytes {
            let _ = write!(&mut s, "{b:02x}");
        }
        s
    }
    pub fn hex_upper() -> String {
        let mut bytes = [0u8; 16];
        rand::rng().fill_bytes(&mut bytes);
        let mut out = String::with_capacity(32);
        for b in bytes {
            let _ = write!(&mut out, "{b:02X}");
        }
        out
    }
}

fn shuffles<T: Clone>(name: &str, mut a: Vec<T>) {
    let mut b = a.clone();
    compare(
        name,
        262144 / a.len(),
        || old::shuffle(black_box(&mut a[..])),
        || native::shuffle(black_box(&mut b[..])),
    );
}

fn main() {
    if std::env::args().nth(2).as_deref() == Some("check") {
        #[cfg(not(feature = "baseline"))]
        native::check();
        return;
    }
    #[cfg(feature = "allocations")]
    println!("label,side,n,calls,bytes,reallocs,growth,live,peak");
    #[cfg(all(feature = "allocations", not(feature = "baseline")))]
    {
        allocations::first("old", old::random_u32);
        allocations::first("new", native::random_u32);
    }
    #[cfg(not(feature = "allocations"))]
    println!("label,pair,n,old_cycles,new_cycles,old_ns,new_ns");
    macro_rules! measure {
        ($name:literal,$n:expr, $op:ident, $transform:expr) => {
            compare(
                $name,
                $n,
                || {
                    black_box(($transform)(old::$op()));
                },
                || {
                    black_box(($transform)(native::$op()));
                },
            );
        };
    }
    measure!("jitter", 524288, random_u16, |x| u64::from(x % 500u16));
    measure!("u32", 524288, random_u32, |x| x);
    measure!("song", 262144, random_u64, |x| x);
    measure!("gif", 262144, random_u64, |x| (x as usize)
        % black_box(37usize));
    measure!("nick", 32768, nick, |x| x);
    for (name, prefix) in [("workshop", ".workshop-"), ("backup", ".workshop-backup-")] {
        compare(
            name,
            32768,
            || {
                black_box(old::temporary_name(prefix));
            },
            || {
                black_box(native::temporary_name(prefix));
            },
        );
    }
    measure!("journal", 16384, hex_lower, |x| x);
    measure!("qr", 16384, hex_upper, |x| x);
    for len in [8, 32, 128, 1024, 4096, 10000] {
        shuffles(&format!("order{len}"), (0..len).collect::<Vec<usize>>());
    }
    for len in [32, 512, 4096] {
        shuffles(
            &format!("packs{len}"),
            (0..len)
                .map(|id: u64| {
                    (
                        id,
                        String::new(),
                        0u32,
                        0u64,
                        None::<std::collections::HashSet<String>>,
                    )
                })
                .collect(),
        );
    }
}
