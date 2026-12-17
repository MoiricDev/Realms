mod arch;
mod bench;
mod e2e;

use std::{
    env,
    error::Error,
    ffi::OsStr,
    io,
    path::PathBuf,
    process::{Command, Output},
};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

fn root() -> PathBuf {
    // Cargo can reuse a binary from a shared target directory across checkouts.
    // Prefer the workspace from which the command was invoked over the build path.
    if let Ok(cwd) = env::current_dir()
        && let Some(dir) = cwd
            .ancestors()
            .find(|dir| dir.join("Cargo.toml").is_file() && dir.join("xtask/Cargo.toml").is_file())
    {
        return dir.to_path_buf();
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask has workspace parent")
        .to_path_buf()
}

fn run(program: impl AsRef<OsStr>, args: &[&str]) -> Result {
    let program = program.as_ref();
    eprintln!("+ {} {}", program.to_string_lossy(), args.join(" "));
    let status = Command::new(program)
        .args(args)
        .current_dir(root())
        .status()
        .map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("could not start {}: {e}", program.to_string_lossy()),
            )
        })?;
    if !status.success() {
        return Err(format!("{} failed with {status}", program.to_string_lossy()).into());
    }
    Ok(())
}

fn output(program: &str, args: &[&str], cwd: &std::path::Path) -> Result<Output> {
    let result = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .output()
        .map_err(|e| io::Error::new(e.kind(), format!("could not start {program}: {e}")))?;
    if !result.status.success() {
        return Err(format!(
            "{program} failed with {}\n{}\n{}",
            result.status,
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        )
        .into());
    }
    Ok(result)
}

fn prove() -> Result {
    let dir = root().join("verification");
    let lean = output("lean", &["+leanprover/lean4:v4.24.0", "Realms.lean"], &dir)?;
    let lean_text = String::from_utf8(lean.stdout)?;
    print!("{lean_text}");
    eprint!("{}", String::from_utf8_lossy(&lean.stderr));
    if lean_text.contains("sorryAx") || String::from_utf8_lossy(&lean.stderr).contains("sorryAx") {
        return Err("a Lean theorem depends on sorryAx".into());
    }
    let z3 = output("z3", &["-smt2", "publication.smt2"], &dir)?;
    let z3_text = String::from_utf8(z3.stdout)?;
    print!("{z3_text}");
    eprint!("{}", String::from_utf8_lossy(&z3.stderr));
    let statuses: Vec<_> = z3_text
        .lines()
        .filter(|line| matches!(*line, "sat" | "unsat" | "unknown"))
        .collect();
    if statuses
        != [
            "unsat", "unsat", "unsat", "unsat", "unsat", "sat", "unsat", "sat", "unsat", "unsat",
            "sat", "sat",
        ]
    {
        return Err(format!("unexpected Z3 results: {statuses:?}").into());
    }
    Ok(())
}

fn leptos(args: &[&str]) -> Result {
    output("cargo", &["leptos", "--version"], &root()).map_err(|e| {
        format!(
            "cargo-leptos is required (cargo install cargo-leptos --version 0.3.11 --locked): {e}"
        )
    })?;
    let targets = output("rustup", &["target", "list", "--installed"], &root())?;
    if !String::from_utf8(targets.stdout)?
        .lines()
        .any(|line| line == "wasm32-unknown-unknown")
    {
        return Err(
            "wasm32-unknown-unknown target is required (rustup target add wasm32-unknown-unknown)"
                .into(),
        );
    }
    let mut command = vec!["leptos"];
    command.extend_from_slice(args);
    command.push("--cargo-locked");
    run("cargo", &command)
}

fn main() -> Result {
    let mut args = env::args().skip(1);
    let task = args.next().unwrap_or_default();
    if args.next().is_some() {
        return Err(
            "unexpected arguments; expected cargo xtask <dev|build|prove|test|arch|e2e|bench|seed>"
                .into(),
        );
    }
    match task.as_str() {
        "dev" => leptos(&["watch"]),
        "build" => leptos(&["build", "--release"]),
        "prove" => prove(),
        "test" => run("cargo", &["test", "--locked", "--workspace"]),
        "arch" => arch::run(),
        "e2e" => e2e::run(),
        "bench" => bench::run(),
        "seed" => run(
            "cargo",
            &["run", "--locked", "-p", "realms-service", "--", "seed"],
        ),
        _ => Err("usage: cargo xtask <dev|build|prove|test|arch|e2e|bench|seed>".into()),
    }
}
