#![forbid(unsafe_code)]
//! The composition root wires local or split-custody stores into the API, SSR app, and `realms` CLI.
pub mod cli;

use axum::{
    Router,
    http::{StatusCode, header},
    middleware,
    response::Html,
    routing::get,
};
use leptos_config::LeptosOptions;
use std::{path::Path, sync::Arc};
use tower_http::services::ServeDir;

pub use realms_app::Error;
pub use realms_sqlite::{CustodyStore, Database};

pub fn router(db: Database) -> Router {
    router_with_options(
        db,
        LeptosOptions::builder()
            .output_name("realms")
            .site_root("target/site")
            .build(),
    )
}

pub fn router_with_options(db: Database, options: LeptosOptions) -> Router {
    let service: Arc<dyn realms_app::Service> = Arc::new(db);
    compose_sovereign(service, options, None)
}

/// Sovereign exposure router (`--exposure sovereign`): unified `Private U Public` reads/writes,
/// loopback or bearer-authenticated private mesh (`100.64.0.0/10` / `fc00::/7`).
pub fn sovereign_router(
    store: CustodyStore,
    options: LeptosOptions,
    bearer_token: Option<Arc<String>>,
) -> Router {
    let service: Arc<dyn realms_app::Service> = Arc::new(store);
    compose_sovereign(service, options, bearer_token)
}

/// Strictly read-only router for `--exposure public-internet`.
/// Never opens `private.sqlite3`, omits `/studio`, `/transfer`, and all mutation endpoints.
pub fn public_internet_router(store: CustodyStore, options: LeptosOptions) -> Router {
    let service: Arc<dyn realms_app::Service> = Arc::new(store);
    let assets = Path::new(&*options.site_root).join(&*options.site_pkg_dir);
    let browser = realms_web::public_readonly_router(service.clone(), options);
    realms_http::public_readonly_router(service)
        .merge(browser)
        .nest_service("/pkg", ServeDir::new(assets))
        .route(
            "/realms-mark.svg",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/svg+xml")],
                    include_str!("../../assets/realms-mark.svg"),
                )
            }),
        )
        .layer(middleware::from_fn(realms_http::public_readonly_guard))
        .fallback(|| async {
            (
                StatusCode::NOT_FOUND,
                [(header::CONTENT_TYPE, "application/json")],
                r#"{"error":{"code":"not_found","message":"unknown route"}}"#,
            )
        })
        .method_not_allowed_fallback(|| async {
            (
                StatusCode::METHOD_NOT_ALLOWED,
                [(header::CONTENT_TYPE, "application/json")],
                r#"{"error":{"code":"method_not_allowed","message":"unsupported method"}}"#,
            )
        })
}

fn compose_sovereign(
    service: Arc<dyn realms_app::Service>,
    options: LeptosOptions,
    bearer_token: Option<Arc<String>>,
) -> Router {
    let assets = Path::new(&*options.site_root).join(&*options.site_pkg_dir);
    let browser = realms_web::router(service.clone(), options)
        .layer(middleware::from_fn(realms_http::same_origin_guard));
    let base = realms_http::router(service)
        .merge(browser)
        .nest_service("/pkg", ServeDir::new(assets))
        .route(
            "/realms-mark.svg",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/svg+xml")],
                    include_str!("../../assets/realms-mark.svg"),
                )
            }),
        )
        .route(
            "/legacy-export",
            get(|| async { Html(include_str!("../../migration/legacy/index.html")) }),
        )
        .fallback(|| async {
            (
                StatusCode::NOT_FOUND,
                [(header::CONTENT_TYPE, "application/json")],
                r#"{"error":{"code":"not_found","message":"unknown route"}}"#,
            )
        })
        .method_not_allowed_fallback(|| async {
            (
                StatusCode::METHOD_NOT_ALLOWED,
                [(header::CONTENT_TYPE, "application/json")],
                r#"{"error":{"code":"method_not_allowed","message":"unsupported method"}}"#,
            )
        });
    if let Some(token) = bearer_token {
        base.layer(middleware::from_fn_with_state(
            token,
            realms_http::bearer_auth_guard,
        ))
    } else {
        base
    }
}
