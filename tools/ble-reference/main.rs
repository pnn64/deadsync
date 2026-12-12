#[cfg(feature = "allocations")]
mod allocations;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;

fn main() {
    #[cfg(feature = "allocations")]
    println!("case,version,n,allocations,bytes,reallocations,growth_bytes,live_delta,peak_bytes");
    #[cfg(not(feature = "allocations"))]
    println!("case,pair,n,old_cycles,new_cycles,old_ns,new_ns");
    #[cfg(target_os = "linux")]
    if std::env::args().nth(2).as_deref() == Some("bluez") {
        compare("bluez", 12, before::system(), after::system());
        return;
    }
    #[cfg(windows)]
    compare("adapters", 5, before::system(), after::system());
    for (name, n) in [("first-scan-2", 2), ("first-scan-16", 16)] {
        compare(name, 40000 / n, before::cold(n), after::cold(n));
    }
    for (name, devices, count, bytes) in [
        ("scan-2", 2, 0, 0),
        ("scan-16", 16, 0, 0),
        ("live-idle", 0, 0, 0),
        ("notification", 0, 1, 3),
        ("both-players", 0, 2, 8),
        ("burst", 0, 16, 20),
        ("inline-64", 0, 2, 64),
        ("long-512", 0, 2, 512),
    ] {
        let n = 100000 / (devices + count).max(1);
        compare(
            name,
            n,
            before::replay(devices, count, bytes),
            after::replay(devices, count, bytes),
        );
    }
}
