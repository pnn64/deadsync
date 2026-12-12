use std::hint::black_box;

fn on_event(_: &Selection<2>, event: Event<'_>) {
    if let Event::Notification { device_id, value } = event {
        black_box((device_id, value));
    } else {
        panic!("unexpected replay event");
    }
}
fn inputs(scan: usize) -> (Mutex<Selection<2>>, Vec<Arc<str>>) {
    let ids: Vec<Arc<str>> = (0..scan.max(2))
        .map(|i| Arc::from(format!("AA:00:11:22:33:{i:02X}")))
        .collect();
    (
        Mutex::new(Selection {
            enabled: true,
            discover: scan != 0,
            device_ids: std::array::from_fn(|i| (scan == 0).then(|| ids[i].clone())),
        }),
        ids,
    )
}

#[allow(dead_code)]
fn subscription() -> Subscription {
    Subscription {
        service: crate::Uuid::from_u128(0x0000180d00001000800000805f9b34fb),
        characteristic: crate::Uuid::from_u128(0x00002a3700001000800000805f9b34fb),
        unnamed_device_label: "Unknown",
    }
}
