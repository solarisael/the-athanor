//! An extent cannot match more distinct query keys than the entire field.
//! Space and 36 folded ASCII symbols fit in a base-37 u16 trigram.
const RADIX: u16 = 37;
const DOMAIN: usize = 37 * 37 * 37;

fn keys(word: &str) -> impl Iterator<Item = usize> + '_ {
    let digits = word.bytes().map(|byte| match byte {
        b'0'..=b'9' => 27 + u16::from(byte - b'0'),
        _ => 1 + u16::from(byte.to_ascii_lowercase() - b'a'),
    });
    digits.chain(std::iter::once(0)).scan(0_u16, |key, digit| {
        *key = (*key % (RADIX * RADIX)) * RADIX + digit;
        Some(usize::from(*key))
    })
}

pub(super) struct QueryTrigrams {
    member: Vec<bool>,
    required: usize,
    matched: Vec<usize>,
}

impl QueryTrigrams {
    pub fn new(query: &str) -> Self {
        let mut member = vec![false; DOMAIN];
        let mut distinct = 0_usize;

        for word in query.split(|c: char| !c.is_ascii_alphanumeric()) {
            if word.is_empty() {
                continue;
            }

            for key in keys(word) {
                if !member[key] {
                    member[key] = true;
                    distinct += 1;
                }
            }
        }

        // Leave headroom below PostgreSQL's 0.30 floor for floating point rounding.
        Self {
            member,
            required: (distinct * 29).div_ceil(100),
            matched: Vec::new(),
        }
    }

    pub fn candidate(&mut self, text: &str) -> bool {
        for key in self.matched.drain(..) {
            self.member[key] = true;
        }

        let mut uncertain = 0;
        for word in text.split(|c: char| !c.is_alphanumeric()) {
            if word.is_empty() {
                continue;
            }

            if word.is_ascii() {
                for key in keys(word) {
                    if self.member[key] {
                        self.member[key] = false;
                        self.matched.push(key);
                    }
                }
            } else {
                // pg_trgm hashes multibyte keys and C may split this word.
                // Allow a key and a trailing pad for every byte, never a gap.
                uncertain += 2 * word.len();
            }

            if self.matched.len() + uncertain >= self.required {
                return true;
            }
        }

        false
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn typography_does_not_admit_unrelated_fields() {
        let mut scan = super::QueryTrigrams::new("lighthouse beacon illumination");
        assert!(!scan.candidate("“other” — unrelated"));
        assert!(scan.candidate("“lighthouse”—beacon"));
        assert!(scan.candidate("lighthouse illumination"));
    }
}
