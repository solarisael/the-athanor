//! Conservative content-lane prefilter. Only PostgreSQL assigns scores.
//! C-locale ASCII words use two left spaces and one right space. Encoding
//! space + 36 folded symbols in base 37 fits each trigram in a u16.
const RADIX: u16 = 37;
const DOMAIN: usize = 37 * 37 * 37;

fn trigrams(text: &str) -> impl Iterator<Item = u16> + '_ {
    text.as_bytes()
        .split(|b| !b.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .flat_map(|word| {
            word.iter()
                .map(|b| match b {
                    b'0'..=b'9' => 27 + u16::from(b - b'0'),
                    _ => 1 + u16::from(b.to_ascii_lowercase() - b'a'),
                })
                .chain(std::iter::once(0))
                .scan(0_u16, |key, digit| {
                    *key = (*key % (RADIX * RADIX)) * RADIX + digit;
                    Some(*key)
                })
        })
}

pub(super) struct QueryTrigrams {
    member: Vec<bool>,
    distinct: usize,
    sequence: Vec<u16>,
    counts: Vec<usize>,
}

impl QueryTrigrams {
    pub fn new(query: &str) -> Self {
        let mut member = vec![false; DOMAIN];
        let mut distinct = 0;
        for key in trigrams(query) {
            distinct += usize::from(!std::mem::replace(&mut member[usize::from(key)], true));
        }

        Self {
            member,
            distinct,
            sequence: Vec::new(),
            counts: vec![0; DOMAIN],
        }
    }

    pub fn candidate(&mut self, text: &str) -> bool {
        // Locale-dependent word boundaries and multibyte trigrams belong to pg_trgm.
        if !text.is_ascii() {
            return true;
        }

        self.sequence.clear();
        self.sequence.extend(trigrams(text));
        // For n query keys, a window with m distinct matches and g distinct
        // gaps scores m/(n+g). Use 0.29 below PostgreSQL's 0.30 floor to err
        // on the side of rechecking. Each sweep can only tighten the bound.
        let mut upper = self.distinct;
        for _ in 0..4 {
            let Some(budget) = (upper * 100 / 29).checked_sub(self.distinct) else {
                return false;
            };

            let peak = self.peak_matches(budget);

            if peak == upper {
                break;
            }

            upper = peak;
        }

        upper * 100 >= self.distinct * 29
    }

    fn peak_matches(&mut self, budget: usize) -> usize {
        let (mut left, mut peak) = (0, 0);
        let mut distinct = [0, 0]; // non-query gaps, query matches
        for &key in &self.sequence {
            let i = usize::from(key);
            distinct[usize::from(self.member[i])] += usize::from(self.counts[i] == 0);
            self.counts[i] += 1;

            while distinct[0] > budget {
                let j = usize::from(self.sequence[left]);
                left += 1;
                self.counts[j] -= 1;
                distinct[usize::from(self.member[j])] -= usize::from(self.counts[j] == 0);
            }

            peak = peak.max(distinct[1]);
        }

        for &key in &self.sequence[left..] {
            self.counts[usize::from(key)] = 0;
        }

        peak
    }
}
