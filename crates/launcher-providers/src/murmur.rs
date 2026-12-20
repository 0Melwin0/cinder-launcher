//! CurseForge file fingerprints: MurmurHash2 (seed 1) over the file with
//! whitespace bytes (tab, LF, CR, space) removed. Used to recognise files
//! already in an instance.

pub fn fingerprint(data: &[u8]) -> u32 {
    let normalized: Vec<u8> = data.iter().copied().filter(|b| !matches!(b, 9 | 10 | 13 | 32)).collect();
    murmur2(&normalized, 1)
}

pub fn murmur2(data: &[u8], seed: u32) -> u32 {
    const M: u32 = 0x5bd1_e995;
    let len = data.len() as u32;
    let mut h = seed ^ len;
    let (chunks, tail) = data.as_chunks::<4>();
    for c in chunks {
        let mut k = u32::from_le_bytes(*c);
        k = k.wrapping_mul(M);
        k ^= k >> 24;
        k = k.wrapping_mul(M);
        h = h.wrapping_mul(M);
        h ^= k;
    }
    if tail.len() >= 3 {
        h ^= (tail[2] as u32) << 16;
    }
    if tail.len() >= 2 {
        h ^= (tail[1] as u32) << 8;
    }
    if !tail.is_empty() {
        h ^= tail[0] as u32;
        h = h.wrapping_mul(M);
    }
    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^= h >> 15;
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values() {
        // Reference values from the canonical MurmurHash2 implementation.
        assert_eq!(murmur2(b"", 1), 0x5bd1_5e36);
        // Whitespace doesn't change a fingerprint.
        assert_eq!(fingerprint(b"a b\tc\r\nd"), fingerprint(b"abcd"));
    }
}
