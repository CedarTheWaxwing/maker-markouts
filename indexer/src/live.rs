//! Live mode: follow Flint's public fill stream, decode each new transaction
//! on chain, store it, and announce new maker fills to subscribers.

use std::time::Duration;

use anyhow::{bail, Result};
use bytes::{Buf, BytesMut};
use futures_util::StreamExt;
use prost::Message;
use serde::Serialize;
use tokio::sync::broadcast;

use crate::decode::decode_transaction;
use crate::flint_api::{FillEvent, MAINNET_API};
use crate::rpc::Rpc;
use crate::store::Store;

#[derive(Clone, PartialEq, Message)]
struct SubscribeFillsRequest {}

#[derive(Debug, Clone, Serialize)]
/// One new fill for the live feed. Carries no maker identity.
pub struct LiveFill {
    pub signature: String,
    pub event_index: u32,
    pub ts: i64,
    pub pair: String,
    pub side: i8,
    pub base_atoms: u64,
    pub quote_atoms: u64,
}

/// Pull complete gRPC web frames out of `buf`. Returns data frame payloads;
/// a trailer frame with a non zero status is an error.
pub fn take_frames(buf: &mut BytesMut) -> Result<Vec<Vec<u8>>> {
    let mut out = Vec::new();
    while buf.len() >= 5 {
        let len = u32::from_be_bytes([buf[1], buf[2], buf[3], buf[4]]) as usize;
        if buf.len() < 5 + len {
            break;
        }
        let flag = buf[0];
        buf.advance(5);
        let frame = buf.split_to(len);
        if flag & 0x80 != 0 {
            let trailers = String::from_utf8_lossy(&frame);
            if let Some(code) = trailers.lines().find_map(|l| l.trim().strip_prefix("grpc-status:")) {
                if code.trim() != "0" {
                    bail!("stream ended with grpc-status {}", code.trim());
                }
            }
        } else {
            out.push(frame.to_vec());
        }
    }
    Ok(out)
}

/// Run forever: reconnect with backoff whenever the stream drops.
pub async fn run(store: Store, rpc: Rpc, tx: broadcast::Sender<LiveFill>) {
    let mut backoff = Duration::from_secs(1);
    loop {
        match follow(&store, &rpc, &tx).await {
            Ok(()) => tracing::info!("live stream closed, reconnecting"),
            Err(e) => tracing::warn!(error = %e, "live stream error, reconnecting"),
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(60));
    }
}

async fn follow(store: &Store, rpc: &Rpc, tx: &broadcast::Sender<LiveFill>) -> Result<()> {
    let http = reqwest::Client::builder().user_agent("maker-markouts/0.1").build()?;
    let payload = SubscribeFillsRequest {}.encode_to_vec();
    let mut body = vec![0u8];
    body.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    body.extend_from_slice(&payload);
    let resp = http
        .post(format!("{MAINNET_API}/flint.spot.v1.MarketDataService/SubscribeFills"))
        .header("Content-Type", "application/grpc-web+proto")
        .header("X-Grpc-Web", "1")
        .body(body)
        .send()
        .await?;
    if !resp.status().is_success() {
        bail!("subscribe returned {}", resp.status());
    }
    tracing::info!("live stream connected");
    let mut stream = resp.bytes_stream();
    let mut buf = BytesMut::new();
    while let Some(chunk) = stream.next().await {
        buf.extend_from_slice(&chunk?);
        for frame in take_frames(&mut buf)? {
            let event = FillEvent::decode(frame.as_slice())?;
            if let Err(e) = handle(store, rpc, tx, &event).await {
                tracing::warn!(sig = %event.signature, error = %e, "live fill not stored");
            }
        }
    }
    Ok(())
}

async fn handle(store: &Store, rpc: &Rpc, tx: &broadcast::Sender<LiveFill>, event: &FillEvent) -> Result<()> {
    let pair = event.pair.as_ref().map(|p| p.label.clone()).unwrap_or_default();
    // Several stream events can share one transaction (one per maker); decode it once.
    if !store.enqueue_live(&pair, event).await? {
        return Ok(());
    }
    let Some((rpc_tx, raw)) = fetch_with_retry(rpc, &event.signature).await? else {
        store.mark(&event.signature, "missing", Some("rpc returned null")).await?;
        return Ok(());
    };
    let decoded = decode_transaction(&rpc_tx)?;
    store.save_decoded(&decoded, Some(&raw)).await?;
    for f in &decoded.fills {
        // The page shows USDC pairs only, like the stored reports.
        let Some((base, 0, fill_pair)) = store.pair_of(f.maker_buy_spot, f.maker_sell_spot).await? else {
            continue;
        };
        let (side, base_atoms, quote_atoms) = f.oriented(base);
        let _ = tx.send(LiveFill {
            signature: decoded.signature.clone(),
            event_index: f.event_index,
            ts: decoded.block_time.unwrap_or(0),
            pair: fill_pair,
            side,
            base_atoms,
            quote_atoms,
        });
    }
    Ok(())
}

/// A just landed transaction can take a few seconds to reach `finalized`.
async fn fetch_with_retry(rpc: &Rpc, sig: &str) -> Result<Option<(crate::decode::RpcTransaction, String)>> {
    for wait in [5u64, 10, 20, 40] {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        if let Some(found) = rpc.get_transaction(sig).await? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_split_across_chunks() {
        let mut buf = BytesMut::new();
        buf.extend_from_slice(&[0, 0, 0, 0, 3, b'a']);
        assert!(take_frames(&mut buf).unwrap().is_empty());
        buf.extend_from_slice(&[b'b', b'c', 0, 0, 0, 0, 1, b'd']);
        assert_eq!(take_frames(&mut buf).unwrap(), vec![b"abc".to_vec(), b"d".to_vec()]);
        assert!(buf.is_empty());
    }

    #[test]
    fn error_trailer_is_reported() {
        let trailer = b"grpc-status:14\r\ngrpc-message:unavailable\r\n";
        let mut buf = BytesMut::new();
        buf.extend_from_slice(&[0x80, 0, 0, 0, trailer.len() as u8]);
        buf.extend_from_slice(trailer);
        assert!(take_frames(&mut buf).is_err());
    }
}
