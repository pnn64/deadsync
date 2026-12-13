use super::descriptor::DescriptorError;
use super::*;
use crate::backend::InputThreadPolicy;

fn host() -> BackendHost {
    BackendHost::new(
        |_, _| 0,
        |_, _| false,
        || 119,
        |_| None,
        InputThreadPolicy::none,
    )
}

#[test]
fn ordered_ids_nested_collections_and_repeated_usage() {
    let descriptor = [
        5, 1, 9, 5, 0xa1, 1, 9, 1, 0xa1, 0, // gamepad, then physical collection
        0x85, 7, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 3, 5, 9, 0x29, 3, 0x19, 2, 0x81,
        2, // max before min, repeat usage 3
        0xc0, 0x85, 2, 0x95, 1, 0x0b, 0x90, 0, 1, 0, 0x81, 2, 0x75, 7, 0x81, 1, 0xc0,
    ];
    let mut reports = parse_reports(&descriptor).unwrap();
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0].report_id, Some(2));
    assert_eq!(reports[1].report_id, Some(7));
    let event = (PadId(2), [4; 16], host());
    let mut events = Vec::new();
    let mut emit = |e| events.push(e);
    assert!(!process_matching_report(
        event,
        (&[7, 1], 2),
        &mut emit,
        &mut reports[0]
    ));
    assert!(!process_matching_report(
        event,
        (&[2, 1], 1),
        &mut emit,
        &mut reports[0]
    ));
    assert!(process_matching_report(
        event,
        (&[2, 1], 2),
        &mut emit,
        &mut reports[0]
    ));
    assert!(process_known_report(
        event,
        (&[2, 1], 2),
        &mut emit,
        &mut reports[0]
    ));
    assert!(process_known_report(
        event,
        (&[7, 5], 2),
        &mut emit,
        &mut reports[1]
    ));
    assert!(matches!(
        events.as_slice(),
        [
            PadEvent::RawButton {
                code: PadCode(0x10090),
                pressed: true,
                host_nanos: 119,
                ..
            },
            PadEvent::Dir {
                dir: PadDir::Up,
                pressed: true,
                ..
            },
            PadEvent::RawButton {
                code: PadCode(0x90002),
                pressed: true,
                ..
            },
            PadEvent::RawButton {
                code: PadCode(0x90003),
                pressed: false,
                ..
            },
            PadEvent::RawButton {
                code: PadCode(0x90003),
                pressed: true,
                ..
            },
        ]
    ));
}

#[test]
fn unaligned_sign_extension_unsigned_max_and_missing_bytes() {
    let field = VariableField {
        bits: 5..17,
        logical_minimum: -2048,
        logical_maximum: 2047,
    };
    assert_eq!(field.field_value(&[0, 0, 1]), Some(-2048));
    assert_eq!(field.field_value(&[255, 255, 255]), Some(-1));
    assert_eq!(field.field_value(&[255, 255]), None);
    let wide = VariableField {
        bits: 7..71,
        logical_minimum: -1,
        logical_maximum: 1,
    };
    assert_eq!(wide.field_value(&[255; 9]), Some(-1));
    assert_eq!(wide.field_value(&[255; 8]), None);
    let unsigned = VariableField {
        bits: 0..32,
        logical_minimum: 0,
        logical_maximum: -1,
    };
    assert_eq!(unsigned.field_value(&[255; 4]), Some(u32::MAX as i64));
}

#[test]
fn arrays_and_padding_keep_offsets_without_becoming_controls() {
    let descriptor = [
        5, 1, 9, 4, 0xa1, 1, 0x15, 0, 0x25, 7, 0x75, 4, 0x95, 1, 9, 0x30, 0x81, 0, // array
        0x81, 1, // padding
        9, 0x39, 0x81, 0x42, 0xc0,
    ];
    let mut reports = parse_reports(&descriptor).unwrap();
    assert_eq!(reports[0].payload_bytes, 2);
    let mut events = Vec::new();
    for data in [[255, 1], [0, 1], [0, 8], [0, 4]] {
        assert!(process_known_report(
            (PadId(0), [0; 16], host()),
            (&data, 2),
            &mut |e| events.push(e),
            &mut reports[0]
        ));
    }
    assert!(matches!(
        events.as_slice(),
        [
            PadEvent::RawAxis { value: 1.0, .. },
            PadEvent::Dir {
                dir: PadDir::Up,
                pressed: true,
                ..
            },
            PadEvent::Dir {
                dir: PadDir::Right,
                pressed: true,
                ..
            },
            PadEvent::RawAxis { value: 4.0, .. },
            PadEvent::Dir {
                dir: PadDir::Up,
                pressed: false,
                ..
            },
            PadEvent::Dir {
                dir: PadDir::Down,
                pressed: true,
                ..
            },
            PadEvent::Dir {
                dir: PadDir::Right,
                pressed: false,
                ..
            },
        ]
    ));
}

#[test]
fn invalid_report_preserves_prefix_and_other_ids() {
    let descriptor = [
        5, 1, 9, 5, 0xa1, 1, 0x15, 0, 0x25, 127, 0x75, 8, 0x95, 1, 9, 0x30, 0x81, 2, 0x25, 0, 9,
        0x31, 0x81, 2, // invalid logical range
        0x25, 127, 9, 0x32, 0x81, 2, // same id stays stopped
        0x85, 1, 9, 0x33, 0x81, 2, 0xc0,
    ];
    let reports = parse_reports(&descriptor).unwrap();
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0].report_id, None);
    assert_eq!(reports[1].report_id, Some(1));
    assert!(
        reports
            .iter()
            .all(|r| r.payload_bytes == 1 && r.fields.len() == 1)
    );
}

#[test]
fn malformed_items_match_descriptor_diagnostics() {
    use DescriptorError::*;
    for (bytes, expected) in [
        (&[0x81][..], InvalidMainItem),
        (&[0x05], InvalidGlobalItem),
        (&[0x0a, 0], InvalidLocalItem),
        (&[0xfe, 0, 1], ReservedItemNotSupported),
        (&[0xb4], InvalidPop),
        (&[0xa9, 1], DelimiterNotSupported),
    ] {
        assert_eq!(parse_reports(bytes).err(), Some(expected));
    }
}

#[test]
fn invalid_field_widths_do_not_panic_or_emit_signed_values() {
    for bits in [0..0, 3..3, 0..65, 1..96] {
        let field = VariableField {
            bits,
            logical_minimum: -1,
            logical_maximum: 1,
        };
        assert_eq!(field.field_value(&[0; 12]), None);
    }
}
