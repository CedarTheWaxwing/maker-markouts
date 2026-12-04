//! Solana JSON RPC with global pacing and bounded retries.

use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tokio::time::{sleep, Instant};

use crate::decode::{parse_rpc_json, RpcTransaction};

pub const PUBLIC_MAINNET_RPC: &str = "https://api.mainnet-beta.solana.com";

pub struct Rpc {
    http: reqwest::Client,
    url: String,
    min_gap: Duration,
    last: Mutex<Instant>,
    max_retries: u32,
}

impl Rpc {
    /// `rps` is the request rate shared by every caller of this client.
    pub fn new(url: impl Into<String>, rps: f64) -> Self {
        Self {
            http: reqwest::Client::builder()
                .user_agent("maker-markouts/0.1")
                .timeout(Duration::from_secs(30))
                .build()
                .expect("http client"),
            url: url.into(),
            min_gap: Duration::from_secs_f64(1.0 / rps.max(0.1)),
            last: Mutex::new(Instant::now() - Duration::from_secs(10)),
            max_retries: 6,
        }
    }

    async fn pace(&self) {
        let mut last = self.last.lock().await;
        let next = *last + self.min_gap;
        let now = Instant::now();
        if next > now {
            sleep(next - now).await;
        }
        *last = Instant::now();
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let mut attempt = 0;
        loop {
            self.pace().await;
            let res = self.http.post(&self.url).json(&body).send().await;
            let retry_after = match res {
                Ok(r) if r.status().as_u16() == 429 || r.status().is_server_error() => {
                    let wait = r
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse::<u64>().ok())
                        .map(Duration::from_secs);
                    tracing::warn!(status = %r.status(), method, attempt, "rpc throttled");
                    wait
                }
                Ok(r) => {
                    // Never let the URL (which can hold an API key) into errors or logs.
                    let v: Value = r.json().await.map_err(|e| anyhow::anyhow!("rpc json: {}", e.without_url()))?;
                    if let Some(err) = v.get("error") {
                        bail!("{method}: {err}");
                    }
                    return Ok(v.get("result").cloned().unwrap_or(Value::Null));
                }
                Err(e) => {
                    tracing::warn!(error = %e.without_url(), method, attempt, "rpc request failed");
                    None
                }
            };
            attempt += 1;
            if attempt > self.max_retries {
                bail!("{method}: gave up after {attempt} attempts");
            }
            // Never retry sooner than our own backoff: a provider that sends
            // Retry-After: 0 would otherwise get hammered with instant retries.
            let own = Duration::from_millis(500 * 2u64.pow(attempt.min(6)));
            let backoff = retry_after.map_or(own, |w| w.max(own));
            sleep(backoff).await;
        }
    }

    /// Every account owned by `program` whose data starts with `prefix`, as (pubkey, data).
    pub async fn program_accounts_with_prefix(&self, program: &str, prefix: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
        use base64::Engine;
        let result = self
            .call(
                "getProgramAccounts",
                json!([program, {"encoding": "base64", "filters": [{"memcmp": {"offset": 0, "bytes": bs58::encode(prefix).into_string(), "encoding": "base58"}}]}]),
            )
            .await?;
        let mut out = Vec::new();
        for item in result.as_array().cloned().unwrap_or_default() {
            let key = item["pubkey"].as_str().unwrap_or_default().to_string();
            let b64 = item["account"]["data"][0].as_str().unwrap_or_default();
            let data = base64::engine::general_purpose::STANDARD.decode(b64).context("account data")?;
            out.push((key, data));
        }
        Ok(out)
    }

    /// Returns `None` when the node no longer has the transaction.
    pub async fn get_transaction(&self, signature: &str) -> Result<Option<(RpcTransaction, String)>> {
        let result = self
            .call(
                "getTransaction",
                json!([signature, {"encoding": "json", "maxSupportedTransactionVersion": 1, "commitment": "finalized"}]),
            )
            .await?;
        if result.is_null() {
            return Ok(None);
        }
        let raw = result.to_string();
        let tx = parse_rpc_json(&raw).context("parse transaction")?;
        Ok(Some((tx, raw)))
    }
}
