use crate::{AuthFault, LaunchCode, SessionIssuer, UiOrigin, WebState, socket};
use axum::{
    Extension, Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Request, State, rejection::JsonRejection},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::json;

const MAX_EXCHANGE_BYTES: usize = 512;

pub(crate) fn router(state: WebState) -> Router {
    Router::new()
        .route(
            "/api/session",
            post(exchange).layer(DefaultBodyLimit::max(MAX_EXCHANGE_BYTES)),
        )
        .route("/ws", get(socket::upgrade))
        .route("/", get(asset))
        .route("/index.html", get(asset))
        .route("/assets/{*path}", get(asset))
        .route("/favicon.ico", get(asset))
        .route("/favicon.svg", get(asset))
        .route("/THIRD-PARTY-NOTICES.md", get(asset))
        .layer(middleware::from_fn_with_state(state.clone(), boundary))
        .with_state(state)
}

async fn boundary(State(state): State<WebState>, mut request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let protected = matches!(path, "/api/session" | "/ws");
    // Requests use origin-form on the dedicated loopback listener. There is
    // no forward proxy, and no credentials are accepted in a query.
    let origin =
        if request.uri().authority().is_some() || (protected && request.uri().query().is_some()) {
            None
        } else {
            check_headers(
                request.headers(),
                state.endpoint.address().port(),
                protected,
            )
        };
    let mut response = if let Some(origin) = origin {
        request.extensions_mut().insert(origin);
        next.run(request).await
    } else {
        StatusCode::FORBIDDEN.into_response()
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    let port = state.endpoint.address().port();
    let policy = format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; \
         connect-src 'self' ws://127.0.0.1:{port} ws://localhost:{port}; \
         base-uri 'none'; frame-ancestors 'none'; form-action 'none'"
    );
    if let Ok(value) = HeaderValue::from_str(&policy) {
        headers.insert(header::CONTENT_SECURITY_POLICY, value);
    }
    response
}

fn check_headers(headers: &HeaderMap, port: u16, protected: bool) -> Option<UiOrigin> {
    let mut hosts = headers.get_all(header::HOST).iter();
    let host = hosts.next()?.to_str().ok()?;
    if hosts.next().is_some() {
        return None;
    }
    let alias = if host == format!("127.0.0.1:{port}") {
        UiOrigin::Loopback
    } else if host == format!("localhost:{port}") {
        UiOrigin::Localhost
    } else {
        return None;
    };

    let mut origins = headers.get_all(header::ORIGIN).iter();
    match origins.next() {
        None if !protected => Some(alias),
        Some(origin)
            if origins.next().is_none()
                && origin.as_bytes() == format!("http://{host}").as_bytes() =>
        {
            Some(alias)
        }
        _ => None,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExchangeInput {
    launch_code: String,
}

async fn exchange(
    State(state): State<WebState>,
    Extension(origin): Extension<UiOrigin>,
    input: Result<Json<ExchangeInput>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = input else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if state.cancel.is_cancelled() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let result = state
        .sessions
        .lock()
        .map_err(|_| AuthFault::Unavailable)
        .and_then(|mut sessions| {
            sessions.exchange(LaunchCode::from_wire(input.launch_code), origin)
        });
    match result {
        Ok(token) => Json(json!({ "sessionToken": token.as_str() })).into_response(),
        Err(AuthFault::Denied) => StatusCode::UNAUTHORIZED.into_response(),
        Err(AuthFault::Busy | AuthFault::Unavailable) => {
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

async fn asset(State(state): State<WebState>, request: Request) -> Response {
    let Some(asset) = state.assets.get(request.uri().path()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut response = Response::new(Body::from(asset.body.clone()));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(asset.content_type),
    );
    response
}
