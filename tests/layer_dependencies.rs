//! Check layer and subsystem boundaries, including dependencies hidden by
//! aliases, optional features, target/build tables and workspace helpers.

use deadlib_serialize::{json, json_decode_struct};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

struct Metadata {
    packages: Vec<Package>,
    workspace_members: Vec<String>,
}

json_decode_struct!(impl<'a> Metadata, "Metadata", {
    packages: required => "packages",
    workspace_members: required => "workspace_members",
});

struct Package {
    id: String,
    name: String,
    dependencies: Vec<Dependency>,
}

json_decode_struct!(impl<'a> Package, "Package", {
    id: required => "id",
    name: required => "name",
    dependencies: required => "dependencies",
});

struct Dependency {
    // Cargo reports the package name here, even when the manifest renames it.
    name: String,
    kind: Option<String>,
}

json_decode_struct!(impl<'a> Dependency, "Dependency", {
    name: required => "name",
    kind: optional => "kind",
});

#[derive(Clone, Copy)]
enum Layer {
    Engine,
    Game,
    Theme,
    Application,
    Other,
}

fn layer(name: &str) -> Layer {
    match name {
        // These two composition roots wire game services and the selected theme.
        "deadsync" | "deadsync-shell" => Layer::Application,
        "deadsync-theme" => Layer::Theme,
        _ if name.starts_with("deadsync-theme-") => Layer::Theme,
        _ if name.starts_with("deadlib-") => Layer::Engine,
        _ if name.starts_with("deadsync-") => Layer::Game,
        _ => Layer::Other,
    }
}

fn points_upward(source: Layer, dependency: Layer) -> bool {
    match source {
        Layer::Engine => matches!(dependency, Layer::Game | Layer::Theme | Layer::Application),
        Layer::Game => matches!(dependency, Layer::Theme | Layer::Application),
        Layer::Theme => matches!(dependency, Layer::Application),
        Layer::Application | Layer::Other => false,
    }
}

fn presentation_crate(name: &str) -> bool {
    matches!(layer(name), Layer::Theme)
        || matches!(
            name,
            "deadlib-render-core"
                | "deadlib-present"
                | "deadlib-assets"
                | "deadsync-assets"
                | "deadsync-notefield"
                | "deadsync-song-lua"
        )
}

fn runtime_renderer(name: &str) -> bool {
    matches!(name, "deadlib-render" | "deadlib-renderer")
        || name.starts_with("deadlib-render-backend-")
}

fn subsystem_forbids(owner: &str, dependency: &str, direct: bool) -> bool {
    // Test fixtures may exercise the renderer facade, never a concrete backend.
    if direct
        && presentation_crate(owner)
        && runtime_renderer(dependency)
        && dependency != "deadlib-render"
    {
        return true;
    }

    // Both crates reach platform types through logical input. Only gameplay
    // imports logical input directly, and neither may use platform APIs directly.
    if matches!(owner, "deadsync-gameplay" | "deadsync-notefield") {
        return (direct && dependency == "deadlib-platform")
            || (direct && owner == "deadsync-notefield" && dependency == "deadsync-input")
            || matches!(
                dependency,
                "deadsync-assets"
                    | "deadsync-config"
                    | "deadsync-input-fsr"
                    | "deadsync-lights"
                    | "deadsync-online"
                    | "deadsync-profile"
                    | "deadsync-profile-gameplay"
                    | "deadsync-simfile"
                    | "deadsync-smx"
                    | "deadsync-updater"
                    | "deadlib-input-native"
                    | "rfd"
                    | "winit"
            )
            || dependency.starts_with("deadsync-audio")
            || dependency.starts_with("deadlib-audio")
            || dependency.starts_with("deadlib-video")
            || runtime_renderer(dependency)
            || (owner == "deadsync-gameplay"
                && matches!(
                    dependency,
                    "deadsync-notefield"
                        | "deadsync-noteskin"
                        | "deadsync-score"
                        | "deadsync-song-lua"
                        | "deadlib-present"
                        | "deadlib-render-core"
                        | "rssp"
                        | "rssp-core"
                ));
    }

    match owner {
        "deadlib-platform" | "deadsync-config" => dependency == "deadlib-input-native",
        "deadsync-profile" => {
            matches!(dependency, "deadsync-config" | "deadlib-input-native")
                || dependency.starts_with("deadsync-input")
        }
        "deadsync-noteskin" => {
            matches!(
                dependency,
                "deadlib-platform" | "deadlib-present" | "deadlib-render-core"
            ) || runtime_renderer(dependency)
        }
        "deadsync-theme" => dependency == "deadsync-notefield",
        "deadsync-shell" => dependency.starts_with("deadsync-theme-"),
        _ => false,
    }
}

fn violations(metadata: &Metadata) -> Vec<String> {
    dependency_violations(metadata, None)
}

fn dependency_violations(metadata: &Metadata, test_owner: Option<&str>) -> Vec<String> {
    let members: BTreeSet<_> = metadata
        .workspace_members
        .iter()
        .map(String::as_str)
        .collect();
    let packages: Vec<_> = metadata
        .packages
        .iter()
        .filter(|package| members.contains(package.id.as_str()))
        .collect();
    assert!(!members.is_empty(), "Cargo reported no workspace members");
    assert_eq!(packages.len(), members.len(), "missing workspace packages");

    let graph: BTreeMap<_, Vec<_>> = packages
        .iter()
        .map(|package| {
            let mut dependencies: Vec<_> = package
                .dependencies
                .iter()
                // A test build includes the owner's dev dependencies, but not
                // those belonging to its dependencies. The general production
                // graph excludes all dev edges. Both include optional edges
                // and target declarations beyond the platform running this test.
                .filter(|dependency| {
                    dependency.kind.as_deref() != Some("dev")
                        || test_owner == Some(package.name.as_str())
                })
                .map(|dependency| dependency.name.as_str())
                .collect();
            dependencies.sort_unstable();
            dependencies.dedup();
            (package.name.as_str(), dependencies)
        })
        .collect();
    assert_eq!(
        graph.len(),
        packages.len(),
        "ambiguous workspace package names"
    );
    if let Some(owner) = test_owner {
        assert!(
            graph.contains_key(owner),
            "missing test-build owner {owner}"
        );
    }

    let mut failures = Vec::new();
    for &source in graph.keys() {
        if test_owner.is_some_and(|owner| source != owner) {
            continue;
        }
        let source_layer = layer(source);
        if source == "deadsync" || matches!(source_layer, Layer::Other) {
            continue;
        }
        let mut visited = BTreeSet::from([source]);
        let mut pending = VecDeque::from([vec![source]]);
        while let Some(path) = pending.pop_front() {
            let Some(dependencies) = graph.get(path.last().unwrap()) else {
                // --no-deps does not resolve third-party dependency internals.
                continue;
            };
            for &dependency in dependencies {
                if !visited.insert(dependency) {
                    continue;
                }
                let mut next = path.clone();
                next.push(dependency);
                if points_upward(source_layer, layer(dependency))
                    || (matches!(source_layer, Layer::Theme)
                        && dependency.starts_with("deadsync-theme-"))
                    || subsystem_forbids(source, dependency, path.len() == 1)
                    // Presentation tests can render fixtures through the runtime.
                    || (test_owner.is_none() && presentation_crate(source)
                        && runtime_renderer(dependency))
                {
                    failures.push(next.join(" -> "));
                } else {
                    pending.push_back(next);
                }
            }
        }
    }
    failures
}

fn workspace_metadata() -> &'static Metadata {
    static METADATA: OnceLock<Metadata> = OnceLock::new();
    METADATA.get_or_init(load_workspace_metadata)
}

fn load_workspace_metadata() -> Metadata {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .current_dir(root)
        .args([
            "metadata",
            "--offline",
            "--no-deps",
            "--format-version",
            "1",
        ])
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"))
        .output()
        .expect("run cargo metadata for the workspace dependency graph");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    json::decode_slice(&output.stdout).expect("Cargo metadata JSON")
}

#[test]
fn production_crate_dependencies_follow_layer_direction() {
    let failures = violations(workspace_metadata());
    assert!(
        failures.is_empty(),
        "production dependencies cross layer or subsystem boundaries:\n{}",
        failures.join("\n")
    );
}

#[test]
fn game_presentation_contracts_are_owned_below_themes() {
    let metadata = workspace_metadata();
    for (owner, required) in [
        ("deadsync-notefield", "deadsync-core"),
        ("deadsync-theme", "deadsync-core"),
        ("deadsync-theme-simply-love", "deadsync-theme"),
        ("deadsync-theme-simply-love", "deadsync-notefield"),
    ] {
        let package = metadata
            .packages
            .iter()
            .find(|p| p.name == owner)
            .unwrap_or_else(|| panic!("missing workspace package {owner}"));
        assert!(
            package
                .dependencies
                .iter()
                .any(|d| d.name == required && d.kind.is_none()),
            "{owner} must consume {required} directly in production"
        );
    }

    let assets = metadata
        .packages
        .iter()
        .find(|p| p.name == "deadlib-assets")
        .expect("engine assets workspace package");
    assert!(
        assets
            .dependencies
            .iter()
            .any(|d| { d.name == "deadlib-render" && d.kind.as_deref() == Some("dev") }),
        "engine asset rendering fixtures need the renderer as a dev dependency"
    );
}

#[test]
fn optional_themes_are_registered_by_the_executable() {
    let metadata = workspace_metadata();
    let shell = metadata
        .packages
        .iter()
        .find(|package| package.name == "deadsync-shell")
        .expect("shell workspace package");
    let executable = metadata
        .packages
        .iter()
        .find(|package| package.name == "deadsync")
        .expect("executable workspace package");
    let themes: Vec<&str> = metadata
        .packages
        .iter()
        .filter(|package| package.name.starts_with("deadsync-theme-"))
        .map(|package| package.name.as_str())
        .collect();
    assert!(!themes.is_empty(), "expected at least one concrete theme");
    for theme in themes {
        assert!(
            executable
                .dependencies
                .iter()
                .any(|dependency| { dependency.name == theme && dependency.kind.is_none() }),
            "executable must register concrete theme {theme} in production"
        );
        assert!(
            shell.dependencies.iter().all(|dependency| {
                dependency.name != theme || dependency.kind.as_deref() == Some("dev")
            }),
            "deadsync-shell must not depend on concrete theme {theme} outside dev-dependencies"
        );
    }
}

#[test]
fn test_builds_respect_subsystem_and_layer_boundaries() {
    let metadata = workspace_metadata();
    for owner in [
        "deadlib-assets",
        "deadlib-platform",
        "deadlib-present",
        "deadlib-render-core",
        "deadsync-assets",
        "deadsync-config",
        "deadsync-gameplay",
        "deadsync-notefield",
        "deadsync-noteskin",
        "deadsync-online",
        "deadsync-profile",
        "deadsync-simfile",
        "deadsync-song-lua",
    ]
    .into_iter()
    .chain(
        metadata
            .packages
            .iter()
            .filter(|p| matches!(layer(&p.name), Layer::Theme))
            .map(|p| p.name.as_str()),
    ) {
        let failures = dependency_violations(metadata, Some(owner));
        assert!(
            failures.is_empty(),
            "{owner} test dependencies cross layer or subsystem boundaries:\n{}",
            failures.join("\n")
        );
    }
}

#[test]
fn physical_input_contract_does_not_own_game_device_slots() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = std::fs::read_to_string(root.join("crates/deadlib-platform/src/input.rs"))
        .expect("physical input contract");
    let identifiers: BTreeSet<_> = source
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .collect();
    for game_policy in ["REFLEX_PAD_ID_BASE", "PAD_ID_COUNT_CAP"] {
        assert!(
            !identifiers.contains(game_policy),
            "deadlib-platform owns game device allocation policy: {game_policy}"
        );
    }
}

fn package(name: &str, dependencies: &[(&str, Option<&str>)]) -> Package {
    Package {
        id: name.to_owned(),
        name: name.to_owned(),
        dependencies: dependencies
            .iter()
            .map(|&(name, kind)| Dependency {
                name: name.to_owned(),
                kind: kind.map(str::to_owned),
            })
            .collect(),
    }
}

fn fixture(packages: Vec<Package>) -> Metadata {
    Metadata {
        workspace_members: packages.iter().map(|package| package.id.clone()).collect(),
        packages,
    }
}

#[test]
fn guard_checks_aliases_optional_targets_and_build_dependencies() {
    // Exercise the same decoder as cargo metadata, including fields that
    // must not change the package identity or exclude a declared edge.
    let metadata: Metadata = json::decode_str(
        r#"{
        "workspace_members": ["engine", "game", "theme", "shell"],
        "packages": [
            { "id": "engine", "name": "deadlib-future", "dependencies": [
                { "name": "deadsync-future", "rename": "generic_alias", "kind": "build",
                  "target": "cfg(target_os = \"other\")", "optional": true }
            ] },
            { "id": "game", "name": "deadsync-future", "dependencies": [
                { "name": "deadsync-theme-future", "rename": "style", "kind": null }
            ] },
            { "id": "theme", "name": "deadsync-theme-future", "dependencies": [
                { "name": "deadsync-shell", "kind": null }
            ] },
            { "id": "shell", "name": "deadsync-shell", "dependencies": [] }
        ]
    }"#,
    )
    .expect("fixture metadata");
    assert_eq!(
        violations(&metadata),
        [
            "deadlib-future -> deadsync-future",
            "deadsync-future -> deadsync-theme-future",
            "deadsync-theme-future -> deadsync-shell",
        ]
    );
}

#[test]
fn guard_follows_workspace_bridges_and_ignores_dev_edges() {
    let metadata = fixture(vec![
        package(
            "deadlib-future",
            &[("helper", None), ("deadsync-theme-future", Some("dev"))],
        ),
        package("helper", &[("deadsync-future", None)]),
        package("deadsync-future", &[("deadsync-theme-future", Some("dev"))]),
        package("deadsync-theme-future", &[]),
    ]);
    assert_eq!(
        violations(&metadata),
        ["deadlib-future -> helper -> deadsync-future"]
    );
}

#[test]
fn guard_accepts_downward_dependencies_and_application_composition() {
    let metadata = fixture(vec![
        package(
            "deadsync",
            &[("deadsync-shell", None), ("deadsync-theme-future", None)],
        ),
        package(
            "deadsync-shell",
            &[
                ("deadsync-theme", None),
                ("deadsync-theme-future", Some("dev")),
            ],
        ),
        package(
            "deadsync-theme-future",
            &[("deadsync-theme", None), ("deadsync-future", None)],
        ),
        package("deadsync-theme", &[("deadsync-future", None)]),
        package("deadsync-future", &[("deadlib-future", None)]),
        package("deadlib-future", &[("deadsync-future", Some("dev"))]),
    ]);
    assert!(violations(&metadata).is_empty());
}

#[test]
fn subsystem_guards_follow_helpers_and_report_the_full_path() {
    for (owner, forbidden) in [
        ("deadsync-shell", "deadsync-theme-future"),
        ("deadsync-gameplay", "deadsync-score"),
        ("deadsync-gameplay", "deadsync-profile-gameplay"),
        ("deadsync-gameplay", "deadlib-audio-backend-alsa"),
        ("deadsync-gameplay", "deadlib-render-core"),
        ("deadsync-notefield", "deadsync-config"),
        ("deadsync-noteskin", "deadlib-present"),
        ("deadsync-noteskin", "deadlib-render-core"),
        ("deadsync-profile", "deadsync-input"),
        ("deadsync-profile", "deadsync-config"),
        ("deadsync-config", "deadlib-input-native"),
        ("deadlib-platform", "deadlib-input-native"),
        ("deadsync-theme", "deadsync-notefield"),
        ("deadsync-theme-future", "deadlib-render"),
        ("deadlib-present", "deadlib-render-backend-future"),
    ] {
        let metadata = fixture(vec![
            package(owner, &[("helper", None)]),
            package("helper", &[(forbidden, Some("build"))]),
            package(forbidden, &[]),
        ]);
        assert_eq!(
            violations(&metadata),
            [format!("{owner} -> helper -> {forbidden}")]
        );
    }
}

#[test]
fn logical_input_can_supply_platform_types_without_direct_platform_access() {
    let mut metadata = fixture(vec![
        package("deadsync-notefield", &[("deadsync-gameplay", None)]),
        package("deadsync-gameplay", &[("deadsync-input", None)]),
        package("deadsync-input", &[("deadlib-platform", None)]),
        package("deadlib-platform", &[]),
    ]);
    assert!(violations(&metadata).is_empty());
    metadata.packages[0] = package("deadsync-notefield", &[("deadsync-input", None)]);
    metadata.packages[1] = package("deadsync-gameplay", &[("deadlib-platform", None)]);
    assert_eq!(
        violations(&metadata),
        [
            "deadsync-gameplay -> deadlib-platform",
            "deadsync-notefield -> deadsync-input",
        ]
    );
}

#[test]
fn rendering_fixtures_are_distinct_from_runtime_dependencies() {
    let metadata = fixture(vec![
        package(
            "deadsync-song-lua",
            &[
                ("deadlib-render-core", None),
                ("deadlib-render", Some("dev")),
            ],
        ),
        package("deadlib-render", &[("deadlib-render-backend-future", None)]),
        package(
            "deadsync-theme-future",
            &[("deadlib-render-backend-future", Some("dev"))],
        ),
    ]);
    assert!(violations(&metadata).is_empty());
    assert!(dependency_violations(&metadata, Some("deadsync-song-lua")).is_empty());
    assert_eq!(
        dependency_violations(&metadata, Some("deadsync-theme-future")),
        ["deadsync-theme-future -> deadlib-render-backend-future"]
    );
}

#[test]
fn test_build_guard_checks_owner_dependencies_and_transitive_production_edges() {
    for owner_kind in [None, Some("build"), Some("dev")] {
        for transitive_kind in [None, Some("build")] {
            for forbidden in [
                "deadsync-theme",
                "deadsync-theme-future",
                "deadsync-shell",
                "deadsync",
            ] {
                let metadata = fixture(vec![
                    package("deadsync-song-lua", &[("test-helper", owner_kind)]),
                    package("test-helper", &[(forbidden, transitive_kind)]),
                    package(forbidden, &[]),
                ]);
                assert_eq!(
                    dependency_violations(&metadata, Some("deadsync-song-lua")),
                    [format!("deadsync-song-lua -> test-helper -> {forbidden}")],
                    "owner edge {owner_kind:?}, transitive edge {transitive_kind:?}"
                );
                if owner_kind == Some("dev") {
                    assert!(violations(&metadata).is_empty());
                }
            }
        }
    }
}

#[test]
fn test_build_guard_excludes_dependency_dev_edges_and_unrelated_packages() {
    let metadata = fixture(vec![
        package("deadsync-song-lua", &[("test-helper", Some("dev"))]),
        package(
            "test-helper",
            &[
                ("deadlib-future", None),
                ("deadsync-theme-future", Some("dev")),
            ],
        ),
        package("deadlib-future", &[("deadsync-shell", Some("dev"))]),
        package("deadsync-unrelated", &[("deadsync-theme-future", None)]),
        package("deadsync-theme-future", &[]),
        package("deadsync-shell", &[]),
    ]);
    assert!(dependency_violations(&metadata, Some("deadsync-song-lua")).is_empty());
    assert_eq!(
        violations(&metadata),
        ["deadsync-unrelated -> deadsync-theme-future"],
        "unrelated production violations still belong to the general guard"
    );
}
