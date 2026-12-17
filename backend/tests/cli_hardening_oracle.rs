#![forbid(unsafe_code)]
//! Room-1 Carbon High hostile CLI hardening oracles (`ulimit -v 524288`, FIFO,
//! flag smuggling, unknown/duplicate flags, invalid `--format`, strict JSON `null`/unknown keys/
//! `-0`/`-1e-60`/`1e39`/duplicate keys/float & overflow `nonce_u64`).

use serde_json::Value;
use std::{
    fs::OpenOptions,
    io::Write,
    process::{Command, Stdio},
};
use tempfile::TempDir;

fn realms_bin() -> &'static str {
    env!("CARGO_BIN_EXE_realms")
}

fn run_realms(args: &[&str], stdin_bytes: Option<&[u8]>) -> (i32, String, String) {
    let mut cmd = Command::new(realms_bin());
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    if stdin_bytes.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd.spawn().expect("spawn realms binary");
    if let Some(bytes) = stdin_bytes {
        let _ = child.stdin.take().unwrap().write_all(bytes);
    }
    let out = child.wait_with_output().expect("wait realms");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn carbon_high_hardening_oom_fifo_smuggling_flags_and_strict_json() {
    let dir = TempDir::new().unwrap();
    let vault = dir.path().join("vault");
    let vault_str = vault.to_str().unwrap();

    // 1. Strict JSON rejection: -0, -1e-60, 1e39, duplicate keys, null, unknown keys, float/overflow u64.
    for bad in [
        r#"{"experiment_id":"e1","title":"t","hypothesis":"h","prediction":"p","author":"a","nonce_u64":-0}"#,
        r#"{"experiment_id":"e1","title":"t","hypothesis":"h","prediction":"p","author":"a","nonce_u64":-1e-60}"#,
        r#"{"experiment_id":"e1","title":"t","hypothesis":"h","prediction":"p","author":"a","nonce_u64":1e39}"#,
        r#"{"experiment_id":"e1","experiment_id":"e2","title":"t","hypothesis":"h","prediction":"p","author":"a"}"#,
        r#"{"experiment_id":"e1","title":"t","hypothesis":"h","prediction":"p","author":"a","nonce_u64":1.5}"#,
        r#"{"experiment_id":"e1","title":"t","hypothesis":"h","prediction":"p","author":"a","nonce_u64":18446744073709551616}"#,
        r#"{"experiment_id":"e1","title":"t","hypothesis":"h","prediction":"p","author":"a","nonce_u64":null}"#,
        r#"{"experiment_id":"e1","title":"t","hypothesis":"h","prediction":"p","author":"a","bogus_key":1}"#,
    ] {
        let (code, out, err) = run_realms(
            &[
                "experiment",
                "preregister",
                "--input",
                "-",
                "--vault-dir",
                vault_str,
                "--format",
                "json",
            ],
            Some(bad.as_bytes()),
        );
        assert_eq!(
            code, 2,
            "expected exit 2 for {bad}, got {code} out={out} err={err}"
        );
        assert!(err.is_empty(), "expected 0 B stderr for {bad}, got: {err}");
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["ok"], false);
    }

    // 2. Reject unknown/duplicate flags, invalid --format, and --input=--smuggled -> exit 2, 0 B stderr.
    for bad_args in [
        vec![
            "experiment",
            "preregister",
            "--input=--smuggled",
            "--vault-dir",
            vault_str,
            "--format",
            "json",
        ],
        vec![
            "capabilities",
            "--bogus-flag",
            "smuggled",
            "--format",
            "json",
        ],
        vec!["capabilities", "--format", "bogus_fmt"],
        vec!["capabilities", "--format", "json", "--format", "json"],
    ] {
        let (code, out, err) = run_realms(&bad_args, None);
        assert_eq!(code, 2, "args={bad_args:?} out={out} err={err}");
        assert!(err.is_empty(), "args={bad_args:?} stderr={err}");
    }

    // 3. 600 MB sparse file & 450 MB /dev/zero stdin under ulimit -v 524288 -> exit 2/3, 0 B stderr.
    #[cfg(unix)]
    {
        let sparse = dir.path().join("sparse600m.json");
        let f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&sparse)
            .unwrap();
        f.set_len(600 * 1024 * 1024).unwrap();
        drop(f);

        let sh_out = Command::new("bash")
            .arg("-c")
            .arg(format!(
                "ulimit -v 524288; '{}' experiment preregister --input '{}' --vault-dir '{}' --format json",
                realms_bin(),
                sparse.display(),
                vault.display()
            ))
            .output()
            .unwrap();
        assert!(matches!(sh_out.status.code().unwrap_or(-1), 2 | 3));
        assert!(sh_out.stderr.is_empty());

        let sh_in = Command::new("bash")
            .arg("-c")
            .arg(format!(
                "head -c 471859200 /dev/zero | (ulimit -v 524288; '{}' experiment preregister --input - --vault-dir '{}' --format json)",
                realms_bin(),
                vault.display()
            ))
            .output()
            .unwrap();
        assert!(matches!(sh_in.status.code().unwrap_or(-1), 2 | 3));
        assert!(sh_in.stderr.is_empty());

        // 4. Pre-open Unix FIFO rejection (no writer -> immediate exit 1, 0 B stderr).
        let fifo = dir.path().join("input.fifo");
        assert!(
            Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let (code, _out, err) = run_realms(
            &[
                "experiment",
                "preregister",
                "--input",
                fifo.to_str().unwrap(),
                "--vault-dir",
                vault_str,
                "--format",
                "json",
            ],
            None,
        );
        assert_eq!(code, 1);
        assert!(err.is_empty());
    }
}
