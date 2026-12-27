//! The .NET conversions Newtonsoft leans on, as the Gateway's runtime does them.

/// `char.IsWhiteSpace` on one UTF-16 unit.
pub(super) fn is_white_space(c: u16) -> bool {
    char::from_u32(u32::from(c)).is_some_and(char::is_whitespace)
}

/// `char.IsLetterOrDigit` on one UTF-16 unit.
pub(super) fn is_letter_or_digit(c: u16) -> bool {
    char::from_u32(u32::from(c)).is_some_and(|c| c.is_alphabetic() || c.is_numeric())
}

/// `char.IsNumber` on one UTF-16 unit.
pub(super) fn is_number(c: u16) -> bool {
    char::from_u32(u32::from(c)).is_some_and(char::is_numeric)
}

/// One UTF-16 unit as text (a lone surrogate as U+FFFD).
pub(super) fn unit(c: u16) -> String {
    String::from_utf16_lossy(&[c])
}

/// The whitespace `NumberStyles.AllowLeadingWhite`/`AllowTrailingWhite` skip.
fn is_number_white(c: char) -> bool {
    matches!(c, '\t'..='\r' | ' ')
}

/// What `long.Parse(s, NumberStyles.Integer, InvariantCulture)` gives: `None` for a bad format,
/// `Some(None)` for an overflow.
pub(super) fn parse_integer(s: &str) -> Option<Option<i64>> {
    let t = s.trim_matches(is_number_white);
    let (negative, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut value: i128 = 0;
    for b in digits.bytes() {
        value = value * 10 + i128::from(b - b'0');
        if value > i128::from(i64::MAX) + 1 {
            return Some(None);
        }
    }
    let value = if negative { -value } else { value };
    Some(i64::try_from(value).ok())
}

/// `ConvertUtils.Int64TryParse` on a JSON number's text: an optional `-` and digits only.
pub(super) enum Parsed {
    Ok(i64),
    Overflow,
    Invalid,
}

pub(super) fn int_try_parse(text: &str, max_digits: usize, min: i128, max: i128) -> Parsed {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Parsed::Invalid;
    }
    if digits.len() > max_digits {
        return Parsed::Overflow;
    }
    let mut value: i128 = 0;
    for b in digits.bytes() {
        value = value * 10 + i128::from(b - b'0');
    }
    let value = if text.starts_with('-') { -value } else { value };
    if value < min || value > max {
        return Parsed::Overflow;
    }
    i64::try_from(value).map_or(Parsed::Overflow, Parsed::Ok)
}

/// `double.TryParse(s, NumberStyles.Float, InvariantCulture)` on a JSON number's text (only
/// digits, signs, `.`, `e`, `x` and hex letters reach it).
pub(super) fn parse_double(text: &str) -> Option<f64> {
    if text
        .bytes()
        .any(|b| !matches!(b, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E'))
    {
        return None;
    }
    text.parse::<f64>().ok()
}

/// `Convert.ToInt64(string, 16)` (an optional `0x`) or `Convert.ToInt64(string, 8)`, as the
/// unsigned bits read.
pub(super) fn parse_radix(text: &str) -> Option<u64> {
    let (digits, radix) = match text.get(..2) {
        Some(p) if p.eq_ignore_ascii_case("0x") => (&text[2..], 16),
        _ => (text, 8),
    };
    if digits.starts_with(['+', '-']) {
        return None;
    }
    u64::from_str_radix(digits, radix).ok()
}

/// `Convert.ToInt64(double)`: rounded half to even; `None` when out of range (or NaN).
pub(super) fn double_to_int64(value: f64) -> Option<i64> {
    let (max, min) = (i64::MAX as f64, i64::MIN as f64);
    if !(value >= min - 0.5 && value < max + 0.5) {
        return None;
    }
    let rounded = value.round_ties_even();
    if rounded >= max {
        return None;
    }
    Some(rounded as i64)
}

/// `double.ToString()` in .NET Core 3+: the shortest text that reads back, in scientific
/// notation when the exponent is below -5 or 15 and above. The Gateway runs with the invariant
/// culture, so infinities are `Infinity` and `-Infinity`, not `∞` (recorded on mainnet).
pub(super) fn double_to_string(value: f64) -> String {
    if value.is_nan() {
        return "NaN".into();
    }
    if value.is_infinite() {
        return if value > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".into()
        } else {
            "0".into()
        };
    }
    let sci = format!("{value:e}");
    let (mantissa, exponent) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if (-5..15).contains(&exponent) {
        return format!("{value}");
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{}E{sign}{:02}", mantissa, exponent.unsigned_abs())
}

/// `bool.TryParse`: `true`/`false` in any case, whitespace and NULs around allowed.
pub(super) fn parse_bool(s: &str) -> Option<bool> {
    let t = s.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    if t.eq_ignore_ascii_case("true") {
        Some(true)
    } else if t.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

/// `EnumUtils.ParseEnum` for an enum of these names and values, numbers allowed: the value, or
/// the `ArgumentException`/`OverflowException` it raises.
pub(super) fn parse_enum(names: &[(&str, i64)], value: &str) -> Result<i64, ()> {
    let by_name = |name: &str, ignore_case: bool| {
        names
            .iter()
            .find(|(n, _)| {
                if ignore_case {
                    n.eq_ignore_ascii_case(name)
                } else {
                    *n == name
                }
            })
            .map(|(_, v)| *v)
    };
    if let Some(v) = by_name(value, false) {
        return Ok(v);
    }
    let trimmed = value.trim();
    let first = trimmed.chars().next().ok_or(())?;
    if first.is_ascii_digit() || first == '-' || first == '+' {
        match parse_integer(trimmed) {
            Some(Some(n)) => return i32::try_from(n).map(i64::from).map_err(|_| ()),
            Some(None) => return Err(()),
            None => {}
        }
    }
    // Flags: names joined by commas, each trimmed, case-sensitive first.
    let mut result = 0;
    for part in value.split(',') {
        let part = part.trim();
        match by_name(part, false).or_else(|| by_name(part, true)) {
            Some(v) => result |= v,
            None => return by_name(value, true).ok_or(()),
        }
    }
    Ok(result)
}

/// An ISO 8601 date: `yyyy-MM-dd`, optionally with a time (`T` or a space, `hh:mm`, seconds and
/// their fraction) and with a `Z` or an offset. The instant, in milliseconds since 1970 (UTC when
/// it has no offset). Every field has all its digits and nothing is left over: a date is never
/// guessed. .NET takes more (`2024/10/01`, `1:00`), which nobody should send.
pub(super) fn parse_date_time(s: &str) -> Option<i64> {
    let s = s.trim();
    let date = s.get(..10)?;
    let mut parts = date.split('-');
    let year = digits(parts.next()?, 4..=4)?;
    let month = digits(parts.next()?, 2..=2)?;
    let day = digits(parts.next()?, 2..=2)?;
    if !(1..=12).contains(&month) {
        return None;
    }
    let days_in_month = match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if !(1..=9999).contains(&year) || !(1..=days_in_month).contains(&day) {
        return None;
    }
    let mut ms = days_from_civil(year, month, day) * 86_400_000;
    let rest = &s[10..];
    let (time, offset) = match rest.find(['Z', 'z', '+', '-']) {
        Some(at) => (rest[..at].trim_end(), &rest[at..]),
        None => (rest, ""),
    };
    if !time.is_empty() {
        ms += time_of_day(time.strip_prefix(['T', 't', ' '])?)?;
    }
    match offset {
        "" | "Z" | "z" => Some(ms),
        _ => {
            let there = match offset.strip_prefix('-') {
                Some(behind) => ms + offset_minutes(behind)? * 60_000,
                None => ms - offset_minutes(offset.strip_prefix('+')?)? * 60_000,
            };
            // .NET has no year 10,000.
            (there < days_from_civil(10_000, 1, 1) * 86_400_000).then_some(there)
        }
    }
}

/// The milliseconds since midnight of `hh:mm`, `hh:mm:ss` or `hh:mm:ss.fff…`.
fn time_of_day(text: &str) -> Option<i64> {
    let (clock, fraction) = text.split_once('.').unwrap_or((text, ""));
    let mut fields = clock.split(':');
    let hours = digits(fields.next()?, 2..=2)?;
    let minutes = digits(fields.next()?, 2..=2)?;
    let seconds = fields.next().map_or(Some(0), |text| digits(text, 2..=2))?;
    let whole = fields.next().is_none() && fraction.bytes().all(|b| b.is_ascii_digit());
    if !whole || hours > 23 || minutes > 59 || seconds > 59 {
        return None;
    }
    // The fraction to the millisecond, the rest cut off: a round timestamp (whole
    // milliseconds) is at or before the instant exactly when it is at or before this.
    let thousandths = fraction
        .bytes()
        .chain(std::iter::repeat(b'0'))
        .take(3)
        .fold(0, |acc, digit| acc * 10 + i64::from(digit - b'0'));
    Some(((hours * 60 + minutes) * 60 + seconds) * 1000 + thousandths)
}

/// A number of this many decimal digits and nothing else, not even a sign.
fn digits(text: &str, count: std::ops::RangeInclusive<usize>) -> Option<i64> {
    let only = count.contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
    only.then(|| text.parse().ok())?
}

/// The minutes of a time zone's offset without its sign: `h`, `hh`, `hmm`, `hhmm`, or hours and
/// minutes of one or two digits around a colon; at most 14 hours, the furthest zone there is.
fn offset_minutes(text: &str) -> Option<i64> {
    let (hours, minutes) = match text.split_once(':') {
        Some((hours, minutes)) => (digits(hours, 1..=2)?, digits(minutes, 1..=2)?),
        None => match digits(text, 1..=4)? {
            both if text.len() > 2 => (both / 100, both % 100),
            hours => (hours, 0),
        },
    };
    let all = hours * 60 + minutes;
    (minutes < 60 && all <= 14 * 60).then_some(all)
}

/// Days since 1970-01-01 of a proleptic Gregorian date.
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
