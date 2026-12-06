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
        assert_eq!(left.decl.models, right.decl.models, "{} models", left.key);
        assert_eq!(left.decl.refs, right.decl.refs, "{} refs", left.key);
        assert_eq!(
            left.decl.path_refs, right.decl.path_refs,
            "{} path refs",
            left.key
        );
        assert_eq!(
            left.decl.sprites.len(),
            right.decl.sprites.len(),
            "{} sprites",
            left.key
        );
        // Compare the actor fields and all f32 bits directly, rather than
        // losing nonfinite numbers and the signs of zero in a JSON tree.
        for (left_sprite, right_sprite) in left.decl.sprites.iter().zip(&right.decl.sprites) {
            assert_eq!(
                (
                    &left_sprite.texture_expr,
                    left_sprite.frame0,
                    left_sprite.frame_count,
                    &left_sprite.frame_indices,
                    &left_sprite.commands
                ),
                (
                    &right_sprite.texture_expr,
                    right_sprite.frame0,
                    right_sprite.frame_count,
                    &right_sprite.frame_indices,
                    &right_sprite.commands
                ),
                "{} sprite",
                left.key,
            );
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
