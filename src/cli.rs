//! Thin CLI dispatch. Parses argv, dispatches help/run, selects the formatter,
//! and returns an exit code. All business logic lives in the domain modules.
//!
//! Exit codes: 2 on parse error, 0 on help or success, 1 on a find/parse/walk
//! error.

use crate::duplicate_finder::{self, FindResult};
use crate::format;
use crate::options::{Format, Options, ParseResult};

/// Parses `args` (already stripped of the program name), runs the scan, writes
/// output to stdout/stderr, and returns the process exit code.
pub fn run(args: Vec<String>) -> i32 {
    match Options::parse(&args) {
        ParseResult::Error(message) => {
            // Message, a blank line, then usage, then a trailing newline.
            eprintln!("{message}\n\n{}", Options::usage());
            2
        }
        ParseResult::Help => {
            println!("{}", Options::usage());
            0
        }
        ParseResult::Ok(options) => match duplicate_finder::find_duplicates(&options) {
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
                0
            }
        },
    }
}
