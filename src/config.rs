//! The committed `.dry4tsrc.json` config file: discovery, parsing, and the
//! partial-config type that feeds the precedence merge in [`crate::options`].
//!
//! `Config` is a *partial* view of a run's settings: every field is optional,
//! so a config only states what it wants to override. It deserializes from
//! JSON with camelCase keys and `deny_unknown_fields`, so a typo like
//! `minLine` is rejected at the boundary rather than silently ignored. Scalars
//! land here as pre-validation primitives (`Option<f64>`, `Option<i64>`,
//! `Option<String>`); [`crate::options::resolve`] runs them through the same
//! validators the CLI uses, so `Format` and the clamped `usize` widths are
//! never constructed by serde and the error vocabulary stays uniform.
//!
//! Failures are returned as values via [`ConfigResult`], never thrown: a
//! malformed or unreadable config is a configuration error the caller maps to
//! exit code 2, the same class as a bad CLI argument.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The discovered/explicit config filename, mirroring the `.oxlintrc.json` /
/// `.oxfmtrc.json` family this project's audience already uses.
pub const CONFIG_FILE_NAME: &str = ".dry4tsrc.json";

/// A partial configuration. Every field is optional; an absent field means
/// "do not override". Unknown keys are rejected (`deny_unknown_fields`).
///
/// Scalars are stored as the JSON-native primitive and validated later in
/// [`crate::options::resolve`], not here, so all validation lives at one
/// boundary and produces the same messages as the equivalent CLI flag.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    pub threshold: Option<f64>,
    pub min_lines: Option<i64>,
    pub min_nodes: Option<i64>,
    pub format: Option<String>,
    pub ignore_patterns: Option<Vec<String>>,
    pub fail_on_found: Option<bool>,
}

/// Where to load configuration from. Decided by the CLI layer from the parsed
/// flags, then handed to [`Config::load`] so the single I/O seam stays here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    /// Walk up from `from` through its ancestors to the first config file.
    Discover { from: PathBuf },
    /// Load exactly this path (`--config`); a missing/unreadable file is an error.
    Explicit { path: PathBuf },
    /// `--no-config`: never touch the disk; resolve with an empty config.
    Disabled,
}

/// Outcome of loading configuration. A not-found config during discovery is a
/// normal outcome (`Found(Config::empty())`), not an error; only a malformed,
/// unreadable, or explicitly-missing file is an `Error`.
#[derive(Debug, PartialEq)]
pub enum ConfigResult {
    Found(Config),
    Error(String),
}

impl Config {
    /// An all-`None` config: overrides nothing.
    pub fn empty() -> Config {
        Config::default()
    }

    /// Resolves a [`ConfigSource`] to a [`ConfigResult`]. This is the only
    /// place `config.rs` touches the filesystem.
    pub fn load(source: ConfigSource) -> ConfigResult {
        match source {
            ConfigSource::Disabled => ConfigResult::Found(Config::empty()),
            ConfigSource::Explicit { path } => Config::read_and_parse(&path),
            ConfigSource::Discover { from } => match discover(&from) {
                Some(path) => Config::read_and_parse(&path),
                None => ConfigResult::Found(Config::empty()),
            },
        }
    }

    fn read_and_parse(path: &Path) -> ConfigResult {
        match std::fs::read_to_string(path) {
            Ok(text) => Config::parse(&text, &path.to_string_lossy()),
            Err(error) => ConfigResult::Error(format!(
                "could not read config file {}: {error}",
                path.display()
            )),
        }
    }

    /// Parses config JSON, tagging any serde error with the file it came from.
    /// `origin` is only used to make the error message actionable.
    pub fn parse(text: &str, origin: &str) -> ConfigResult {
        match serde_json::from_str::<Config>(text) {
            Ok(config) => ConfigResult::Found(config),
            Err(error) => ConfigResult::Error(format!("{origin}: {error}")),
        }
    }
}

/// Walks `from` and its ancestors, returning the first directory that holds a
/// `.dry4tsrc.json`. Monorepo-friendly: a scan launched from a package subdir
/// still finds the workspace-root config.
fn discover(from: &Path) -> Option<PathBuf> {
    for dir in from.ancestors() {
        let candidate = dir.join(CONFIG_FILE_NAME);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    /// A temp directory tree that cleans itself up on drop.
    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let mut path = std::env::temp_dir();
            let unique = format!(
                "dry4ts-config-{label}-{}-{:?}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            path.push(unique);
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }

        fn write(&self, name: &str, text: &str) -> PathBuf {
            let file = self.path.join(name);
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent).expect("create parent dir");
            }
            fs::write(&file, text).expect("write file");
            file
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn expect_found(result: ConfigResult) -> Config {
        match result {
            ConfigResult::Found(config) => config,
            ConfigResult::Error(message) => panic!("expected found, got error: {message}"),
        }
    }

    fn parse(text: &str) -> ConfigResult {
        Config::parse(text, "test.json")
    }

    #[test]
    fn parses_full_valid_config() {
        let config = expect_found(parse(
            r#"{
                "threshold": 0.85,
                "minLines": 6,
                "minNodes": 24,
                "format": "json",
                "ignorePatterns": ["**/*.test.ts", "src/generated/**"],
                "failOnFound": true
            }"#,
        ));
        assert_eq!(config.threshold, Some(0.85));
        assert_eq!(config.min_lines, Some(6));
        assert_eq!(config.min_nodes, Some(24));
        assert_eq!(config.format.as_deref(), Some("json"));
        assert_eq!(
            config.ignore_patterns,
            Some(vec![
                "**/*.test.ts".to_string(),
                "src/generated/**".to_string()
            ])
        );
        assert_eq!(config.fail_on_found, Some(true));
    }

    #[test]
    fn empty_object_is_empty_config() {
        assert_eq!(expect_found(parse("{}")), Config::empty());
    }

    #[test]
    fn rejects_unknown_key() {
        // `deny_unknown_fields`: a typo of `minLines` must error, not be ignored.
        let ConfigResult::Error(message) = parse(r#"{ "minLine": 5 }"#) else {
            panic!("expected error for unknown key");
        };
        assert!(message.contains("minLine"), "message: {message}");
    }

    #[test]
    fn rejects_malformed_json() {
        assert!(matches!(parse("{ not json"), ConfigResult::Error(_)));
    }

    #[test]
    fn rejects_fractional_min_lines() {
        // A non-integer where an integer is expected is a serde error (matches
        // the CLI rejecting `--min-lines 20.5`).
        assert!(matches!(
            parse(r#"{ "minLines": 6.5 }"#),
            ConfigResult::Error(_)
        ));
    }

    #[test]
    fn keeps_negative_min_lines_for_later_clamping() {
        // Negatives deserialize fine as i64 here; `resolve` clamps them to 0,
        // mirroring the CLI. (Deserializing straight to usize would reject.)
        let config = expect_found(parse(r#"{ "minLines": -3 }"#));
        assert_eq!(config.min_lines, Some(-3));
    }

    #[test]
    fn disabled_never_reads_disk_returns_empty() {
        let dir = TempDir::new("disabled");
        dir.write(CONFIG_FILE_NAME, r#"{ "threshold": 0.99 }"#);
        // Even with a config present, Disabled resolves to empty without reading.
        assert_eq!(
            Config::load(ConfigSource::Disabled),
            ConfigResult::Found(Config::empty())
        );
    }

    #[test]
    fn explicit_missing_config_is_error() {
        let dir = TempDir::new("explicit-missing");
        let missing = dir.path.join("nope.json");
        assert!(matches!(
            Config::load(ConfigSource::Explicit { path: missing }),
            ConfigResult::Error(_)
        ));
    }

    #[test]
    fn explicit_config_is_loaded() {
        let dir = TempDir::new("explicit");
        let path = dir.write(CONFIG_FILE_NAME, r#"{ "threshold": 0.91 }"#);
        let config = expect_found(Config::load(ConfigSource::Explicit { path }));
        assert_eq!(config.threshold, Some(0.91));
    }

    #[test]
    fn discover_walks_up_to_first_config() {
        let dir = TempDir::new("discover");
        dir.write(CONFIG_FILE_NAME, r#"{ "threshold": 0.7 }"#);
        let nested = dir.path.join("packages").join("web");
        fs::create_dir_all(&nested).expect("nested dirs");
        let config = expect_found(Config::load(ConfigSource::Discover { from: nested }));
        assert_eq!(config.threshold, Some(0.7));
    }

    #[test]
    fn discover_prefers_the_closest_config() {
        let dir = TempDir::new("discover-shadow");
        dir.write(CONFIG_FILE_NAME, r#"{ "threshold": 0.7 }"#);
        let nested = dir.path.join("packages").join("web");
        fs::create_dir_all(&nested).expect("nested dirs");
        fs::write(nested.join(CONFIG_FILE_NAME), r#"{ "threshold": 0.95 }"#).expect("write nested");
        let config = expect_found(Config::load(ConfigSource::Discover { from: nested }));
        // The closer config shadows the ancestor.
        assert_eq!(config.threshold, Some(0.95));
    }

    #[test]
    fn discover_with_no_config_returns_empty() {
        let dir = TempDir::new("discover-none");
        let config = expect_found(Config::load(ConfigSource::Discover {
            from: dir.path.clone(),
        }));
        assert_eq!(config, Config::empty());
    }
}
