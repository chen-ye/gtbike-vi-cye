//! Cloudflare Quick Tunnel token/cookie authentication middleware.

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use super::WebState;

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        let ab = a.get(i).copied().unwrap_or(0);
        let bb = b.get(i).copied().unwrap_or(0);
        diff |= (ab ^ bb) as usize;
    }
    diff == 0
}

fn is_cloudflare_proxied(headers: &HeaderMap) -> bool {
    headers.contains_key("cf-connecting-ip") || headers.contains_key("cf-ray")
}

fn extract_query_param<'a>(query: Option<&'a str>, key: &str) -> Option<&'a str> {
    let query = query?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v);
            }
        }
    }
    None
}

fn extract_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    for raw in headers.get_all(header::COOKIE).iter() {
        let Ok(text) = raw.to_str() else {
            continue;
        };
        for part in text.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                if k.trim() == name {
                    return Some(v.trim());
                }
            }
        }
    }
    None
}

pub(super) async fn tunnel_auth_middleware(
    State(state): State<WebState>,
    req: Request,
    next: Next,
) -> Response {
    if is_cloudflare_proxied(req.headers()) {
        if let Some(expected) = state.tunnel_manager.active_token() {
            let expected_bytes = expected.as_bytes();
            if let Some(tok) = extract_query_param(req.uri().query(), "token") {
                if constant_time_eq(tok.as_bytes(), expected_bytes) {
                    let cookie = format!(
                        "gtbikevi_session={expected}; HttpOnly; Secure; SameSite=Lax; Path=/"
                    );
                    return (
                        StatusCode::FOUND,
                        [
                            (header::LOCATION, "/".to_string()),
                            (header::SET_COOKIE, cookie),
                        ],
                    )
                        .into_response();
                }
            }
            if let Some(cookie_tok) = extract_cookie(req.headers(), "gtbikevi_session") {
                if constant_time_eq(cookie_tok.as_bytes(), expected_bytes) {
                    return next.run(req).await;
                }
            }
            return (
                StatusCode::UNAUTHORIZED,
                [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                "Unauthorized",
            )
                .into_response();
        }
    }
    next.run(req).await
}
