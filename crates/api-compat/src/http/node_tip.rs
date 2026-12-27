//! What the follower last saw of the node: whether an old round is a quiet network or an index
//! that is behind.

/// What the follower last saw of the node, shared with the API (see [`ApiState::node_tip`](crate::http::ApiState::node_tip)).
#[derive(Debug)]
pub struct NodeTip {
    top: std::sync::atomic::AtomicU64,
    /// The node's sync target; `u64::MAX` while unknown.
    target: std::sync::atomic::AtomicU64,
    /// When it was seen, Unix ms; 0 for never.
    seen_ms: std::sync::atomic::AtomicI64,
}

/// How far a node's sync target may run ahead of its top and still count as level: peers
/// announce a few versions ahead between commits (measured on mainnet: −16 to +10).
pub const NODE_TARGET_SLACK: u64 = 100;

/// How old a sighting of the node may be and still count (the follower looks every second
/// or less).
pub const NODE_TIP_MAX_AGE_MS: i64 = 10_000;

/// How old the index's last round may be and still be put down to a quiet network. The node's
/// target tells no more than that: while it is not syncing (just started, or with no peer to
/// tell it better) the node gives its own top as the target, however far behind it is. The
/// longest stops seen on mainnet last about a minute.
pub const MAX_QUIET_MS: i64 = 300_000;

impl Default for NodeTip {
    fn default() -> Self {
        Self::new()
    }
}

impl NodeTip {
    /// Unknown until the first [`Self::record`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            top: std::sync::atomic::AtomicU64::new(0),
            target: std::sync::atomic::AtomicU64::new(u64::MAX),
            seen_ms: std::sync::atomic::AtomicI64::new(0),
        }
    }

    /// The node had committed up to `top`, syncing towards `target` (`None`: unknown), at
    /// `now_ms`.
    pub fn record(&self, top: u64, target: Option<u64>, now_ms: i64) {
        use std::sync::atomic::Ordering::Release;
        self.top.store(top, Release);
        self.target.store(target.unwrap_or(u64::MAX), Release);
        self.seen_ms.store(now_ms, Release);
    }

    /// Whether an index at `version`, whose round is of `round_ms`, holds all that the network
    /// has: everything the node had, with the node level with the network as far as it knew,
    /// seen at most [`NODE_TIP_MAX_AGE_MS`] before `now_ms`, and a round at most
    /// [`MAX_QUIET_MS`] old.
    #[must_use]
    pub fn level_with(&self, version: u64, round_ms: i64, now_ms: i64) -> bool {
        use std::sync::atomic::Ordering::Acquire;
        let seen = self.seen_ms.load(Acquire);
        let top = self.top.load(Acquire);
        let target = self.target.load(Acquire);
        seen > 0
            && now_ms.saturating_sub(seen) <= NODE_TIP_MAX_AGE_MS
            && now_ms.saturating_sub(round_ms) <= MAX_QUIET_MS
            && version >= top
            && target <= top.saturating_add(NODE_TARGET_SLACK)
    }
}
