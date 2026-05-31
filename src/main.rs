//! Thin binary entry. Wires argv (minus the program name) into `cli::run` and
//! exits with its returned status code. All logic lives in the library.
//!
//! The scan runs on a worker thread with a 256 MiB stack. oxc is recursive-
//! descent with no stack guard; deep/minified/generated TypeScript can overflow
//! the default 8 MiB main-thread stack. A pre-parse bracket-depth check in
//! `duplicate_finder` catches the worst cases first, but realistic AST depth
//! can still exceed 8 MiB of recursion in the normalizer's Visit walk. Running
//! on a large-stacked worker thread gives a safe margin for the parse + visit
//! path without spawning threads per file.

fn main() {
    // `args().skip(1)` drops the program name, matching Node's
    // `process.argv.slice(2)` (Rust's args() has only the program, not a
    // runtime + script pair).
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Attempt to run on a large-stacked worker thread. If the spawn fails
    // (e.g. the OS refuses or exhausts threads), fall back to the main thread.
    let code = std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn({
            let args = args.clone();
            move || dry4ts::cli::run(args)
        })
        .ok()
        .and_then(|handle| handle.join().ok())
        .unwrap_or_else(|| dry4ts::cli::run(args));

    std::process::exit(code);
}
