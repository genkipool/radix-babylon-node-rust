//! Byte counts as gigabytes (10^9 bytes, cut rather than rounded) for messages.

/// Whole gigabytes, for free space and thresholds.
#[must_use]
pub(crate) fn whole_gigabytes(bytes: u64) -> u64 {
    bytes / 1_000_000_000
}

/// Gigabytes with two decimals, for the size of an archive.
#[must_use]
pub(crate) fn gigabytes(bytes: u64) -> String {
    format!(
        "{}.{:02}",
        whole_gigabytes(bytes),
        bytes % 1_000_000_000 / 10_000_000
    )
}

#[cfg(test)]
#[path = "units_tests.rs"]
mod tests;
