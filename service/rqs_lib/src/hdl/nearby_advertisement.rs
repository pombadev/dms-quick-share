//! What this computer says over Bluetooth so phones without a shared network can find it.
//!
//! The format was worked out by open-quickshare (GPL-3.0), which this follows.

use rand::RngCore;
use sha2::{Digest, Sha256};

use super::bluetooth::SERVICE_ID_HASH;

const SERVICE_ID: &[u8] = b"NearbySharing";
const NO_BLUETOOTH_ADDRESS: [u8; 6] = [0; 6];
const FILTER_BYTES: usize = 10;
const FILTER_ROUNDS: i32 = 5;
const HASH_BYTES: usize = 4;

/// Everything about this computer, in the same form a phone uses.
///
/// `endpoint_info` has to be the very same that's said on the network, or phones list this computer
/// twice. The Bluetooth address is left out, so phones don't try an older way that isn't supported.
pub fn full_advertisement(endpoint_id: [u8; 4], endpoint_info: &[u8], channel: Option<u16>) -> Vec<u8> {
    const INNER_VERSION: u8 = 0x23;
    const OUTER_VERSION: u8 = 0x48;
    let mut inner = vec![INNER_VERSION];
    inner.extend_from_slice(&SERVICE_ID_HASH);
    inner.extend_from_slice(&endpoint_id);
    inner.push(endpoint_info.len() as u8);
    inner.extend_from_slice(endpoint_info);
    inner.extend_from_slice(&NO_BLUETOOTH_ADDRESS);
    inner.extend_from_slice(&[0, 0]);

    let mut bytes = vec![OUTER_VERSION];
    bytes.extend_from_slice(&SERVICE_ID_HASH);
    bytes.extend_from_slice(&(inner.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&inner);
    bytes.extend_from_slice(&rand::random::<[u8; 2]>());
    match channel {
        Some(channel) => {
            bytes.push(1);
            bytes.extend_from_slice(&channel.to_be_bytes());
        }
        None => bytes.push(0),
    }
    bytes
}

/// The short version for phones that can't receive the full one. It only says that Quick Share is
/// here; the phone then connects and reads the rest.
pub fn short_advertisement(full: &[u8], is_full_sent_too: bool, channel: Option<u16>) -> Vec<u8> {
    const VERSION_WITH_ONE_SLOT: u8 = 0x41;
    const FULL_IS_SENT_TOO: u8 = 0x10;
    let mut noise = [0; 128];
    rand::rng().fill_bytes(&mut noise);

    let mut bytes = vec![VERSION_WITH_ONE_SLOT | if is_full_sent_too { FULL_IS_SENT_TOO } else { 0 }];
    bytes.extend_from_slice(&filter(&[&noise, SERVICE_ID]));
    let seed = &Sha256::digest(noise)[..HASH_BYTES];
    bytes.extend_from_slice(&Sha256::digest([seed, full].concat())[..HASH_BYTES]);
    if let Some(channel) = channel {
        bytes.extend_from_slice(&channel.to_be_bytes());
    }
    bytes
}

/// A Bloom filter: phones look up "NearbySharing" in it before they bother to connect.
fn filter(entries: &[&[u8]]) -> [u8; FILTER_BYTES] {
    let mut bytes = [0; FILTER_BYTES];
    for entry in entries {
        for position in filter_positions(entry) {
            bytes[position / 8] |= 1 << (position % 8);
        }
    }
    bytes
}

fn filter_positions(entry: &[u8]) -> impl Iterator<Item = usize> {
    let hash = murmur3_low(entry);
    let (first, second) = (hash as i32, (hash >> 32) as i32);
    (1..=FILTER_ROUNDS).map(move |round| {
        let combined = first.wrapping_add(round.wrapping_mul(second));
        let positive = if combined < 0 { !combined } else { combined };
        positive as usize % (FILTER_BYTES * 8)
    })
}

/// The lower half of MurmurHash3_x64_128 with seed 0
fn murmur3_low(data: &[u8]) -> u64 {
    const C1: u64 = 0x87c3_7b91_1142_53d5;
    const C2: u64 = 0x4cf5_ad43_2745_937f;
    let mix_first = |k: u64| k.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
    let mix_second = |k: u64| k.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
    let half = |bytes: &[u8]| {
        let mut padded = [0; 8];
        padded[..bytes.len()].copy_from_slice(bytes);
        u64::from_le_bytes(padded)
    };
    let finish = |mut k: u64| {
        k = (k ^ k >> 33).wrapping_mul(0xff51_afd7_ed55_8ccd);
        k = (k ^ k >> 33).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        k ^ k >> 33
    };

    let (mut h1, mut h2) = (0u64, 0u64);
    let blocks = data.chunks_exact(16);
    let rest = blocks.remainder();
    for block in blocks {
        h1 = (h1 ^ mix_first(half(&block[..8]))).rotate_left(27).wrapping_add(h2);
        h1 = h1.wrapping_mul(5).wrapping_add(0x52dc_e729);
        h2 = (h2 ^ mix_second(half(&block[8..]))).rotate_left(31).wrapping_add(h1);
        h2 = h2.wrapping_mul(5).wrapping_add(0x3849_5ab5);
    }
    let (low, high) = rest.split_at(rest.len().min(8));
    h2 ^= mix_second(half(high));
    h1 ^= mix_first(half(low));

    h1 ^= data.len() as u64;
    h2 ^= data.len() as u64;
    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);
    finish(h1).wrapping_add(finish(h2))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made with the original C++ code by open-quickshare
    #[test]
    fn hashes_match_the_original() {
        assert_eq!(murmur3_low(b""), 0);
        assert_eq!(murmur3_low(b"NearbySharing"), 0x7985_79c2_52d5_fe64);
        assert_eq!(murmur3_low(b"ELEMENT_1"), 0x519f_d3f0_18f6_5142);
    }

    #[test]
    fn filters_match_the_original() {
        let sixteen: Vec<u8> = (0..16).collect();
        assert_eq!(filter(&[b"NearbySharing"]), [0x20, 0, 0, 0x10, 2, 0, 0, 3, 0, 0]);
        assert_eq!(
            filter(&[&sixteen, b"NearbySharing"]),
            [0x60, 4, 0, 0x10, 2, 4, 0, 0x8b, 0, 0]
        );
    }

    #[test]
    fn the_short_version_fits_in_every_advertisement() {
        const MOST_THAT_OLD_BLUETOOTH_CARRIES: usize = 31 - 4;
        let full = full_advertisement(*b"AB12", &[7; 40], Some(0x91));
        let short = short_advertisement(&full, true, Some(0x91));
        assert_eq!((short.len(), short[0]), (17, 0x51));
        assert!(short.len() <= MOST_THAT_OLD_BLUETOOTH_CARRIES);
        assert_eq!(short_advertisement(&full, false, None)[0], 0x41);
        assert!(filter_positions(SERVICE_ID).all(|it| short[1 + it / 8] & 1 << (it % 8) != 0));
    }

    #[test]
    fn the_full_version_ends_with_the_channel() {
        let with = full_advertisement(*b"AB12", &[7; 40], Some(0x91));
        assert_eq!(with[with.len() - 3..], [1, 0, 0x91]);
        assert_eq!(with[12..16], *b"AB12");
        assert_eq!(full_advertisement(*b"AB12", &[7; 40], None).last(), Some(&0));
    }
}
