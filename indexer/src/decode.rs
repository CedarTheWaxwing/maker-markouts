//! Decodes Flint Spot fills from a Solana transaction.
//!
//! Flint emits events through a self CPI: an inner instruction to the Flint
//! program whose first byte is `8`. The payload is an 8 byte header followed by
//! repeated `{kind: u32, len: u32, body: [u8; len]}` records.
//!
//! Layouts come from Flint's Codama IDL and were checked by hand against
//! mainnet transactions (see `SPEC.md`, section 4).

use serde::Deserialize;
use thiserror::Error;

pub const FLINT_PROGRAM: &str = "FLiNTXPwppyoJabCoxc2uiiRygAHpmMXajiDXo2Ub1z";

/// The USDC global quote is spot 0 on Flint.
pub const QUOTE_SPOT: u16 = 0;

const TAG_EVENT_LOG: u8 = 8;
const LOG_HEADER_LEN: usize = 8;

const KIND_TRADE_SETTLEMENT: u32 = 1;
const KIND_SWAP: u32 = 7;
const KIND_MATCH_V2: u32 = 12;

/// One maker's share of a taker swap at one price level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MakerFill {
    /// Position among the match events of this transaction (stable, 0 based).
    pub event_index: u32,
    pub maker_id: u16,
    /// Spot the maker received.
    pub maker_buy_spot: u16,
    /// Spot the maker gave up.
    pub maker_sell_spot: u16,
    /// Atoms of `maker_buy_spot` the maker received.
    pub buy_atoms: u64,
    /// Atoms of `maker_sell_spot` the maker gave up.
    pub sell_atoms: u64,
    pub trade_idx: u32,
}

impl MakerFill {
    /// Atoms of `spot` moved in this fill (0 when the fill does not touch it).
    pub fn atoms_of(&self, spot: u16) -> u64 {
        if spot == self.maker_buy_spot {
            self.buy_atoms
        } else if spot == self.maker_sell_spot {
            self.sell_atoms
        } else {
            0
        }
    }

    /// This fill seen from a pair with base spot `base`: (maker side, base atoms,
    /// quote atoms). Side is +1 when the maker bought the base asset.
    pub fn oriented(&self, base: u16) -> (i8, u64, u64) {
        if self.maker_buy_spot == base {
            (1, self.buy_atoms, self.sell_atoms)
        } else {
            (-1, self.sell_atoms, self.buy_atoms)
        }
    }
}

/// A match event before its two amounts are tied to spots. The event carries
/// them as "base" and "quote" atoms, but which spot is which depends on the
/// pair (USDC pairs and cross pairs differ), so they are resolved against the
/// settlement events of the same transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RawMatch {
    maker_id: u16,
    maker_buy_spot: u16,
    maker_sell_spot: u16,
    atoms_a: u64,
    atoms_b: u64,
    trade_idx: u32,
}

/// Taker side totals for one swap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwapSummary {
    pub taker_buy_spot: u16,
    pub taker_sell_spot: u16,
    pub taker_buy_atoms: u64,
    pub taker_sell_atoms: u64,
    pub fee_atoms: u64,
}

/// Per maker totals the program reports after matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settlement {
    pub maker_id: u16,
    pub maker_buy_spot: u16,
    pub maker_sell_spot: u16,
    pub maker_buy_atoms: u64,
    pub maker_sell_atoms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecodedTx {
    pub signature: String,
    pub slot: u64,
    pub block_time: Option<i64>,
    /// Fee payer of the transaction (often an aggregator user, not the Flint taker account).
    pub fee_payer: String,
    pub failed: bool,
    pub fills: Vec<MakerFill>,
    pub settlements: Vec<Settlement>,
    pub swaps: Vec<SwapSummary>,
    /// Event kinds seen but not decoded, for coverage reporting.
    pub skipped_kinds: Vec<u32>,
    /// Match events whose amounts could not be tied to spots (left out of `fills`).
    pub unresolved_matches: u32,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DecodeError {
    #[error("transaction has no signatures")]
    NoSignature,
    #[error("account index {0} out of range")]
    AccountIndex(usize),
    #[error("bad base58 instruction data")]
    Base58,
    #[error("event log truncated at offset {offset} (len {len})")]
    Truncated { offset: usize, len: usize },
    #[error("event kind {kind} body too short: {len} bytes")]
    ShortBody { kind: u32, len: usize },
}

// Shape of `getTransaction` with `encoding: "json"`.

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcTransaction {
    pub slot: u64,
    pub block_time: Option<i64>,
    pub meta: RpcMeta,
    pub transaction: RpcInnerTransaction,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcMeta {
    pub err: Option<serde_json::Value>,
    #[serde(default)]
    pub inner_instructions: Option<Vec<RpcInnerGroup>>,
    #[serde(default)]
    pub loaded_addresses: Option<RpcLoadedAddresses>,
}

#[derive(Debug, Deserialize)]
pub struct RpcInnerGroup {
    pub instructions: Vec<RpcInstruction>,
}

#[derive(Debug, Deserialize, Default)]
pub struct RpcLoadedAddresses {
    #[serde(default)]
    pub writable: Vec<String>,
    #[serde(default)]
    pub readonly: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct RpcInnerTransaction {
    pub signatures: Vec<String>,
    pub message: RpcMessage,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcMessage {
    pub account_keys: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcInstruction {
    pub program_id_index: usize,
    pub data: String,
}

/// Decode every Flint fill in a transaction.
pub fn decode_transaction(tx: &RpcTransaction) -> Result<DecodedTx, DecodeError> {
    let signature = tx
        .transaction
        .signatures
        .first()
        .ok_or(DecodeError::NoSignature)?
        .clone();

    // Static keys, then address lookup table keys (writable, then readonly).
    let loaded = tx.meta.loaded_addresses.as_ref();
    let keys: Vec<&str> = tx
        .transaction
        .message
        .account_keys
        .iter()
        .chain(loaded.into_iter().flat_map(|l| l.writable.iter()))
        .chain(loaded.into_iter().flat_map(|l| l.readonly.iter()))
        .map(String::as_str)
        .collect();

    let mut out = DecodedTx {
        signature,
        slot: tx.slot,
        block_time: tx.block_time,
        fee_payer: keys.first().map(|k| k.to_string()).unwrap_or_default(),
        failed: tx.meta.err.is_some(),
        ..Default::default()
    };
    if out.failed {
        return Ok(out);
    }

    let mut raw = Vec::new();
    for group in tx.meta.inner_instructions.iter().flatten() {
        for ix in &group.instructions {
            let program = keys
                .get(ix.program_id_index)
                .ok_or(DecodeError::AccountIndex(ix.program_id_index))?;
            if *program != FLINT_PROGRAM {
                continue;
            }
            let data = bs58::decode(&ix.data)
                .into_vec()
                .map_err(|_| DecodeError::Base58)?;
            if data.first() == Some(&TAG_EVENT_LOG) {
                decode_event_log(&data, &mut out, &mut raw)?;
            }
        }
    }
    resolve_matches(raw, &mut out);
    Ok(out)
}

/// Tie each match's two amounts to the maker's buy and sell spots.
///
/// Matches are grouped by (maker, buy spot, sell spot); each group sums to one
/// settlement event, which reports atoms per spot. The group's order is the
/// one under which its sums equal the settlement. Without a settlement, a USDC
/// pair falls back to the order seen on every USDC fill so far (non USDC
/// amount first); a cross pair is left unresolved rather than guessed.
fn resolve_matches(raw: Vec<RawMatch>, out: &mut DecodedTx) {
    use std::collections::HashMap;
    let mut sums: HashMap<(u16, u16, u16), (u64, u64)> = HashMap::new();
    for m in &raw {
        let e = sums.entry((m.maker_id, m.maker_buy_spot, m.maker_sell_spot)).or_default();
        e.0 = e.0.saturating_add(m.atoms_a);
        e.1 = e.1.saturating_add(m.atoms_b);
    }
    let mut a_is_buy: HashMap<(u16, u16, u16), bool> = HashMap::new();
    for (key, (sum_a, sum_b)) in &sums {
        let settled = out
            .settlements
            .iter()
            .find(|s| (s.maker_id, s.maker_buy_spot, s.maker_sell_spot) == *key)
            .map(|s| (s.maker_buy_atoms, s.maker_sell_atoms));
        let order = match settled {
            Some((buy, sell)) if (*sum_a, *sum_b) == (buy, sell) => Some(true),
            Some((buy, sell)) if (*sum_a, *sum_b) == (sell, buy) => Some(false),
            _ if key.1 == QUOTE_SPOT => Some(false),
            _ if key.2 == QUOTE_SPOT => Some(true),
            _ => None,
        };
        if let Some(o) = order {
            a_is_buy.insert(*key, o);
        }
    }
    for (event_index, m) in raw.into_iter().enumerate() {
        let Some(&a_buy) = a_is_buy.get(&(m.maker_id, m.maker_buy_spot, m.maker_sell_spot)) else {
            out.unresolved_matches += 1;
            continue;
        };
        let (buy_atoms, sell_atoms) = if a_buy { (m.atoms_a, m.atoms_b) } else { (m.atoms_b, m.atoms_a) };
        out.fills.push(MakerFill {
            event_index: event_index as u32,
            maker_id: m.maker_id,
            maker_buy_spot: m.maker_buy_spot,
            maker_sell_spot: m.maker_sell_spot,
            buy_atoms,
            sell_atoms,
            trade_idx: m.trade_idx,
        });
    }
}

/// Decode one self CPI event log payload (including its tag byte).
fn decode_event_log(data: &[u8], out: &mut DecodedTx, raw: &mut Vec<RawMatch>) -> Result<(), DecodeError> {
    let mut offset = LOG_HEADER_LEN;
    while offset < data.len() {
        let kind = read_u32(data, offset).ok_or(DecodeError::Truncated { offset, len: data.len() })?;
        let len = read_u32(data, offset + 4).ok_or(DecodeError::Truncated { offset, len: data.len() })? as usize;
        let start = offset + 8;
        let body = data
            .get(start..start + len)
            .ok_or(DecodeError::Truncated { offset, len: data.len() })?;
        match kind {
            KIND_MATCH_V2 => raw.push(decode_match_v2(body)?),
            KIND_TRADE_SETTLEMENT => out.settlements.push(decode_settlement(body)?),
            KIND_SWAP => out.swaps.push(decode_swap(body)?),
            other => out.skipped_kinds.push(other),
        }
        offset = start + len;
    }
    Ok(())
}

// matchV2: makerId u16, makerBuy u16, makerSell u16, pad u16,
// buyOrderId {u64, u64}, sellOrderId {u64, u64},
// baseAtoms u64, quoteAtoms u64, priceBuySide u32, priceSellSide u32,
// tradeIdx u32, pad u32. Total 72 bytes.
fn decode_match_v2(b: &[u8]) -> Result<RawMatch, DecodeError> {
    need(b, 72, KIND_MATCH_V2)?;
    Ok(RawMatch {
        maker_id: read_u16(b, 0).unwrap(),
        maker_buy_spot: read_u16(b, 2).unwrap(),
        maker_sell_spot: read_u16(b, 4).unwrap(),
        atoms_a: read_u64(b, 40).unwrap(),
        atoms_b: read_u64(b, 48).unwrap(),
        trade_idx: read_u32(b, 64).unwrap(),
    })
}

// tradeSettlement: makerId, makerBuy, makerSell, pad (u16 each),
// makerBuyAtoms u64, makerSellAtoms u64. Total 24 bytes.
fn decode_settlement(b: &[u8]) -> Result<Settlement, DecodeError> {
    need(b, 24, KIND_TRADE_SETTLEMENT)?;
    Ok(Settlement {
        maker_id: read_u16(b, 0).unwrap(),
        maker_buy_spot: read_u16(b, 2).unwrap(),
        maker_sell_spot: read_u16(b, 4).unwrap(),
        maker_buy_atoms: read_u64(b, 8).unwrap(),
        maker_sell_atoms: read_u64(b, 16).unwrap(),
    })
}

// swap: takerBuy u16, takerSell u16, pad u32, takerBuyAtoms u64,
// takerSellAtoms u64, feeAtoms u64. Total 32 bytes.
fn decode_swap(b: &[u8]) -> Result<SwapSummary, DecodeError> {
    need(b, 32, KIND_SWAP)?;
    Ok(SwapSummary {
        taker_buy_spot: read_u16(b, 0).unwrap(),
        taker_sell_spot: read_u16(b, 2).unwrap(),
        taker_buy_atoms: read_u64(b, 8).unwrap(),
        taker_sell_atoms: read_u64(b, 16).unwrap(),
        fee_atoms: read_u64(b, 24).unwrap(),
    })
}

fn need(b: &[u8], n: usize, kind: u32) -> Result<(), DecodeError> {
    if b.len() < n {
        Err(DecodeError::ShortBody { kind, len: b.len() })
    } else {
        Ok(())
    }
}

fn read_u16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn read_u32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn read_u64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// Parse a full JSON RPC response (`{"result": {...}}`) or a bare result object.
pub fn parse_rpc_json(json: &str) -> Result<RpcTransaction, serde_json::Error> {
    let v: serde_json::Value = serde_json::from_str(json)?;
    let inner = v.get("result").cloned().unwrap_or(v);
    serde_json::from_value(inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn fixture(name: &str) -> DecodedTx {
        let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
        let json = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        decode_transaction(&parse_rpc_json(&json).unwrap()).unwrap()
    }

    const SWAP_FIXTURES: &[&str] = &[
        "single_spot1_takerbuy",
        "single_spot1_takersell",
        "single_spot2_takerbuy",
        "single_spot2_takersell",
        "single_spot5_takersell",
        "multi_spot1_takerbuy",
        "multi_spot2_takerbuy",
        "multi_spot2_takersell",
        "multi_spot5_takerbuy",
        "v1_single_spot2_takersell",
        "cross_popcat_wsol",
    ];

    #[test]
    fn version_1_transaction_decodes() {
        let tx = fixture("v1_single_spot2_takersell");
        assert_eq!(tx.fills.len(), 1);
        assert_eq!(tx.fills[0].oriented(2).0, 1, "taker sold WSOL, so the maker bought it");
    }

    #[test]
    fn hand_checked_wsol_fill() {
        // Same shape as the fill decoded by hand on day 1: taker buys WSOL with USDC.
        let tx = fixture("single_spot2_takerbuy");
        assert_eq!(tx.fills.len(), 1);
        let f = &tx.fills[0];
        assert_eq!(f.maker_sell_spot, 2);
        assert_eq!(f.oriented(2).0, -1, "maker sold WSOL to the taker");
        assert_eq!(f.maker_buy_spot, QUOTE_SPOT);
    }

    #[test]
    fn cross_pair_amounts_follow_spots() {
        // Maker 9 buys WSOL (spot 2) with POPCAT (spot 19) on POPCAT/WSOL. The
        // match event lists the WSOL amount first here, the opposite of USDC pairs.
        let tx = fixture("cross_popcat_wsol");
        assert_eq!(tx.unresolved_matches, 0);
        let f = &tx.fills[0];
        assert_eq!((f.maker_buy_spot, f.maker_sell_spot), (2, 19));
        assert_eq!(f.atoms_of(2), 23_862_819, "about 0.024 WSOL");
        assert_eq!(f.atoms_of(19), 62_847_953_771, "about 62.8 POPCAT");
        assert_eq!(f.oriented(19), (-1, 62_847_953_771, 23_862_819), "maker sold the POPCAT base");
    }

    #[test]
    fn oracle_update_has_no_fills() {
        let tx = fixture("oracle_update");
        assert!(tx.fills.is_empty());
        assert!(tx.swaps.is_empty());
    }

    #[test]
    fn makers_receive_what_taker_paid_minus_fee() {
        for name in SWAP_FIXTURES {
            let tx = fixture(name);
            assert_eq!(tx.swaps.len(), 1, "{name}");
            let s = &tx.swaps[0];
            let to_makers: u64 = tx
                .fills
                .iter()
                .filter(|f| f.maker_buy_spot == s.taker_sell_spot)
                .map(|f| f.atoms_of(s.taker_sell_spot))
                .sum();
            let from_makers: u64 = tx
                .fills
                .iter()
                .filter(|f| f.maker_sell_spot == s.taker_buy_spot)
                .map(|f| f.atoms_of(s.taker_buy_spot))
                .sum();
            assert_eq!(to_makers + s.fee_atoms, s.taker_sell_atoms, "{name}: taker input");
            assert_eq!(from_makers, s.taker_buy_atoms, "{name}: taker output");
        }
    }

    #[test]
    fn matches_sum_to_settlements() {
        for name in SWAP_FIXTURES {
            let tx = fixture(name);
            let mut agg: BTreeMap<(u16, u16, u16), (u64, u64)> = BTreeMap::new();
            for f in &tx.fills {
                let e = agg.entry((f.maker_id, f.maker_buy_spot, f.maker_sell_spot)).or_default();
                e.0 += f.atoms_of(f.maker_buy_spot);
                e.1 += f.atoms_of(f.maker_sell_spot);
            }
            let settled: BTreeMap<_, _> = tx
                .settlements
                .iter()
                .map(|s| ((s.maker_id, s.maker_buy_spot, s.maker_sell_spot), (s.maker_buy_atoms, s.maker_sell_atoms)))
                .collect();
            assert_eq!(agg, settled, "{name}");
        }
    }

    #[test]
    fn multi_fixtures_have_several_matches() {
        for name in SWAP_FIXTURES.iter().filter(|n| n.starts_with("multi")) {
            let tx = fixture(name);
            assert!(tx.fills.len() > 1, "{name}");
            let idx: Vec<u32> = tx.fills.iter().map(|f| f.event_index).collect();
            assert_eq!(idx, (0..tx.fills.len() as u32).collect::<Vec<_>>(), "{name}");
        }
    }

    #[test]
    fn truncated_log_is_an_error() {
        let mut data = vec![TAG_EVENT_LOG, 0, 0, 0, 0, 0, 0, 0];
        data.extend_from_slice(&KIND_SWAP.to_le_bytes());
        data.extend_from_slice(&32u32.to_le_bytes());
        data.extend_from_slice(&[0u8; 10]);
        let mut out = DecodedTx::default();
        assert!(matches!(decode_event_log(&data, &mut out, &mut Vec::new()), Err(DecodeError::Truncated { .. })));
    }

    #[test]
    fn unknown_kinds_are_counted_not_fatal() {
        let mut data = vec![TAG_EVENT_LOG, 0, 0, 0, 0, 0, 0, 0];
        data.extend_from_slice(&99u32.to_le_bytes());
        data.extend_from_slice(&4u32.to_le_bytes());
        data.extend_from_slice(&[1, 2, 3, 4]);
        let mut out = DecodedTx::default();
        decode_event_log(&data, &mut out, &mut Vec::new()).unwrap();
        assert_eq!(out.skipped_kinds, vec![99]);
    }
}
