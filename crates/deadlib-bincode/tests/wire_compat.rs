// Generated with the crates.io bincode 2.0.1 artifact and standard config.
const BINCODE_2_FIXTURE: &[u8] = &[
    0x07, 0x01, 0xfb, 0xf4, 0x01, 0x04, b'D', b'S', b'Y', b'N', 0x03, 0x00, 0xfa, 0xfb, 0xfb, 0x00,
    0x01, 0x2a,
];

bincode::wire_struct! {
    #[derive(Debug, PartialEq)]
    struct WireFixture {
        schema: u8,
        enabled: bool,
        score: u32,
        name: String,
        values: Vec<u16>,
        state: FixtureState,
    }
}

bincode::wire_enum! {
    #[derive(Debug, PartialEq)]
    enum FixtureState {
        0 => Idle,
        1 => Active(value: u16),
    }
}

fn fixture() -> WireFixture {
    WireFixture {
        schema: 7,
        enabled: true,
        score: 500,
        name: "DSYN".to_owned(),
        values: vec![0, 250, 251],
        state: FixtureState::Active(42),
    }
}

#[test]
fn standard_config_matches_bincode_2_fixture() {
    let bytes = bincode::encode_to_vec(fixture(), bincode::config::standard()).unwrap();
    assert_eq!(bytes, BINCODE_2_FIXTURE);
}

#[test]
fn standard_config_reads_bincode_2_fixture() {
    let (decoded, used): (WireFixture, _) =
        bincode::decode_from_slice(BINCODE_2_FIXTURE, bincode::config::standard()).unwrap();
    assert_eq!(decoded, fixture());
    assert_eq!(used, BINCODE_2_FIXTURE.len());
}

bincode::wire_unit_enum! {
    range;
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum RangeTag { First = 0, Middle = 1, Last = 2 }
}

bincode::wire_unit_enum! {
    list;
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[repr(usize)]
    enum ExplicitTag { First = 0, Last = 1 }
}

#[test]
fn unit_tags_and_malformed_variant_diagnostics_keep_the_old_contract() {
    use bincode::error::{AllowedEnumVariants, DecodeError};

    fn check<C: bincode::config::Config>(config: C) {
        for (tag, value) in [RangeTag::First, RangeTag::Middle, RangeTag::Last]
            .into_iter()
            .enumerate()
        {
            let expected = bincode::encode_to_vec(tag as u32, config).unwrap();
            let encoded = bincode::encode_to_vec(value, config).unwrap();
            assert_eq!(encoded, expected);
            assert_eq!(
                bincode::decode_from_slice(&encoded, config).unwrap(),
                (value, encoded.len())
            );
            assert_eq!(
                bincode::borrow_decode_from_slice(&encoded, config).unwrap(),
                (value, encoded.len())
            );
        }
        for (tag, value) in [ExplicitTag::First, ExplicitTag::Last]
            .into_iter()
            .enumerate()
        {
            let expected = bincode::encode_to_vec(tag as u32, config).unwrap();
            let encoded = bincode::encode_to_vec(value, config).unwrap();
            assert_eq!(encoded, expected);
            assert_eq!(
                bincode::decode_from_slice(&encoded, config).unwrap(),
                (value, encoded.len())
            );
            assert_eq!(
                bincode::borrow_decode_from_slice(&encoded, config).unwrap(),
                (value, encoded.len())
            );
        }
        let invalid = bincode::encode_to_vec(300u32, config).unwrap();
        for error in [
            bincode::decode_from_slice::<RangeTag, _>(&invalid, config).unwrap_err(),
            bincode::borrow_decode_from_slice::<RangeTag, _>(&invalid, config).unwrap_err(),
        ] {
            assert!(
                matches!(
                    error,
                    DecodeError::UnexpectedVariant {
                        type_name: "RangeTag",
                        found: 300,
                        allowed: AllowedEnumVariants::Range { min: 0, max: 2 },
                    }
                ),
                "{error:?}"
            );
        }
        for error in [
            bincode::decode_from_slice::<ExplicitTag, _>(&invalid, config).unwrap_err(),
            bincode::borrow_decode_from_slice::<ExplicitTag, _>(&invalid, config).unwrap_err(),
        ] {
            assert!(
                matches!(
                    error,
                    DecodeError::UnexpectedVariant {
                        type_name: "ExplicitTag",
                        found: 300,
                        allowed: AllowedEnumVariants::Allowed(&[0, 1]),
                    }
                ),
                "{error:?}"
            );
        }
        assert!(matches!(
            bincode::decode_from_slice::<FixtureState, _>(&invalid, config).unwrap_err(),
            DecodeError::UnexpectedVariant {
                type_name: "FixtureState",
                found: 300,
                allowed: AllowedEnumVariants::Range { min: 0, max: 1 },
            }
        ));
        let truncated = bincode::encode_to_vec(1u32, config).unwrap();
        assert!(matches!(
            bincode::decode_from_slice::<FixtureState, _>(&truncated, config).unwrap_err(),
            DecodeError::UnexpectedEnd { .. }
        ));
        assert!(matches!(
            bincode::borrow_decode_from_slice::<FixtureState, _>(&truncated, config).unwrap_err(),
            DecodeError::UnexpectedEnd { .. }
        ));
    }
    check(bincode::config::standard());
    check(bincode::config::standard().with_big_endian());
    check(bincode::config::legacy());
    check(bincode::config::legacy().with_big_endian());
}
