//! Fast Rust-side `pg_trgm`-compatible `word_similarity` and SQL `ILIKE`
//! pre-filtering for the Recall content lane.
//!
//! Why this exists (issue #80):
//!
//! PostgreSQL's `pg_trgm` `word_similarity(query, body)` has two compounding
//! pathologies on live corpora (~15k chunks, 198 MB TOAST):
//! 1. An `N`-branch `c.body ILIKE $6 OR ... OR c.body ILIKE $N` predicate
//!    detoasts and decompresses `c.body` up to `N` times per chunk (76k–90k
//!    shared buffer hits and 1.0–2.9 s on 28–50 term queries).
//! 2. `pg_trgm`'s `calc_word_similarity` recomputes query trigrams on every
//!    row and scans windows without knowing the caller's `min_similarity`
//!    floor, scaling roughly as `O(|T(query)| * |L(body)|)`: ~0.30 ms/chunk
//!    for a 27-char query, ~0.74 ms/chunk for 180 chars, and ~1.41 ms/chunk
//!    for 350 chars — 6 to 15 CPU-seconds across 5,700–7,000 matching chunks.
//!
//! Here we extract the same word-padded trigrams (`KEEPONLYALNUM`,
//! `IGNORECASE`), pack each `[char; 3]` losslessly into a `u64` (3 * 21 bits),
//! compress the body into alternating matching/non-matching runs with dense
//! integer IDs, and prune with a strict `O(|L(body)|)` two-pointer fixed-point
//! sweep before running the exact window check only on surviving starting runs:
//!
//! ```text
//! sim(l, r) = U_in1 / (N1 + U_not1) >= cutoff
//!   ==> U_not1 <= max_in1 / cutoff - N1
//! ```
//!
//! Every surviving candidate is still hydrated and verified by PostgreSQL's
//! own `word_similarity($1, c.body)` and `ILIKE` inside the same transaction,
//! guaranteeing bit-for-bit identical scores, ordering, and operator scope.

use regex::Regex;
use std::collections::HashMap;

/// Pack a 3-char trigram losslessly into 63 bits (`char` is 21 bits).
#[inline]
fn pack_trgm(a: char, b: char, c: char) -> u64 {
    ((a as u64) << 42) | ((b as u64) << 21) | (c as u64)
}

/// Pack an ASCII byte trigram losslessly using the exact same layout as
/// [`pack_trgm`] so ASCII and Unicode paths share one key space.
#[inline]
fn pack_ascii_trgm(a: u8, b: u8, c: u8) -> u64 {
    ((a as u64) << 42) | ((b as u64) << 21) | (c as u64)
}

#[inline]
fn hash_u64(mut x: u64) -> usize {
    // SplitMix64 finalizer: cheap, high-entropy dispersion for open addressing.
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (x ^ (x >> 31)) as usize
}

/// Precompiled query trigram index built once per recall request.
pub(crate) struct QueryTrigrams {
    /// Open-addressed map `trgm_key -> query_id (0..len)` for L1-resident O(1)
    /// lookup. Empty slots hold `u64::MAX` (impossible for valid 63-bit keys).
    keys: Vec<u64>,
    ids: Vec<u16>,
    mask: usize,
    len: usize,
    /// True when the query contains any non-ASCII alphanumeric character.
    has_non_ascii_alnum: bool,
}

impl QueryTrigrams {
    pub(crate) fn new(query: &str) -> Self {
        let mut unique: HashMap<u64, u16> = HashMap::new();
        let has_non_ascii_alnum = query.chars().any(|c| !c.is_ascii() && c.is_alphanumeric());
        let mut word_buf = Vec::with_capacity(32);
        emit_trigrams(query, &mut word_buf, |key| {
            let next_id = unique.len();
            if next_id < u16::MAX as usize {
                unique.entry(key).or_insert(next_id as u16);
            }
        });
        let len = unique.len();
        let cap = (len.saturating_mul(4)).max(16).next_power_of_two();
        let mask = cap - 1;
        let mut keys = vec![u64::MAX; cap];
        let mut ids = vec![0u16; cap];
        for (key, id) in unique {
            let mut slot = hash_u64(key) & mask;
            while keys[slot] != u64::MAX {
                slot = (slot + 1) & mask;
            }
            keys[slot] = key;
            ids[slot] = id;
        }
        Self {
            keys,
            ids,
            mask,
            len,
            has_non_ascii_alnum,
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    pub(crate) fn has_non_ascii_alnum(&self) -> bool {
        self.has_non_ascii_alnum
    }

    #[inline]
    fn lookup(&self, key: u64) -> Option<u16> {
        let mut slot = hash_u64(key) & self.mask;
        loop {
            let stored = self.keys[slot];
            if stored == key {
                return Some(self.ids[slot]);
            }
            if stored == u64::MAX {
                return None;
            }
            slot = (slot + 1) & self.mask;
        }
    }
}

/// Emit `pg_trgm` (`KEEPONLYALNUM`, `IGNORECASE`) trigrams for `text` in
/// document order, with duplicates preserved.
///
/// Each alphanumeric word `w[0..L]` is padded as `"  " + w + " "`:
/// - `L == 1`: `"  w0"`, `" w0 "`
/// - `L >= 2`: `"  w0"`, `" w0w1"`, `w[i..i+3]`, `"w[L-2]w[L-1] "`
///
/// Uses an ASCII byte fast path per word even when the document contains
/// non-ASCII punctuation (such as markdown em-dashes `—` or arrows `→`),
/// falling back to Unicode `char::is_alphanumeric` / `to_lowercase` only for
/// words that touch a non-ASCII byte.
fn emit_trigrams(text: &str, word_buf: &mut Vec<char>, mut emit: impl FnMut(u64)) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0;

    while i < n {
        let b = bytes[i];
        if b < 0x80 {
            if !b.is_ascii_alphanumeric() {
                i += 1;
                continue;
            }
            let start = i;
            i += 1;
            while i < n && bytes[i] < 0x80 && bytes[i].is_ascii_alphanumeric() {
                i += 1;
            }
            // If this ASCII prefix is immediately followed by a non-ASCII
            // alphanumeric (e.g. `café`), handle the full word via UTF-8 chars.
            if i < n && bytes[i] >= 0x80 {
                let next_ch = text[i..].chars().next().expect("valid UTF-8 char");
                if next_ch.is_alphanumeric() {
                    word_buf.clear();
                    for &ab in &bytes[start..i] {
                        word_buf.push(ab.to_ascii_lowercase() as char);
                    }
                    let mut chars = text[i..].char_indices();
                    let mut end_offset = 0usize;
                    for (off, ch) in &mut chars {
                        if ch.is_alphanumeric() {
                            // Match glibc `towlower` 1-to-1 char mapping (e.g. U+0130 `İ` -> `i`)
                            // so trigram counts agree with PostgreSQL `pg_trgm` under en_US.UTF-8.
                            word_buf.push(ch.to_lowercase().next().unwrap_or(ch));
                            end_offset = off + ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                    i += end_offset;
                    emit_word_chars(word_buf, &mut emit);
                    continue;
                }
            }
            let len = i - start;
            let c0 = bytes[start].to_ascii_lowercase();
            emit(pack_ascii_trgm(b' ', b' ', c0));
            if len == 1 {
                emit(pack_ascii_trgm(b' ', c0, b' '));
            } else {
                let c1 = bytes[start + 1].to_ascii_lowercase();
                emit(pack_ascii_trgm(b' ', c0, c1));
                let mut prev2 = c0;
                let mut prev1 = c1;
                for &wb in &bytes[start + 2..i] {
                    let cur = wb.to_ascii_lowercase();
                    emit(pack_ascii_trgm(prev2, prev1, cur));
                    prev2 = prev1;
                    prev1 = cur;
                }
                emit(pack_ascii_trgm(prev2, prev1, b' '));
            }
        } else {
            let ch = text[i..].chars().next().expect("valid UTF-8 char");
            if !ch.is_alphanumeric() {
                i += ch.len_utf8();
                continue;
            }
            word_buf.clear();
            let mut end_offset = 0usize;
            for (off, c) in text[i..].char_indices() {
                if c.is_alphanumeric() {
                    word_buf.push(c.to_lowercase().next().unwrap_or(c));
                    end_offset = off + c.len_utf8();
                } else {
                    break;
                }
            }
            i += end_offset;
            emit_word_chars(word_buf, &mut emit);
        }
    }
}

#[inline]
fn emit_word_chars(word: &[char], emit: &mut impl FnMut(u64)) {
    let len = word.len();
    let c0 = word[0];
    emit(pack_trgm(' ', ' ', c0));
    if len == 1 {
        emit(pack_trgm(' ', c0, ' '));
    } else {
        let c1 = word[1];
        emit(pack_trgm(' ', c0, c1));
        for w in word.windows(3) {
            emit(pack_trgm(w[0], w[1], w[2]));
        }
        emit(pack_trgm(word[len - 2], word[len - 1], ' '));
    }
}

/// Reusable scratch buffers so scoring thousands of chunks performs zero
/// per-chunk heap allocations in the steady state.
pub(crate) struct WordSimScratch {
    /// Flattened matching query trigram IDs across all matching runs.
    match_ids: Vec<u16>,
    /// Raw non-matching trigram keys between matching runs (Pass 0).
    gap_raw_keys: Vec<u64>,
    /// Dense non-matching trigram IDs `0..unique_not1` (Pass 1+).
    gap_ids: Vec<u32>,
    /// Start offsets in `match_ids` for each matching run (`num_runs + 1`).
    match_offsets: Vec<u32>,
    /// Start offsets in `gap_raw_keys` / `gap_ids` for each gap (`num_runs`;
    /// gap `r` between run `r` and `r + 1` is `gap_offsets[r]..gap_offsets[r + 1]`).
    gap_offsets: Vec<u32>,
    /// Per-run upper bound `u_in1(l, r(l, budget))` from the latest O(N) sweep.
    run_max_in1: Vec<u32>,
    /// Stamp array indexed by query trigram ID (`0..query.len()`).
    in1_stamps: Vec<u32>,
    /// Stamp array indexed by dense non-match ID (`0..unique_not1`).
    not1_stamps: Vec<u32>,
    /// Reference counts for the O(N) two-pointer sweep (`0..query.len()`).
    in1_cnt: Vec<u32>,
    /// Reference counts for the O(N) two-pointer sweep (`0..unique_not1`).
    not1_cnt: Vec<u32>,
    /// Reusable open-addressed table mapping raw `u64` non-match key -> dense `u32` ID.
    intern_keys: Vec<u64>,
    intern_vals: Vec<u32>,
    intern_stamps: Vec<u32>,
    intern_epoch: u32,
    epoch: u32,
    /// Reusable buffer for words containing non-ASCII alphanumerics.
    word_buf: Vec<char>,
}

impl WordSimScratch {
    pub(crate) fn new(query_trgm_count: usize) -> Self {
        Self {
            match_ids: Vec::with_capacity(256),
            gap_raw_keys: Vec::with_capacity(2048),
            gap_ids: Vec::with_capacity(2048),
            match_offsets: Vec::with_capacity(128),
            gap_offsets: Vec::with_capacity(128),
            run_max_in1: Vec::with_capacity(128),
            in1_stamps: vec![0; query_trgm_count],
            not1_stamps: Vec::with_capacity(1024),
            in1_cnt: vec![0; query_trgm_count],
            not1_cnt: Vec::with_capacity(1024),
            intern_keys: vec![0; 4096],
            intern_vals: vec![0; 4096],
            intern_stamps: vec![0; 4096],
            intern_epoch: 0,
            epoch: 0,
            word_buf: Vec::with_capacity(32),
        }
    }

    #[inline]
    fn next_epoch(&mut self) -> u32 {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.in1_stamps.fill(0);
            self.not1_stamps.fill(0);
            self.epoch = 1;
        }
        self.epoch
    }

    #[inline]
    fn next_intern_epoch(&mut self) -> u32 {
        self.intern_epoch = self.intern_epoch.wrapping_add(1);
        if self.intern_epoch == 0 {
            self.intern_stamps.fill(0);
            self.intern_epoch = 1;
        }
        self.intern_epoch
    }

    /// Map `gap_raw_keys` into dense IDs `0..unique_not1` in one linear pass.
    fn intern_gap_keys(&mut self) -> usize {
        let n_raw = self.gap_raw_keys.len();
        self.gap_ids.clear();
        if n_raw == 0 {
            return 0;
        }
        self.gap_ids.reserve(n_raw);

        // Ensure <= 50% load factor even if every raw key is unique, and mask
        // to `needed` (not `self.intern_keys.len()`) so one huge 68 KB outlier
        // chunk never forces subsequent normal chunks out of L1/L2 cache.
        let needed = (n_raw.saturating_mul(2)).max(64).next_power_of_two();
        if self.intern_keys.len() < needed {
            self.intern_keys.resize(needed, 0);
            self.intern_vals.resize(needed, 0);
            self.intern_stamps.resize(needed, 0);
        }
        let mask = needed - 1;
        let epoch = self.next_intern_epoch();
        let mut next_id: u32 = 0;

        for i in 0..n_raw {
            let key = self.gap_raw_keys[i];
            let mut slot = hash_u64(key) & mask;
            loop {
                if self.intern_stamps[slot] != epoch {
                    self.intern_stamps[slot] = epoch;
                    self.intern_keys[slot] = key;
                    self.intern_vals[slot] = next_id;
                    self.gap_ids.push(next_id);
                    next_id += 1;
                    break;
                }
                if self.intern_keys[slot] == key {
                    self.gap_ids.push(self.intern_vals[slot]);
                    break;
                }
                slot = (slot + 1) & mask;
            }
        }
        next_id as usize
    }

    /// Strict `O(|trg2|)` two-pointer sweep: for every starting run `l`, finds
    /// the rightmost run `r` with `U_not1(l, r) <= budget`, recording
    /// `run_max_in1[l] = U_in1(l, r)` and updating `best` with every valid
    /// `(l, r)` window score seen along the way.
    ///
    /// Returns `peak_in1 = max_l run_max_in1[l]`.
    fn two_pointer_sweep(&mut self, n1: usize, unique_not1: usize, budget: usize, best: &mut f32) -> usize {
        let num_runs = self.match_offsets.len() - 1;
        self.run_max_in1.clear();
        self.run_max_in1.resize(num_runs, 0);

        self.in1_cnt[..n1].fill(0);
        if self.not1_cnt.len() < unique_not1 {
            self.not1_cnt.resize(unique_not1, 0);
        } else {
            self.not1_cnt[..unique_not1].fill(0);
        }

        let mut u_in1: usize = 0;
        let mut u_not1: usize = 0;
        let mut r: usize = 0;
        let mut pending_gap_pos: usize = self.gap_offsets[0] as usize;

        // Seed window with match_runs[0].
        for idx in self.match_offsets[0] as usize..self.match_offsets[1] as usize {
            let id = self.match_ids[idx] as usize;
            if self.in1_cnt[id] == 0 {
                u_in1 += 1;
            }
            self.in1_cnt[id] += 1;
        }

        let mut peak_in1: usize = 0;

        for l in 0..num_runs {
            if r < l {
                r = l;
                pending_gap_pos = self.gap_offsets[r] as usize;
                for idx in self.match_offsets[r] as usize..self.match_offsets[r + 1] as usize {
                    let id = self.match_ids[idx] as usize;
                    if self.in1_cnt[id] == 0 {
                        u_in1 += 1;
                    }
                    self.in1_cnt[id] += 1;
                }
            }

            // Expand `r` as far as `u_not1 <= budget` permits, resuming inside
            // gap `r` at `pending_gap_pos` so each gap trigram is added once.
            while r + 1 < num_runs {
                let g_end = self.gap_offsets[r + 1] as usize;
                let mut blocked = false;
                while pending_gap_pos < g_end {
                    let gid = self.gap_ids[pending_gap_pos] as usize;
                    if self.not1_cnt[gid] == 0 {
                        if u_not1 >= budget {
                            blocked = true;
                            break;
                        }
                        u_not1 += 1;
                    }
                    self.not1_cnt[gid] += 1;
                    pending_gap_pos += 1;
                }
                if blocked {
                    break;
                }
                r += 1;
                for idx in self.match_offsets[r] as usize..self.match_offsets[r + 1] as usize {
                    let id = self.match_ids[idx] as usize;
                    if self.in1_cnt[id] == 0 {
                        u_in1 += 1;
                    }
                    self.in1_cnt[id] += 1;
                }
                let sim = (u_in1 as f32) / ((n1 + u_not1) as f32);
                if sim > *best {
                    *best = sim;
                }
                pending_gap_pos = self.gap_offsets[r] as usize;
            }

            // Also score single-run or boundary window `(l, r)`.
            // Note: `u_not1` may include partial trigrams from `gap[r]` up to
            // `pending_gap_pos`, which is >= true `U_not1(l, r)`, so `sim` is
            // always a valid lower bound on `word_similarity(l, r)`.
            let sim = (u_in1 as f32) / ((n1 + u_not1) as f32);
            if sim > *best {
                *best = sim;
            }

            self.run_max_in1[l] = u_in1 as u32;
            if u_in1 > peak_in1 {
                peak_in1 = u_in1;
            }

            // Shrink window from left: remove `match_runs[l]`.
            for idx in self.match_offsets[l] as usize..self.match_offsets[l + 1] as usize {
                let id = self.match_ids[idx] as usize;
                self.in1_cnt[id] -= 1;
                if self.in1_cnt[id] == 0 {
                    u_in1 -= 1;
                }
            }
            if l < r {
                // Remove complete `gap_runs[l]`.
                let g_start = self.gap_offsets[l] as usize;
                let g_end = self.gap_offsets[l + 1] as usize;
                for idx in g_start..g_end {
                    let gid = self.gap_ids[idx] as usize;
                    self.not1_cnt[gid] -= 1;
                    if self.not1_cnt[gid] == 0 {
                        u_not1 -= 1;
                    }
                }
            } else if l + 1 < num_runs {
                // `l == r`: discard the partially scanned prefix of `gap_runs[l]`
                // before moving `l` past `r`.
                let g_start = self.gap_offsets[l] as usize;
                for idx in g_start..pending_gap_pos {
                    let gid = self.gap_ids[idx] as usize;
                    self.not1_cnt[gid] -= 1;
                    if self.not1_cnt[gid] == 0 {
                        u_not1 -= 1;
                    }
                }
            }
        }

        peak_in1
    }

    /// Compute `word_similarity(query, body)` exactly whenever the true value
    /// is `>= min_cutoff`. When the true value is strictly `< min_cutoff`,
    /// returns a value `< min_cutoff` (possibly `0.0`).
    ///
    /// Matches PostgreSQL `pg_trgm` `word_similarity` (`f32` division result).
    pub(crate) fn word_similarity_at_least(
        &mut self,
        query: &QueryTrigrams,
        body: &str,
        min_cutoff: f64,
    ) -> f32 {
        let n1 = query.len();
        if n1 == 0 {
            return 0.0;
        }
        if self.in1_stamps.len() < n1 {
            self.in1_stamps.resize(n1, 0);
            self.in1_cnt.resize(n1, 0);
        }

        self.match_ids.clear();
        self.gap_raw_keys.clear();
        self.match_offsets.clear();
        self.gap_offsets.clear();

        let count_epoch = self.next_epoch();
        let mut total_in1: usize = 0;
        let mut in_match_run = false;
        let mut saw_any_match = false;
        let mut pending_gap_start: usize = 0;

        let mut word_buf = std::mem::take(&mut self.word_buf);
        emit_trigrams(body, &mut word_buf, |key| {
            if let Some(id) = query.lookup(key) {
                if self.in1_stamps[id as usize] != count_epoch {
                    self.in1_stamps[id as usize] = count_epoch;
                    total_in1 += 1;
                }
                if !in_match_run {
                    if saw_any_match {
                        self.gap_offsets.push(self.gap_raw_keys.len() as u32);
                    } else {
                        self.gap_raw_keys.clear();
                        self.gap_offsets.push(0);
                    }
                    self.match_offsets.push(self.match_ids.len() as u32);
                    in_match_run = true;
                    saw_any_match = true;
                }
                self.match_ids.push(id);
            } else if saw_any_match {
                if in_match_run {
                    pending_gap_start = self.gap_raw_keys.len();
                    in_match_run = false;
                }
                self.gap_raw_keys.push(key);
            }
        });
        self.word_buf = word_buf;

        if !saw_any_match {
            return 0.0;
        }
        if !in_match_run {
            self.gap_raw_keys.truncate(pending_gap_start);
        }
        self.match_offsets.push(self.match_ids.len() as u32);
        let num_runs = self.match_offsets.len() - 1;

        // Global upper bound: even a zero-gap window covering every distinct
        // matching trigram in the body scores at most `total_in1 / n1`.
        if min_cutoff > 0.0 && ((total_in1 as f32) / (n1 as f32)) < (min_cutoff as f32) {
            return 0.0;
        }

        // Fast single-run case (zero gaps): exact score is simply `total_in1 / n1`.
        if num_runs == 1 {
            return (total_in1 as f32) / (n1 as f32);
        }

        // First score every individual matching run (zero gap cost) to raise
        // `best` immediately — e.g. an exact match returns 1.0 without even
        // interning gaps!
        let mut best: f32 = 0.0;
        for i in 0..num_runs {
            let m_start = self.match_offsets[i] as usize;
            let m_end = self.match_offsets[i + 1] as usize;
            let epoch = self.next_epoch();
            let mut u_in1: usize = 0;
            for idx in m_start..m_end {
                let id = self.match_ids[idx] as usize;
                if self.in1_stamps[id] != epoch {
                    self.in1_stamps[id] = epoch;
                    u_in1 += 1;
                }
            }
            let sim = (u_in1 as f32) / (n1 as f32);
            if sim > best {
                best = sim;
                if best >= 1.0 {
                    return 1.0;
                }
            }
        }

        let mut cutoff = min_cutoff.max(best as f64);
        // If `best` already captures all distinct matching trigrams in the
        // body with zero gaps, no multi-run window can beat it.
        if (best as f64) >= ((total_in1 as f64) / (n1 as f64)) - 1e-7 {
            return best;
        }

        let unique_not1 = self.intern_gap_keys();
        if self.not1_stamps.len() < unique_not1 {
            self.not1_stamps.resize(unique_not1, 0);
        }

        // Fixed-point O(|trg2|) two-pointer contraction:
        // Each linear sweep finds `peak_in1 = max_l U_in1(l, r(l, budget))`.
        // Any qualifying window must have `U_in1 >= cutoff * N1` and
        // `U_not1 <= peak_in1 / cutoff - N1`. Non-qualifying chunks exit here
        // after 1–2 linear array sweeps without ever entering the nested loop.
        let mut budget = max_allowed_not1(total_in1, n1, cutoff).min(unique_not1);
        for _ in 0..4 {
            let peak_in1 = self.two_pointer_sweep(n1, unique_not1, budget, &mut best);
            if best >= 1.0 {
                return 1.0;
            }
            cutoff = cutoff.max(best as f64);
            if cutoff > 0.0 && ((peak_in1 as f32) / (n1 as f32)) < (cutoff as f32) {
                return best;
            }
            let tighter = max_allowed_not1(peak_in1, n1, cutoff).min(unique_not1);
            if tighter >= budget || budget - tighter < 8 {
                budget = tighter;
                break;
            }
            budget = tighter;
        }

        // Exact window check only on the runs `l` that survived the tightened
        // O(N) sweep, using plain array indexing on `not1_stamps` (zero hashing).
        for i in 0..num_runs {
            let run_cap_in1 = (self.run_max_in1[i] as usize).min(total_in1);
            if cutoff > 0.0 && ((run_cap_in1 as f32) / (n1 as f32)) < (cutoff as f32) {
                continue;
            }
            let mut max_not1 = max_allowed_not1(run_cap_in1, n1, cutoff).min(budget);

            let epoch = self.next_epoch();
            let mut u_in1: usize = 0;
            let mut u_not1: usize = 0;

            for j in i..num_runs {
                if j > i {
                    let g_start = self.gap_offsets[j - 1] as usize;
                    let g_end = self.gap_offsets[j] as usize;
                    for g_idx in g_start..g_end {
                        let gid = self.gap_ids[g_idx] as usize;
                        if self.not1_stamps[gid] != epoch {
                            self.not1_stamps[gid] = epoch;
                            u_not1 += 1;
                            if u_not1 > max_not1 {
                                break;
                            }
                        }
                    }
                    if u_not1 > max_not1 {
                        break;
                    }
                }

                let m_start = self.match_offsets[j] as usize;
                let m_end = self.match_offsets[j + 1] as usize;
                for m_idx in m_start..m_end {
                    let id = self.match_ids[m_idx] as usize;
                    if self.in1_stamps[id] != epoch {
                        self.in1_stamps[id] = epoch;
                        u_in1 += 1;
                    }
                }

                let sim = (u_in1 as f32) / ((n1 + u_not1) as f32);
                if sim > best {
                    best = sim;
                    if best >= 1.0 {
                        return 1.0;
                    }
                    if (best as f64) > cutoff {
                        cutoff = best as f64;
                        max_not1 = max_allowed_not1(run_cap_in1, n1, cutoff).min(budget);
                    }
                }

                if u_in1 >= run_cap_in1 {
                    break;
                }
            }
        }

        best
    }
}

/// Largest integer `u_not1` for which `max_in1 / (n1 + u_not1)` can still reach
/// `cutoff`, with `+1` slack so floating-point rounding never prunes a boundary
/// match.
#[inline]
fn max_allowed_not1(max_in1: usize, n1: usize, cutoff: f64) -> usize {
    if cutoff <= 0.0 {
        return usize::MAX;
    }
    let raw = (max_in1 as f64) / cutoff - (n1 as f64);
    if raw < 0.0 {
        0
    } else if raw >= (usize::MAX - 1) as f64 {
        usize::MAX
    } else {
        (raw.ceil() as usize).saturating_add(1)
    }
}

/// Precompiled case-insensitive SQL `ILIKE` matcher covering an OR group of
/// patterns.
///
/// Simple `%literal%` patterns (the 99.9% case from `evidence::like_patterns`)
/// are deduplicated by substring subsumption and compiled into a single
/// case-insensitive alternation regex so the `regex` crate's Teddy SIMD
/// multi-substring engine runs in one pass over each chunk. Any pattern with
/// internal SQL wildcards (`%`, `_`, `\`) or non-wildcard edges is translated
/// with exact SQL `ILIKE` semantics (`\` default escape, dot matches newline).
pub(crate) struct IlikeMatcher {
    simple_regex: Option<Regex>,
    complex_regexes: Vec<Regex>,
}

impl IlikeMatcher {
    pub(crate) fn new(patterns: &[String]) -> Self {
        let mut simple_literals: Vec<String> = Vec::new();
        let mut complex_regexes: Vec<Regex> = Vec::new();

        for pattern in patterns {
            if let Some(lit) = extract_simple_contains_literal(pattern) {
                if lit.is_empty() {
                    return Self {
                        simple_regex: Some(Regex::new("").expect("empty regex is valid")),
                        complex_regexes: Vec::new(),
                    };
                }
                simple_literals.push(lit.to_lowercase());
            } else {
                let re_src = sql_ilike_to_regex(pattern);
                if let Ok(re) = Regex::new(&re_src) {
                    complex_regexes.push(re);
                }
            }
        }

        // Remove subsumed literals in an OR: if `a` is a substring of `b`,
        // then `%b%` can only match where `%a%` already matches.
        simple_literals.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
        simple_literals.dedup();
        let mut minimal: Vec<String> = Vec::with_capacity(simple_literals.len());
        for lit in simple_literals {
            if !minimal.iter().any(|shorter| lit.contains(shorter.as_str())) {
                minimal.push(lit);
            }
        }

        let mut ascii_literals: Vec<String> = Vec::new();
        let mut unicode_literals: Vec<String> = Vec::new();
        for lit in minimal {
            if lit.is_ascii() {
                ascii_literals.push(lit);
            } else {
                unicode_literals.push(lit);
            }
        }

        // `(?i-u)` keeps ASCII literal alternations on the `regex` crate's
        // byte-level Teddy SIMD fast path instead of Unicode case-folding.
        let simple_regex = if ascii_literals.is_empty() {
            None
        } else {
            let alternation = ascii_literals
                .iter()
                .map(|lit| regex::escape(lit))
                .collect::<Vec<_>>()
                .join("|");
            Regex::new(&format!("(?i-u)(?:{alternation})")).ok()
        };
        if !unicode_literals.is_empty() {
            let alternation = unicode_literals
                .iter()
                .map(|lit| regex::escape(lit))
                .collect::<Vec<_>>()
                .join("|");
            if let Ok(re) = Regex::new(&format!("(?i)(?:{alternation})")) {
                complex_regexes.push(re);
            }
        }

        Self {
            simple_regex,
            complex_regexes,
        }
    }

    #[inline]
    pub(crate) fn is_match(&self, haystack: &str) -> bool {
        if let Some(re) = &self.simple_regex
            && re.is_match(haystack)
        {
            return true;
        }
        self.complex_regexes.iter().any(|re| re.is_match(haystack))
    }
}

/// If `pattern` is `%<literal>%` where `<literal>` contains no SQL `ILIKE`
/// metacharacters (`%`, `_`, `\`), return `Some(<literal>)`.
fn extract_simple_contains_literal(pattern: &str) -> Option<&str> {
    let inner = pattern.strip_prefix('%')?.strip_suffix('%')?;
    if inner.contains(['%', '_', '\\']) {
        return None;
    }
    Some(inner)
}

/// Translate a PostgreSQL `ILIKE` pattern (default escape `\`) into a full-
/// string case-insensitive Rust regex (`(?is)\A...\z`).
fn sql_ilike_to_regex(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len() * 2 + 12);
    out.push_str("(?is)\\A");
    let mut chars = pattern.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                if let Some(escaped) = chars.next() {
                    out.push_str(&regex::escape(&escaped.to_string()));
                } else {
                    out.push_str("\\\\");
                }
            }
            '%' => out.push_str(".*"),
            '_' => out.push('.'),
            other => out.push_str(&regex::escape(&other.to_string())),
        }
    }
    out.push_str("\\z");
    out
}

#[cfg(test)]
mod tests {
    use super::{IlikeMatcher, QueryTrigrams, WordSimScratch};

    fn ws(query: &str, body: &str) -> f32 {
        let q = QueryTrigrams::new(query);
        let mut scratch = WordSimScratch::new(q.len());
        scratch.word_similarity_at_least(&q, body, 0.0)
    }

    fn approx_eq(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn matches_pg_trgm_reference_values() {
        assert!(approx_eq(ws("abc", "abc"), 1.0));
        assert!(approx_eq(ws("abc", "xyz abc xyz"), 1.0));
        assert!(approx_eq(ws("abc def", "abc xxx def"), 8.0 / 12.0));
        assert!(approx_eq(ws("abc def", "abc def"), 1.0));
        assert!(approx_eq(ws("aaa", "aaa aaa"), 1.0));
        assert!(approx_eq(ws("ab cd", "ab ab cd"), 1.0));
        assert!(approx_eq(ws("ab cd", "ab xx xx cd"), 6.0 / 9.0));
        assert!(approx_eq(ws("ab cd", "ab xx yy cd"), 6.0 / 12.0));
        assert!(approx_eq(ws("ab cd ef", "ab cd ab ef"), 1.0));
        assert!(approx_eq(ws("ab cd", "ab xx cd"), 6.0 / 9.0));
        assert!(approx_eq(ws("ab", "abc"), 2.0 / 3.0));
        assert!(approx_eq(ws("abc def", "abc xxx yyy zzz def"), 0.5));
        assert!(approx_eq(ws("abc", "a b c"), 0.25));
        assert!(approx_eq(ws("ab", "xxabxx"), 0.0));
        assert!(approx_eq(ws("abc def", "abcdef"), 0.5));
        assert!(approx_eq(ws("---", "abc"), 0.0));
        assert!(approx_eq(ws("abc", "---"), 0.0));
        assert!(approx_eq(
            ws("abc def ghi", "abc xxx def yyy ghi"),
            12.0 / 20.0
        ));
        assert!(approx_eq(ws("café", "CAFÉ"), 1.0));
        assert!(approx_eq(ws("ação", "AÇÃO"), 1.0));
        assert!(approx_eq(ws("foo bar", "foo İ bar"), 0.8));
        assert!(approx_eq(ws("a", "b a c"), 1.0));
        assert!(approx_eq(ws("ab", "abxxab"), 2.0 / 3.0));
    }

    #[test]
    fn cutoff_pruning_never_underestimates_passing_chunks() {
        let query = "investigate why recall content lane takes seconds on tower";
        let q = QueryTrigrams::new(query);
        let mut scratch = WordSimScratch::new(q.len());
        let repeated = "partial overlap: recall and tower are far apart ".repeat(20);
        let bodies = [
            "unrelated prose about gardening and weather",
            "we should investigate recall content lane latency on the tower soon",
            "takes seconds when recall content lane scans chunks on tower and laptop",
            repeated.as_str(),
        ];
        for body in bodies {
            let exact = scratch.word_similarity_at_least(&q, body, 0.0);
            for cutoff in [0.05, 0.15, 0.25, 0.30, 0.50, 0.75] {
                let pruned = scratch.word_similarity_at_least(&q, body, cutoff);
                if (exact as f64) >= cutoff {
                    assert!(
                        approx_eq(pruned, exact),
                        "cutoff {cutoff} underestimated exact {exact} (got {pruned}) for {body:?}"
                    );
                } else {
                    assert!(
                        (pruned as f64) < cutoff + 1e-6,
                        "cutoff {cutoff} returned {pruned} above exact {exact}"
                    );
                }
            }
        }
    }

    #[test]
    fn ilike_matcher_handles_subsumption_wildcards_and_unicode() {
        let m = IlikeMatcher::new(&[
            "%word%".to_owned(),
            "%word_similarity%".to_owned(),
            "%café%".to_owned(),
        ]);
        assert!(m.is_match("hello WORD_SIMILARITY world"));
        assert!(m.is_match("just a word here"));
        assert!(m.is_match("um CAFÉ quente"));
        assert!(!m.is_match("nothing matching here"));

        let wild = IlikeMatcher::new(&["%a_c%".to_owned()]);
        assert!(wild.is_match("xxA-Cyy"));
        assert!(wild.is_match("xxa\ncyy"));
        assert!(!wild.is_match("xxacyy"));

        let esc = IlikeMatcher::new(&["%a\\_c%".to_owned()]);
        assert!(esc.is_match("xxA_Cyy"));
        assert!(!esc.is_match("xxA-Cyy"));
    }

    #[test]
    fn mixed_ascii_unicode_words_and_giant_chunk_reuse_stay_exact() {
        let query = "café coração — résumé recall";
        let q = QueryTrigrams::new(query);
        let mut scratch = WordSimScratch::new(q.len());

        // Giant 20 KB chunk first to grow internal tables, followed by small chunks.
        let giant = format!(
            "{} café coração résumé recall {}",
            "filler text with em-dash — and arrows → ".repeat(350),
            "more trailing filler ".repeat(200)
        );
        let giant_exact = scratch.word_similarity_at_least(&q, &giant, 0.0);
        let giant_pruned = scratch.word_similarity_at_least(&q, &giant, 0.50);
        assert!(approx_eq(giant_exact, 1.0));
        assert!(approx_eq(giant_pruned, 1.0));

        // Subsequent small chunks must still produce exact scores after table growth.
        let small = "Um CAFÉ e um CORAÇÃO — depois um RÉSUMÉ sobre recall.";
        let small_exact = scratch.word_similarity_at_least(&q, small, 0.0);
        let small_pruned = scratch.word_similarity_at_least(&q, small, 0.30);
        assert!(small_exact > 0.30);
        assert!(approx_eq(small_exact, small_pruned));
    }
}
