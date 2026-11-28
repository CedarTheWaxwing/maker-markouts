//! HTTP API over the indexed fills.
//!
//! Endpoints (all JSON, all read only):
//! * `GET /api/health`
//! * `GET /api/makers` (leaderboard)
//! * `GET /api/makers/{id}/markouts?horizons=0,1,5&max_age=60&pair=ORCA/USDC`
//! * `GET /api/makers/{id}/fills?limit=100&pair=ORCA/USDC`
//! * `GET /api/makers/{id}/pnl`
//! * `GET /api/makers/{id}/chart?pair=ORCA/USDC`
//! * `GET /api/lookup/{wallet}` (which makers a wallet controls)
//! * `GET /api/coverage`
//! * `GET /api/live` (server sent events; only when started with `LIVE=1`)
//!
//! If `WEB_DIST` points at the built web app, it is served at `/`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use axum::response::sse::{Event, KeepAlive, Sse};
use flint_indexer::live::LiveFill;
use flint_indexer::makers::roles_of;
use flint_indexer::markouts::{DEFAULT_HORIZONS, DEFAULT_MAX_AGE_S};
use flint_indexer::prices::PriceSource;
use flint_indexer::report::{chart_data, maker_pnl, maker_report, recent_fills};
use flint_indexer::rpc::{Rpc, PUBLIC_MAINNET_RPC};
use flint_indexer::store::Store;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tower_http::compression::CompressionLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

const CACHE_TTL: Duration = Duration::from_secs(60);
const MAX_HORIZON_S: i64 = 3600;
const MAX_FILLS: usize = 1000;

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

#[derive(Deserialize)]
struct MarkoutQuery {
    horizons: Option<String>,
    max_age: Option<i64>,
    pair: Option<String>,
}

#[derive(Deserialize)]
struct FillsQuery {
    limit: Option<usize>,
    pair: Option<String>,
    horizons: Option<String>,
    max_age: Option<i64>,
}

fn parse_horizons(raw: Option<&str>) -> Result<Vec<i64>, ApiError> {
    let Some(raw) = raw.filter(|s| !s.is_empty()) else { return Ok(DEFAULT_HORIZONS.to_vec()) };
    let bad = || ApiError(StatusCode::BAD_REQUEST, format!("horizons must be comma separated seconds, 0 to {MAX_HORIZON_S}"));
    let hs: Vec<i64> = raw.split(',').map(|s| s.trim().parse::<i64>()).collect::<Result<_, _>>().map_err(|_| bad())?;
    if hs.is_empty() || hs.len() > 12 || hs.iter().any(|h| !(0..=MAX_HORIZON_S).contains(h)) {
        return Err(bad());
    }
    Ok(hs)
}

fn check_pair(pair: &Option<String>) -> Result<(), ApiError> {
    match pair {
        Some(p) if p.len() > 32 || !p.chars().all(|c| c.is_ascii_alphanumeric() || c == '/' || c == '.') => {
            Err(ApiError(StatusCode::BAD_REQUEST, "bad pair".into()))
        }
        _ => Ok(()),
    }
}

async fn health(State(s): State<AppState>) -> Json<Value> {
    Json(json!({ "ok": true, "live": s.live.is_some() }))
}

#[derive(Serialize)]
struct MakerRow {
    maker_id: i64,
    /// Maker account and admin wallet, when the maker accounts have been fetched.
    account: Option<String>,
    admin: Option<String>,
    fills: usize,
    priced_fills: usize,
    notional: f64,
    first_ts: Option<i64>,
    last_ts: Option<i64>,
    pairs: Vec<String>,
    horizons: Vec<i64>,
    /// Notional weighted markout per default horizon, across priced pairs.
    markouts: Vec<Option<f64>>,
}

async fn makers(State(s): State<AppState>) -> ApiResult {
    let store = s.store.clone();
    s.cached("makers".into(), || async move {
        let accounts = store.maker_accounts().await?;
        let mut rows = Vec::new();
        for (maker_id, _, _) in store.maker_summary().await? {
            let r = maker_report(&store, Some(maker_id), None, DEFAULT_HORIZONS, DEFAULT_MAX_AGE_S).await?;
            let acct = accounts.iter().find(|a| a.maker_id as i64 == maker_id);
            rows.push(MakerRow {
                maker_id,
                account: acct.map(|a| a.account.clone()),
                admin: acct.map(|a| a.admin.clone()),
                fills: r.fills,
                priced_fills: r.priced_fills,
                notional: r.notional,
                first_ts: r.first_ts,
                last_ts: r.last_ts,
                pairs: r.pairs.iter().map(|p| p.pair.clone()).collect(),
                horizons: r.horizons.clone(),
                markouts: r.overall.iter().map(|h| h.bps).collect(),
            });
        }
        Ok(rows)
    })
    .await
}

async fn maker_markouts(State(s): State<AppState>, Path(id): Path<i64>, Query(q): Query<MarkoutQuery>) -> ApiResult {
    let horizons = parse_horizons(q.horizons.as_deref())?;
    let max_age = q.max_age.unwrap_or(DEFAULT_MAX_AGE_S).clamp(1, 3600);
    check_pair(&q.pair)?;
    let key = format!("markouts:{id}:{horizons:?}:{max_age}:{:?}", q.pair);
    let store = s.store.clone();
    s.cached(key, || async move { maker_report(&store, Some(id), q.pair.as_deref(), &horizons, max_age).await })
        .await
}

async fn maker_fills(State(s): State<AppState>, Path(id): Path<i64>, Query(q): Query<FillsQuery>) -> ApiResult {
    let horizons = parse_horizons(q.horizons.as_deref())?;
    let max_age = q.max_age.unwrap_or(DEFAULT_MAX_AGE_S).clamp(1, 3600);
    let limit = q.limit.unwrap_or(100).min(MAX_FILLS);
    check_pair(&q.pair)?;
    let key = format!("fills:{id}:{horizons:?}:{max_age}:{limit}:{:?}", q.pair);
    let store = s.store.clone();
    s.cached(key, || async move {
        let fills = recent_fills(&store, Some(id), q.pair.as_deref(), &horizons, max_age, limit).await?;
        anyhow::Ok(json!({ "horizons": horizons, "max_age_s": max_age, "fills": fills }))
    })
    .await
}

async fn maker_pnl_route(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let store = s.store.clone();
    s.cached(format!("pnl:{id}"), || async move { maker_pnl(&store, id, 800).await }).await
}

#[derive(Deserialize)]
struct ChartQuery {
    pair: Option<String>,
}

async fn maker_chart(State(s): State<AppState>, Path(id): Path<i64>, Query(q): Query<ChartQuery>) -> ApiResult {
    check_pair(&q.pair)?;
    let Some(pair) = q.pair else {
        return Err(ApiError(StatusCode::BAD_REQUEST, "pair is required".into()));
    };
    let store = s.store.clone();
    s.cached(format!("chart:{id}:{pair}"), || async move { chart_data(&store, id, &pair, 3000).await }).await
}

async fn lookup(State(s): State<AppState>, Path(wallet): Path<String>) -> ApiResult {
    let wallet = wallet.trim().to_string();
    let valid = (32..=44).contains(&wallet.len()) && bs58::decode(&wallet).into_vec().map(|b| b.len() == 32).unwrap_or(false);
    if !valid {
        return Err(ApiError(StatusCode::BAD_REQUEST, "that isn't a Solana address".into()));
    }
    let matches: Vec<Value> = s
        .store
        .maker_accounts()
        .await?
        .iter()
        .filter_map(|m| {
            let roles = roles_of(m, &wallet);
            (!roles.is_empty() || m.account == wallet).then(|| {
                let roles = if roles.is_empty() { vec!["maker account"] } else { roles };
                json!({ "maker_id": m.maker_id, "roles": roles })
            })
        })
        .collect();
    Ok(Json(json!({ "wallet": wallet, "makers": matches })))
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
    s.cached("coverage".into(), || async move {
        let c = store.coverage().await?;
        let pairs: Vec<Value> = store
            .fills_by_pair()
            .await?
            .into_iter()
            .map(|(pair, fills, notional)| {
                let source = PriceSource::for_pair(&pair).map(|p| p.label());
                json!({ "pair": pair, "fills": fills, "notional": notional, "source": source })
            })
            .collect();
        anyhow::Ok(json!({ "indexing": c, "pairs": pairs }))
    })
    .await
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
        .route("/api/makers", get(makers))
        .route("/api/makers/{id}/markouts", get(maker_markouts))
        .route("/api/makers/{id}/fills", get(maker_fills))
        .route("/api/makers/{id}/pnl", get(maker_pnl_route))
        .route("/api/makers/{id}/chart", get(maker_chart))
        .route("/api/lookup/{wallet}", get(lookup))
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
