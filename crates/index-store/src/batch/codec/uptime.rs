//! `validator_epoch`: the epochs each validator was active in, [`EPOCHS_PER_ROW`] to a row, with
//! its totals before them. A total up to any epoch then reads one row, and a row written twice
//! holds the same.

/// How many epochs a row covers.
pub const EPOCHS_PER_ROW: u64 = 256;

/// A validator's proposals and active epochs over some epochs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Uptime {
    /// Proposals made.
    pub made: u64,
    /// Proposals missed.
    pub missed: u64,
    /// Epochs it was active in.
    pub epochs: u64,
}

impl Uptime {
    /// Both together; `None` past 64 bits.
    #[must_use]
    pub fn checked_add(self, other: Self) -> Option<Self> {
        Some(Self {
            made: self.made.checked_add(other.made)?,
            missed: self.missed.checked_add(other.missed)?,
            epochs: self.epochs.checked_add(other.epochs)?,
        })
    }
}

/// A `validator_epoch` row's value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UptimeRow {
    /// The validator's totals before the row's first epoch.
    pub before: Uptime,
    /// Each epoch it was active in, by its place in the row, with proposals made and missed.
    active: std::collections::BTreeMap<u8, (u64, u64)>,
}

/// The row `epoch` is in, and its place there.
const fn place(epoch: u64) -> (u64, u8) {
    let [.., place] = epoch.to_be_bytes();
    (epoch / EPOCHS_PER_ROW, place)
}

impl UptimeRow {
    /// A row with no epoch yet, after these totals.
    #[must_use]
    pub fn going_on_from(before: Uptime) -> Self {
        Self {
            before,
            ..Self::default()
        }
    }

    /// Sets what the validator did in `epoch`, one of this row's.
    pub fn set(&mut self, epoch: u64, made: u64, missed: u64) {
        self.active.insert(place(epoch).1, (made, missed));
    }

    /// The totals up to and with the row's epoch at `last`; the row's own when `last` is past it.
    #[must_use]
    pub fn up_to(&self, row: u64, last: u64) -> Option<Uptime> {
        let (last_row, last_place) = place(last);
        self.active
            .iter()
            .filter(|(at, _)| last_row > row || **at <= last_place)
            .try_fold(self.before, |sum, (_, &(made, missed))| {
                sum.checked_add(Uptime {
                    made,
                    missed,
                    epochs: 1,
                })
            })
    }

    /// The totals with every epoch of the row.
    #[must_use]
    pub fn after(&self) -> Option<Uptime> {
        self.up_to(0, u64::MAX)
    }

    /// The epochs of row `row` the validator was active in, in order.
    pub fn epochs(&self, row: u64) -> impl DoubleEndedIterator<Item = u64> {
        self.active
            .keys()
            .map(move |at| row * EPOCHS_PER_ROW + u64::from(*at))
    }

    /// The value: the totals before (three numbers), then place (1) ‖ made ‖ missed for each
    /// active epoch; numbers in LEB128.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for n in [self.before.made, self.before.missed, self.before.epochs] {
            push_number(&mut out, n);
        }
        for (at, (made, missed)) in &self.active {
            out.push(*at);
            push_number(&mut out, *made);
            push_number(&mut out, *missed);
        }
        out
    }

    /// A value back; `None` when malformed.
    #[must_use]
    pub fn from_bytes(mut bytes: &[u8]) -> Option<Self> {
        let rest = &mut bytes;
        let before = Uptime {
            made: read_number(rest)?,
            missed: read_number(rest)?,
            epochs: read_number(rest)?,
        };
        let mut row = Self::going_on_from(before);
        while let Some((at, after)) = rest.split_first() {
            *rest = after;
            let did = (read_number(rest)?, read_number(rest)?);
            row.active.insert(*at, did);
        }
        Some(row)
    }
}

fn push_number(out: &mut Vec<u8>, mut n: u64) {
    loop {
        let [low, ..] = (n & 0x7f).to_le_bytes();
        n >>= 7;
        if n == 0 {
            out.push(low);
            return;
        }
        out.push(low | 0x80);
    }
}

fn read_number(bytes: &mut &[u8]) -> Option<u64> {
    let mut n = 0u64;
    for shift in (0..64).step_by(7) {
        let (byte, rest) = bytes.split_first()?;
        *bytes = rest;
        let part = u64::from(byte & 0x7f);
        // What does not fit in 64 bits is not a number this writes.
        if (part << shift) >> shift != part {
            return None;
        }
        n |= part << shift;
        if byte & 0x80 == 0 {
            return Some(n);
        }
    }
    None
}

/// A `validator_epoch` key: validator ‖ row (8, big-endian).
#[must_use]
pub fn uptime_key(validator: &[u8; 30], row: u64) -> Vec<u8> {
    [&validator[..], &row.to_be_bytes()].concat()
}

/// The row that holds `epoch`.
#[must_use]
pub const fn uptime_row_of(epoch: u64) -> u64 {
    place(epoch).0
}

/// A `validator_epoch` key back into its validator and row; `None` when malformed.
#[must_use]
pub fn decode_uptime_key(key: &[u8]) -> Option<([u8; 30], u64)> {
    let (validator, row) = super::head::<30>(key)?;
    Some((validator, u64::from_be_bytes(row.try_into().ok()?)))
}

#[cfg(test)]
#[path = "uptime_tests.rs"]
mod tests;
