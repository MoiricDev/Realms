#![forbid(unsafe_code)]
//! Deterministic JSONL + SHA-256 vault snapshot export for `MoiricDev/moiric-canon-vault`
//! and `MoiricDev/Hephaestus` (`"LTX1"` SQLite WAL replication) metadata.

use crate::cli::{promote::contains_raw_secret, strict_json::CliError};
use realms_app::Service;
use realms_core::ListRequest;
use realms_sqlite::CustodyStore;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs, path::Path};

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(64);
    for b in Sha256::digest(bytes) {
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub async fn export_vault(store: &CustodyStore, out_dir: &Path) -> Result<Value, CliError> {
    let private = store.private_db().ok_or_else(|| {
        CliError::invalid("not_sovereign", "vault export requires sovereign custody")
    })?;
    fs::create_dir_all(out_dir).map_err(|e| {
        CliError::io(
            "io_error",
            format!("cannot create {}: {e}", out_dir.display()),
        )
    })?;

    let mut monograph_ids = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let page = private
            .library(Default::default(), ListRequest { after, limit: 100 })
            .await
            .map_err(|e| CliError::invalid("export_error", e.to_string()))?;
        for item in page.items {
            monograph_ids.push(item.id);
        }
        if page.next_after.is_none() {
            break;
        }
        after = page.next_after;
    }
    monograph_ids.sort();

    let mut entity_ids = BTreeSet::new();
    let mut evidence_ids = BTreeSet::new();
    let mut assertion_ids = BTreeSet::new();
    let mut monographs = Vec::new();
    let mut editions = Vec::new();

    for mid in &monograph_ids {
        let m = private
            .monograph(mid.clone())
            .await
            .map_err(|e| CliError::invalid("export_error", e.to_string()))?;
        monographs.push(m);
        let mut ed_after = None;
        loop {
            let page = private
                .editions(
                    mid.clone(),
                    ListRequest {
                        after: ed_after,
                        limit: 100,
                    },
                )
                .await
                .map_err(|e| CliError::invalid("export_error", e.to_string()))?;
            for ed in page.items {
                for aid in &ed.assertions {
                    assertion_ids.insert(aid.clone());
                }
                editions.push(ed);
            }
            if page.next_after.is_none() {
                break;
            }
            ed_after = page.next_after;
        }
    }

    let mut assertions = Vec::new();
    for aid in &assertion_ids {
        let a = private
            .assertion(aid.clone())
            .await
            .map_err(|e| CliError::invalid("export_error", e.to_string()))?;
        entity_ids.insert(a.subject.clone());
        if let realms_core::Value::Entity(ref obj) = a.value {
            entity_ids.insert(obj.clone());
        }
        for evid in &a.evidence {
            evidence_ids.insert(evid.clone());
        }
        assertions.push(a);
    }

    let mut lines: Vec<String> = Vec::new();
    for eid in &entity_ids {
        let ent = private
            .entity(eid.clone())
            .await
            .map_err(|e| CliError::invalid("export_error", e.to_string()))?;
        lines.push(json!({"record":"entity","data":ent}).to_string());
    }
    for evid in &evidence_ids {
        let ev = private
            .evidence(evid.clone())
            .await
            .map_err(|e| CliError::invalid("export_error", e.to_string()))?;
        lines.push(json!({"record":"evidence","data":ev}).to_string());
    }
    for a in &assertions {
        lines.push(json!({"record":"assertion","data":a}).to_string());
    }
    for m in &monographs {
        lines.push(json!({"record":"monograph","data":m}).to_string());
    }
    for ed in &editions {
        lines.push(json!({"record":"edition","data":ed}).to_string());
    }

    let jsonl = if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    };
    if let Some(pat) = contains_raw_secret(&jsonl) {
        return Err(CliError::invalid(
            "secret_detected",
            format!("refusing vault export: raw secret pattern '{pat}' detected"),
        ));
    }

    let jsonl_sha256 = sha256_hex(jsonl.as_bytes());
    let jsonl_path = out_dir.join("vault.jsonl");
    fs::write(&jsonl_path, jsonl.as_bytes())
        .map_err(|e| CliError::io("io_error", format!("write {}: {e}", jsonl_path.display())))?;

    let manifest = json!({
        "schema_version": 1,
        "ontology": "The Moiric Loom",
        "vault_repo": "MoiricDev/moiric-canon-vault",
        "wal_replication_engine": "MoiricDev/Hephaestus",
        "wal_replication_format": "LTX1",
        "cas_format": "GRNB0002 (FastCDC+BLAKE3)",
        "vault_jsonl": "vault.jsonl",
        "vault_jsonl_sha256": jsonl_sha256,
        "counts": {
            "entities": entity_ids.len(),
            "evidence": evidence_ids.len(),
            "assertions": assertions.len(),
            "monographs": monographs.len(),
            "editions": editions.len(),
        },
        "raw_secrets_detected": 0
    });
    let manifest_bytes = serde_json::to_string_pretty(&manifest)
        .map_err(|e| CliError::invalid("serialize_error", e.to_string()))?;
    let manifest_path = out_dir.join("manifest.json");
    fs::write(&manifest_path, format!("{manifest_bytes}\n")).map_err(|e| {
        CliError::io(
            "io_error",
            format!("write {}: {e}", manifest_path.display()),
        )
    })?;

    Ok(json!({
        "ok": true,
        "out_dir": out_dir.display().to_string(),
        "vault_jsonl_sha256": jsonl_sha256,
        "counts": manifest["counts"],
    }))
}
