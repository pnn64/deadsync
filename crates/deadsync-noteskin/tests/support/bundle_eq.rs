use deadsync_noteskin::compiled;

pub fn equal_bundles(
    left: &compiled::CompiledNoteskinBundle,
    right: &compiled::CompiledNoteskinBundle,
) {
    assert_eq!(
        (left.version, &left.game, &left.skin, &left.source_hash),
        (right.version, &right.game, &right.skin, &right.source_hash)
    );
    assert_eq!(
        (left.loader.version, &left.loader.game, &left.loader.skin),
        (right.loader.version, &right.loader.game, &right.loader.skin),
    );
    assert_eq!(left.loader.entries.len(), right.loader.entries.len());
    for (index, (left, right)) in left
        .loader
        .entries
        .iter()
        .zip(&right.loader.entries)
        .enumerate()
    {
        assert_eq!(left, right, "loader entry {index}");
    }
    assert_eq!(left.actors.version, right.actors.version);
    assert_eq!(left.actors.files.len(), right.actors.files.len());
    for (left, right) in left.actors.files.iter().zip(&right.actors.files) {
        assert_eq!(left.key, right.key);
        assert_eq!(
            serde_json::to_value(&left.decl).unwrap(),
            serde_json::to_value(&right.decl).unwrap(),
            "{}",
            left.key
        );
        // JSON normalizes nonfinite numbers and compares the two zero signs
        // equally. Preserve every f32 bit in the declaration's delay arrays.
        for (left_sprite, right_sprite) in left.decl.sprites.iter().zip(&right.decl.sprites) {
            let bits = |sprite: &deadsync_noteskin::actor::ItgLuaSpriteDecl| {
                sprite.frame_delays.as_ref().map(|delays| {
                    delays
                        .iter()
                        .map(|value| value.to_bits())
                        .collect::<Vec<_>>()
                })
            };
            assert_eq!(
                bits(left_sprite),
                bits(right_sprite),
                "{} frame delays",
                left.key
            );
        }
    }
}
