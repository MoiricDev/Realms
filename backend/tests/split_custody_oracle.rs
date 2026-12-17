#![forbid(unsafe_code)]
//! Room-1 black-box verification oracles for Realms physical dual-database air-gap
//! (`--exposure sovereign` vs `--exposure public-internet`).

use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use leptos_config::LeptosOptions;
use realms_app::{MonographInput, Publish, Service, Visibility};
use realms_service::{CustodyStore, Database, public_internet_router, sovereign_router};
use serde_json::{Value as JsonValue, json};
use std::sync::Arc;
use tempfile::TempDir;
use tower::ServiceExt;

fn test_options() -> LeptosOptions {
    LeptosOptions::builder()
        .output_name("realms")
        .site_root("target/site")
        .build()
}

fn count_open_fds_matching(needle: &str) -> usize {
    #[cfg(target_os = "linux")]
    {
        let mut count = 0usize;
        if let Ok(entries) = std::fs::read_dir("/proc/self/fd") {
            for entry in entries.flatten() {
                if let Ok(target) = std::fs::read_link(entry.path())
                    && target.to_string_lossy().contains(needle)
                {
                    count += 1;
                }
            }
        }
        count
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = needle;
        0
    }
}

async fn send(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: Option<JsonValue>,
    bearer: Option<&str>,
) -> (StatusCode, String) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(tok) = bearer {
        req = req.header("authorization", format!("Bearer {tok}"));
    }
    let payload = if let Some(val) = body {
        req = req.header("content-type", "application/json");
        Body::from(val.to_string())
    } else {
        Body::empty()
    };
    let resp = app
        .clone()
        .oneshot(req.body(payload).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn public_internet_has_zero_private_fds_is_readonly_and_blocks_mutations() {
    let dir = TempDir::new().unwrap();
    let vault_dir = dir.path().join("vault");
    let unique_priv_path = vault_dir.join("private.sqlite3");
    let unique_priv_marker = unique_priv_path.to_str().unwrap();

    // Seed private.sqlite3 and public.sqlite3 (including a private-tagged legacy row in public.sqlite3),
    // then drop all sovereign handles before opening public-internet.
    {
        let sovereign = CustodyStore::open_sovereign(&vault_dir).unwrap();
        sovereign
            .create_monograph(MonographInput {
                id: "priv-book".into(),
                title: "Secret Wave 14 Weights".into(),
                visibility: Visibility::Private,
            })
            .await
            .unwrap();
        sovereign
            .create_monograph(MonographInput {
                id: "pub-book".into(),
                title: "Public Architecture Monograph".into(),
                visibility: Visibility::Public,
            })
            .await
            .unwrap();
        sovereign
            .publish(
                "pub-book".into(),
                Publish {
                    id: "v1".into(),
                    expected_head: None,
                    narrative: "Public narrative".into(),
                    assertions: vec![],
                    visibility: Visibility::Public,
                },
            )
            .await
            .unwrap();
        // Also insert a private-visibility monograph directly into public.sqlite3 to verify
        // defense-in-depth sub-edition guards block /chapters, /evidence, and /atlas leaks.
        let raw_pub = Database::open(vault_dir.join("public.sqlite3")).unwrap();
        raw_pub
            .create_monograph(MonographInput {
                id: "legacy-priv".into(),
                title: "Legacy Private Row".into(),
                visibility: Visibility::Private,
            })
            .await
            .unwrap();
        raw_pub
            .publish(
                "legacy-priv".into(),
                Publish {
                    id: "e1".into(),
                    expected_head: None,
                    narrative: "Must never leak".into(),
                    assertions: vec![],
                    visibility: Visibility::Private,
                },
            )
            .await
            .unwrap();
    }

    let public_db = vault_dir.join("public.sqlite3");
    let store = CustodyStore::open_public_internet(&public_db).unwrap();
    let app = public_internet_router(store, test_options());

    assert_eq!(count_open_fds_matching(unique_priv_marker), 0);

    let (status, body) = send(&app, Method::GET, "/v1/monographs/pub-book", None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let v: JsonValue = serde_json::from_str(&body).unwrap();
    assert_eq!(v["visibility"], "public");

    // Private monograph and sub-edition endpoints of private-tagged rows MUST return 404.
    for path in [
        "/v1/monographs/priv-book",
        "/v1/monographs/legacy-priv",
        "/v1/monographs/legacy-priv/editions/e1/chapters",
        "/v1/monographs/legacy-priv/editions/e1/chapters/0",
        "/v1/monographs/legacy-priv/editions/e1/evidence",
        "/v1/monographs/legacy-priv/editions/e1/atlas?direction=out",
    ] {
        let (st, _) = send(&app, Method::GET, path, None, None).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "leaked private row on {path}");
    }

    let (status, html) = send(&app, Method::GET, "/library", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("PUBLIC"));
    assert!(!html.contains("Secret Wave 14 Weights"));
    assert!(!html.contains("Legacy Private Row"));

    for (method, path, payload) in [
        (
            Method::POST,
            "/v1/entities",
            Some(json!({"id":"x","label":"x"})),
        ),
        (
            Method::POST,
            "/v1/monographs",
            Some(json!({"id":"m","title":"m"})),
        ),
        (
            Method::PUT,
            "/v1/preferences",
            Some(json!({"theme":"editorial","current_passage":null})),
        ),
        (Method::POST, "/actions/theme", None),
        (Method::GET, "/transfer", None),
        (Method::POST, "/actions/import-legacy", None),
    ] {
        let (st, _) = send(&app, method.clone(), path, payload, None).await;
        assert!(
            matches!(st, StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED),
            "expected 404/405 for {method} {path}, got {st}"
        );
    }

    assert_eq!(count_open_fds_matching(unique_priv_marker), 0);
}

#[tokio::test]
async fn sovereign_exposure_unifies_private_and_public_with_badges_and_bearer_auth() {
    let dir = TempDir::new().unwrap();
    let vault_dir = dir.path().join("sovereign-vault");
    let store = CustodyStore::open_sovereign(&vault_dir).unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&vault_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(vault_dir.join("private.sqlite3"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    store
        .create_monograph(MonographInput {
            id: "m-priv".into(),
            title: "Private Wave 14 Study".into(),
            visibility: Visibility::Private,
        })
        .await
        .unwrap();
    store
        .create_monograph(MonographInput {
            id: "m-pub".into(),
            title: "Public Wave 14 Summary".into(),
            visibility: Visibility::Public,
        })
        .await
        .unwrap();

    let token = Arc::new("sovereign-test-token-42".to_string());
    let app = sovereign_router(store, test_options(), Some(token));

    assert_eq!(
        send(&app, Method::GET, "/v1/library", None, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(&app, Method::GET, "/v1/library", None, Some("wrong"))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );

    let (status, body) = send(
        &app,
        Method::GET,
        "/v1/library",
        None,
        Some("sovereign-test-token-42"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let items = serde_json::from_str::<JsonValue>(&body).unwrap()["items"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(items.len(), 2);
    assert!(
        items
            .iter()
            .any(|i| i["id"] == "m-priv" && i["visibility"] == "private")
    );
    assert!(
        items
            .iter()
            .any(|i| i["id"] == "m-pub" && i["visibility"] == "public")
    );

    let (status, html) = send(
        &app,
        Method::GET,
        "/library",
        None,
        Some("sovereign-test-token-42"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("PRIVATE · VAULT"));
    assert!(html.contains("PUBLIC"));
}
