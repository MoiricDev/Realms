//! Local-server host and origin protection, shared by API and form routes.
use axum::{
    Json,
    extract::Request,
    http::{
        HeaderMap, Method, StatusCode, Uri,
        header::{HOST, ORIGIN},
    },
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde_json::json;
use std::net::IpAddr;

fn single<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, ()> {
    let mut values = headers.get_all(name).iter();
    let value = values.next();
    if values.next().is_some() {
        return Err(());
    }
    value.map(|v| v.to_str().map_err(|_| ())).transpose()
}

fn loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn authority(s: &str) -> Option<axum::http::uri::Authority> {
    let a: axum::http::uri::Authority = s.parse().ok()?;
    if a.as_str().contains('@') || a.host().is_empty() {
        return None;
    }
    let rest = a.as_str().strip_prefix(a.host())?;
    if !rest.is_empty() && (!rest.starts_with(':') || a.port_u16().is_none()) {
        return None;
    }
    Some(a)
}

fn allowed(req: &Request) -> bool {
    let headers = req.headers();
    let Ok(host) = single(headers, HOST.as_str()) else {
        return false;
    };
    let host = match host {
        Some(h) => match authority(h) {
            Some(a) if loopback(a.host()) => Some(a),
            _ => return false,
        },
        None => None,
    };
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        return true;
    }
    let Ok(site) = single(headers, "sec-fetch-site") else {
        return false;
    };
    if site.is_some_and(|s| !matches!(s, "same-origin" | "none")) {
        return false;
    }
    let Ok(origin) = single(headers, ORIGIN.as_str()) else {
        return false;
    };
    let Some(origin) = origin else { return true };
    let Some(host) = host else { return false };
    let raw_origin = origin;
    let Ok(origin) = origin.parse::<Uri>() else {
        return false;
    };
    let Some(scheme) = origin.scheme_str() else {
        return false;
    };
    let Some(origin_host) = origin.authority() else {
        return false;
    };
    // An Origin is a serialized origin, not a URL with path, query or credentials.
    if !matches!(scheme, "http" | "https")
        || raw_origin.split_once("://").map(|(_, value)| value) != Some(origin_host.as_str())
        || origin_host.as_str().contains('@')
    {
        return false;
    }
    let request_scheme = req.uri().scheme_str().unwrap_or("http");
    let port = |a: &axum::http::uri::Authority, scheme: &str| {
        a.port_u16()
            .unwrap_or(if scheme == "https" { 443 } else { 80 })
    };
    scheme.eq_ignore_ascii_case(request_scheme)
        && origin_host.host().eq_ignore_ascii_case(host.host())
        && port(origin_host, scheme) == port(&host, request_scheme)
}

/// Reject hostile Host headers and cross-origin unsafe requests. Headerless local
/// clients remain supported. Apply to both JSON routes and browser form routes.
pub async fn same_origin_guard(req: Request, next: Next) -> Response {
    if allowed(&req) {
        next.run(req).await
    } else {
        (
            StatusCode::FORBIDDEN,
            Json(json!({"error":{"code":"forbidden","message":"cross-origin request rejected"}})),
        )
            .into_response()
    }
}

/// Fail-closed read-only guard for `--exposure public-internet`: rejects any method other than
/// `GET`, `HEAD`, or `OPTIONS` with `405 Method Not Allowed`.
pub async fn public_readonly_guard(req: Request, next: Next) -> Response {
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        next.run(req).await
    } else {
        (
            StatusCode::METHOD_NOT_ALLOWED,
            Json(json!({"error":{"code":"method_not_allowed","message":"public-internet exposure is strictly read-only"}})),
        )
            .into_response()
    }
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Constant-time bearer-token authentication guard for sovereign private-mesh exposure.
pub async fn bearer_auth_guard(
    axum::extract::State(expected): axum::extract::State<std::sync::Arc<String>>,
    req: Request,
    next: Next,
) -> Response {
    let ok = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .is_some_and(|presented| ct_eq(presented.as_bytes(), expected.as_bytes()));
    if ok {
        next.run(req).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":{"code":"unauthorized","message":"valid bearer token required"}})),
        )
            .into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;

    fn check(method: &str, host: Option<&str>, origin: Option<&str>, site: Option<&str>) -> bool {
        let mut b = Request::builder().method(method).uri("/actions/save");
        if let Some(h) = host {
            b = b.header("host", h);
        }
        if let Some(o) = origin {
            b = b.header("origin", o);
        }
        if let Some(s) = site {
            b = b.header("sec-fetch-site", s);
        }
        allowed(&b.body(Body::empty()).unwrap())
    }

    #[test]
    fn local_legacy_and_same_origin_work() {
        assert!(check("POST", None, None, None));
        assert!(check("POST", Some("localhost:3000"), None, None));
        assert!(check(
            "POST",
            Some("localhost:3000"),
            Some("http://localhost:3000"),
            Some("same-origin")
        ));
        assert!(check(
            "POST",
            Some("[::1]:3000"),
            Some("http://[::1]:3000"),
            None
        ));
    }

    #[test]
    fn rejects_host_and_origin_attacks() {
        for (host, origin, site) in [
            (Some("evil.example"), None, None),
            (Some("localhost.evil.example"), None, None),
            (Some("localhost:abc"), None, None),
            (Some("localhost:3000"), Some("http://evil.example"), None),
            (Some("localhost:3000"), Some("http://localhost:3001"), None),
            (Some("localhost:3000"), Some("https://localhost:3000"), None),
            (Some("localhost:3000"), Some("null"), None),
            (Some("localhost:3000"), None, Some("cross-site")),
            (Some("localhost:3000"), None, Some("same-site")),
        ] {
            assert!(
                !check("POST", host, origin, site),
                "{host:?} {origin:?} {site:?}"
            );
        }
    }
}
