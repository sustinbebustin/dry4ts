//! Runtime options for a duplication scan, plus the argv parser.
//!
//! `Format` is an enum so illegal format values are rejected at the parse
//! boundary and internal state can never represent an unknown format.

/// Output format for a scan. Illegal values are rejected at parse time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Text,
    Json,
}

/// Validated options for a duplication scan.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub paths: Vec<String>,
    pub threshold: f64,
    pub min_lines: usize,
    pub min_nodes: usize,
    pub format: Format,
}

/// Result of parsing argv. Errors are returned as values rather than thrown:
/// `Ok` carries options, `Help` requests usage output, `Error` carries a
/// user-facing message.
#[derive(Debug, Clone, PartialEq)]
pub enum ParseResult {
    Ok(Options),
    Help,
    Error(String),
}

const USAGE: &str = "Usage: dry4ts [options] [file-or-directory ...]

Options:
  --threshold N   report pairs scoring at least N (0.0-1.0); default 0.82
  --min-lines N   skip candidates shorter than N source lines; default 4
  --min-nodes N   skip candidates with fewer than N normalized nodes; default 20
  --format F      \"text\" or \"json\"; default text
  --json          shorthand for --format json
  --text          shorthand for --format text
  --help, -h      print this help";

/// Internal accumulator threading defaults and explicit `i64` widths for the
/// int options. Negative ints are accepted by the reference grammar
/// (`/^[+-]?\d+$/`); the inclusive `>=` filters make them a no-op, so they are
/// clamped to 0 when stored as `usize`.
struct Accumulator {
    paths: Vec<String>,
    threshold: f64,
    min_lines: usize,
    min_nodes: usize,
    format: Format,
}

impl Options {
    /// Contract-pinned defaults: paths `["."]`, threshold 0.82, min-lines 4,
    /// min-nodes 20, format text.
    pub fn defaults() -> Options {
        Options {
            paths: vec![".".to_string()],
            threshold: 0.82,
            min_lines: 4,
            min_nodes: 20,
            format: Format::Text,
        }
    }

    /// The exact usage string (no trailing newline; the caller appends one).
    pub fn usage() -> &'static str {
        USAGE
    }

    /// Parses argv left to right. Errors are returned as values, never thrown.
    /// Value options consume the following argument. `--opt=value` is not
    /// supported and is treated as an unknown option. A single-dash arg (e.g.
    /// `-x`) does not start with `--`, so it is treated as a path. Empty paths
    /// default to `["."]`.
    pub fn parse(args: &[String]) -> ParseResult {
        let mut acc = Accumulator {
            paths: Vec::new(),
            threshold: 0.82,
            min_lines: 4,
            min_nodes: 20,
            format: Format::Text,
        };
        let mut i = 0;
        while i < args.len() {
            let arg = &args[i];
            if arg == "--help" || arg == "-h" {
                return ParseResult::Help;
            }
            if arg == "--json" {
                acc.format = Format::Json;
                i += 1;
                continue;
            }
            if arg == "--text" {
                acc.format = Format::Text;
                i += 1;
                continue;
            }
            if is_value_option(arg) {
                let Some(value) = args.get(i + 1) else {
                    return ParseResult::Error(format!("missing value for {arg}"));
                };
                i += 2;
                if let Some(error) = apply_value_option(&mut acc, arg, value) {
                    return ParseResult::Error(error);
                }
                continue;
            }
            if arg.starts_with("--") {
                return ParseResult::Error(format!("unknown option: {arg}"));
            }
            acc.paths.push(arg.clone());
            i += 1;
        }
        let paths = if acc.paths.is_empty() {
            vec![".".to_string()]
        } else {
            acc.paths
        };
        ParseResult::Ok(Options {
            paths,
            threshold: acc.threshold,
            min_lines: acc.min_lines,
            min_nodes: acc.min_nodes,
            format: acc.format,
        })
    }
}

fn is_value_option(arg: &str) -> bool {
    matches!(
        arg,
        "--threshold" | "--min-lines" | "--min-nodes" | "--format"
    )
}

fn apply_value_option(acc: &mut Accumulator, arg: &str, value: &str) -> Option<String> {
    match arg {
        "--threshold" => match parse_go_float(value) {
            Some(n) => {
                acc.threshold = n;
                None
            }
            None => Some(format!("invalid value for {arg}: {value}")),
        },
        "--min-lines" => match parse_go_int(value) {
            Some(n) => {
                acc.min_lines = clamp_to_usize(n);
                None
            }
            None => Some(format!("invalid value for {arg}: {value}")),
        },
        "--min-nodes" => match parse_go_int(value) {
            Some(n) => {
                acc.min_nodes = clamp_to_usize(n);
                None
            }
            None => Some(format!("invalid value for {arg}: {value}")),
        },
        "--format" => match value {
            "text" => {
                acc.format = Format::Text;
                None
            }
            "json" => {
                acc.format = Format::Json;
                None
            }
            other => Some(format!("unknown format: {other}")),
        },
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

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_all_value_options_and_a_path() {
        let result = Options::parse(&args(&[
            "--threshold",
            "0.9",
            "--min-lines",
            "5",
            "--min-nodes",
            "30",
            "--json",
            "pkg",
        ]));
        let ParseResult::Ok(opts) = result else {
            panic!("expected ok, got {result:?}");
        };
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
    fn treats_text_as_format_shortcut() {
        let ParseResult::Ok(opts) = Options::parse(&args(&["--text"])) else {
            panic!("expected ok");
        };
        assert_eq!(opts.format, Format::Text);
    }

    #[test]
    fn treats_json_as_format_shortcut() {
        let ParseResult::Ok(opts) = Options::parse(&args(&["--json"])) else {
            panic!("expected ok");
        };
        assert_eq!(opts.format, Format::Json);
    }

    #[test]
    fn accepts_format_json() {
        let ParseResult::Ok(opts) = Options::parse(&args(&["--format", "json"])) else {
            panic!("expected ok");
        };
        assert_eq!(opts.format, Format::Json);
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
            let ParseResult::Ok(opts) = Options::parse(&args(&["--threshold", value])) else {
                panic!("expected ok for {value}");
            };
            assert_eq!(opts.threshold, expected, "value {value}");
        }
    }

    #[test]
    fn accepts_inf_and_nan_thresholds() {
        let ParseResult::Ok(inf) = Options::parse(&args(&["--threshold", "Infinity"])) else {
            panic!("expected ok");
        };
        assert_eq!(inf.threshold, f64::INFINITY);
        let ParseResult::Ok(nan) = Options::parse(&args(&["--threshold", "NaN"])) else {
            panic!("expected ok");
        };
        assert!(nan.threshold.is_nan());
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
        let ParseResult::Ok(opts) = Options::parse(&args(&["-x"])) else {
            panic!("expected ok");
        };
        assert_eq!(opts.paths, vec!["-x".to_string()]);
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
        let ParseResult::Ok(opts) = Options::parse(&args(&["--min-lines", "-3"])) else {
            panic!("expected ok");
        };
        assert_eq!(opts.min_lines, 0);
    }
}
