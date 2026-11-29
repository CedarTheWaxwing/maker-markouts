//! Minimal client for Flint's public market data API.
//!
//! The API speaks gRPC web at `https://mainnet.api.flint.trade`. Messages are
//! written by hand with `prost` derives (field numbers from Flint's published
//! `api.proto`) so the build needs no `protoc`.

use anyhow::{anyhow, bail, Context, Result};
use bytes::{Buf, BufMut, BytesMut};
use prost::Message;

pub const MAINNET_API: &str = "https://mainnet.api.flint.trade";

#[derive(Clone, PartialEq, Message)]
pub struct Pair {
    #[prost(uint64, optional, tag = "3")]
    pub base_id: Option<u64>,
    #[prost(string, tag = "4")]
    pub base: String,
    #[prost(uint64, optional, tag = "5")]
    pub quote_id: Option<u64>,
    #[prost(string, tag = "6")]
    pub quote: String,
    #[prost(string, tag = "7")]
    pub label: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct Decimal {
    #[prost(string, tag = "1")]
    pub value: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct Timestamp {
    #[prost(uint64, tag = "1")]
    pub micros: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct SpotId {
    #[prost(uint64, tag = "1")]
    pub id: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct SpotMetadata {
    #[prost(message, optional, tag = "1")]
    pub id: Option<SpotId>,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(string, tag = "3")]
    pub mint: String,
    #[prost(uint32, tag = "5")]
    pub decimals: u32,
    #[prost(uint32, tag = "6")]
    pub atoms_per_lot: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct ListedPair {
    #[prost(message, optional, tag = "1")]
    pub pair: Option<Pair>,
    #[prost(message, optional, tag = "2")]
    pub base: Option<SpotMetadata>,
    #[prost(message, optional, tag = "3")]
    pub last_price: Option<Decimal>,
    #[prost(message, optional, tag = "4")]
    pub quote: Option<SpotMetadata>,
    #[prost(uint32, tag = "5")]
    pub fee_hbps: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct ListPairsRequest {}

#[derive(Clone, PartialEq, Message)]
pub struct ListPairsResponse {
    #[prost(message, repeated, tag = "1")]
    pub pairs: Vec<ListedPair>,
}

#[derive(Clone, PartialEq, Message)]
pub struct GetFillsRequest {
    #[prost(message, optional, tag = "1")]
    pub pair: Option<Pair>,
    #[prost(message, optional, tag = "2")]
    pub start: Option<Timestamp>,
    #[prost(message, optional, tag = "3")]
    pub end: Option<Timestamp>,
    #[prost(uint32, tag = "4")]
    pub limit: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct FillEvent {
    #[prost(message, optional, tag = "1")]
    pub pair: Option<Pair>,
    /// Taker side: 1 buy, 2 sell.
    #[prost(int32, tag = "2")]
    pub side: i32,
    #[prost(message, optional, tag = "3")]
    pub price: Option<Decimal>,
    #[prost(message, optional, tag = "4")]
    pub size: Option<Decimal>,
    #[prost(uint64, tag = "5")]
    pub slot: u64,
    #[prost(message, optional, tag = "6")]
    pub ts: Option<Timestamp>,
    #[prost(string, tag = "7")]
    pub signature: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct GetFillsResponse {
    #[prost(message, repeated, tag = "1")]
    pub fills: Vec<FillEvent>,
}

pub const MAX_FILLS_PER_CALL: u32 = 1000;

#[derive(Clone)]
pub struct FlintApi {
    http: reqwest::Client,
    base: String,
}

impl FlintApi {
    pub fn new(base: impl Into<String>) -> Self {
        Self {
            http: reqwest::Client::builder()
                .user_agent("maker-markouts/0.1")
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .expect("http client"),
            base: base.into(),
        }
    }

    pub async fn list_pairs(&self) -> Result<Vec<ListedPair>> {
        let resp: ListPairsResponse = self
            .call("flint.spot.v1.MarketDataService/ListPairs", &ListPairsRequest {})
            .await?;
        Ok(resp.pairs)
    }

    /// Fills for one pair, newest first, with `start <= ts < end` (micros; 0 = unbounded).
    pub async fn get_fills(&self, base: &str, quote: &str, start_us: u64, end_us: u64, limit: u32) -> Result<Vec<FillEvent>> {
        let req = GetFillsRequest {
            pair: Some(Pair { base: base.into(), quote: quote.into(), ..Default::default() }),
            start: (start_us > 0).then_some(Timestamp { micros: start_us }),
            end: (end_us > 0).then_some(Timestamp { micros: end_us }),
            limit,
        };
        let resp: GetFillsResponse = self.call("flint.spot.v1.HistoricalService/GetFills", &req).await?;
        Ok(resp.fills)
    }

    async fn call<Req: Message, Resp: Message + Default>(&self, method: &str, req: &Req) -> Result<Resp> {
        let url = format!("{}/{}", self.base, method);
        let resp = self
            .http
            .post(&url)
            .header("Content-Type", "application/grpc-web+proto")
            .header("X-Grpc-Web", "1")
            .body(encode_frame(req))
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        // Errors without a body arrive as headers.
        if let Some(status) = resp.headers().get("grpc-status") {
            let status = status.to_str().unwrap_or("?").to_string();
            if status != "0" {
                let msg = resp.headers().get("grpc-message").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                bail!("{method}: grpc-status {status} {}", url_decode(&msg));
            }
        }
        let body = resp.bytes().await?;
        decode_frames(&body, method)
    }
}

fn encode_frame<M: Message>(msg: &M) -> Vec<u8> {
    let payload = msg.encode_to_vec();
    let mut out = BytesMut::with_capacity(5 + payload.len());
    out.put_u8(0);
    out.put_u32(payload.len() as u32);
    out.put_slice(&payload);
    out.to_vec()
}

/// Parse gRPC web frames: data frames (flag 0) and a trailer frame (flag 0x80).
fn decode_frames<M: Message + Default>(mut body: &[u8], method: &str) -> Result<M> {
    let mut message = None;
    while body.remaining() >= 5 {
        let flag = body.get_u8();
        let len = body.get_u32() as usize;
        if body.len() < len {
            bail!("{method}: truncated frame");
        }
        let (frame, rest) = body.split_at(len);
        body = rest;
        if flag & 0x80 != 0 {
            let trailers = String::from_utf8_lossy(frame);
            for line in trailers.split("\r\n") {
                if let Some(code) = line.strip_prefix("grpc-status:") {
                    if code.trim() != "0" {
                        bail!("{method}: grpc-status {} ({trailers})", code.trim());
                    }
                }
            }
        } else {
            message = Some(M::decode(frame).with_context(|| format!("{method}: decode"))?);
        }
    }
    message.ok_or_else(|| anyhow!("{method}: empty response"))
}

fn url_decode(s: &str) -> String {
    s.replace("%20", " ").replace("%3A", ":")
}

impl FillEvent {
    pub fn ts_micros(&self) -> u64 {
        self.ts.as_ref().map(|t| t.micros).unwrap_or(0)
    }
}
