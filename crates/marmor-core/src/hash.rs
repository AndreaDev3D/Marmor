//! Hash tables for geometry: the standard ones with a much faster hash. The standard hash resists
//! keys chosen to collide, which indices and coordinates are not. The order of iteration depends on
//! the keys alone, but nothing may build on it.

use std::hash::{BuildHasherDefault, Hasher};

pub type HashMap<K, V> = std::collections::HashMap<K, V, Build>;
pub type HashSet<T> = std::collections::HashSet<T, Build>;
pub type Build = BuildHasherDefault<Mix>;

/// A map with room for `n` entries.
pub fn map_for<K, V>(n: usize) -> HashMap<K, V> {
    HashMap::with_capacity_and_hasher(n, Build::default())
}

/// A set with room for `n` entries.
pub fn set_for<T>(n: usize) -> HashSet<T> {
    HashSet::with_capacity_and_hasher(n, Build::default())
}

/// Folds the full product of each word into the state, so that high bits (all that tells one
/// round coordinate from another) reach the low ones that pick the slot.
#[derive(Default, Clone, Copy)]
pub struct Mix(u64);

impl Mix {
    #[inline]
    fn add(&mut self, x: u64) {
        let p = u128::from(self.0 ^ x ^ 0x243f_6a88_85a3_08d3) * 0x9e37_79b9_7f4a_7c15;
        self.0 = (p as u64) ^ ((p >> 64) as u64);
    }
}

impl Hasher for Mix {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for c in bytes.chunks(8) {
            let mut b = [0u8; 8];
            b[..c.len()].copy_from_slice(c);
            self.add(u64::from_le_bytes(b));
        }
        self.add(bytes.len() as u64);
    }
    #[inline]
    fn write_u8(&mut self, x: u8) {
        self.add(u64::from(x));
    }
    #[inline]
    fn write_u16(&mut self, x: u16) {
        self.add(u64::from(x));
    }
    #[inline]
    fn write_u32(&mut self, x: u32) {
        self.add(u64::from(x));
    }
    #[inline]
    fn write_u64(&mut self, x: u64) {
        self.add(x);
    }
    #[inline]
    fn write_usize(&mut self, x: usize) {
        self.add(x as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasher, Hash};

    /// Neighbouring lattice cells and round coordinates must not share slots.
    #[test]
    fn keys_of_meshes_spread_over_the_slots() {
        fn worst<K: Hash>(keys: Vec<K>) -> usize {
            let slots = keys.len().next_power_of_two();
            let mut n = vec![0usize; slots];
            keys.iter().for_each(|k| n[Build::default().hash_one(k) as usize & (slots - 1)] += 1);
            n.into_iter().max().unwrap()
        }
        let grid = |f: fn(i32) -> f64| (0..16).flat_map(move |x| (0..16).flat_map(move |y| (0..16).map(move |z| [x, y, z].map(|v| f(v).to_bits())))).collect::<Vec<_>>();
        assert!(worst(grid(f64::from)) < 10);
        assert!(worst(grid(|v| f64::from(v) * 0.25 - 2.0)) < 10);
        assert!(worst((0..4096usize).map(|i| (i, i + 1)).collect()) < 10);
        assert!(worst((-2048..2048i64).map(|i| (i, -i, 3i64)).collect()) < 10);
        assert!(worst((0..4096).map(|i| format!("part {i}")).collect()) < 10);
    }
}
