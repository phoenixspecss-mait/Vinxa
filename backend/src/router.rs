use crate::{api, auth::{Account, Auth}, copilot::Copilot, notes::NotesService, store::Store, stt::SttRouter, ws::{self, Rooms}};
use axum::{
    extract::State, http::{header, HeaderValue, Method, StatusCode},
    middleware::{self, Next}, response::{IntoResponse, Response},
    routing::{get, post}, Router,
};
use std::sync::{atomic::{AtomicBool, Ordering}, Arc};
use tower_http::{cors::{AllowOrigin, CorsLayer}, trace::TraceLayer};

#[derive(Clone)]
pub struct App {
    pub store: Arc<dyn Store>,
    pub stt: SttRouter,
    pub notes: NotesService,
    pub copilot: Copilot,
    pub auth: Option<Auth>,
    pub edits: Arc<tokio::sync::Mutex<()>>,
    pub rooms: Arc<Rooms>,
    pub origins: Arc<Vec<HeaderValue>>,
    pub primary_origin: String,
    pub ready: Arc<AtomicBool>,
}

pub fn build(app: App) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::list(app.origins.iter().cloned()))
        .allow_methods([Method::GET, Method::POST, Method::DELETE])
        .allow_headers([header::CONTENT_TYPE, header::ACCEPT, header::AUTHORIZATION])
        .allow_credentials(true);
    let owned = Router::new()
        .route("/api/account/session", get(api::session))
        .route("/api/meetings", get(api::history))
        .route("/api/meetings/{id}", get(api::owner))
        .route("/api/meetings/{id}/share", post(api::create_share).delete(api::revoke))
        .route("/api/meetings/{id}/ask", post(api::ask))
        .route("/api/meetings/{id}/notes/retry", post(api::retry))
        .route("/api/meetings/{id}/review", post(api::review))
        .route("/api/meetings/{id}/tasks/{index}/send", post(api::send_task))
        .route("/api/meetings/{id}/dub", post(api::dub))
        .route_layer(middleware::from_fn_with_state(app.clone(), authenticate));
    let routes = owned
        .route("/ws", get(ws::upgrade))
        .route("/api/shared/{token}", get(api::shared))
        .route_layer(middleware::from_fn_with_state(app.clone(), guard));
    routes.route("/health", get(health))
        .with_state(app)
        .layer(cors)
        .layer(TraceLayer::new_for_http().make_span_with(|request: &axum::http::Request<_>| {
            tracing::info_span!("http_request", method = %request.method())
        }))
}

async fn authenticate(State(app): State<App>, mut request: axum::extract::Request, next: Next) -> Response {
    let account = if let Some(auth) = &app.auth {
        let token = request.headers().get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "));
        let Some(token) = token else { return StatusCode::UNAUTHORIZED.into_response() };
        let Some(uid) = auth.verify(token).await else { return StatusCode::UNAUTHORIZED.into_response() };
        Account(Some(uid))
    } else {
        Account(None)
    };
    request.extensions_mut().insert(account);
    next.run(request).await
}

async fn guard(State(app): State<App>, request: axum::extract::Request, next: Next) -> Response {
    if !app.ready.load(Ordering::Acquire) { return StatusCode::SERVICE_UNAVAILABLE.into_response(); }
    if request.headers().get(header::ORIGIN).is_some_and(|origin| !app.origins.contains(origin)) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = next.run(request).await;
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn health(State(app): State<App>) -> Response {
    let (status, body) = if app.ready.load(Ordering::Acquire) {
        (StatusCode::OK, "ready")
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "warming")
    };
    (status, [(header::HeaderName::from_static("x-recap-health"), HeaderValue::from_static("1"))], body).into_response()
}
