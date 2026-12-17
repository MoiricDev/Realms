#![forbid(unsafe_code)]
//! `realms experiment` and `realms claim` subcommands.

use crate::cli::{
    commands::{ensure_entity, open_vault, parse_flags, parse_vis_field, read_json_input, req_str},
    strict_json::{CliError, reject_unknown_keys},
};
use realms_app::Service;
use realms_core::{Assertion, EpistemicKind, EvidenceInput, Value};
use serde_json::{Value as JsonValue, json};

fn parse_evidence_ids(body: &JsonValue) -> Result<Vec<String>, CliError> {
    body.get("evidence")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| CliError::invalid("missing_field", "missing evidence array"))?
        .iter()
        .map(|v| {
            v.as_str()
                .map(Into::into)
                .ok_or_else(|| CliError::invalid("invalid_field", "evidence IDs must be strings"))
        })
        .collect()
}

pub async fn dispatch_experiment(args: &[String]) -> Result<JsonValue, CliError> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    let (flags, _) = parse_flags(&args[1..], &["--input", "--vault-dir", "--format"], &[])?;
    let store = open_vault(&flags)?;
    let body = read_json_input(&flags)?;
    let vis = parse_vis_field(&body)?;

    match sub {
        "preregister" => {
            reject_unknown_keys(
                &body,
                &[
                    "experiment_id",
                    "title",
                    "hypothesis",
                    "prediction",
                    "author",
                    "source_uri",
                    "nonce_u64",
                    "visibility",
                ],
            )?;
            let exp_id = req_str(&body, "experiment_id")?;
            let title = req_str(&body, "title")?;
            let hypothesis = req_str(&body, "hypothesis")?;
            let prediction = req_str(&body, "prediction")?;
            let author = req_str(&body, "author")?;
            let nonce_u64 = match body.get("nonce_u64") {
                None => None,
                Some(v) => Some(v.as_u64().ok_or_else(|| {
                    CliError::invalid(
                        "invalid_field",
                        "nonce_u64 must be an unsigned 64-bit integer",
                    )
                })?),
            };
            ensure_entity(&store, exp_id, title, vis).await?;
            let ev_id = format!("prereg-{exp_id}");
            let ev = store
                .create_evidence(EvidenceInput {
                    id: ev_id.clone(),
                    source_id: format!("prereg-{hypothesis}"),
                    source_uri: body
                        .get("source_uri")
                        .and_then(JsonValue::as_str)
                        .map(Into::into),
                    content: body.to_string(),
                    visibility: vis,
                })
                .await
                .map_err(|e| CliError::invalid("store_error", e.to_string()))?;
            let claim = store
                .create_assertion(Assertion {
                    id: format!("claim-prereg-{exp_id}"),
                    subject: exp_id.into(),
                    predicate: format!("preregisters-{hypothesis}"),
                    value: Value::Text(prediction.into()),
                    author: author.into(),
                    evidence: vec![ev_id],
                    visibility: vis,
                    epistemic_kind: None,
                })
                .await
                .map_err(|e| CliError::invalid("store_error", e.to_string()))?;
            Ok(json!({
                "ok": true,
                "experiment_id": exp_id,
                "evidence_sha256": ev.sha256,
                "assertion_id": claim.id,
                "visibility": vis.as_str(),
                "nonce_u64": nonce_u64,
            }))
        }
        "record-receipt" => {
            reject_unknown_keys(
                &body,
                &[
                    "evidence_id",
                    "source_id",
                    "source_uri",
                    "content",
                    "visibility",
                ],
            )?;
            let ev_id = req_str(&body, "evidence_id")?;
            let source_id = req_str(&body, "source_id")?;
            let content = req_str(&body, "content")?;
            let source_uri = body
                .get("source_uri")
                .and_then(JsonValue::as_str)
                .map(Into::into);
            let ev = store
                .create_evidence(EvidenceInput {
                    id: ev_id.into(),
                    source_id: source_id.into(),
                    source_uri,
                    content: content.into(),
                    visibility: vis,
                })
                .await
                .map_err(|e| CliError::invalid("store_error", e.to_string()))?;
            Ok(json!({ "ok": true, "evidence": ev }))
        }
        "confront" => {
            reject_unknown_keys(
                &body,
                &[
                    "experiment_id",
                    "assertion_id",
                    "verdict",
                    "summary",
                    "author",
                    "evidence",
                    "visibility",
                ],
            )?;
            let exp_id = req_str(&body, "experiment_id")?;
            let claim_id = req_str(&body, "assertion_id")?;
            let verdict = req_str(&body, "verdict")?;
            let summary = req_str(&body, "summary")?;
            let author = req_str(&body, "author")?;
            let ev_ids = parse_evidence_ids(&body)?;
            let kind = match verdict {
                "CONFIRMED" => EpistemicKind::ConfirmedLaw,
                "FALSIFIED" => EpistemicKind::FalsifiedHypothesis,
                "HARDWARE_CONSTRAINT" => EpistemicKind::HardwareConstraint,
                _ => EpistemicKind::ExternalSynthesis,
            };
            ensure_entity(&store, exp_id, exp_id, vis).await?;
            let claim = store
                .create_assertion(Assertion {
                    id: claim_id.into(),
                    subject: exp_id.into(),
                    predicate: format!("confrontation-{}", verdict.to_lowercase()),
                    value: Value::Text(summary.into()),
                    author: author.into(),
                    evidence: ev_ids,
                    visibility: vis,
                    epistemic_kind: Some(kind),
                })
                .await
                .map_err(|e| CliError::invalid("store_error", e.to_string()))?;
            Ok(json!({ "ok": true, "assertion": claim }))
        }
        other => Err(CliError::invalid(
            "unknown_subcommand",
            format!("unknown experiment subcommand '{other}'"),
        )),
    }
}

pub async fn dispatch_claim(args: &[String]) -> Result<JsonValue, CliError> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    let allowed: &[&str] = match sub {
        "assert" | "falsify" => &["--input", "--vault-dir", "--format"],
        "search" => &[
            "--query",
            "--kind",
            "--visibility",
            "--vault-dir",
            "--format",
        ],
        "trace" => &["--id", "--vault-dir", "--format"],
        _ => &["--vault-dir", "--format"],
    };
    let (flags, _) = parse_flags(&args[1..], allowed, &[])?;
    let store = open_vault(&flags)?;

    match sub {
        "assert" | "falsify" => {
            let body = read_json_input(&flags)?;
            reject_unknown_keys(
                &body,
                &[
                    "id",
                    "subject",
                    "predicate",
                    "text",
                    "object",
                    "author",
                    "kind",
                    "evidence",
                    "visibility",
                ],
            )?;
            let vis = parse_vis_field(&body)?;
            let id = req_str(&body, "id")?;
            let subject = req_str(&body, "subject")?;
            let predicate = req_str(&body, "predicate")?;
            let author = req_str(&body, "author")?;
            let kind = if sub == "falsify" {
                Some(EpistemicKind::FalsifiedHypothesis)
            } else if let Some(k) = body.get("kind").and_then(JsonValue::as_str) {
                Some(EpistemicKind::parse(k).map_err(|e| CliError::invalid("invalid_field", e))?)
            } else {
                None
            };
            let value = if let Some(t) = body.get("text").and_then(JsonValue::as_str) {
                Value::Text(t.into())
            } else if let Some(o) = body.get("object").and_then(JsonValue::as_str) {
                ensure_entity(&store, o, o, vis).await?;
                Value::Entity(o.into())
            } else {
                return Err(CliError::invalid(
                    "missing_field",
                    "require 'text' or 'object'",
                ));
            };
            let ev_ids = parse_evidence_ids(&body)?;
            ensure_entity(&store, subject, subject, vis).await?;
            let claim = store
                .create_assertion(Assertion {
                    id: id.into(),
                    subject: subject.into(),
                    predicate: predicate.into(),
                    value,
                    author: author.into(),
                    evidence: ev_ids,
                    visibility: vis,
                    epistemic_kind: kind,
                })
                .await
                .map_err(|e| CliError::invalid("store_error", e.to_string()))?;
            Ok(json!({ "ok": true, "assertion": claim }))
        }
        "search" => {
            let query = flags.get("--query").cloned().unwrap_or_default();
            let kind = flags
                .get("--kind")
                .map(|k| EpistemicKind::parse(k).map_err(|e| CliError::invalid("invalid_field", e)))
                .transpose()?;
            let mut results = Vec::new();
            if let Some(priv_db) = store.private_db() {
                results.extend(
                    priv_db
                        .search_assertions(query.clone(), kind)
                        .await
                        .map_err(|e| CliError::invalid("store_error", e.to_string()))?,
                );
            }
            for item in store
                .public_db()
                .search_assertions(query, kind)
                .await
                .map_err(|e| CliError::invalid("store_error", e.to_string()))?
            {
                if !results.iter().any(|x| x.id == item.id) {
                    results.push(item);
                }
            }
            Ok(json!({ "ok": true, "count": results.len(), "assertions": results }))
        }
        "trace" => {
            let id = flags
                .get("--id")
                .ok_or_else(|| CliError::invalid("missing_flag", "claim trace requires --id"))?;
            let claim = store
                .assertion(id.clone())
                .await
                .map_err(|e| CliError::invalid("not_found", e.to_string()))?;
            let mut evs = Vec::with_capacity(claim.evidence.len());
            for eid in &claim.evidence {
                let ev = store
                    .evidence(eid.clone())
                    .await
                    .map_err(|e| CliError::invalid("not_found", e.to_string()))?;
                evs.push(ev);
            }
            Ok(json!({ "ok": true, "assertion": claim, "evidence": evs }))
        }
        other => Err(CliError::invalid(
            "unknown_subcommand",
            format!("unknown claim subcommand '{other}'"),
        )),
    }
}
