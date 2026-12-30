#[cfg(test)]
use deadsync_config::ini::SimpleIni;
use deadsync_config::ini::ini_value;
use deadsync_config::theme::{LanguageFlag, resolve_language_locale};
use deadlib_hash::FxHashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub type LanguageMap = FxHashMap<Box<str>, FxHashMap<Box<str>, Arc<str>>>;

mod map;

/// Language resources prepared at the asset boundary for a concrete theme.
#[derive(Clone, Default)]
pub struct LanguageBundle {
    pub active: LanguageMap,
    pub fallback: LanguageMap,
    pub locale: String,
}

impl LanguageBundle {
    /// Look up a localized string in the active locale table with English fallback.
    #[must_use]
    pub fn lookup(&self, section: &str, key: &str) -> Option<&Arc<str>> {
        self.active
            .get(section)
            .and_then(|entries| entries.get(key))
            .or_else(|| {
                self.fallback
                    .get(section)
                    .and_then(|entries| entries.get(key))
            })
    }

    /// Look up a localized string, falling back to `"Section.Key"` when absent.
    #[must_use]
    pub fn tr(&self, section: &str, key: &str) -> Arc<str> {
        self.lookup(section, key)
            .cloned()
            .unwrap_or_else(|| Arc::from(format!("{section}.{key}")))
    }

    /// Look up a localized string, falling back to `default` when absent.
    #[must_use]
    pub fn tr_or(&self, section: &str, key: &str, default: &str) -> Arc<str> {
        self.lookup(section, key)
            .cloned()
            .unwrap_or_else(|| Arc::from(default))
    }

    /// Look up a localized template and substitute named `{placeholder}` arguments.
    #[must_use]
    pub fn tr_fmt(&self, section: &str, key: &str, args: &[(&str, &str)]) -> Arc<str> {
        let template = self.tr(section, key);
        format_template(template.as_ref(), args)
    }
}

fn format_template(template: &str, args: &[(&str, &str)]) -> Arc<str> {
    let mut out = template.to_owned();
    for (name, value) in args {
        let mut search_from = 0usize;
        while let Some(relative_open) = out[search_from..].find('{') {
            let open = search_from + relative_open;
            let name_start = open + 1;
            let name_end = name_start.saturating_add(name.len());
            let close = name_end.saturating_add(1);
            let matches = out
                .get(name_start..name_end)
                .is_some_and(|candidate| candidate == *name)
                && out.as_bytes().get(name_end) == Some(&b'}');
            if matches {
                out.replace_range(open..close, value);
                search_from = open.saturating_add(value.len());
            } else {
                search_from = name_start;
            }
        }
    }
    Arc::from(out)
}

const OS_LOCALE_ENV_KEYS: [&str; 4] = ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"];

fn languages_dir_path() -> PathBuf {
    crate::resolve_asset_path("assets/languages")
}

fn language_file_path(languages_dir: &Path, locale: &str) -> PathBuf {
    languages_dir.join(format!("{locale}.ini"))
}

fn locale_file_exists(languages_dir: &Path, code: &str) -> bool {
    language_file_path(languages_dir, code).exists()
}

fn load_ini_to_map(path: &Path) -> LanguageMap {
    match std::fs::read_to_string(path) {
        Ok(content) => map::parse_language_map(&content),
        Err(e) => {
            deadlib_log::warn!("Failed to load language file {}: {e}", path.display());
            LanguageMap::default()
        }
    }
}

fn native_name(path: &Path, locale_code: &str) -> String {
    match std::fs::read_to_string(path) {
        Ok(content) => ini_value(&content, "Meta", "NativeName")
            .unwrap_or(locale_code)
            .to_owned(),
        Err(e) => {
            deadlib_log::warn!("Failed to load language file {}: {e}", path.display());
            locale_code.to_string()
        }
    }
}

fn load_from_dir(languages_dir: &Path, locale: &str) -> LanguageBundle {
    LanguageBundle {
        fallback: load_ini_to_map(&language_file_path(languages_dir, "en")),
        active: if locale == "en" {
            LanguageMap::default()
        } else {
            load_ini_to_map(&language_file_path(languages_dir, locale))
        },
        locale: locale.to_string(),
    }
}

/// Load the selected language and English fallback from bundled assets.
#[must_use]
pub fn load(locale: &str) -> LanguageBundle {
    load_from_dir(&languages_dir_path(), locale)
}

/// Resolve a configured language choice against bundled assets and the host
/// locale environment.
#[must_use]
pub fn resolve_locale(flag: LanguageFlag) -> String {
    let languages_dir = languages_dir_path();
    resolve_language_locale(flag, raw_os_locale().as_deref(), |code| {
        locale_file_exists(&languages_dir, code)
    })
}

fn raw_os_locale_from_values<T: AsRef<str>>(values: impl IntoIterator<Item = T>) -> Option<String> {
    for value in values {
        let locale = value.as_ref().split(':').next().unwrap_or_default().trim();
        if !locale.is_empty() {
            return Some(locale.to_string());
        }
    }
    None
}

fn raw_os_locale() -> Option<String> {
    raw_os_locale_from_values(
        OS_LOCALE_ENV_KEYS
            .into_iter()
            .filter_map(|key| std::env::var(key).ok()),
    )
}

/// Return bundled `(locale_code, native_name)` pairs sorted by locale code.
#[must_use]
pub fn available_locales() -> Vec<(String, String)> {
    let languages_dir = languages_dir_path();
    let mut locales = Vec::new();
    let entries = match std::fs::read_dir(&languages_dir) {
        Ok(entries) => entries,
        Err(e) => {
            deadlib_log::warn!(
                "Failed to read languages directory {}: {e}",
                languages_dir.display()
            );
            return locales;
        }
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("ini") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if stem == "pseudo" {
            continue;
        }
        let name = native_name(&path, stem);
        locales.push((stem.to_string(), name));
    }
    locales.sort_by(|a, b| a.0.cmp(&b.0));
    locales
}

/// Load root-repository language assets for theme unit tests.
#[doc(hidden)]
pub fn load_for_tests(locale: &str) -> LanguageBundle {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root_dir = manifest_dir
        .parent()
        .and_then(Path::parent)
        .unwrap_or(manifest_dir);
    load_from_dir(&root_dir.join("assets").join("languages"), locale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_names_match_full_ini_loading_and_keep_file_fallbacks() {
        let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/languages");
        for path in std::fs::read_dir(bundled)
            .unwrap()
            .map(|entry| entry.unwrap().path())
        {
            if path.extension().is_some_and(|ext| ext == "ini") {
                let mut ini = SimpleIni::new();
                ini.load(&path).unwrap();
                assert_eq!(
                    native_name(&path, "fallback"),
                    ini.get("Meta", "NativeName").unwrap_or("fallback")
                );
            }
        }
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "deadsync-native-name-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("locale.ini");
        assert_eq!(native_name(&path, "fallback"), "fallback");
        for (bytes, expected) in [
            (b"[Other]\nNativeName=ignored".as_slice(), "fallback"),
            (
                b"[Meta]\nNativeName=first\n[Other]\nNativeName=no\n[Meta]\nNativeName=last",
                "last",
            ),
            (b"[Meta]\nNativeName=", ""),
            (b"\xff", "fallback"),
        ] {
            std::fs::write(&path, bytes).unwrap();
            assert_eq!(native_name(&path, "fallback"), expected);
        }
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn raw_os_locale_uses_first_colon_separated_locale() {
        assert_eq!(
            raw_os_locale_from_values([" fr_FR.UTF-8:en_US.UTF-8 "]),
            Some("fr_FR.UTF-8".to_string())
        );
    }

    #[test]
    fn raw_os_locale_skips_empty_values() {
        assert_eq!(
            raw_os_locale_from_values(["", "  ", "ja_JP.UTF-8"]),
            Some("ja_JP.UTF-8".to_string())
        );
    }

    #[test]
    fn raw_os_locale_returns_none_without_nonempty_values() {
        assert_eq!(raw_os_locale_from_values(["", "  "]), None);
    }

    #[test]
    fn locale_file_exists_checks_language_ini() {
        let dir = std::env::temp_dir().join(format!(
            "deadsync-assets-language-locale-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create locale dir");
        std::fs::write(dir.join("en.ini"), "").expect("write locale file");

        assert!(locale_file_exists(&dir, "en"));
        assert!(!locale_file_exists(&dir, "missing"));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn bundle_lookup_prefers_active_and_falls_back_to_english() {
        let bundle = LanguageBundle {
            active: map::parse_language_map("[Common]\nLoading=Cargando\n"),
            fallback: map::parse_language_map(
                "[Common]\nLoading=Loading\nYes=Yes\nSongs={count} Songs Played\n",
            ),
            locale: "es".to_string(),
        };
        assert_eq!(bundle.lookup("Common", "Loading").map(Arc::as_ref), Some("Cargando"));
        assert_eq!(bundle.lookup("Common", "Yes").map(Arc::as_ref), Some("Yes"));
        assert_eq!(bundle.lookup("Common", "Missing"), None);
        assert_eq!(bundle.tr("Common", "Loading").as_ref(), "Cargando");
        assert_eq!(bundle.tr("Common", "Missing").as_ref(), "Common.Missing");
        assert_eq!(bundle.tr_or("Common", "Missing", "Fallback").as_ref(), "Fallback");
        assert_eq!(
            bundle.tr_fmt("Common", "Songs", &[("count", "42")]).as_ref(),
            "42 Songs Played"
        );
    }
}
