// Appended to the allocator module in the isolated benchmark only.
pub fn first(side: &str, draw: impl Fn() -> u32) {
    for (label, n) in [("cold", 1), ("reseed", 16384)] {
        COUNT.set(Some(Totals::default()));
        for _ in 0..n {
            black_box(draw());
        }
        let t = COUNT.replace(None).unwrap();
        println!(
            "{label},{side},{n},{},{},{},{},{},{}",
            t.calls, t.bytes, t.reallocs, t.growth, t.live, t.peak
        );
    }
}
