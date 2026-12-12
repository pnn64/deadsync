struct Replay {
    ids: Vec<Arc<str>>,
    scan: usize,
}
impl Backend for Replay {
    fn scan(&mut self, enabled: bool) -> Result<(), String> {
        assert!(enabled);
        Ok(())
    }
    fn discover(&mut self, worker: &mut Worker) -> Result<(), String> {
        if self.scan != 0 {
            for id in &self.ids {
                worker.found(id, name(black_box(Some("  Monitor  ")), None).unwrap());
            }
        }
        Ok(())
    }
    fn connect(&mut self, _: &str, _: u64) {
        panic!()
    }
    fn disconnect(&mut self, _: u64) {
        panic!()
    }
}
pub fn replay(scan: usize, count: usize, bytes: usize) -> impl FnMut() {
    let (desired, ids) = inputs(scan);
    let mut radio = Replay { ids, scan };
    let mut worker = Worker::default();
    let shared = Shared::default();
    if scan == 0 {
        for (i, id) in radio.ids.iter().enumerate() {
            worker.found(id, "Monitor");
            worker.devices[i].link = Some(Link {
                token: i as u64 + 1,
                starting: false,
                early: Vec::new(),
            });
            worker.devices[i].last_attempt = Some(Instant::now());
        }
    }
    move || {
        for i in 0..count {
            worker
                .inbox
                .value((i % 2) as u64 + 1, black_box(&[1; 512][..bytes]));
        }
        let current = desired.lock().unwrap().clone();
        worker
            .step(&mut radio, &current, &shared, on_event)
            .unwrap();
        assert_eq!(worker.scanning, scan != 0);
        if scan != 0 {
            assert_eq!(shared.discovery.read().unwrap().devices.len(), scan);
        }
    }
}

pub fn cold(n: usize) -> impl FnMut() {
    let (_, ids) = inputs(n);
    move || {
        let shared = Shared::default();
        let mut worker = Worker::default();
        for id in &ids {
            worker.found(id, name(black_box(Some("  Monitor  ")), None).unwrap());
        }
        worker.publish(&shared);
        assert_eq!(shared.discovery.read().unwrap().devices.len(), n);
        black_box(worker);
    }
}

#[cfg(windows)]
pub fn system() -> impl FnMut() {
    let mut env = native::Environment::default();
    move || match native::Radio::open(&mut env, subscription(), Inbox::default()) {
        Ok(radio) => drop(black_box(radio)),
        Err(e) => assert_eq!(e, "No Bluetooth adapter found"),
    }
}
#[cfg(target_os = "linux")]
pub fn system() -> impl FnMut() {
    let mut worker = Worker::default();
    let mut radio = native::Radio::open(
        &mut native::Environment::default(),
        subscription(),
        worker.inbox.clone(),
    )
    .unwrap();
    let shared = Shared::default();
    radio.scan(true).unwrap();
    move || {
        radio.poll().unwrap();
        radio.discover(&mut worker).unwrap();
        worker.publish(&shared);
        assert_eq!(shared.discovery.read().unwrap().devices[0].label, "Sensor");
    }
}
