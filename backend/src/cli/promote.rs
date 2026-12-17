#![forbid(unsafe_code)]
//! `realms promote` transitive-closure verifier and secret/local-path/private-repo scrubber.

use crate::cli::strict_json::CliError;
use realms_app::Service;
use realms_core::{
    Assertion, Entity, EvidenceInput, MonographInput, PromoteMode, Publish, Value, Visibility,
};
use realms_sqlite::CustodyStore;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const SECRET_PATTERNS: &[&str] = &[
    "sk-",
    "ghp_",
    "gho_",
    "AIza",
    "Bearer ",
    "-----BEGIN ",
    "AKIA",
    "xoxb-",
];

const SCRUB_PATH_PREFIXES: &[&str] = &[
    "file:///home/",
    "file:///Users/",
    "/home/",
    "/Users/",
    "/data/tmp/",
];

const PRIVATE_REPO_MARKERS: &[&str] = &["MoiricDev/moiric-canon-vault", "moiric-canon-vault"];

pub fn contains_raw_secret(text: &str) -> Option<&'static str> {
    SECRET_PATTERNS
        .iter()
        .copied()
        .find(|pat| text.contains(pat))
}

fn scrub_text(input: &str) -> Result<(String, usize), CliError> {
    if let Some(pat) = contains_raw_secret(input) {
        return Err(CliError::invalid(
            "secret_detected",
            format!("refusing promotion: raw secret pattern '{pat}' detected"),
        ));
    }
    let mut out = input.to_string();
    let mut count = 0usize;
    for marker in PRIVATE_REPO_MARKERS {
        if out.contains(marker) {
            out = out.replace(marker, "[REDACTED_PRIVATE_REPO]");
            count += 1;
        }
    }
    for prefix in SCRUB_PATH_PREFIXES {
        while let Some(idx) = out.find(prefix) {
            let end = out[idx..]
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']' | ',' | ';')
                })
                .map_or(out.len(), |off| idx + off);
            out.replace_range(idx..end, "[REDACTED_LOCAL_PATH]");
            count += 1;
        }
    }
    Ok((out, count))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(64);
    for b in Sha256::digest(bytes) {
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub async fn promote_edition(
    store: &CustodyStore,
    monograph_id: &str,
    edition_id: &str,
    mode: PromoteMode,
    dry_run: bool,
) -> Result<serde_json::Value, CliError> {
    let private = store.private_db().ok_or_else(|| {
        CliError::invalid("not_sovereign", "promotion requires sovereign custody")
    })?;
    let public = store.public_db();

    let mono = private
        .monograph(monograph_id.to_string())
        .await
        .map_err(|e| CliError::invalid("missing_monograph", e.to_string()))?;
    let ed = private
        .edition(monograph_id.to_string(), edition_id.to_string())
        .await
        .map_err(|e| CliError::invalid("missing_edition", e.to_string()))?;

    let mut assertions = Vec::with_capacity(ed.assertions.len());
    let mut entity_ids = BTreeSet::new();
    let mut evidence_ids = BTreeSet::new();

    for aid in &ed.assertions {
        let a = match private.assertion(aid.clone()).await {
            Ok(v) => v,
            Err(realms_app::Error::Missing(_)) => public
                .assertion(aid.clone())
                .await
                .map_err(|e| CliError::invalid("missing_assertion", e.to_string()))?,
            Err(e) => return Err(CliError::invalid("missing_assertion", e.to_string())),
        };
        entity_ids.insert(a.subject.clone());
        if let Value::Entity(obj) = &a.value {
            entity_ids.insert(obj.clone());
        }
        for eid in &a.evidence {
            evidence_ids.insert(eid.clone());
        }
        assertions.push(a);
    }

    let mut entities = BTreeMap::new();
    for eid in &entity_ids {
        let ent = match private.entity(eid.clone()).await {
            Ok(v) => v,
            Err(realms_app::Error::Missing(_)) => public
                .entity(eid.clone())
                .await
                .map_err(|e| CliError::invalid("missing_entity", e.to_string()))?,
            Err(e) => return Err(CliError::invalid("missing_entity", e.to_string())),
        };
        entities.insert(eid.clone(), ent);
    }

    let mut evidences = BTreeMap::new();
    for evid in &evidence_ids {
        let ev = match private.evidence(evid.clone()).await {
            Ok(v) => v,
            Err(realms_app::Error::Missing(_)) => public
                .evidence(evid.clone())
                .await
                .map_err(|e| CliError::invalid("missing_evidence", e.to_string()))?,
            Err(e) => return Err(CliError::invalid("missing_evidence", e.to_string())),
        };
        evidences.insert(evid.clone(), ev);
    }

    // Compute deterministic SHA-256 commitment over the private closure.
    let mut hasher = Sha256::new();
    hasher.update(mono.id.as_bytes());
    hasher.update(b"\n");
    hasher.update(ed.id.as_bytes());
    hasher.update(b"\n");
    hasher.update(ed.narrative.as_bytes());
    hasher.update(b"\n");
    for a in &assertions {
        hasher.update(a.id.as_bytes());
        hasher.update(b"\n");
    }
    for ev in evidences.values() {
        hasher.update(ev.id.as_bytes());
        hasher.update(b":");
        hasher.update(ev.sha256.as_bytes());
        hasher.update(b"\n");
    }
    let commitment_sha256 = sha256_hex(&hasher.finalize());

    let mut scrubbed_findings = 0usize;
    let (clean_title, c) = scrub_text(&mono.title)?;
    scrubbed_findings += c;
    let (clean_narrative, c) = scrub_text(&ed.narrative)?;
    scrubbed_findings += c;

    let mut clean_entities = Vec::with_capacity(entities.len());
    for ent in entities.values() {
        let (label, c) = scrub_text(&ent.label)?;
        scrubbed_findings += c;
        clean_entities.push(Entity {
            id: ent.id.clone(),
            label,
            visibility: Visibility::Public,
        });
    }

    let mut clean_evidences = Vec::with_capacity(evidences.len());
    for ev in evidences.values() {
        if let Some(pat) = contains_raw_secret(&ev.content) {
            return Err(CliError::invalid(
                "secret_detected",
                format!("raw secret '{pat}' in evidence '{}'", ev.id),
            ));
        }
        let (source_uri, content) = match mode {
            PromoteMode::Full => {
                let uri = match &ev.source_uri {
                    Some(u) => {
                        let (su, c) = scrub_text(u)?;
                        scrubbed_findings += c;
                        Some(su)
                    }
                    None => None,
                };
                let (sc, c) = scrub_text(&ev.content)?;
                scrubbed_findings += c;
                (uri, sc)
            }
            PromoteMode::CommitmentOnly => {
                scrubbed_findings += 1;
                (
                    None,
                    json!({
                        "mode": "commitment-only",
                        "source_id": ev.source_id,
                        "commitment_sha256": ev.sha256,
                        "edition_commitment_sha256": commitment_sha256,
                    })
                    .to_string(),
                )
            }
        };
        clean_evidences.push(EvidenceInput {
            id: ev.id.clone(),
            source_id: ev.source_id.clone(),
            source_uri,
            content,
            visibility: Visibility::Public,
        });
    }

    let mut clean_assertions = Vec::with_capacity(assertions.len());
    for a in &assertions {
        let (pred, c) = scrub_text(&a.predicate)?;
        scrubbed_findings += c;
        let (author, c) = scrub_text(&a.author)?;
        scrubbed_findings += c;
        let value = match &a.value {
            Value::Entity(id) => Value::Entity(id.clone()),
            Value::Text(t) => {
                let (st, c) = scrub_text(t)?;
                scrubbed_findings += c;
                Value::Text(st)
            }
        };
        clean_assertions.push(Assertion {
            id: a.id.clone(),
            subject: a.subject.clone(),
            predicate: pred,
            value,
            author,
            evidence: a.evidence.clone(),
            visibility: Visibility::Public,
            epistemic_kind: a.epistemic_kind,
        });
    }

    if !dry_run {
        for ent in clean_entities {
            match public.create_entity(ent).await {
                Ok(_) | Err(realms_app::Error::Conflict(_)) => {}
                Err(e) => return Err(CliError::invalid("promote_failed", e.to_string())),
            }
        }
        for ev in clean_evidences {
            match public.create_evidence(ev).await {
                Ok(_) | Err(realms_app::Error::Conflict(_)) => {}
                Err(e) => return Err(CliError::invalid("promote_failed", e.to_string())),
            }
        }
        for a in clean_assertions {
            match public.create_assertion(a).await {
                Ok(_) | Err(realms_app::Error::Conflict(_)) => {}
                Err(e) => return Err(CliError::invalid("promote_failed", e.to_string())),
            }
        }
        match public
            .create_monograph(MonographInput {
                id: mono.id.clone(),
                title: clean_title,
                visibility: Visibility::Public,
            })
            .await
        {
            Ok(_) | Err(realms_app::Error::Conflict(_)) => {}
            Err(e) => return Err(CliError::invalid("promote_failed", e.to_string())),
        }
        let pub_head = public
            .monograph(mono.id.clone())
            .await
            .map_err(|e| CliError::invalid("promote_failed", e.to_string()))?
            .head;
        public
            .publish(
                mono.id.clone(),
                Publish {
                    id: ed.id.clone(),
                    expected_head: pub_head,
                    narrative: clean_narrative,
                    assertions: ed.assertions.clone(),
                    visibility: Visibility::Public,
                },
            )
            .await
            .map_err(|e| CliError::invalid("promote_failed", e.to_string()))?;
        public
            .record_promotion_receipt(
                mono.id.clone(),
                ed.id.clone(),
                mode.as_str().to_string(),
                commitment_sha256.clone(),
                scrubbed_findings,
            )
            .await
            .map_err(|e| CliError::invalid("promote_failed", e.to_string()))?;
    }

    Ok(json!({
        "ok": true,
        "dry_run": dry_run,
        "monograph_id": monograph_id,
        "edition_id": edition_id,
        "mode": mode.as_str(),
        "commitment_sha256": commitment_sha256,
        "entities": entity_ids.len(),
        "evidence": evidence_ids.len(),
        "assertions": assertions.len(),
        "scrubbed_findings": scrubbed_findings,
    }))
}
