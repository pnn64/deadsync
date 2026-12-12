// Exercise both public monitors against the same isolated D-Bus service.
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

macro_rules! check {
    ($implementation:ident) => {{
        use $implementation::{Monitor, Selection, Subscription, Uuid};
        static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let id = "hci0/dev_11_22_33_44_55_66";
        let sub = Subscription {
            service: Uuid::from_u128(0x0000180d00001000800000805f9b34fb),
            characteristic: Uuid::from_u128(0x00002a3700001000800000805f9b34fb),
            unnamed_device_label: "Unknown",
        };
        let selection = Arc::new(Mutex::new(Selection {
            enabled: true,
            discover: true,
            device_ids: [None, None],
        }));
        let monitor = Monitor::start(sub, selection.clone(), |_, e| {
            let mut events = EVENTS.lock().unwrap();
            let text = format!("{e:?}");
            if events.last() != Some(&text) {
                events.push(text);
            }
        });
        let until = Instant::now() + Duration::from_secs(8);
        let wait = |test: &dyn Fn() -> bool| {
            while !test() {
                let snapshot = monitor.discovery_snapshot();
                assert!(
                    snapshot.error.is_none() && Instant::now() < until,
                    "{snapshot:?} {:?}",
                    EVENTS.lock().unwrap()
                );
                thread::sleep(Duration::from_millis(10));
            }
        };
        wait(&|| !monitor.discovery_snapshot().devices.is_empty());
        let snapshot = monitor.discovery_snapshot();
        assert!(snapshot.scanning);
        assert_eq!(snapshot.devices.len(), 1);
        assert_eq!(snapshot.devices[0].id, id);
        assert_eq!(snapshot.devices[0].label, "Sensor");
        selection.lock().unwrap().device_ids = [Some(Arc::from(id)), Some(Arc::from(id))];
        wait(&|| EVENTS.lock().unwrap().len() >= 3);
        let snapshot = monitor.discovery_snapshot();
        assert!(!snapshot.scanning);
        assert_eq!(snapshot.devices[0].label, "GAP");
        selection.lock().unwrap().enabled = false;
        wait(&|| EVENTS.lock().unwrap().iter().any(|e| e == "Disabled"));
        drop(monitor);
        let events = EVENTS.lock().unwrap().clone();
        assert_eq!(events.len(), 4);
        assert!(events[2].contains("[1, 35, 1]"));
        println!("{} {events:?}", stringify!($implementation));
        events
    }};
}
fn main() {
    assert_eq!(check!(before), check!(after));
}
