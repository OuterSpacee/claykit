//! Deterministic hash maps: no random seeds, and iteration follows
//! insertion order, so results are identical on every platform (the bucket
//! layout of `std::collections::HashMap` depends on the pointer width and the
//! SIMD group size, which would make iteration order platform dependent).

use std::borrow::Borrow;
use std::hash::{Hash, Hasher};

#[derive(Default, Clone, Copy)]
pub struct FxHasher {
    hash: u64,
}

const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;

impl FxHasher {
    #[inline]
    fn add(&mut self, w: u64) {
        self.hash = (self.hash.rotate_left(5) ^ w).wrapping_mul(SEED);
    }
}

impl Hasher for FxHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut b = [0u8; 8];
            b[..chunk.len()].copy_from_slice(chunk);
            self.add(u64::from_le_bytes(b));
        }
    }
    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add(i as u64);
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add(i as u64);
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }
    #[inline]
    fn write_i64(&mut self, i: i64) {
        self.add(i as u64);
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }
    #[inline]
    fn finish(&self) -> u64 {
        // Final avalanche so that low bits are well mixed for hashbrown.
        let mut z = self.hash;
        z = (z ^ (z >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
        z ^ (z >> 33)
    }
}

fn hash_of<Q: Hash + ?Sized>(k: &Q) -> u64 {
    let mut h = FxHasher::default();
    k.hash(&mut h);
    h.finish()
}

const EMPTY: u32 = u32::MAX;

#[doc(hidden)]
pub struct Slot<K, V> {
    hash: u64,
    key: K,
    value: V,
}

/// Hash map with insertion-ordered iteration (removal moves the last entry
/// into the hole). Open addressing with linear probing over an index table.
pub struct FxHashMap<K, V> {
    entries: Vec<Slot<K, V>>,
    table: Vec<u32>,
}

impl<K: Clone, V: Clone> Clone for FxHashMap<K, V> {
    fn clone(&self) -> Self {
        FxHashMap {
            entries: self.entries.iter().map(|s| Slot { hash: s.hash, key: s.key.clone(), value: s.value.clone() }).collect(),
            table: self.table.clone(),
        }
    }
}

impl<K: std::fmt::Debug, V: std::fmt::Debug> std::fmt::Debug for FxHashMap<K, V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map().entries(self.entries.iter().map(|s| (&s.key, &s.value))).finish()
    }
}

impl<K, V> Default for FxHashMap<K, V> {
    fn default() -> Self {
        FxHashMap { entries: Vec::new(), table: Vec::new() }
    }
}

pub enum Entry<'a, K, V> {
    Occupied(&'a mut FxHashMap<K, V>, usize),
    Vacant(&'a mut FxHashMap<K, V>, u64, K),
}

impl<'a, K: Hash + Eq, V> Entry<'a, K, V> {
    pub fn or_insert_with<F: FnOnce() -> V>(self, f: F) -> &'a mut V {
        match self {
            Entry::Occupied(m, i) => &mut m.entries[i].value,
            Entry::Vacant(m, h, k) => {
                let i = m.push_new(h, k, f());
                &mut m.entries[i].value
            }
        }
    }
    pub fn or_insert(self, v: V) -> &'a mut V {
        self.or_insert_with(|| v)
    }
    pub fn and_modify<F: FnOnce(&mut V)>(self, f: F) -> Self {
        match self {
            Entry::Occupied(m, i) => {
                f(&mut m.entries[i].value);
                Entry::Occupied(m, i)
            }
            e => e,
        }
    }
}

impl<'a, K: Hash + Eq, V: Default> Entry<'a, K, V> {
    pub fn or_default(self) -> &'a mut V {
        self.or_insert_with(V::default)
    }
}

impl<K: Hash + Eq, V> FxHashMap<K, V> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_capacity(n: usize) -> Self {
        let mut m = Self::default();
        if n > 0 {
            m.entries.reserve(n);
            m.table = vec![EMPTY; (2 * n).next_power_of_two().max(8)];
        }
        m
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.table.fill(EMPTY);
    }
    #[inline]
    fn mask(&self) -> usize {
        self.table.len() - 1
    }
    /// Table position holding `key`, if present.
    fn find<Q: Hash + Eq + ?Sized>(&self, h: u64, key: &Q) -> Option<usize>
    where
        K: Borrow<Q>,
    {
        if self.table.is_empty() {
            return None;
        }
        let mask = self.mask();
        let mut i = h as usize & mask;
        loop {
            let e = self.table[i];
            if e == EMPTY {
                return None;
            }
            let s = &self.entries[e as usize];
            if s.hash == h && s.key.borrow() == key {
                return Some(i);
            }
            i = (i + 1) & mask;
        }
    }
    fn grow(&mut self) {
        let n = (self.table.len() * 2).max(8);
        self.table = vec![EMPTY; n];
        let mask = n - 1;
        for (idx, s) in self.entries.iter().enumerate() {
            let mut i = s.hash as usize & mask;
            while self.table[i] != EMPTY {
                i = (i + 1) & mask;
            }
            self.table[i] = idx as u32;
        }
    }
    fn push_new(&mut self, h: u64, key: K, value: V) -> usize {
        if (self.entries.len() + 1) * 2 > self.table.len() {
            self.grow();
        }
        let mask = self.mask();
        let mut i = h as usize & mask;
        while self.table[i] != EMPTY {
            i = (i + 1) & mask;
        }
        let idx = self.entries.len();
        self.table[i] = idx as u32;
        self.entries.push(Slot { hash: h, key, value });
        idx
    }
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let h = hash_of(&key);
        match self.find(h, &key) {
            Some(t) => Some(std::mem::replace(&mut self.entries[self.table[t] as usize].value, value)),
            None => {
                self.push_new(h, key, value);
                None
            }
        }
    }
    pub fn entry(&mut self, key: K) -> Entry<'_, K, V> {
        let h = hash_of(&key);
        match self.find(h, &key) {
            Some(t) => {
                let i = self.table[t] as usize;
                Entry::Occupied(self, i)
            }
            None => Entry::Vacant(self, h, key),
        }
    }
    pub fn get<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        self.find(hash_of(key), key).map(|t| &self.entries[self.table[t] as usize].value)
    }
    pub fn get_mut<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
    {
        match self.find(hash_of(key), key) {
            Some(t) => {
                let i = self.table[t] as usize;
                Some(&mut self.entries[i].value)
            }
            None => None,
        }
    }
    pub fn contains_key<Q: Hash + Eq + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.find(hash_of(key), key).is_some()
    }
    /// Empty table position `p` and close the probe gap behind it.
    fn unlink(&mut self, mut p: usize) {
        let mask = self.mask();
        self.table[p] = EMPTY;
        let mut j = p;
        loop {
            j = (j + 1) & mask;
            let e = self.table[j];
            if e == EMPTY {
                return;
            }
            let k = self.entries[e as usize].hash as usize & mask;
            // Move entry j back to p unless its home lies cyclically in (p, j].
            let home_between = if p <= j { p < k && k <= j } else { p < k || k <= j };
            if !home_between {
                self.table[p] = e;
                self.table[j] = EMPTY;
                p = j;
            }
        }
    }
    fn remove_index(&mut self, t: usize) -> (K, V) {
        let idx = self.table[t] as usize;
        self.unlink(t);
        let last = self.entries.len() - 1;
        if idx != last {
            // The last entry moves to `idx`: repoint its table slot.
            let mask = self.mask();
            let mut i = self.entries[last].hash as usize & mask;
            while self.table[i] as usize != last {
                i = (i + 1) & mask;
            }
            self.table[i] = idx as u32;
        }
        let s = self.entries.swap_remove(idx);
        (s.key, s.value)
    }
    pub fn remove<Q: Hash + Eq + ?Sized>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
    {
        self.find(hash_of(key), key).map(|t| self.remove_index(t).1)
    }
    pub fn retain<F: FnMut(&K, &mut V) -> bool>(&mut self, mut f: F) {
        let old = std::mem::take(&mut self.entries);
        self.clear();
        for mut s in old {
            if f(&s.key, &mut s.value) {
                self.push_new(s.hash, s.key, s.value);
            }
        }
    }
    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> + '_ {
        self.entries.iter().map(|s| (&s.key, &s.value))
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&K, &mut V)> + '_ {
        self.entries.iter_mut().map(|s| (&s.key, &mut s.value))
    }
    pub fn keys(&self) -> impl Iterator<Item = &K> + '_ {
        self.entries.iter().map(|s| &s.key)
    }
    pub fn values(&self) -> impl Iterator<Item = &V> + '_ {
        self.entries.iter().map(|s| &s.value)
    }
    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut V> + '_ {
        self.entries.iter_mut().map(|s| &mut s.value)
    }
}

impl<K: Hash + Eq, V> Extend<(K, V)> for FxHashMap<K, V> {
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, it: I) {
        for (k, v) in it {
            self.insert(k, v);
        }
    }
}

impl<K: Hash + Eq, V> FromIterator<(K, V)> for FxHashMap<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(it: I) -> Self {
        let mut m = Self::default();
        m.extend(it);
        m
    }
}

impl<K, V> IntoIterator for FxHashMap<K, V> {
    type Item = (K, V);
    type IntoIter = std::iter::Map<std::vec::IntoIter<Slot<K, V>>, fn(Slot<K, V>) -> (K, V)>;
    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter().map(|s| (s.key, s.value))
    }
}

impl<'a, K, V> IntoIterator for &'a FxHashMap<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = std::iter::Map<std::slice::Iter<'a, Slot<K, V>>, fn(&'a Slot<K, V>) -> (&'a K, &'a V)>;
    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter().map(|s| (&s.key, &s.value))
    }
}

impl<'a, K, V> IntoIterator for &'a mut FxHashMap<K, V> {
    type Item = (&'a K, &'a mut V);
    type IntoIter = std::iter::Map<std::slice::IterMut<'a, Slot<K, V>>, fn(&'a mut Slot<K, V>) -> (&'a K, &'a mut V)>;
    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter_mut().map(|s| (&s.key, &mut s.value))
    }
}

impl<K: Hash + Eq + Borrow<Q>, Q: Hash + Eq + ?Sized, V> std::ops::Index<&Q> for FxHashMap<K, V> {
    type Output = V;
    fn index(&self, k: &Q) -> &V {
        self.get(k).expect("key not in map")
    }
}

/// Insertion-ordered hash set.
#[derive(Clone, Debug)]
pub struct FxHashSet<K>(FxHashMap<K, ()>);

impl<K> Default for FxHashSet<K> {
    fn default() -> Self {
        FxHashSet(FxHashMap::default())
    }
}

impl<K: Hash + Eq> FxHashSet<K> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_capacity(n: usize) -> Self {
        FxHashSet(FxHashMap::with_capacity(n))
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn clear(&mut self) {
        self.0.clear()
    }
    /// Returns true if the value was not present.
    pub fn insert(&mut self, k: K) -> bool {
        let h = hash_of(&k);
        if self.0.find(h, &k).is_some() {
            return false;
        }
        self.0.push_new(h, k, ());
        true
    }
    pub fn contains<Q: Hash + Eq + ?Sized>(&self, k: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.0.contains_key(k)
    }
    pub fn remove<Q: Hash + Eq + ?Sized>(&mut self, k: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.0.remove(k).is_some()
    }
    pub fn retain<F: FnMut(&K) -> bool>(&mut self, mut f: F) {
        self.0.retain(|k, _| f(k))
    }
    pub fn iter(&self) -> impl Iterator<Item = &K> + '_ {
        self.0.keys()
    }
}

impl<K: Hash + Eq> Extend<K> for FxHashSet<K> {
    fn extend<I: IntoIterator<Item = K>>(&mut self, it: I) {
        for k in it {
            self.insert(k);
        }
    }
}

impl<K: Hash + Eq> FromIterator<K> for FxHashSet<K> {
    fn from_iter<I: IntoIterator<Item = K>>(it: I) -> Self {
        let mut s = Self::default();
        s.extend(it);
        s
    }
}

impl<K> IntoIterator for FxHashSet<K> {
    type Item = K;
    type IntoIter = std::iter::Map<std::vec::IntoIter<Slot<K, ()>>, fn(Slot<K, ()>) -> K>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.entries.into_iter().map(|s| s.key)
    }
}

impl<'a, K> IntoIterator for &'a FxHashSet<K> {
    type Item = &'a K;
    type IntoIter = std::iter::Map<std::slice::Iter<'a, Slot<K, ()>>, fn(&'a Slot<K, ()>) -> &'a K>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.entries.iter().map(|s| &s.key)
    }
}

pub fn map<K: Hash + Eq, V>() -> FxHashMap<K, V> {
    FxHashMap::new()
}
pub fn map_cap<K: Hash + Eq, V>(n: usize) -> FxHashMap<K, V> {
    FxHashMap::with_capacity(n)
}
pub fn set<K: Hash + Eq>() -> FxHashSet<K> {
    FxHashSet::new()
}

/// Undirected edge key.
#[inline]
pub fn ekey(a: u32, b: u32) -> (u32, u32) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

/// Format a number compactly for human-readable output: up to `sig` significant
/// digits, no trailing zeros, never "-0".
pub fn fmt_num(v: f64) -> String {
    fmt_sig(v, 6)
}

pub fn fmt_sig(v: f64, sig: usize) -> String {
    if !v.is_finite() {
        return format!("{}", v);
    }
    if v == 0.0 {
        return "0".to_string();
    }
    let a = v.abs();
    let mag = crate::math::m::floor(crate::math::m::log10(a)) as i32;
    if !(-5..=15).contains(&mag) {
        let s = format!("{:.*e}", sig.saturating_sub(1), v);
        return s;
    }
    let decimals = (sig as i32 - 1 - mag).max(0) as usize;
    let mut s = format!("{:.*}", decimals, v);
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        s = "0".into();
    }
    s
}

/// Round to `sig` significant digits (for human-facing reports).
pub fn round_sig(v: f64, sig: i32) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return if v == 0.0 { 0.0 } else { v };
    }
    let mag = crate::math::m::floor(crate::math::m::log10(v.abs())) as i32;
    let p = crate::math::m::pow(10.0, (sig - 1 - mag) as f64);
    let r = crate::math::m::round(v * p) / p;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}
