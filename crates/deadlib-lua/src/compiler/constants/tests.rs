use super::*;

#[test]
fn decoded_string_finds_a_parsed_string_after_switching_to_content_lookup() {
    use crate::memory::text::Text;

    let mut pool = Constants::default();
    let name = Lexeme::Source {
        start: 0,
        end: 3,
        string_id: 1,
    };
    assert_eq!(pool.source_string(&name, b"old").unwrap(), Some(0));
    for i in 0..32 {
        assert_eq!(
            pool.intern(Constant::Number(i as f64)).unwrap(),
            Some(i + 1)
        );
    }
    let decoded = Lexeme::Owned(Text::new(b"old").unwrap());
    assert_eq!(pool.source_string(&decoded, b"").unwrap(), Some(0));
    assert_eq!(pool.source_string(&name, b"old").unwrap(), Some(0));
    assert_eq!(pool.finish().unwrap().values().len(), 33);

    assert_eq!(pool.source_string(&name, b"new").unwrap(), Some(0));
    let finished = pool.finish().unwrap();
    assert_eq!(
        finished.values()[0].string(finished.strings()),
        Some(b"new".as_slice())
    );
}

fn equivalent(a: &Constant, b: &Constant) -> bool {
    match (a, b) {
        (Constant::Nil, Constant::Nil) => true,
        (Constant::Boolean(a), Constant::Boolean(b)) => a == b,
        (Constant::Number(a), Constant::Number(b)) => a == b,
        (Constant::String(a), Constant::String(b)) => a == b,
        _ => false,
    }
}
fn same_bits(a: &Constant, b: &Constant, strings: &[u8]) -> bool {
    match (a, b) {
        (Constant::Number(a), Constant::Number(b)) => a.to_bits() == b.to_bits(),
        (a, Constant::String(b)) => a.string(strings) == Some(b),
        _ => equivalent(a, b),
    }
}

#[test]
fn indexed_pool_matches_append_ordered_linear_numeric_and_binary_pooling() {
    let mut actual = Constants::default();
    let mut expected: Vec<Constant> = Vec::new();
    let mut random = 0x123456789abcdef0u64;
    for i in 0..12000 {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        let value = match i % 12 {
            0 => Constant::Nil,
            1 => Constant::Boolean(random & 1 != 0),
            2 => Constant::Number(0.0),
            3 => Constant::Number(-0.0),
            4 => Constant::Number(f64::INFINITY),
            5 => Constant::Number(f64::NEG_INFINITY),
            6 => Constant::Number(f64::from_bits(0x7ff8000000000000 | (random & 255))),
            7 => Constant::Number(f64::from_bits(random)),
            8 => Constant::Number((random % 1024) as f64),
            _ => {
                let mut bytes = vec![(random % 64) as u8; (random % 80) as usize];
                if let Some(last) = bytes.last_mut() {
                    *last = (random >> 16) as u8;
                }
                Constant::String(bytes.into_boxed_slice())
            }
        };
        let id = if let Some(i) = expected.iter().position(|v| equivalent(v, &value)) {
            i as u32
        } else {
            let id = expected.len() as u32;
            expected.push(value.clone());
            id
        };
        let got = match &value {
            Constant::String(bytes) if i % 2 == 0 => actual.string(bytes).unwrap(),
            _ => actual.intern(value).unwrap(),
        };
        assert_eq!(got, Some(id));
    }
    let finished = actual.finish().unwrap();
    let (values, strings) = (finished.values(), finished.strings());
    assert_eq!(values.len(), expected.len());
    assert!(
        values
            .iter()
            .zip(&expected)
            .all(|(a, b)| same_bits(a, b, strings))
    );
}

#[test]
fn collided_wrapped_clusters_keep_full_equality_and_stable_ids_after_growth() {
    let keys: Vec<Vec<u8>> = (0..)
        .map(|i| format!("constant-collision-{i}").into_bytes())
        .filter(|s| Key::String(s).hash().unwrap() & 1023 == 1023)
        .take(196)
        .collect();
    let mut pool = Constants::default();
    for (i, key) in keys.iter().enumerate() {
        assert_eq!(pool.string(key).unwrap(), Some(i as u32));
    }
    assert_ne!(pool.slots[0], 0);
    assert_ne!(*pool.slots.last().unwrap(), 0);
    for (i, key) in keys.iter().enumerate().rev() {
        assert_eq!(
            pool.intern(Constant::String(key.clone().into_boxed_slice()))
                .unwrap(),
            Some(i as u32)
        );
    }
    let finished = pool.finish().unwrap();
    let (values, strings) = (finished.values(), finished.strings());
    assert_eq!(values.len(), keys.len());
    assert!(
        values
            .iter()
            .zip(keys)
            .all(|(v, k)| v.string(strings) == Some(k.as_slice()))
    );
}

#[test]
fn borrowed_literals_copy_only_new_values_and_own_their_bytes() {
    let mut pool = Constants::default();
    let original = vec![255; 4097];
    let mut caller = original.clone();
    assert_eq!(pool.string(&caller).unwrap(), Some(0));
    caller[2048] = 0;
    assert_eq!(pool.string(&caller).unwrap(), Some(1));
    assert_eq!(pool.string(&original).unwrap(), Some(0));
    caller[0] = 17;
    for i in 0..256 {
        assert_eq!(
            pool.string(format!("extra-{i}").as_bytes()).unwrap(),
            Some(i + 2)
        );
    }
    assert_eq!(pool.string(&original).unwrap(), Some(0));
    let mut changed = original.clone();
    changed[2048] = 0;
    assert_eq!(pool.string(&changed).unwrap(), Some(1));
    let finished = pool.finish().unwrap();
    let (values, strings) = (finished.values(), finished.strings());
    assert_eq!(values[0].string(strings), Some(original.as_slice()));
    assert_eq!(values[1].string(strings), Some(changed.as_slice()));
}
