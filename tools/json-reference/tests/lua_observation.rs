#![cfg(feature = "lua-observation")]

use deadlib_serialize::json::{self, OrderedValue};
use serde_json::{Value, json as old_json};

#[path = "../../../crates/deadsync-song-lua/src/observations/state_call.rs"]
mod native;
use native::{SongLuaStateCall, StateCallArgs};

// Match the preceding public audit record's Debug derives exactly.
#[allow(dead_code)]
mod old {
    #[derive(Debug, Clone)]
    pub struct SongLuaStateCall {
        pub operation: &'static str,
        pub beat: f32,
        pub second: f32,
        pub args: Vec<serde_json::Value>,
    }
}

fn compare(operation: &'static str, expected: Vec<Value>, actual: SongLuaStateCall) {
    assert_eq!(actual.operation, operation);
    let expected = old::SongLuaStateCall {
        operation,
        beat: actual.beat,
        second: actual.second,
        args: expected,
    };
    assert_eq!(
        serde_json::to_string(&expected.args).unwrap(),
        json::to_string(actual.args.as_slice())
    );
    assert_eq!(format!("{expected:?}"), format!("{actual:?}"));
    assert_eq!(format!("{expected:#?}"), format!("{actual:#?}"));
    assert_eq!(format!("{actual:?}"), format!("{:?}", actual.clone()));
}

fn call(operation: &'static str, args: StateCallArgs<'_>) -> SongLuaStateCall {
    SongLuaStateCall {
        operation,
        beat: -0.0,
        second: 12.25,
        args: args.into_values(),
    }
}

#[test]
fn state_call_descriptors_preserve_arguments_and_debug() {
    for player in [0, 1, usize::MAX] {
        compare(
            "GameState.SetCurrentSteps",
            vec![old_json!(player), Value::Null],
            call(
                "GameState.SetCurrentSteps",
                StateCallArgs::CurrentSteps { player, step: None },
            ),
        );
        for description in ["", "Expert", "quoted\"\\\u{0}\u{e9}\u{1f3b5}"] {
            compare(
                "GameState.SetCurrentSteps",
                vec![
                    old_json!(player),
                    old_json!("StepsType_Dance_Single"),
                    old_json!("Difficulty_Challenge"),
                    old_json!(description),
                ],
                call(
                    "GameState.SetCurrentSteps",
                    StateCallArgs::CurrentSteps {
                        player,
                        step: Some((
                            "StepsType_Dance_Single",
                            "Difficulty_Challenge",
                            description,
                        )),
                    },
                ),
            );
        }
    }
    for name in ["", "ScreenGameplay", "Screen\u{e9}\"\\"] {
        compare(
            "ScreenManager.SetNewScreen",
            vec![old_json!(name)],
            call("ScreenManager.SetNewScreen", StateCallArgs::Screen(name)),
        );
    }
    for bytes in [
        b"".as_slice(),
        b"Message",
        b"A\xffB\x80",
        b"\0\xff",
        "\u{e9}\u{1f3b5}".as_bytes(),
    ] {
        compare(
            "MessageManager.Broadcast",
            vec![old_json!(String::from_utf8_lossy(bytes))],
            call("MessageManager.Broadcast", StateCallArgs::Broadcast(bytes)),
        );
    }
}

#[test]
fn state_call_debug_keeps_nested_value_spelling_and_generated_bits() {
    let mut bits = 0x243f6a8885a308d3u64;
    for i in 0..10000 {
        bits ^= bits << 13;
        bits ^= bits >> 7;
        bits ^= bits << 17;
        let value = f64::from_bits(bits);
        let old = vec![
            old_json!({"z":[null,true,value,-0.0],"a":bits,"s":format!("x{i}\u{e9}\u{0}")}),
            old_json!(bits as i64),
        ];
        let raw = serde_json::to_string(&old).unwrap();
        let native: Vec<OrderedValue<'_>> = json::decode_str(&raw).unwrap();
        let actual = SongLuaStateCall {
            operation: "fixture",
            beat: -0.0,
            second: 0.5,
            args: native.into_iter().map(OrderedValue::into_owned).collect(),
        };
        compare("fixture", old, actual);
    }
}

#[test]
fn broadcast_lossy_utf8_matches_serde_for_generated_bytes() {
    let mut state = 0xda942042e4dd58b5u64;
    for len in 0..128 {
        let bytes = (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state as u8
            })
            .collect::<Vec<_>>();
        compare(
            "MessageManager.Broadcast",
            vec![old_json!(String::from_utf8_lossy(&bytes))],
            call("MessageManager.Broadcast", StateCallArgs::Broadcast(&bytes)),
        );
    }
}
