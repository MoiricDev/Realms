#![forbid(unsafe_code)]
//! Composable `realms` CLI dispatcher (`capabilities`, `monograph`, `promote`, `vault`).

use crate::cli::{
    epistemic::{dispatch_claim, dispatch_experiment},
    promote::promote_edition,
    strict_json::{
        CliError, parse_strict_json, read_bounded_input, reject_unknown_keys, validate_path_arg,
    },
    vault::export_vault,
};
use realms_app::Service;
use realms_core::{Entity, MonographInput, PromoteMode, Publish, Visibility};
use realms_sqlite::CustodyStore;
use serde_json::{Value as JsonValue, json};
use std::{
    collections::BTreeMap,
    env,
    path::{Path, PathBuf},
};

fn default_vault_dir() -> PathBuf {
    if let Ok(home) = env::var("HOME") {
        PathBuf::from(home).join(".local/share/moiric/realms")
    } else {
        PathBuf::from(".realms-vault")
    }
}

pub fn parse_flags(
    args: &[String],
    allowed_kv: &[&str],
    allowed_switches: &[&str],
) -> Result<(BTreeMap<String, String>, Vec<String>), CliError> {
    let mut flags = BTreeMap::new();
    let mut switches = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if let Some((k, v)) = arg.split_once('=')
            && k.starts_with("--")
        {
            if !allowed_kv.contains(&k) {
                return Err(CliError::invalid(
                    "unknown_flag",
                    format!("unknown flag '{k}'"),
                ));
            }
            validate_path_arg(k, v)?;
            if flags.insert(k.to_string(), v.to_string()).is_some() {
                return Err(CliError::invalid(
                    "duplicate_flag",
                    format!("duplicate flag '{k}'"),
                ));
            }
            i += 1;
            continue;
        }
        if allowed_switches.contains(&arg.as_str()) {
            if switches.iter().any(|s| s == arg) {
                return Err(CliError::invalid(
                    "duplicate_flag",
                    format!("duplicate flag '{arg}'"),
                ));
            }
            switches.push(arg.clone());
            i += 1;
            continue;
        }
        if arg.starts_with("--") {
            if !allowed_kv.contains(&arg.as_str()) {
                return Err(CliError::invalid(
                    "unknown_flag",
                    format!("unknown flag '{arg}'"),
                ));
            }
            let val = args.get(i + 1).ok_or_else(|| {
                CliError::invalid("missing_value", format!("missing value for {arg}"))
            })?;
            if matches!(
                arg.as_str(),
                "--input" | "--out" | "--output" | "--vault-dir" | "--file"
            ) {
                validate_path_arg(arg, val)?;
            }
            if flags.insert(arg.clone(), val.clone()).is_some() {
                return Err(CliError::invalid(
                    "duplicate_flag",
                    format!("duplicate flag '{arg}'"),
                ));
            }
            i += 2;
        } else {
            return Err(CliError::invalid(
                "unexpected_argument",
                format!("unexpected argument '{arg}'"),
            ));
        }
    }
    if let Some(fmt) = flags.get("--format")
        && !matches!(fmt.as_str(), "json" | "ndjson" | "text")
    {
        return Err(CliError::invalid(
            "invalid_format",
            format!("invalid --format '{fmt}'; expected json, ndjson, or text"),
        ));
    }
    Ok((flags, switches))
}

pub fn req_str<'a>(obj: &'a JsonValue, key: &str) -> Result<&'a str, CliError> {
    obj.get(key)
        .and_then(JsonValue::as_str)
        .ok_or_else(|| CliError::invalid("missing_field", format!("missing string field '{key}'")))
}

pub fn parse_vis_field(obj: &JsonValue) -> Result<Visibility, CliError> {
    match obj.get("visibility") {
        None => Ok(Visibility::Private),
        Some(v) => v
            .as_str()
            .ok_or_else(|| CliError::invalid("invalid_field", "visibility must be a string"))
            .and_then(|s| Visibility::parse(s).map_err(|e| CliError::invalid("invalid_field", e))),
    }
}

pub fn open_vault(flags: &BTreeMap<String, String>) -> Result<CustodyStore, CliError> {
    let dir = flags
        .get("--vault-dir")
        .map(PathBuf::from)
        .unwrap_or_else(default_vault_dir);
    CustodyStore::open_sovereign(&dir).map_err(|e| CliError::io("vault_open_error", e.to_string()))
}

pub fn read_json_input(flags: &BTreeMap<String, String>) -> Result<JsonValue, CliError> {
    let spec = flags.get("--input").map(String::as_str).unwrap_or("-");
    let bytes = read_bounded_input(spec)?;
    parse_strict_json(&bytes)
}

pub async fn ensure_entity(
    store: &CustodyStore,
    id: &str,
    label: &str,
    vis: Visibility,
) -> Result<(), CliError> {
    match store
        .create_entity(Entity {
            id: id.into(),
            label: label.into(),
            visibility: vis,
        })
        .await
    {
        Ok(_) | Err(realms_app::Error::Conflict(_)) => Ok(()),
        Err(e) => Err(CliError::invalid("store_error", e.to_string())),
    }
}

fn capabilities_json() -> JsonValue {
    json!({
        "ok": true,
        "schema_version": 1,
        "service": "MoiricDev/Realms",
        "ontology": "The Moiric Loom",
        "backup_vault_engine": "MoiricDev/Hephaestus (LTX1 SQLite WAL replication + FastCDC+BLAKE3 CAS)",
        "private_canon_repo": "MoiricDev/moiric-canon-vault",
        "capabilities": [
            {"id": "visibility-lattice", "owner": "realms-core::visibility", "cli": "realms capabilities --format json"},
            {"id": "dual-db-airgap", "owner": "realms-sqlite::custody", "cli": "realms-service --exposure <sovereign|public-internet>"},
            {"id": "experiment-ledger", "owner": "realms-service::cli::experiment", "cli": "realms experiment {preregister,record-receipt,confront}"},
            {"id": "epistemic-claims", "owner": "realms-service::cli::claim", "cli": "realms claim {assert,falsify,search,trace}"},
            {"id": "monograph-editions", "owner": "realms-service::cli::monograph", "cli": "realms monograph {compose,publish-edition}"},
            {"id": "promotion-scrubber", "owner": "realms-service::cli::promote", "cli": "realms promote --monograph <id> --edition <ed> [--mode full|commitment-only] [--dry-run|--confirm]"},
            {"id": "vault-snapshot-export", "owner": "realms-service::cli::vault", "cli": "realms vault export --out <dir>"}
        ]
    })
}

pub async fn dispatch(args: &[String]) -> Result<JsonValue, CliError> {
    let first = args.first().map(String::as_str).unwrap_or("");
    match first {
        "capabilities" => {
            let _ = parse_flags(&args[1..], &["--format"], &[])?;
            Ok(capabilities_json())
        }
        "experiment" => dispatch_experiment(&args[1..]).await,
        "claim" => dispatch_claim(&args[1..]).await,
        "monograph" => dispatch_monograph(&args[1..]).await,
        "promote" => dispatch_promote(&args[1..]).await,
        "vault" => dispatch_vault(&args[1..]).await,
        other => Err(CliError::invalid(
            "unknown_command",
            format!(
                "unknown subcommand '{other}'; expected capabilities|experiment|claim|monograph|promote|vault"
            ),
        )),
    }
}

async fn dispatch_monograph(args: &[String]) -> Result<JsonValue, CliError> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    let (flags, _) = parse_flags(&args[1..], &["--input", "--vault-dir", "--format"], &[])?;
    let store = open_vault(&flags)?;
    let body = read_json_input(&flags)?;
    let vis = parse_vis_field(&body)?;

    match sub {
        "compose" => {
            reject_unknown_keys(&body, &["id", "title", "visibility"])?;
            let id = req_str(&body, "id")?;
            let title = req_str(&body, "title")?;
            let m = store
                .create_monograph(MonographInput {
                    id: id.into(),
                    title: title.into(),
                    visibility: vis,
                })
                .await
                .map_err(|e| CliError::invalid("store_error", e.to_string()))?;
            Ok(json!({ "ok": true, "monograph": m }))
        }
        "publish-edition" => {
            reject_unknown_keys(
                &body,
                &[
                    "monograph_id",
                    "id",
                    "expected_head",
                    "narrative",
                    "assertions",
                    "visibility",
                ],
            )?;
            let monograph_id = req_str(&body, "monograph_id")?;
            let id = req_str(&body, "id")?;
            let narrative = req_str(&body, "narrative")?;
            let expected_head = match body.get("expected_head") {
                None => None,
                Some(v) => Some(
                    v.as_str()
                        .ok_or_else(|| {
                            CliError::invalid("invalid_field", "expected_head must be a string")
                        })?
                        .to_string(),
                ),
            };
            let assertions: Vec<String> = body
                .get("assertions")
                .and_then(JsonValue::as_array)
                .ok_or_else(|| CliError::invalid("missing_field", "missing assertions array"))?
                .iter()
                .map(|v| {
                    v.as_str().map(Into::into).ok_or_else(|| {
                        CliError::invalid("invalid_field", "assertion IDs must be strings")
                    })
                })
                .collect::<Result<_, _>>()?;
            let pub_res = store
                .publish(
                    monograph_id.into(),
                    Publish {
                        id: id.into(),
                        expected_head,
                        narrative: narrative.into(),
                        assertions,
                        visibility: vis,
                    },
                )
                .await
                .map_err(|e| CliError::invalid("store_error", e.to_string()))?;
            Ok(json!({ "ok": true, "created": pub_res.created, "edition": pub_res.edition }))
        }
        other => Err(CliError::invalid(
            "unknown_subcommand",
            format!("unknown monograph subcommand '{other}'"),
        )),
    }
}

async fn dispatch_promote(args: &[String]) -> Result<JsonValue, CliError> {
    let (flags, switches) = parse_flags(
        args,
        &[
            "--monograph",
            "--edition",
            "--mode",
            "--vault-dir",
            "--format",
        ],
        &["--dry-run", "--confirm"],
    )?;
    let monograph = flags
        .get("--monograph")
        .ok_or_else(|| CliError::invalid("missing_flag", "promote requires --monograph"))?;
    let edition = flags
        .get("--edition")
        .ok_or_else(|| CliError::invalid("missing_flag", "promote requires --edition"))?;
    let mode = match flags.get("--mode") {
        Some(m) => PromoteMode::parse(m).map_err(|e| CliError::invalid("invalid_flag", e))?,
        None => PromoteMode::Full,
    };
    let dry_run = switches.iter().any(|s| s == "--dry-run");
    let confirm = switches.iter().any(|s| s == "--confirm");
    if dry_run == confirm {
        return Err(CliError::invalid(
            "invalid_flag",
            "promote requires exactly one of --dry-run or --confirm",
        ));
    }
    let store = open_vault(&flags)?;
    promote_edition(&store, monograph, edition, mode, dry_run).await
}

async fn dispatch_vault(args: &[String]) -> Result<JsonValue, CliError> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    let (flags, _) = parse_flags(&args[1..], &["--out", "--vault-dir", "--format"], &[])?;
    if sub != "export" {
        return Err(CliError::invalid(
            "unknown_subcommand",
            format!("unknown vault subcommand '{sub}'; expected export"),
        ));
    }
    let out = flags
        .get("--out")
        .ok_or_else(|| CliError::invalid("missing_flag", "vault export requires --out"))?;
    let store = open_vault(&flags)?;
    export_vault(&store, Path::new(out)).await
}
