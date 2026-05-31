//! CLI dispatch. Parses argv, loads and merges configuration, runs the scan,
//! selects the formatter, and returns an exit code. All business logic lives
//! in the domain modules.
//!
//! Exit codes:
//! - `0` success or `--help`.
//! - `1` a find/parse/walk runtime error.
//! - `2` a bad argument or a configuration error (malformed/missing config,
//!   unknown format, bad ignore glob) -- the same "fix your invocation" class.
//! - `3` ran fine but reported duplicates, only when `--fail-on-found` is set.

use std::path::PathBuf;

use crate::config::{Config, ConfigResult, ConfigSource};
use crate::duplicate_finder::{self, FindResult};
use crate::format;
use crate::options::{self, CliInput, CliResult, ConfigChoice, Format, Options};

/// Parses `args` (already stripped of the program name), loads/merges config,
/// runs the scan, writes output to stdout/stderr, and returns the exit code.
pub fn run(args: Vec<String>) -> i32 {
    let cli = match options::parse_cli(&args) {
        CliResult::Help => {
            println!("{}", Options::usage());
            return 0;
        }
        CliResult::Error(message) => return config_error(&message),
        CliResult::Ok(cli) => cli,
    };

    let config = match Config::load(config_source(&cli)) {
        ConfigResult::Found(config) => config,
        // A malformed/unreadable config is a configuration error: exit 2.
        ConfigResult::Error(message) => return config_error(&message),
    };

    let options = match options::resolve(&config, &cli) {
        Ok(options) => options,
        Err(message) => return config_error(&message),
    };

    // A bad ignore glob is a configuration mistake, surfaced here (exit 2)
    // rather than as a runtime walk error.
    if let Err(message) = duplicate_finder::validate_ignore_patterns(&options.ignore_patterns) {
        return config_error(&message);
    }

    match duplicate_finder::find_duplicates(&options) {
        FindResult::ParseError { file, message } => {
            eprintln!("{file}: {message}");
            1
        }
        FindResult::WalkError { message } => {
            eprintln!("{message}");
            1
        }
        FindResult::Ok(candidates) => {
            let output = match options.format {
                Format::Json => format::json(&candidates),
                Format::Text => format::text(&candidates),
            };
            print!("{output}");
            if options.fail_on_found && !candidates.is_empty() {
                3
            } else {
                0
            }
        }
    }
}

/// Maps the parsed config choice to a [`ConfigSource`]. Discovery is rooted at
/// the working directory; if it cannot be determined, fall back to `.`.
fn config_source(cli: &CliInput) -> ConfigSource {
    match &cli.config {
        ConfigChoice::Disabled => ConfigSource::Disabled,
        ConfigChoice::Explicit(path) => ConfigSource::Explicit {
            path: PathBuf::from(path),
        },
        ConfigChoice::Discover => ConfigSource::Discover {
            from: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        },
    }
}

/// Prints a configuration/argument error and its usage, returning exit code 2.
fn config_error(message: &str) -> i32 {
    eprintln!("{message}\n\n{}", Options::usage());
    2
}
