#![forbid(unsafe_code)]
//! Composable `realms` CLI module.

pub mod commands;
pub mod epistemic;
pub mod io_guard;
pub mod promote;
pub mod strict_json;
pub mod vault;

use std::io::Write;

/// Execute the `realms` CLI with `args` (excluding argv[0]) and return the process exit code.
/// In `--format json` mode (or default structured mode), all errors emit JSON to stdout and 0 B to stderr.
pub async fn run_args(args: Vec<String>) -> i32 {
    let text_mode = args
        .windows(2)
        .any(|w| w[0] == "--format" && w[1] == "text")
        || args.iter().any(|a| a == "--format=text");
    match commands::dispatch(&args).await {
        Ok(val) => {
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "{val}");
            0
        }
        Err(err) => {
            if !text_mode {
                let mut out = std::io::stdout().lock();
                let _ = writeln!(out, "{}", err.to_json_envelope());
            } else {
                let mut stderr = std::io::stderr().lock();
                let _ = writeln!(stderr, "realms: [{}] {}", err.code, err.message);
            }
            err.exit_code
        }
    }
}
