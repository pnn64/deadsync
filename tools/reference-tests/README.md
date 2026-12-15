# Reference tests

The application workspace uses only local crates and the two project Git repositories.
Reference codecs, parsers, fixture generators and other comparison libraries have
their own [dependency list](dependencies.toml) and [lockfile](Cargo.lock) here.

Run these commands from the repository root with Python 3.11 or newer. The first
reference build may download crates. Later runs can use `--offline`. See the
[fixture setup](../../README.md) for tests that use the fixture submodule.

```sh
cargo build --locked
cargo check --workspace --all-targets --all-features --locked
python tools/reference-tests/run.py check --workspace --all-targets --all-features
python tools/reference-tests/run.py test -p deadlib-net
python tools/reference-tests/run.py test -p deadsync-updater --test native_zip
python tools/reference-tests/run.py test --test full_song_lua -- --list
python tools/reference-tests/run.py run --release -p deadlib-collection --example compare
```

The runner passes the Cargo command and its arguments through, adds `--locked`
and uses a separate build directory by default. It assembles a workspace in
`target/reference-tests/workspace` from the current manifests. Directory links
(junctions on Windows) keep the original Rust files and fixtures in place. Edits
to those files are shared with the checkout. Edit the original manifests here
in the repository, since the generated manifests are recreated on each invocation.

## Adding tests

* Use regular Cargo targets for tests that only need local dependencies. In
  packages with `autotests = false` or `autoexamples = false`, list each new
  ordinary target explicitly as `[[test]]` or `[[example]]` in the package manifest.
* Add external test dependencies under the corresponding package name in
  `dependencies.toml`. In the isolated workspace these become dev-dependencies.
  Keep any test-only profile overrides and registry patches in `workspace.toml`.
* The reference workspace restores test and example discovery. For a custom
  harness, path or feature requirement, use `[[package.metadata.reference.test]]`
  or `[[package.metadata.reference.example]]`. These become Cargo target tables
  only in the generated workspace.
* Keep private unit comparisons with the implementation. Use
  `#[cfg(feature = "reference-tests")]` inside test modules, or combine it with
  `#[cfg(test)]` on a module. The runner declares and enables this feature.
  The main manifest's `[lints.rust]` entry recognizes its name without enabling it.
* After dependency changes, run `python tools/reference-tests/run.py refresh-lock`
  and review the new lockfile. Keep the Git revisions aligned with the main
  lockfile when upgrading project dependencies.
