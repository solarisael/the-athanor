use protocol::RecallHit;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use vault_documents::Passage;
use vault_documents::text;

// Path, title, heading, tags, keys, metadata, body. Each field has its own length penalty.
const WEIGHT: [f64; 7] = [4.2, 3.8, 3.4, 2.8, 2.6, 1.4, 1.0];
const B: [f64; 7] = [0.2, 0.25, 0.3, 0.3, 0.45, 0.5, 0.75];
const K1: f64 = 1.2;

pub(super) struct Index {
    terms: Vec<String>,
    compounds: Vec<usize>,
    phrases: BTreeSet<String>,
    documents: usize,
    frequency: Vec<usize>,
    totals: [usize; 7],
    candidates: Vec<Candidate>,
}

struct Candidate {
    hit: RecallHit,
    heading: String,
    lengths: [usize; 7],
    counts: BTreeMap<usize, [u32; 7]>,
}

impl Index {
    pub(super) fn new(query: &str) -> Self {
        let folded = text::normalized(query);
        let terms = text::terms(&folded);
        let mut compounds = Vec::new();
        for (i, term) in terms.iter().enumerate() {
            if text::compound(term) {
                compounds.push(i);
            }
        }

        Self {
            compounds,
            phrases: text::phrases(&folded),
            documents: 0,
            frequency: vec![0; terms.len()],
            terms,
            totals: [0; 7],
            candidates: Vec::new(),
        }
    }

    pub(super) fn add(&mut self, path: &str, p: Passage<'_>) {
        let title = if p.title.is_empty() {
            Path::new(path)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(path)
        } else {
            p.title
        };
        let fields = [path, title, p.heading, p.tags, p.keys, p.metadata, p.body];
        let mut lengths = [0; 7];
        let mut counts = BTreeMap::new();
        let mut score = 0.0;

        for (field, value) in fields.iter().enumerate() {
            let folded = text::normalized(value);
            text::tokens(&folded, |term| {
                lengths[field] += 1;
                if let Ok(i) = self.terms.binary_search_by(|item| item.as_str().cmp(term)) {
                    counts.entry(i).or_insert([0; 7])[field] += 1;
                }
            });
            self.totals[field] += lengths[field];
            score += self.phrase_boost(field, &folded);
        }

        // Even a passage rejected by the compound gate contributes to corpus statistics.
        self.documents += 1;
        for term in counts.keys() {
            self.frequency[*term] += 1;
        }

        if self.terms.is_empty() || (counts.is_empty() && score == 0.0) {
            return;
        }
        if self.compounds.iter().any(|term| !counts.contains_key(term)) {
            return;
        }

        let hit = RecallHit {
            amendments: Vec::new(),
            neighbors: Vec::new(),
            id: path.to_owned(),
            title: title.to_owned(),
            excerpt: text::excerpt(p.body, &self.terms),
            score,
        };
        self.candidates.push(Candidate {
            hit,
            heading: p.heading.to_owned(),
            lengths,
            counts,
        });
    }

    fn phrase_boost(&self, field: usize, value: &str) -> f64 {
        let boost = if field == 6 { 1.5 } else { 2.25 };
        let matches = self
            .phrases
            .iter()
            .filter(|phrase| value.contains(phrase.as_str()))
            .count();
        WEIGHT[field] * boost * matches as f64
    }

    pub(super) fn rank(mut self, limit: usize) -> Vec<RecallHit> {
        let n = self.documents as f64;
        let average = self.totals.map(|count| (count as f64 / n).max(1.0));
        let idf: Vec<_> = self
            .frequency
            .iter()
            .map(|&df| ((n + 1.0) / (df as f64 + 0.5)).ln())
            .collect();

        for candidate in &mut self.candidates {
            candidate.hit.score += candidate.bm25f(&average, &idf);
        }

        self.candidates.sort_by(|a, b| {
            b.hit
                .score
                .total_cmp(&a.hit.score)
                .then_with(|| a.hit.id.cmp(&b.hit.id))
                .then_with(|| a.heading.cmp(&b.heading))
        });

        self.candidates
            .into_iter()
            .take(limit)
            .map(|candidate| candidate.hit)
            .collect()
    }
}

impl Candidate {
    fn bm25f(&self, average: &[f64; 7], idf: &[f64]) -> f64 {
        let mut score = 0.0;
        for (&term, counts) in &self.counts {
            let mut tf = 0.0;
            for (i, &count) in counts.iter().enumerate() {
                let norm = 1.0 - B[i] + B[i] * self.lengths[i] as f64 / average[i];
                tf += WEIGHT[i] * f64::from(count) / norm;
            }
            score += idf[term] * (K1 + 1.0) * tf / (K1 + tf);
        }

        score
    }
}
