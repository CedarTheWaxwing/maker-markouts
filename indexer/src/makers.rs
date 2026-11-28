//! Flint maker accounts: who controls each numeric maker ID.
//!
//! Layout (from the IDL, checked against mainnet on 2026-11-25): 8 byte
//! discriminator, makerId u16, admin pubkey, withdrawAuthority pubkey,
//! quotingAuthorities [pubkey; 32] (unused slots are all zeros), reserved [u8; 64].

use serde::Serialize;

pub const MAKER_DISCRIMINATOR: [u8; 8] = [0x87, 0x8c, 0x24, 0x0f, 0xd7, 0x17, 0xf3, 0x9d];
const MAKER_LEN: usize = 8 + 2 + 32 + 32 + 32 * 32 + 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MakerAccount {
    pub maker_id: u16,
    pub account: String,
    pub admin: String,
    pub withdraw_authority: String,
    pub quoting_authorities: Vec<String>,
}

pub fn parse_maker(account: &str, data: &[u8]) -> Option<MakerAccount> {
    if data.len() < MAKER_LEN || data[..8] != MAKER_DISCRIMINATOR {
        return None;
    }
    let key = |at: usize| bs58::encode(&data[at..at + 32]).into_string();
    let quoting = (0..32)
        .map(|i| 74 + 32 * i)
        .filter(|&at| data[at..at + 32].iter().any(|&b| b != 0))
        .map(key)
        .collect();
    Some(MakerAccount {
        maker_id: u16::from_le_bytes([data[8], data[9]]),
        account: account.to_string(),
        admin: key(10),
        withdraw_authority: key(42),
        quoting_authorities: quoting,
    })
}

/// Roles a wallet holds on a maker, for the lookup.
pub fn roles_of(m: &MakerAccount, wallet: &str) -> Vec<&'static str> {
    let mut roles = Vec::new();
    if m.admin == wallet {
        roles.push("admin");
    }
    if m.withdraw_authority == wallet {
        roles.push("withdraw authority");
    }
    if m.quoting_authorities.iter().any(|q| q == wallet) {
        roles.push("quoting key");
    }
    roles
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(id: u16, admin: u8, quoters: &[u8]) -> Vec<u8> {
        let mut d = vec![0u8; MAKER_LEN];
        d[..8].copy_from_slice(&MAKER_DISCRIMINATOR);
        d[8..10].copy_from_slice(&id.to_le_bytes());
        d[10..42].fill(admin);
        d[42..74].fill(admin);
        for (i, q) in quoters.iter().enumerate() {
            d[74 + 32 * i..106 + 32 * i].fill(*q);
        }
        d
    }

    #[test]
    fn parses_ids_keys_and_skips_empty_slots() {
        let m = parse_maker("acct", &sample(9, 7, &[1, 2])).unwrap();
        assert_eq!(m.maker_id, 9);
        assert_eq!(m.admin, bs58::encode([7u8; 32]).into_string());
        assert_eq!(m.quoting_authorities.len(), 2);
        assert_eq!(roles_of(&m, &m.admin.clone()), vec!["admin", "withdraw authority"]);
        assert_eq!(roles_of(&m, &bs58::encode([2u8; 32]).into_string()), vec!["quoting key"]);
        assert!(roles_of(&m, "nobody").is_empty());
    }

    #[test]
    fn rejects_other_accounts() {
        let mut d = sample(1, 1, &[]);
        d[0] = 0;
        assert!(parse_maker("x", &d).is_none());
        assert!(parse_maker("x", &d[..100]).is_none());
    }
}
