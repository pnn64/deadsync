mod after;
#[cfg(feature = "allocations")]
mod allocations;
mod before;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;
#[cfg(not(feature = "baseline"))]
use deadlib_uuid::Uuid as New;
use std::hint::black_box;
use uuid::Uuid as Old;
#[cfg(feature = "baseline")]
use uuid::Uuid as New;

const NS: u128 = 0x9d3f7c12_4b8e_5a96_b2d1_e7f4a06c83dd;
fn render(id: New) -> String {
    #[cfg(feature = "baseline")]
    {
        id.to_string()
    }
    #[cfg(not(feature = "baseline"))]
    {
        id.into_string()
    }
}

fn check() {
    for s in [
        "",
        "  ",
        "\u{2003}\t\n",
        "a",
        "99f55b745304ebcf",
        "  99F55B745304EBCF  ",
        "\u{c5}\u{e4}\u{d6} \0AbC \u{df} \u{6771}\u{4eac}",
        "\u{e9}\u{2009}",
    ] {
        assert_eq!(
            before::profile_guid_from_itgmania_guid(s),
            after::profile_guid_from_itgmania_guid(s)
        );
    }
    let mut seed = 0x3141592653589793_u128;
    let mut next = || {
        seed ^= seed << 23;
        seed ^= seed >> 17;
        seed ^= seed << 26;
        seed
    };
    let mut bytes = vec![0; 8192];
    let mut text = String::new();
    for n in 0..=bytes.len() {
        let ns = next();
        let data = &bytes[..n];
        let old = Old::new_v5(&Old::from_u128(ns), data);
        let new = New::new_v5(&New::from_u128(ns), data);
        assert_eq!(old.to_string(), render(new), "v5 length {n}");
        assert_eq!(Old::from_u128(ns).to_string(), render(New::from_u128(ns)));
        assert_eq!(
            before::profile_guid_from_itgmania_guid(&text),
            after::profile_guid_from_itgmania_guid(&text),
            "import length {n}"
        );
        if let Some(b) = bytes.get_mut(n) {
            *b = next() as u8;
            text.push((b' ' + (*b % 95)) as char);
        }
    }
    for _ in 0..4096 {
        let id = after::generate_profile_guid();
        let parsed = Old::parse_str(&id).unwrap();
        assert_eq!(parsed.to_string(), id);
        assert_eq!(parsed.get_version_num(), 4);
        assert_eq!(parsed.get_variant(), uuid::Variant::RFC4122);
    }
    eprintln!(
        "Matched v5, profile imports and canonical strings through 8192 bytes and validated 4096 v4 IDs"
    );
}

fn main() {
    check();
    #[cfg(feature = "allocations")]
    println!("case,version,n,allocations,bytes,reallocations,growth_bytes,live_delta,peak_bytes");
    #[cfg(not(feature = "allocations"))]
    println!("case,pair,n,old_cycles,new_cycles,old_ns,new_ns");
    compare(
        "format",
        160000,
        || {
            black_box(black_box(Old::from_u128(NS)).to_string());
        },
        || {
            black_box(render(black_box(New::from_u128(NS))));
        },
    );
    compare(
        "v4-id",
        40000,
        || {
            black_box(before::generate_profile_guid());
        },
        || {
            black_box(after::generate_profile_guid());
        },
    );
    let sample = b"99f55b745304ebcf";
    compare(
        "v5-bytes",
        40000,
        || {
            black_box(Old::new_v5(&Old::from_u128(NS), black_box(sample)));
        },
        || {
            black_box(New::new_v5(&New::from_u128(NS), black_box(sample)));
        },
    );
    for (label, input) in [
        ("import-16", "99f55b745304ebcf"),
        ("import-trim", "  99F55B745304EBCF  "),
        ("import-39", &"A".repeat(39)),
        ("import-40", &"A".repeat(40)),
        ("import-64", &"A".repeat(64)),
        ("import-65", &"A".repeat(65)),
        ("import-1024", &"abcD".repeat(256)),
    ] {
        let n = 32000 / (1 + input.len() / 64);
        compare(
            label,
            n,
            || {
                black_box(before::profile_guid_from_itgmania_guid(black_box(input)));
            },
            || {
                black_box(after::profile_guid_from_itgmania_guid(black_box(input)));
            },
        );
    }
}
