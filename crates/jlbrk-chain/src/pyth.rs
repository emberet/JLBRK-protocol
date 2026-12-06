//! SOL/USD from Pyth's push-oracle price feed account, read over our own RPC
//! (no Hermes key needed; the account exists on devnet and mainnet).

use solana_pubkey::Pubkey;

use crate::programs::PYTH_RECEIVER;
use crate::rpc::{Rpc, RpcError};

/// `PriceUpdateV2` discriminator: `sha256("account:PriceUpdateV2")[..8]`.
fn discriminator() -> [u8; 8] {
    crate::programs::anchor_account_discriminator("PriceUpdateV2")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PythPrice {
    pub feed_id: [u8; 32],
    pub price: i64,
    pub conf: u64,
    pub exponent: i32,
    pub publish_time: i64,
    pub posted_slot: u64,
    pub fully_verified: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum PythError {
    #[error(transparent)]
    Rpc(#[from] RpcError),
    #[error("price account {0} does not exist")]
    Missing(Pubkey),
    #[error("price account is not owned by the Pyth receiver program")]
    WrongOwner,
    #[error("not a PriceUpdateV2 account")]
    Layout,
    #[error("feed id does not match the configured SOL/USD feed")]
    WrongFeed,
    #[error("price is only partially verified")]
    Unverified,
    #[error("price is {age}s old, above the {max}s limit")]
    Stale { age: i64, max: i64 },
    #[error("price {0} is not positive")]
    NonPositive(i64),
    #[error("confidence interval is too wide ({conf} vs price {price})")]
    Uncertain { price: i64, conf: u64 },
}

pub fn parse(data: &[u8]) -> Result<PythPrice, PythError> {
    if data.len() < 8 + 32 + 1 || data[..8] != discriminator() {
        return Err(PythError::Layout);
    }
    let mut o = 8 + 32; // discriminator, write authority
    let fully_verified = match data[o] {
        0 => {
            o += 2; // Partial { num_signatures: u8 }
            false
        }
        1 => {
            o += 1;
            true
        }
        _ => return Err(PythError::Layout),
    };
    let take = |o: &mut usize, n: usize| -> Result<&[u8], PythError> {
        let s = data.get(*o..*o + n).ok_or(PythError::Layout)?;
        *o += n;
        Ok(s)
    };
    let mut feed_id = [0u8; 32];
    feed_id.copy_from_slice(take(&mut o, 32)?);
    let i64_at = |o: &mut usize| -> Result<i64, PythError> {
        Ok(i64::from_le_bytes(take(o, 8)?.try_into().unwrap()))
    };
    let price = i64_at(&mut o)?;
    let conf = u64::from_le_bytes(take(&mut o, 8)?.try_into().unwrap());
    let exponent = i32::from_le_bytes(take(&mut o, 4)?.try_into().unwrap());
    let publish_time = i64_at(&mut o)?;
    let _prev_publish_time = i64_at(&mut o)?;
    let _ema_price = i64_at(&mut o)?;
    let _ema_conf = take(&mut o, 8)?;
    let posted_slot = u64::from_le_bytes(take(&mut o, 8)?.try_into().unwrap());
    Ok(PythPrice {
        feed_id,
        price,
        conf,
        exponent,
        publish_time,
        posted_slot,
        fully_verified,
    })
}

impl PythPrice {
    /// The price as USD ×1e8 (the fixed point jlbrk-fixed uses), rounded down.
    pub fn usd_e8(&self) -> Option<u64> {
        let p = u128::try_from(self.price).ok()?;
        let shift = self.exponent + 8;
        let v = if shift >= 0 {
            p.checked_mul(10u128.checked_pow(shift as u32)?)?
        } else {
            p / 10u128.checked_pow((-shift) as u32)?
        };
        u64::try_from(v).ok()
    }

    pub fn check(
        &self,
        feed_id: &[u8; 32],
        now_unix: i64,
        max_age_secs: i64,
    ) -> Result<u64, PythError> {
        if self.feed_id != *feed_id {
            return Err(PythError::WrongFeed);
        }
        if !self.fully_verified {
            return Err(PythError::Unverified);
        }
        let age = now_unix - self.publish_time;
        if age > max_age_secs {
            return Err(PythError::Stale {
                age,
                max: max_age_secs,
            });
        }
        if self.price <= 0 {
            return Err(PythError::NonPositive(self.price));
        }
        // Refuse a price whose 1-sigma band is wider than 2% of it.
        if u128::from(self.conf) * 50 > self.price as u128 {
            return Err(PythError::Uncertain {
                price: self.price,
                conf: self.conf,
            });
        }
        self.usd_e8().ok_or(PythError::NonPositive(self.price))
    }
}

pub async fn sol_usd_e8(
    rpc: &Rpc,
    account: &Pubkey,
    feed_id: &[u8; 32],
    now_unix: i64,
    max_age_secs: i64,
) -> Result<(u64, PythPrice), PythError> {
    let a = rpc
        .account(account)
        .await?
        .ok_or(PythError::Missing(*account))?;
    if a.owner != PYTH_RECEIVER {
        return Err(PythError::WrongOwner);
    }
    let p = parse(&a.data)?;
    let v = p.check(feed_id, now_unix, max_age_secs)?;
    Ok((v, p))
}

pub fn feed_id_from_hex(s: &str) -> Option<[u8; 32]> {
    let s = s.strip_prefix("0x").unwrap_or(s);
    if s.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(verified: bool, price: i64, conf: u64, expo: i32, t: i64) -> Vec<u8> {
        let mut d = discriminator().to_vec();
        d.extend_from_slice(&[7; 32]);
        if verified {
            d.push(1);
        } else {
            d.extend_from_slice(&[0, 3]);
        }
        d.extend_from_slice(&[0xef; 32]);
        d.extend_from_slice(&price.to_le_bytes());
        d.extend_from_slice(&conf.to_le_bytes());
        d.extend_from_slice(&expo.to_le_bytes());
        d.extend_from_slice(&t.to_le_bytes());
        d.extend_from_slice(&(t - 1).to_le_bytes());
        d.extend_from_slice(&price.to_le_bytes());
        d.extend_from_slice(&conf.to_le_bytes());
        d.extend_from_slice(&123u64.to_le_bytes());
        d
    }

    #[test]
    fn parses_and_normalizes_to_e8() {
        let p = parse(&sample(true, 14_523_456_789, 5_000_000, -8, 1_000)).unwrap();
        assert_eq!((p.posted_slot, p.usd_e8()), (123, Some(14_523_456_789)));
        let p = parse(&sample(true, 1_452_345, 100, -4, 1_000)).unwrap();
        assert_eq!(p.usd_e8(), Some(14_523_450_000));
        let p = parse(&sample(true, 145_234_567_891, 100, -9, 1_000)).unwrap();
        assert_eq!(p.usd_e8(), Some(14_523_456_789));
    }

    #[test]
    fn refuses_stale_unverified_wrong_feed_and_wide_prices() {
        let feed = [0xef; 32];
        let ok = parse(&sample(true, 15_000_000_000, 1_000_000, -8, 1_000)).unwrap();
        assert_eq!(ok.check(&feed, 1_030, 60).unwrap(), 15_000_000_000);
        assert!(matches!(
            ok.check(&feed, 1_061, 60),
            Err(PythError::Stale { age: 61, .. })
        ));
        assert!(matches!(
            ok.check(&[0; 32], 1_000, 60),
            Err(PythError::WrongFeed)
        ));
        let partial = parse(&sample(false, 15_000_000_000, 1, -8, 1_000)).unwrap();
        assert!(matches!(
            partial.check(&feed, 1_000, 60),
            Err(PythError::Unverified)
        ));
        let wide = parse(&sample(true, 15_000_000_000, 400_000_000, -8, 1_000)).unwrap();
        assert!(matches!(
            wide.check(&feed, 1_000, 60),
            Err(PythError::Uncertain { .. })
        ));
        assert!(matches!(parse(&[0; 40]), Err(PythError::Layout)));
    }

    #[test]
    fn feed_ids_parse_from_hex() {
        let id =
            feed_id_from_hex("ef0d8b6fda2ceba41da15d4095d1da392a0d2f8ed0c6c7bc0f4cfac8c280b56d")
                .unwrap();
        assert_eq!((id[0], id[31]), (0xef, 0x6d));
        assert!(feed_id_from_hex("abc").is_none());
    }
}
