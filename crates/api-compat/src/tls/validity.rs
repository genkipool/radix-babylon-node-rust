//! Between which dates a certificate is good, read from its DER: nobody who asks accepts it
//! outside them, whatever this side thinks of it.

use crate::newtonsoft::days_from_civil;

const DAY: i64 = 86_400;
/// The most that is left when a certificate counts as ending, however long it is good for.
const ENDING: i64 = 21 * DAY;

const INTEGER: u8 = 0x02;
const SEQUENCE: u8 = 0x30;
/// The version of a certificate, which the first version leaves out.
const VERSION: u8 = 0xa0;
const UTC_TIME: u8 = 0x17;
const GENERALIZED_TIME: u8 = 0x18;

/// The dates between which a certificate is good, in Unix seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Validity {
    from: i64,
    until: i64,
}

/// What a certificate's dates say of it at some moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// It is not good yet.
    Early,
    /// It is good for this many whole days more.
    Good(i64),
    /// It is good for this many whole days more, and by now it should have been renewed: less
    /// than a fifth of its time is left, and at most three weeks. Tools renew at a third.
    Ending(i64),
    /// It is no longer good.
    Over,
}

impl Validity {
    /// The dates of the certificate `der`; `None` if it does not have them where X.509 says.
    pub(super) fn of(der: &[u8]) -> Option<Self> {
        let (certificate, _) = element(der, SEQUENCE)?;
        let (mut signed, _) = element(certificate, SEQUENCE)?;
        if let Some((_, rest)) = element(signed, VERSION) {
            signed = rest;
        }
        // Its serial number, its signature's kind and who vouches for it come first.
        for tag in [INTEGER, SEQUENCE, SEQUENCE] {
            signed = element(signed, tag)?.1;
        }
        let (dates, _) = element(signed, SEQUENCE)?;
        let (from, dates) = moment(dates)?;
        let (until, _) = moment(dates)?;
        Some(Self { from, until })
    }

    /// What these dates say at `now`, in Unix seconds.
    #[must_use]
    pub fn at(&self, now: i64) -> Standing {
        let left = self.until - now;
        if now < self.from {
            Standing::Early
        } else if left < 0 {
            Standing::Over
        } else if left < ENDING.min((self.until - self.from) / 5) {
            Standing::Ending(left / DAY)
        } else {
            Standing::Good(left / DAY)
        }
    }
}

/// The content of the DER element at the start of `der`, if it is a `tag`, and what follows it.
fn element(der: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (&[found, short], rest) = der.split_first_chunk()?;
    if found != tag {
        return None;
    }
    let (length, rest) = match short {
        0..0x80 => (usize::from(short), rest),
        _ => {
            let (bytes, rest) = rest.split_at_checked(usize::from(short & 0x7f))?;
            let length = (bytes.iter()).try_fold(0_usize, |length, &byte| {
                length.checked_mul(256)?.checked_add(byte.into())
            })?;
            (length, rest)
        }
    };
    rest.split_at_checked(length)
}

/// The moment at the start of `der`, in Unix seconds, and what follows it.
fn moment(der: &[u8]) -> Option<(i64, &[u8])> {
    let (whole_year, (text, rest)) = match element(der, UTC_TIME) {
        Some(found) => (false, found),
        None => (true, element(der, GENERALIZED_TIME)?),
    };
    let (digits, b"Z") = text.split_at_checked(text.len().checked_sub(1)?)? else {
        return None;
    };
    let pairs = (digits.chunks(2))
        .map(|pair| match pair {
            [tens @ b'0'..=b'9', ones @ b'0'..=b'9'] => {
                Some(i64::from(tens - b'0') * 10 + i64::from(ones - b'0'))
            }
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let (year, after_year) = match (whole_year, pairs.as_slice()) {
        (true, [century, year, after_year @ ..]) => (century * 100 + year, after_year),
        // Two digits: from 1950 to 2049 (RFC 5280, 4.1.2.5.1).
        (false, [year, after_year @ ..]) => {
            (year + if *year < 50 { 2000 } else { 1900 }, after_year)
        }
        _ => return None,
    };
    let &[month, day, hours, minutes, seconds] = after_year else {
        return None;
    };
    let of_day = hours * 3600 + minutes * 60 + seconds;
    Some((days_from_civil(year, month, day) * DAY + of_day, rest))
}

#[cfg(test)]
#[path = "validity_tests.rs"]
mod tests;
