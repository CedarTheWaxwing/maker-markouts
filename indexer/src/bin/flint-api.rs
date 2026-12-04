//! HTTP API over the indexed fills.
//!
//! Endpoints (all JSON, all read only). Every figure pools all makers; no
//! endpoint takes or returns a maker.
//! * `GET /api/health`
//! * `GET /api/overview` (venue wide markouts and the latest fills; the same as the static `overview.json`)
//! * `GET /api/coverage`
//! * `GET /api/live` (server sent events; only when started with `LIVE=1`)
//!
//! If `WEB_DIST` points at the built web app, it is served at `/`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use axum::response::sse::{Event, KeepAlive, Sse};
use flint_indexer::live::LiveFill;
use flint_indexer::report::{coverage_json, overview};
use flint_indexer::rpc::{Rpc, PUBLIC_MAINNET_RPC};
use flint_indexer::store::Store;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tower_http::compression::CompressionLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

const CACHE_TTL: Duration = Duration::from_secs(60);

#[derive(Clone)]
struct AppState {
    store: Store,
    cache: Arc<Mutex<HashMap<String, (Instant, Value)>>>,
    /// Present when live mode is on.
    live: Option<broadcast::Sender<LiveFill>>,
}

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        tracing::error!(error = %e, "request failed");
        Self(StatusCode::INTERNAL_SERVER_ERROR, "internal error".into())
    }
}

type ApiResult = Result<Json<Value>, ApiError>;

impl AppState {
    /// Serve from cache, or compute and remember for `CACHE_TTL`.
    async fn cached<F, Fut, T>(&self, key: String, compute: F) -> ApiResult
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = anyhow::Result<T>>,
        T: Serialize,
    {
        if let Some((at, v)) = self.cache.lock().await.get(&key) {
            if at.elapsed() < CACHE_TTL {
                return Ok(Json(v.clone()));
            }
        }
        let v = serde_json::to_value(compute().await?).map_err(anyhow::Error::from)?;
        self.cache.lock().await.insert(key, (Instant::now(), v.clone()));
        Ok(Json(v))
    }
}

async fn health(State(s): State<AppState>) -> Json<Value> {
    Json(json!({ "ok": true, "live": s.live.is_some() }))
}

async fn overview_route(State(s): State<AppState>) -> ApiResult {
    let store = s.store.clone();
    s.cached("overview".into(), || async move { overview(&store, None, None).await }).await
}

async fn live_route(State(s): State<AppState>) -> Result<Sse<impl tokio_stream::Stream<Item = Result<Event, std::convert::Infallible>>>, ApiError> {
    let Some(tx) = s.live.clone() else {
        return Err(ApiError(StatusCode::NOT_FOUND, "live mode is off on this server".into()));
    };
    let cache = s.cache.clone();
    let stream = BroadcastStream::new(tx.subscribe()).filter_map(move |msg| {
        let fill = msg.ok()?;
        // New data: drop cached reports so the next page load sees it.
        if let Ok(mut c) = cache.try_lock() {
            c.clear();
        }
        Some(Ok(Event::default().event("fill").json_data(fill).ok()?))
    });
    // Send something at once: some proxies hold an SSE response until the first bytes.
    let hello = tokio_stream::once(Ok(Event::default().event("open").data("live")));
    Ok(Sse::new(hello.chain(stream)).keep_alive(KeepAlive::default().interval(Duration::from_secs(15))))
}

async fn coverage(State(s): State<AppState>) -> ApiResult {
    let store = s.store.clone();
    s.cached("coverage".into(), || async move { coverage_json(&store, None, None).await }).await
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,tower_http=info".into()))
        .init();
    let db = std::env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite://data/flint.db".into());
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let port = std::env::var("PORT").unwrap_or_else(|_| "8080".into());

    let store = Store::open(&db).await?;
    let live = if std::env::var("LIVE").is_ok_and(|v| v == "1") {
        let (tx, _) = broadcast::channel(256);
        let rpc_url = std::env::var("SOLANA_RPC_URL").unwrap_or_else(|_| PUBLIC_MAINNET_RPC.into());
        tokio::spawn(flint_indexer::live::run(store.clone(), Rpc::new(rpc_url, 2.0), tx.clone()));
        tracing::info!("live mode on");
        Some(tx)
    } else {
        None
    };
    let state = AppState { store, cache: Default::default(), live };
    let api = Router::new()
        .route("/api/health", get(health))
        .route("/api/overview", get(overview_route))
        .route("/api/live", get(live_route))
        .route("/api/coverage", get(coverage))
        .with_state(state);

    let app = match std::env::var("WEB_DIST") {
        Ok(dir) => {
            let index = format!("{dir}/index.html");
            api.fallback_service(ServeDir::new(&dir).fallback(ServeFile::new(index)))
        }
        Err(_) => api,
    }
    .layer(CompressionLayer::new())
    .layer(TraceLayer::new_for_http());

    let addr = format!("{host}:{port}");
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(%addr, "listening");
    axum::serve(listener, app).await?;
    Ok(())
}
