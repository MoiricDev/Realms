#![forbid(unsafe_code)]
//! Composable `realms` CLI binary.

use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = realms_service::cli::run_args(args).await;
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
