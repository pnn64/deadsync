use super::*;
use std::os::unix::fs::symlink;

#[test]
fn usage_iterator_follows_top_level_collections() {
    let desc = [
        6, 0, 255, 9, 1, 161, 1, 5, 3, 9, 5, 161, 0, 192, 192, 9, 2, 161, 1, 192, 11, 4, 0, 1, 0,
        161, 1, 192,
    ];
    assert_eq!(
        usages(&desc).collect::<Vec<_>>(),
        [(0xff00, 1), (0xff00, 2), (1, 4)]
    );
    assert_eq!(usages(&[5, 1, 9, 2]).next(), Some((1, 2)));
    assert_eq!(usages(&[5, 1, 9, 2, 161, 1]).next(), None);
    assert_eq!(usages(&[0xfe, 2, 0, 9, 7, 5, 1, 9, 5]).next(), Some((1, 5)));
    for len in 0..desc.len() {
        let _ = usages(&desc[..len]).count();
    }
    for tag in 0..=255 {
        for len in 1..=5 {
            let _ = usages(&[tag; 5][..len]).count();
        }
    }
}

#[test]
fn composite_usb_and_uhid_metadata() {
    let root = std::env::temp_dir().join(format!(
        "deadlib-hid-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let usb = root.join("1-2");
    let intf = usb.join("1-2:1.10");
    let hid = intf.join("0003:0483:5750.0001");
    let raw = hid.join("hidraw/hidraw17");
    fs::create_dir_all(&raw).unwrap();
    symlink(&hid, raw.join("device")).unwrap();
    fs::write(usb.join("bcdDevice"), "01af\n").unwrap();
    fs::write(usb.join("product"), "RE:Flex\n").unwrap();
    fs::write(intf.join("bInterfaceNumber"), "0a\n").unwrap();
    fs::write(
        hid.join("uevent"),
        "HID_ID=0003:00000483:00005750\nHID_NAME=Fallback\nHID_UNIQ=abcd\n",
    )
    .unwrap();
    fs::write(
        hid.join("report_descriptor"),
        [5, 1, 9, 2, 161, 1, 192, 9, 3, 161, 1, 192],
    )
    .unwrap();
    let mut list = Vec::new();
    append(&raw, &mut list);
    assert_eq!(list.len(), 2);
    let dev = &list[1];
    assert_eq!(dev.path(), c"/dev/hidraw17");
    assert_eq!(
        (dev.vendor_id(), dev.product_id(), dev.release_number()),
        (0x483, 0x5750, 0x1af)
    );
    assert_eq!(
        (dev.usage_page(), dev.usage(), dev.interface_number()),
        (1, 3, 10)
    );
    assert_eq!(dev.product_string(), Some("RE:Flex"));
    assert_eq!(dev.serial_number(), Some("abcd"));
    assert_eq!(dev.manufacturer_string(), None);
    assert_eq!(dev.bus_type(), BusType::Usb);
    fs::remove_file(usb.join("bcdDevice")).unwrap();
    let dev = metadata(&raw).unwrap();
    assert_eq!(dev.bus_type(), BusType::Unknown);
    assert_eq!(dev.product_string(), Some("Fallback"));
    assert_eq!(dev.interface_number(), -1);
    for (id, bus) in [
        ("0005", BusType::Bluetooth),
        ("0018", BusType::I2c),
        ("001C", BusType::Spi),
    ] {
        fs::write(
            hid.join("uevent"),
            format!("HID_ID={id}:0042:0001\nHID_NAME=Test\nHID_UNIQ=\n"),
        )
        .unwrap();
        let dev = metadata(&raw).unwrap();
        assert_eq!(dev.bus_type(), bus);
        assert_eq!(dev.serial_number(), Some(""));
    }
    for s in [
        "HID_ID=0003:0042:0001",
        "HID_ID=0001:0042:0001\nHID_NAME=Unknown\nHID_UNIQ=\n",
    ] {
        fs::write(hid.join("uevent"), s).unwrap();
        assert!(metadata(&raw).is_none());
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn nonblocking_timeout_truncation_and_hangup() {
    use std::os::fd::OwnedFd;
    let (rx, mut tx) = std::io::pipe().unwrap();
    let dev = HidDevice {
        file: File::from(OwnedFd::from(rx)),
        blocking: Cell::new(true),
        info: OnceCell::new(),
    };
    dev.set_blocking_mode(false).unwrap();
    let mut data = [0; 2];
    assert_eq!(dev.read(&mut data).unwrap(), 0);
    assert_eq!(dev.read_timeout(&mut data, 2).unwrap(), 0);
    tx.write_all(&[0, 7, 8]).unwrap();
    dev.set_blocking_mode(true).unwrap();
    assert_eq!(dev.read(&mut data).unwrap(), 2);
    assert_eq!(data, [0, 7]);
    drop(tx);
    assert!(
        dev.read_timeout(&mut data, 0)
            .unwrap_err()
            .to_string()
            .contains("device disconnected")
    );
    assert!(matches!(
        dev.send_feature_report(&[]),
        Err(HidError::InvalidZeroSizeData)
    ));
    assert_eq!(feature(SEND, 65).unwrap(), 0xc0414806);
    assert_eq!(feature(GET, 64).unwrap(), 0xc0404807);
    assert!(feature(GET, 16384).is_err());
    assert!(HidDevice::open(c"/dev/null").is_err());
}
