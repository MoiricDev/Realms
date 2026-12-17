#![forbid(unsafe_code)]
//! Room-1 black-box verification oracles for `realms` CLI workflows,
//! `docs/architecture/capabilities.toml` 1:1 parity, `realms promote` scrubber, and `vault export`.

use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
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
fn capabilities_json_matches_architecture_toml_one_to_one() {
    let (code, stdout, stderr) = run_realms(&["capabilities", "--format", "json"], None);
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(stderr.is_empty(), "expected 0 B stderr, got: {stderr}");
    let v: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(v["ok"], true);
    let cli_ids: Vec<String> = v["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect();

    let toml_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("docs/architecture/capabilities.toml");
    let toml_ids: Vec<String> = std::fs::read_to_string(&toml_path)
        .unwrap()
        .lines()
        .filter_map(|l| {
            l.trim()
                .strip_prefix("id = \"")?
                .strip_suffix('"')
                .map(ToOwned::to_owned)
        })
        .collect();
    assert!(!toml_ids.is_empty());
    assert_eq!(cli_ids, toml_ids);
}

#[test]
fn experiment_claim_monograph_promote_and_vault_export_roundtrip() {
    let dir = TempDir::new().unwrap();
    let vault = dir.path().join("vault");
    let vault_str = vault.to_str().unwrap();

    // 1. Preregister with lossless u64 > i64::MAX.
    let prereg = json!({
        "experiment_id": "exp-w15-test",
        "title": "Wave 15 Router Codomain Study",
        "hypothesis": "W15-H1",
        "prediction": "wire <= 6.0 MiB and Top-16 >= 91.0%",
        "author": "lab-pi-w15",
        "nonce_u64": 9_223_372_036_854_775_901u64
    });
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
        Some(prereg.to_string().as_bytes()),
    );
    assert_eq!(code, 0, "out={out} err={err}");
    assert!(err.is_empty());
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["nonce_u64"].as_u64(),
        Some(9_223_372_036_854_775_901u64)
    );

    // 2. Record SHA-256 receipt with local path (to test promote scrubber).
    let receipt = json!({
        "evidence_id": "ev-w15-r1",
        "source_id": "g15-01-pmu",
        "source_uri": "file:///home/kmosoti/Projects/MoiricDev/moiric-canon-vault/r1.json",
        "content": "Measured on /home/kmosoti/private/weights.bin with wire=5.53 MiB"
    });
    let (code, out, err) = run_realms(
        &[
            "experiment",
            "record-receipt",
            "--input",
            "-",
            "--vault-dir",
            vault_str,
            "--format",
            "json",
        ],
        Some(receipt.to_string().as_bytes()),
    );
    assert_eq!(code, 0, "out={out} err={err}");
    assert!(err.is_empty());

    // 3. Assert ConfirmedLaw & FalsifiedHypothesis.
    let claim_ok = json!({
        "id": "claim-w15-law",
        "subject": "exp-w15-test",
        "predicate": "confirms",
        "text": "Direct 256-dim codomain fits in Zen 3 L3",
        "author": "lab-pi-w15",
        "kind": "ConfirmedLaw",
        "evidence": ["ev-w15-r1"]
    });
    let (code, out, err) = run_realms(
        &[
            "claim",
            "assert",
            "--input",
            "-",
            "--vault-dir",
            vault_str,
            "--format",
            "json",
        ],
        Some(claim_ok.to_string().as_bytes()),
    );
    assert_eq!(code, 0, "out={out} err={err}");
    assert!(err.is_empty());

    let claim_falsified = json!({
        "id": "claim-w14-wall",
        "subject": "exp-w15-test",
        "predicate": "falsifies",
        "text": "2048->2048 hidden residual map hits orthogonality wall",
        "author": "lab-pi-w15",
        "evidence": ["ev-w15-r1"]
    });
    let (code, out, err) = run_realms(
        &[
            "claim",
            "falsify",
            "--input",
            "-",
            "--vault-dir",
            vault_str,
            "--format",
            "json",
        ],
        Some(claim_falsified.to_string().as_bytes()),
    );
    assert_eq!(code, 0, "out={out} err={err}");
    assert!(err.is_empty());

    // 4. Search and trace claims.
    let (code, out, _) = run_realms(
        &[
            "claim",
            "search",
            "--query",
            "codomain",
            "--vault-dir",
            vault_str,
            "--format",
            "json",
        ],
        None,
    );
    assert_eq!(code, 0);
    assert!(out.contains("claim-w15-law"));
    let (code, out, _) = run_realms(
        &[
            "claim",
            "trace",
            "--id",
            "claim-w15-law",
            "--vault-dir",
            vault_str,
            "--format",
            "json",
        ],
        None,
    );
    assert_eq!(code, 0);
    assert!(out.contains("ev-w15-r1"));

    // 5. Compose monograph and publish edition (omitting expected_head, no JSON null).
    let (code, out, err) = run_realms(
        &[
            "monograph",
            "compose",
            "--input",
            "-",
            "--vault-dir",
            vault_str,
            "--format",
            "json",
        ],
        Some(
            json!({"id": "mono-w15", "title": "Wave 15 Monograph"})
                .to_string()
                .as_bytes(),
        ),
    );
    assert_eq!(code, 0, "out={out} err={err}");
    assert!(err.is_empty());

    let ed = json!({
        "monograph_id": "mono-w15",
        "id": "ed-1",
        "narrative": "Wave 15 empirical findings",
        "assertions": ["claim-w15-law", "claim-w14-wall"]
    });
    let (code, out, err) = run_realms(
        &[
            "monograph",
            "publish-edition",
            "--input",
            "-",
            "--vault-dir",
            vault_str,
            "--format",
            "json",
        ],
        Some(ed.to_string().as_bytes()),
    );
    assert_eq!(code, 0, "out={out} err={err}");
    assert!(err.is_empty());

    // 6. Promote --mode commitment-only --dry-run, then --confirm.
    let (code, out, err) = run_realms(
        &[
            "promote",
            "--monograph",
            "mono-w15",
            "--edition",
            "ed-1",
            "--mode",
            "commitment-only",
            "--dry-run",
            "--vault-dir",
            vault_str,
            "--format",
            "json",
        ],
        None,
    );
    assert_eq!(code, 0, "out={out} err={err}");
    assert!(err.is_empty());
    let dry: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["commitment_sha256"].as_str().unwrap().len(), 64);

    let (code, out, err) = run_realms(
        &[
            "promote",
            "--monograph",
            "mono-w15",
            "--edition",
            "ed-1",
            "--mode",
            "commitment-only",
            "--confirm",
            "--vault-dir",
            vault_str,
            "--format",
            "json",
        ],
        None,
    );
    assert_eq!(code, 0, "out={out} err={err}");
    assert!(err.is_empty());

    // Verify public.sqlite3 has the promoted commitment with ZERO leaked private paths.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let ev_content = rt.block_on(async {
        use realms_app::Service;
        let pub_db = realms_service::Database::open_readonly(vault.join("public.sqlite3")).unwrap();
        pub_db.evidence("ev-w15-r1".into()).await.unwrap().content
    });
    assert!(
        !ev_content.contains("/home/kmosoti"),
        "local path leaked: {ev_content}"
    );
    assert!(
        ev_content.contains("commitment_sha256"),
        "missing commitment: {ev_content}"
    );

    // 7. Vault export deterministic JSONL + SHA-256 manifest.
    let export_dir = dir.path().join("export");
    let (code, out, err) = run_realms(
        &[
            "vault",
            "export",
            "--out",
            export_dir.to_str().unwrap(),
            "--vault-dir",
            vault_str,
            "--format",
            "json",
        ],
        None,
    );
    assert_eq!(code, 0, "out={out} err={err}");
    assert!(err.is_empty());
    assert!(export_dir.join("vault.jsonl").is_file());
    assert!(export_dir.join("manifest.json").is_file());
}
