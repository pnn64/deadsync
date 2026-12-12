pub fn replay(scan: usize, count: usize, bytes: usize) -> impl FnMut() {
    let (desired, ids) = inputs(scan);
    let state = Shared::default();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (event_tx, mut event_rx) = mpsc::unbounded_channel();
    let mut monitors = HashMap::new();
    let mut devices = HashMap::new();
    let mut connecting = HashSet::new();
    let mut last_attempt = HashMap::new();
    let props = PeripheralProperties {
        local_name: Some("  Monitor  ".into()),
        ..Default::default()
    };
    if scan == 0 {
        for id in &ids {
            monitors.insert(id.to_string(), runtime.spawn(std::future::pending::<()>()));
            devices.insert(id.to_string(), ("Monitor".into(), ()));
            last_attempt.insert(id.to_string(), Instant::now());
        }
    }
    move || {
        black_box(&runtime);
        let shared = &state;
        for i in 0..count {
            event_tx
                .send(MonitorEvent::Notification(
                    ids[i % 2].clone(),
                    black_box(&[1; 512][..bytes]).to_vec(),
                ))
                .unwrap();
        }
        let current = desired.lock().unwrap().clone();
        assert!(
            prune_monitors(&current, &mut monitors, &mut connecting, &mut last_attempt).is_empty()
        );
        // RECEIVE
        assert_eq!(should_scan, scan != 0);
        if should_scan {
            for id in &ids {
                devices.insert(
                    id.to_string(),
                    (device_name(black_box(&props)).unwrap(), ()),
                );
            }
            publish_devices(shared, &devices);
            assert_eq!(shared.discovery.read().unwrap().devices.len(), scan);
        }
        assert!(
            ready_monitor(
                &current,
                &devices,
                &monitors,
                &last_attempt,
                !connecting.is_empty()
            )
            .is_none()
        );
    }
}

pub fn cold(n: usize) -> impl FnMut() {
    let (_, ids) = inputs(n);
    let props = PeripheralProperties {
        local_name: Some("  Monitor  ".into()),
        ..Default::default()
    };
    move || {
        let shared = Shared::default();
        let queue = mpsc::unbounded_channel::<MonitorEvent>();
        let mut devices = HashMap::new();
        for id in &ids {
            devices.insert(
                id.to_string(),
                (device_name(black_box(&props)).unwrap(), ()),
            );
        }
        publish_devices(&shared, &devices);
        assert_eq!(shared.discovery.read().unwrap().devices.len(), n);
        black_box(queue);
    }
}

#[cfg(windows)]
pub fn system() -> impl FnMut() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    move || {
        rt.block_on(async {
            let manager = Manager::new().await.unwrap();
            let adapters = manager.adapters().await.unwrap();
            if adapters.is_empty() {
                drop(black_box("No Bluetooth adapter found".to_owned()));
            }
            drop(black_box(adapters));
        })
    }
}
#[cfg(target_os = "linux")]
pub fn system() -> impl FnMut() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let adapters = rt.block_on(async {
        let manager = Manager::new().await.unwrap();
        let adapters = manager.adapters().await.unwrap();
        start_scans(
            &adapters,
            &ScanFilter {
                services: vec![subscription().service],
            },
        )
        .await
        .unwrap();
        adapters
    });
    let shared = Shared::default();
    let mut devices = HashMap::new();
    move || {
        rt.block_on(discover_devices(&adapters, subscription(), &mut devices))
            .unwrap();
        publish_devices(&shared, &devices);
        assert_eq!(shared.discovery.read().unwrap().devices[0].label, "Sensor");
    }
}
