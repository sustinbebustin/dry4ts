//! Runtime options for a duplication scan, the argv parser, and the precedence
//! merge that layers CLI flags over the config file over built-in defaults.
//!
//! Parsing happens in two phases so precedence is correct. [`parse_cli`] turns
//! argv into a partial [`CliInput`] where every overridable field is an
//! `Option` (`None` = "not supplied on the CLI"), so an unspecified flag can
//! never clobber a config value. [`resolve`] then layers
//! `defaults <- config <- cli` field by field into a fully-validated
//! [`Options`], the always-concrete type the rest of the pipeline consumes.
//!
//! `Format` is an enum so illegal format values are rejected at the parse
//! boundary and internal state can never represent an unknown format; the same
//! [`parse_format`] boundary validates the config `format` string, so the error
//! vocabulary is identical whether a bad value came from a flag or the file.

use crate::config::Config;

/// Output format for a scan. Illegal values are rejected at parse time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Text,
    Json,
}

/// Validated, fully-resolved options for a duplication scan. Always concrete:
/// no `Option`s leak past the parse/resolve seam.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub paths: Vec<String>,
    pub threshold: f64,
    pub min_lines: usize,
    pub min_nodes: usize,
    pub format: Format,
    /// gitignore-style exclude globs, layered built-ins-first (see [`resolve`]).
    pub ignore_patterns: Vec<String>,
    /// When set, a scan that reports any candidate exits 3 (see `cli::run`).
    pub fail_on_found: bool,
}

/// How configuration discovery should behave, decided from the CLI flags.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ConfigChoice {
    /// Default: walk up from the working directory for `.dry4tsrc.json`.
    #[default]
    Discover,
    /// `--config <path>`: load exactly this path.
    Explicit(String),
    /// `--no-config`: skip discovery entirely.
    Disabled,
}

/// A partial view of what argv actually set. `None`/empty means "not supplied
/// on the CLI", which is the signal [`resolve`] needs to honor precedence.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CliInput {
    pub paths: Vec<String>,
    pub threshold: Option<f64>,
    pub min_lines: Option<usize>,
    pub min_nodes: Option<usize>,
    pub format: Option<Format>,
    /// Each `--ignore <glob>` appends here.
    pub ignore_patterns: Vec<String>,
    pub fail_on_found: Option<bool>,
    pub config: ConfigChoice,
}

/// Result of parsing argv only (no I/O, no config). Errors as values.
#[derive(Debug, Clone, PartialEq)]
pub enum CliResult {
    Ok(CliInput),
    Help,
    Error(String),
}

/// Result of [`Options::parse`] (argv resolved against an empty config). Kept
/// as the historical config-free entry point used by unit tests.
#[derive(Debug, Clone, PartialEq)]
pub enum ParseResult {
    Ok(Options),
    Help,
    Error(String),
}

const USAGE: &str = "Usage: dry4ts [options] [file-or-directory ...]

Options:
  --threshold N    report pairs scoring at least N (0.0-1.0); default 0.82
  --min-lines N    skip candidates shorter than N source lines; default 4
  --min-nodes N    skip candidates with fewer than N normalized nodes; default 20
  --format F       \"text\" or \"json\"; default text
  --json           shorthand for --format json
  --text           shorthand for --format text
  --ignore GLOB    exclude paths matching GLOB (repeatable; gitignore-style)
  --config PATH    use PATH as the config file (skips discovery)
  --no-config      ignore any .dry4tsrc.json discovery
  --fail-on-found  exit 3 if any duplicate pairs are reported
  --help, -h       print this help";

/// Internal argv accumulator. Value options set `Some` (so an unspecified flag
/// stays `None`), `--ignore` appends, and `--config`/`--no-config` feed the
/// `ConfigChoice` decision made after the scan completes.
#[derive(Default)]
struct CliAccumulator {
    paths: Vec<String>,
    threshold: Option<f64>,
    min_lines: Option<usize>,
    min_nodes: Option<usize>,
    format: Option<Format>,
    ignore_patterns: Vec<String>,
    fail_on_found: Option<bool>,
    config_path: Option<String>,
    no_config: bool,
}

impl Options {
    /// Contract-pinned defaults: paths `["."]`, threshold 0.82, min-lines 4,
    /// min-nodes 20, format text, the built-in directory ignores, and
    /// fail-on-found off. Built-in ignores come from [`builtin_ignores`] so the
    /// `parse(&[]) == defaults()` contract holds by construction.
    pub fn defaults() -> Options {
        Options {
            paths: vec![".".to_string()],
            threshold: 0.82,
            min_lines: 4,
            min_nodes: 20,
            format: Format::Text,
            ignore_patterns: builtin_ignores(),
            fail_on_found: false,
        }
    }

    /// The exact usage string (no trailing newline; the caller appends one).
    pub fn usage() -> &'static str {
        USAGE
    }

    /// Parses argv and resolves it against an empty config (no file is read).
    /// This is the config-free entry point; the full config-aware path lives in
    /// `cli::run` (parse argv, load config, resolve). Errors are values.
    pub fn parse(args: &[String]) -> ParseResult {
        match parse_cli(args) {
            CliResult::Help => ParseResult::Help,
            CliResult::Error(error) => ParseResult::Error(error),
            CliResult::Ok(cli) => match resolve(&Config::empty(), &cli) {
                Ok(options) => ParseResult::Ok(options),
                Err(error) => ParseResult::Error(error),
            },
        }
    }
}

/// Built-in directory ignores, always pruned and never removable by config or
/// CLI. The single source of truth for both [`Options::defaults`] and the
/// first layer of [`resolve`], so the two can never silently diverge.
pub fn builtin_ignores() -> Vec<String> {
    vec![
        ".git".to_string(),
        "node_modules".to_string(),
        "dist".to_string(),
    ]
}

/// Parses argv left to right into a partial [`CliInput`]. Errors are returned
/// as values, never thrown. Value options consume the following argument;
/// `--opt=value` is unsupported and treated as an unknown option. A single-dash
/// arg (e.g. `-x`) does not start with `--`, so it is treated as a path.
pub fn parse_cli(args: &[String]) -> CliResult {
    let mut acc = CliAccumulator::default();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--help" || arg == "-h" {
            return CliResult::Help;
        }
        if arg == "--json" {
            acc.format = Some(Format::Json);
            i += 1;
            continue;
        }
        if arg == "--text" {
            acc.format = Some(Format::Text);
            i += 1;
            continue;
        }
        if arg == "--no-config" {
            acc.no_config = true;
            i += 1;
            continue;
        }
        if arg == "--fail-on-found" {
            acc.fail_on_found = Some(true);
            i += 1;
            continue;
        }
        if is_value_option(arg) {
            let Some(value) = args.get(i + 1) else {
                return CliResult::Error(format!("missing value for {arg}"));
            };
            i += 2;
            if let Some(error) = apply_value_option(&mut acc, arg, value) {
                return CliResult::Error(error);
            }
            continue;
        }
        if arg.starts_with("--") {
            return CliResult::Error(format!("unknown option: {arg}"));
        }
        acc.paths.push(arg.clone());
        i += 1;
    }

    let config = match (acc.config_path, acc.no_config) {
        (Some(_), true) => {
            return CliResult::Error("--config and --no-config are mutually exclusive".to_string());
        }
        (Some(path), false) => ConfigChoice::Explicit(path),
        (None, true) => ConfigChoice::Disabled,
        (None, false) => ConfigChoice::Discover,
    };

    CliResult::Ok(CliInput {
        paths: acc.paths,
        threshold: acc.threshold,
        min_lines: acc.min_lines,
        min_nodes: acc.min_nodes,
        format: acc.format,
        ignore_patterns: acc.ignore_patterns,
        fail_on_found: acc.fail_on_found,
        config,
    })
}

/// Layers `defaults <- config <- cli` field by field into a validated
/// [`Options`]. Pure: no I/O. Returns an error value when the config layer
/// still carries an invalid format string or ignore pattern, which the caller
/// maps to a configuration error (exit 2).
///
/// Ignore patterns LAYER rather than replace: [`builtin_ignores`] first (so
/// `node_modules`/`.git`/`dist` can never be un-ignored), then config
/// `ignorePatterns`, then CLI `--ignore`, with stable first-seen dedup so the
/// order is deterministic. The patterns are checked for exclude-only semantics
/// here but NOT compiled as globs: the returned `Options` may still carry a
/// malformed glob, so a caller must run
/// `duplicate_finder::validate_ignore_patterns` before `find_duplicates` (as
/// `cli::run` does) to surface it as a config error (exit 2) not a walk error.
pub fn resolve(config: &Config, cli: &CliInput) -> Result<Options, String> {
    let defaults = Options::defaults();

    let threshold = cli
        .threshold
        .or(config.threshold)
        .unwrap_or(defaults.threshold);
    let min_lines = cli
        .min_lines
        .or_else(|| config.min_lines.map(clamp_to_usize))
        .unwrap_or(defaults.min_lines);
    let min_nodes = cli
        .min_nodes
        .or_else(|| config.min_nodes.map(clamp_to_usize))
        .unwrap_or(defaults.min_nodes);

    // CLI Format wins; else the config string goes through the SAME boundary
    // that rejects unknown CLI formats; else the default.
    let format = match cli.format {
        Some(format) => format,
        None => match config.format.as_deref() {
            Some(value) => parse_format(value)?,
            None => defaults.format,
        },
    };

    // CLI positionals override the default `["."]`. (Config carries no paths.)
    let paths = if cli.paths.is_empty() {
        defaults.paths.clone()
    } else {
        cli.paths.clone()
    };

    let mut ignore_patterns = builtin_ignores();
    if let Some(patterns) = config.ignore_patterns.as_ref() {
        for pattern in patterns {
            validate_ignore_pattern(pattern)?;
            ignore_patterns.push(pattern.clone());
        }
    }
    ignore_patterns.extend(cli.ignore_patterns.iter().cloned());
    dedup_preserving_order(&mut ignore_patterns);

    let fail_on_found = cli
        .fail_on_found
        .or(config.fail_on_found)
        .unwrap_or(defaults.fail_on_found);

    Ok(Options {
        paths,
        threshold,
        min_lines,
        min_nodes,
        format,
        ignore_patterns,
        fail_on_found,
    })
}

/// Validates `--format`/config-`format` values at the one boundary, so an
/// unknown value is rejected identically from either source.
pub fn parse_format(value: &str) -> Result<Format, String> {
    match value {
        "text" => Ok(Format::Text),
        "json" => Ok(Format::Json),
        other => Err(format!("unknown format: {other}")),
    }
}

/// Validates the *semantics* of an ignore pattern from `--ignore` or config
/// `ignorePatterns`. dry4ts ignore patterns are exclude-only: the `!`
/// re-include prefix is rejected so built-in ignores can never be un-ignored,
/// and the engine prefix stays the tool's sole responsibility (see
/// `duplicate_finder`).
///
/// This does NOT check that the pattern compiles as a glob; glob syntax is
/// validated separately by `duplicate_finder::validate_ignore_patterns` (which
/// runs the glob engine), so a malformed glob surfaces as a configuration error
/// at the `cli::run` boundary rather than a runtime walk error.
pub fn validate_ignore_pattern(pattern: &str) -> Result<(), String> {
    if pattern.trim().is_empty() {
        return Err("ignore pattern must not be empty".to_string());
    }
    if pattern.starts_with('!') {
        return Err(format!("ignore pattern must not start with '!': {pattern}"));
    }
    Ok(())
}

fn dedup_preserving_order(items: &mut Vec<String>) {
    let mut seen = std::collections::HashSet::new();
    items.retain(|item| seen.insert(item.clone()));
}

fn is_value_option(arg: &str) -> bool {
    matches!(
        arg,
        "--threshold" | "--min-lines" | "--min-nodes" | "--format" | "--ignore" | "--config"
    )
}

fn apply_value_option(acc: &mut CliAccumulator, arg: &str, value: &str) -> Option<String> {
    match arg {
        "--threshold" => match parse_go_float(value) {
            Some(n) => {
                acc.threshold = Some(n);
                None
            }
            None => Some(format!("invalid value for {arg}: {value}")),
        },
        "--min-lines" => match parse_go_int(value) {
            Some(n) => {
                acc.min_lines = Some(clamp_to_usize(n));
                None
            }
            None => Some(format!("invalid value for {arg}: {value}")),
        },
        "--min-nodes" => match parse_go_int(value) {
            Some(n) => {
                acc.min_nodes = Some(clamp_to_usize(n));
                None
            }
            None => Some(format!("invalid value for {arg}: {value}")),
        },
        "--format" => match parse_format(value) {
            Ok(format) => {
                acc.format = Some(format);
                None
            }
            Err(error) => Some(error),
        },
        "--ignore" => match validate_ignore_pattern(value) {
            Ok(()) => {
                acc.ignore_patterns.push(value.to_string());
                None
            }
            Err(error) => Some(error),
        },
        "--config" => {
            acc.config_path = Some(value.to_string());
            None
        }
        // is_value_option gates this, so the default is unreachable in practice.
        _ => Some(format!("unknown option: {arg}")),
    }
}

/// Negative ints are valid in the reference grammar but the inclusive `>=`
/// filters make them a no-op; clamp to 0 when narrowing to `usize`.
fn clamp_to_usize(n: i64) -> usize {
    if n < 0 { 0 } else { n as usize }
}

/// Parses a float the way Go's `strconv.ParseFloat` does for threshold inputs.
/// `inf`/`infinity`/`nan` (case-insensitive, optional sign for inf) are
/// accepted; finite decimals go through `str::parse::<f64>()`, which matches
/// the whole token and rejects trailing garbage like `0.9abc`.
fn parse_go_float(value: &str) -> Option<f64> {
    let lower = value.to_ascii_lowercase();
    match lower.as_str() {
        "inf" | "infinity" | "+inf" | "+infinity" => return Some(f64::INFINITY),
        "-inf" | "-infinity" => return Some(f64::NEG_INFINITY),
        "nan" => return Some(f64::NAN),
        _ => {}
    }
    if !is_finite_float_token(value) {
        return None;
    }
    value.parse::<f64>().ok()
}

/// Decimal float grammar matching Go's `ParseFloat` for realistic threshold
/// values: optional sign, an integer and/or fractional part (one side may be
/// empty, as in `5.` or `.5`), and an optional decimal exponent. Mirrors the
/// reference `FLOAT_PATTERN` so the same inputs are accepted/rejected.
fn is_finite_float_token(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut pos = 0;
    if matches!(bytes.first(), Some(b'+') | Some(b'-')) {
        pos += 1;
    }
    let int_start = pos;
    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
        pos += 1;
    }
    let int_digits = pos - int_start;
    let mut frac_digits = 0;
    if pos < bytes.len() && bytes[pos] == b'.' {
        pos += 1;
        let frac_start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        frac_digits = pos - frac_start;
    }
    // Require at least one digit overall (one side of the dot may be empty).
    if int_digits == 0 && frac_digits == 0 {
        return false;
    }
    // Optional exponent: [eE] [+-]? digit+
    if pos < bytes.len() && (bytes[pos] == b'e' || bytes[pos] == b'E') {
        pos += 1;
        if matches!(bytes.get(pos), Some(b'+') | Some(b'-')) {
            pos += 1;
        }
        let exp_start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        if pos - exp_start == 0 {
            return false;
        }
    }
    pos == bytes.len()
}

/// Parses an int the way Go's `strconv.Atoi` does: optional sign then digits,
/// matching the reference `INT_PATTERN` `/^[+-]?\d+$/`. Rejects `5xyz`, `20.5`.
fn parse_go_int(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    let mut pos = 0;
    if matches!(bytes.first(), Some(b'+') | Some(b'-')) {
        pos += 1;
    }
    let digit_start = pos;
    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
        pos += 1;
    }
    if pos != bytes.len() || pos - digit_start == 0 {
        return None;
    }
    value.parse::<i64>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn expect_ok(result: ParseResult) -> Options {
        match result {
            ParseResult::Ok(options) => options,
            other => panic!("expected ok, got {other:?}"),
        }
    }

    fn expect_cli(result: CliResult) -> CliInput {
        match result {
            CliResult::Ok(cli) => cli,
            other => panic!("expected ok cli, got {other:?}"),
        }
    }

    #[test]
    fn parses_all_value_options_and_a_path() {
        let opts = expect_ok(Options::parse(&args(&[
            "--threshold",
            "0.9",
            "--min-lines",
            "5",
            "--min-nodes",
            "30",
            "--json",
            "pkg",
        ])));
        assert_eq!(opts.threshold, 0.9);
        assert_eq!(opts.min_lines, 5);
        assert_eq!(opts.min_nodes, 30);
        assert_eq!(opts.format, Format::Json);
        assert_eq!(opts.paths, vec!["pkg".to_string()]);
    }

    #[test]
    fn defaults_paths_to_dot_when_none_given() {
        assert_eq!(Options::parse(&[]), ParseResult::Ok(Options::defaults()));
    }

    #[test]
    fn defaults_seed_builtin_ignores_and_fail_off() {
        let defaults = Options::defaults();
        assert_eq!(defaults.ignore_patterns, builtin_ignores());
        assert!(!defaults.fail_on_found);
    }

    #[test]
    fn treats_text_as_format_shortcut() {
        assert_eq!(
            expect_ok(Options::parse(&args(&["--text"]))).format,
            Format::Text
        );
    }

    #[test]
    fn treats_json_as_format_shortcut() {
        assert_eq!(
            expect_ok(Options::parse(&args(&["--json"]))).format,
            Format::Json
        );
    }

    #[test]
    fn accepts_format_json() {
        assert_eq!(
            expect_ok(Options::parse(&args(&["--format", "json"]))).format,
            Format::Json
        );
    }

    #[test]
    fn rejects_unknown_format_value() {
        assert_eq!(
            Options::parse(&args(&["--format", "yaml"])),
            ParseResult::Error("unknown format: yaml".to_string())
        );
    }

    #[test]
    fn rejects_missing_value_for_value_option() {
        assert_eq!(
            Options::parse(&args(&["--threshold"])),
            ParseResult::Error("missing value for --threshold".to_string())
        );
    }

    #[test]
    fn rejects_non_numeric_threshold() {
        assert_eq!(
            Options::parse(&args(&["--threshold", "abc"])),
            ParseResult::Error("invalid value for --threshold: abc".to_string())
        );
    }

    #[test]
    fn rejects_threshold_with_trailing_garbage() {
        assert_eq!(
            Options::parse(&args(&["--threshold", "0.9abc"])),
            ParseResult::Error("invalid value for --threshold: 0.9abc".to_string())
        );
    }

    #[test]
    fn rejects_min_lines_with_trailing_garbage() {
        assert_eq!(
            Options::parse(&args(&["--min-lines", "5xyz"])),
            ParseResult::Error("invalid value for --min-lines: 5xyz".to_string())
        );
    }

    #[test]
    fn rejects_fractional_min_nodes() {
        assert_eq!(
            Options::parse(&args(&["--min-nodes", "20.5"])),
            ParseResult::Error("invalid value for --min-nodes: 20.5".to_string())
        );
    }

    #[test]
    fn accepts_threshold_forms_go_accepts() {
        for (value, expected) in [
            ("0.82", 0.82),
            ("+0.9", 0.9),
            ("-0.5", -0.5),
            (".5", 0.5),
            ("5.", 5.0),
            ("1e3", 1000.0),
        ] {
            assert_eq!(
                expect_ok(Options::parse(&args(&["--threshold", value]))).threshold,
                expected,
                "value {value}"
            );
        }
    }

    #[test]
    fn accepts_inf_and_nan_thresholds() {
        assert_eq!(
            expect_ok(Options::parse(&args(&["--threshold", "Infinity"]))).threshold,
            f64::INFINITY
        );
        assert!(
            expect_ok(Options::parse(&args(&["--threshold", "NaN"])))
                .threshold
                .is_nan()
        );
    }

    #[test]
    fn rejects_unknown_long_option() {
        assert_eq!(
            Options::parse(&args(&["--bogus"])),
            ParseResult::Error("unknown option: --bogus".to_string())
        );
    }

    #[test]
    fn treats_single_dash_argument_as_path() {
        assert_eq!(
            expect_ok(Options::parse(&args(&["-x"]))).paths,
            vec!["-x".to_string()]
        );
    }

    #[test]
    fn does_not_support_opt_equals_value_syntax() {
        assert_eq!(
            Options::parse(&args(&["--threshold=0.9"])),
            ParseResult::Error("unknown option: --threshold=0.9".to_string())
        );
    }

    #[test]
    fn returns_help_for_help_flag() {
        assert_eq!(Options::parse(&args(&["--help"])), ParseResult::Help);
    }

    #[test]
    fn returns_help_for_short_h_and_short_circuits() {
        assert_eq!(Options::parse(&args(&["-h", "--bogus"])), ParseResult::Help);
    }

    #[test]
    fn negative_int_clamps_to_zero() {
        assert_eq!(
            expect_ok(Options::parse(&args(&["--min-lines", "-3"]))).min_lines,
            0
        );
    }

    // --- Config-aware parsing and precedence ---

    #[test]
    fn parses_ignore_config_and_fail_on_found_flags() {
        let cli = expect_cli(parse_cli(&args(&[
            "--ignore",
            "**/*.test.ts",
            "--ignore",
            "src/generated/**",
            "--config",
            "custom.json",
            "--fail-on-found",
            "pkg",
        ])));
        assert_eq!(
            cli.ignore_patterns,
            vec!["**/*.test.ts".to_string(), "src/generated/**".to_string()]
        );
        assert_eq!(
            cli.config,
            ConfigChoice::Explicit("custom.json".to_string())
        );
        assert_eq!(cli.fail_on_found, Some(true));
        assert_eq!(cli.paths, vec!["pkg".to_string()]);
    }

    #[test]
    fn no_config_flag_sets_disabled_choice() {
        assert_eq!(
            expect_cli(parse_cli(&args(&["--no-config"]))).config,
            ConfigChoice::Disabled
        );
    }

    #[test]
    fn config_and_no_config_are_mutually_exclusive() {
        let expected =
            CliResult::Error("--config and --no-config are mutually exclusive".to_string());
        // The conflict is detected after the full argv scan, so either ordering
        // must report it.
        assert_eq!(
            parse_cli(&args(&["--config", "x.json", "--no-config"])),
            expected
        );
        assert_eq!(
            parse_cli(&args(&["--no-config", "--config", "x.json"])),
            expected
        );
    }

    #[test]
    fn rejects_ignore_pattern_starting_with_bang() {
        assert_eq!(
            parse_cli(&args(&["--ignore", "!keepme"])),
            CliResult::Error("ignore pattern must not start with '!': !keepme".to_string())
        );
    }

    #[test]
    fn rejects_empty_ignore_pattern() {
        assert_eq!(
            parse_cli(&args(&["--ignore", "   "])),
            CliResult::Error("ignore pattern must not be empty".to_string())
        );
    }

    #[test]
    fn cli_overrides_config_per_field() {
        let config = Config {
            threshold: Some(0.5),
            min_lines: Some(2),
            min_nodes: Some(3),
            format: Some("json".to_string()),
            ignore_patterns: None,
            fail_on_found: Some(false),
        };
        let cli = CliInput {
            threshold: Some(0.95),
            min_lines: Some(9),
            min_nodes: Some(40),
            format: Some(Format::Text),
            fail_on_found: Some(true),
            ..CliInput::default()
        };
        let opts = resolve(&config, &cli).expect("resolve ok");
        assert_eq!(opts.threshold, 0.95);
        assert_eq!(opts.min_lines, 9);
        assert_eq!(opts.min_nodes, 40);
        assert_eq!(opts.format, Format::Text);
        assert!(opts.fail_on_found);
    }

    #[test]
    fn config_is_used_when_cli_flag_is_absent() {
        // The core fix: an unspecified CLI flag must not clobber a config value.
        let config = Config {
            threshold: Some(0.9),
            ..Config::empty()
        };
        let opts = resolve(&config, &CliInput::default()).expect("resolve ok");
        assert_eq!(opts.threshold, 0.9);
        // Untouched fields fall through to defaults.
        assert_eq!(opts.min_lines, Options::defaults().min_lines);
    }

    #[test]
    fn defaults_apply_when_neither_layer_sets_a_field() {
        let opts = resolve(&Config::empty(), &CliInput::default()).expect("resolve ok");
        assert_eq!(opts, Options::defaults());
    }

    #[test]
    fn ignore_patterns_layer_builtins_then_config_then_cli() {
        let config = Config {
            ignore_patterns: Some(vec!["**/*.test.ts".to_string()]),
            ..Config::empty()
        };
        let cli = CliInput {
            ignore_patterns: vec!["src/generated/**".to_string()],
            ..CliInput::default()
        };
        let opts = resolve(&config, &cli).expect("resolve ok");
        let mut expected = builtin_ignores();
        expected.push("**/*.test.ts".to_string());
        expected.push("src/generated/**".to_string());
        assert_eq!(opts.ignore_patterns, expected);
    }

    #[test]
    fn builtins_cannot_be_removed_by_config() {
        let config = Config {
            ignore_patterns: Some(vec!["build".to_string()]),
            ..Config::empty()
        };
        let opts = resolve(&config, &CliInput::default()).expect("resolve ok");
        for builtin in builtin_ignores() {
            assert!(opts.ignore_patterns.contains(&builtin), "missing {builtin}");
        }
        assert!(opts.ignore_patterns.contains(&"build".to_string()));
    }

    #[test]
    fn duplicate_ignore_patterns_collapse_preserving_first_occurrence() {
        // A config pattern duplicating a built-in does not push the built-ins
        // off the front; the first occurrence wins.
        let config = Config {
            ignore_patterns: Some(vec!["dist".to_string(), "extra".to_string()]),
            ..Config::empty()
        };
        let opts = resolve(&config, &CliInput::default()).expect("resolve ok");
        let builtins = builtin_ignores();
        assert_eq!(&opts.ignore_patterns[..builtins.len()], builtins.as_slice());
        assert_eq!(opts.ignore_patterns.last().unwrap(), "extra");
    }

    #[test]
    fn config_format_is_validated_at_the_same_boundary() {
        let config = Config {
            format: Some("yaml".to_string()),
            ..Config::empty()
        };
        assert_eq!(
            resolve(&config, &CliInput::default()),
            Err("unknown format: yaml".to_string())
        );
    }

    #[test]
    fn negative_config_min_lines_clamps_to_zero() {
        let config = Config {
            min_lines: Some(-3),
            ..Config::empty()
        };
        let opts = resolve(&config, &CliInput::default()).expect("resolve ok");
        assert_eq!(opts.min_lines, 0);
    }

    #[test]
    fn config_ignore_pattern_starting_with_bang_is_rejected() {
        let config = Config {
            ignore_patterns: Some(vec!["!keepme".to_string()]),
            ..Config::empty()
        };
        assert_eq!(
            resolve(&config, &CliInput::default()),
            Err("ignore pattern must not start with '!': !keepme".to_string())
        );
    }

    #[test]
    fn fail_on_found_resolves_cli_over_config_over_default() {
        let config = Config {
            fail_on_found: Some(true),
            ..Config::empty()
        };
        // CLI wins.
        assert!(
            !resolve(
                &config,
                &CliInput {
                    fail_on_found: Some(false),
                    ..CliInput::default()
                }
            )
            .unwrap()
            .fail_on_found
        );
        // Config wins when CLI is silent.
        assert!(
            resolve(&config, &CliInput::default())
                .unwrap()
                .fail_on_found
        );
        // Default false when both are silent.
        assert!(
            !resolve(&Config::empty(), &CliInput::default())
                .unwrap()
                .fail_on_found
        );
    }

    mod properties {
        use super::*;

        /// A safe, non-empty ignore pattern (no leading `!`, not blank).
        fn safe_pattern() -> impl Strategy<Value = String> {
            prop::sample::select(vec![
                "**/*.test.ts",
                "src/generated/**",
                "build",
                "dist",
                "node_modules",
                "**/*.spec.tsx",
                "vendor",
            ])
            .prop_map(String::from)
        }

        proptest! {
            /// `resolve` is pure: same inputs -> same output, no hidden state.
            #[test]
            fn resolve_is_deterministic(
                cfg_threshold in prop::option::of(0.0f64..1.0),
                cli_threshold in prop::option::of(0.0f64..1.0),
                cfg_min in prop::option::of(0i64..100),
                cli_min in prop::option::of(0usize..100),
            ) {
                let config = Config { threshold: cfg_threshold, min_lines: cfg_min, ..Config::empty() };
                let cli = CliInput { threshold: cli_threshold, min_lines: cli_min, ..CliInput::default() };
                prop_assert_eq!(resolve(&config, &cli), resolve(&config, &cli));
            }

            /// Precedence holds for an arbitrary scalar present in 0/1/both
            /// layers: cli-if-present, else config-if-present, else default.
            #[test]
            fn threshold_precedence_holds(
                cfg in prop::option::of(0.0f64..1.0),
                cli in prop::option::of(0.0f64..1.0),
            ) {
                let config = Config { threshold: cfg, ..Config::empty() };
                let input = CliInput { threshold: cli, ..CliInput::default() };
                let resolved = resolve(&config, &input).unwrap().threshold;
                let expected = cli.or(cfg).unwrap_or(Options::defaults().threshold);
                prop_assert_eq!(resolved, expected);
            }

            /// Layered ignores always begin with the built-ins and are
            /// duplicate-free, for any config/CLI pattern lists.
            #[test]
            fn ignore_layering_always_leads_with_builtins(
                cfg in prop::collection::vec(safe_pattern(), 0..5),
                cli in prop::collection::vec(safe_pattern(), 0..5),
            ) {
                let config = Config { ignore_patterns: Some(cfg), ..Config::empty() };
                let input = CliInput { ignore_patterns: cli, ..CliInput::default() };
                let resolved = resolve(&config, &input).unwrap().ignore_patterns;
                let builtins = builtin_ignores();
                prop_assert_eq!(&resolved[..builtins.len()], builtins.as_slice());
                let mut seen = std::collections::HashSet::new();
                prop_assert!(resolved.iter().all(|p| seen.insert(p.clone())));
            }

            /// A `Config` survives a JSON serialize/deserialize round-trip,
            /// guarding camelCase rename stability and serde symmetry across
            /// every field combination. Thresholds are drawn from
            /// exactly-round-trippable decimals: serde_json's default float
            /// parser is not bit-exact (the `float_roundtrip` feature is off),
            /// which is immaterial to threshold semantics (a 1-ULP shift never
            /// changes which Jaccard scores clear it) but would make a bit-exact
            /// assertion flaky -- so this property tests structure, not float IO.
            #[test]
            fn config_round_trips_through_json(
                threshold in prop::option::of(prop::sample::select(vec![0.0f64, 0.5, 0.75, 0.82, 0.9, 1.0])),
                min_lines in prop::option::of(0i64..100),
                min_nodes in prop::option::of(0i64..100),
                format in prop::option::of(prop::sample::select(vec!["text".to_string(), "json".to_string()])),
                ignore in prop::option::of(prop::collection::vec(safe_pattern(), 0..4)),
                fail_on_found in prop::option::of(any::<bool>()),
            ) {
                let config = Config { threshold, min_lines, min_nodes, format, ignore_patterns: ignore, fail_on_found };
                let json = serde_json::to_string(&config).unwrap();
                let parsed = match Config::parse(&json, "roundtrip") {
                    crate::config::ConfigResult::Found(c) => c,
                    crate::config::ConfigResult::Error(e) => panic!("round-trip parse failed: {e}"),
                };
                prop_assert_eq!(parsed, config);
            }
        }
    }
}
