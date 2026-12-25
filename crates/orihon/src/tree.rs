use std::cmp::Ordering;

const MAX_LEVEL: u8 = 62;

/// A dyadic interval over nonnegative PostgreSQL sequence coordinates.
#[derive(Clone, Copy, Debug, Hash, Eq, PartialEq)]
pub struct Span {
    first: u64,
    level: u8,
}

impl Span {
    pub fn new(first: u64, level: u8) -> Option<Self> {
        i64::try_from(first).ok()?;
        let max_aligned = first.trailing_zeros().min(u32::from(MAX_LEVEL));

        if u32::from(level) <= max_aligned {
            Some(Self { first, level })
        } else {
            None
        }
    }

    pub fn first(self) -> u64 {
        self.first
    }
    pub fn level(self) -> u8 {
        self.level
    }
    pub fn count(self) -> u64 {
        1 << self.level
    }
    pub fn last(self) -> u64 {
        self.first + self.count() - 1
    }

    pub fn parent(self) -> Option<Self> {
        Self::new(self.first & !self.count(), self.level + 1)
    }

    pub fn children(self) -> Option<[Self; 2]> {
        let level = self.level.checked_sub(1)?;
        Some([
            Self {
                first: self.first,
                level,
            },
            Self {
                first: self.first + (1 << level),
                level,
            },
        ])
    }

    pub fn sibling(self) -> Self {
        Self {
            first: self.first ^ self.count(),
            level: self.level,
        }
    }

    /// Compares distances from the current unit in each span's own width.
    pub fn compare_age(self, other: Self, current: u64) -> Option<Ordering> {
        let left = u128::from(current.checked_sub(self.last())?) << other.level;
        let right = u128::from(current.checked_sub(other.last())?) << self.level;
        Some(left.cmp(&right))
    }
}
