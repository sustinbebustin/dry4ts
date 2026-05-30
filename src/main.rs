//! Thin binary entry. Wires argv (minus the program name) into `cli::run` and
//! exits with its returned status code. All logic lives in the library.

fn main() {
    // `args().skip(1)` drops the program name, matching Node's
    // `process.argv.slice(2)` (Rust's args() has only the program, not a
    // runtime + script pair).
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(dry4ts::cli::run(args));
}
