//! Whose a request is: the address it came from, or the one the operator's own reverse proxy says
//! it came from.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use axum::http::HeaderMap;

/// Where each proxy adds the address it was asked from, at the end.
const FORWARDED: &str = "x-forwarded-for";

/// `address` with only its first `kept` bits.
pub(super) fn first_bits(address: IpAddr, kept: u8) -> IpAddr {
    match address {
        IpAddr::V4(v4) => {
            let dropped = 32u32.saturating_sub(kept.into());
            let mask = u32::MAX.checked_shl(dropped).unwrap_or(0);
            Ipv4Addr::from_bits(v4.to_bits() & mask).into()
        }
        IpAddr::V6(v6) => {
            let dropped = 128u32.saturating_sub(kept.into());
            let mask = u128::MAX.checked_shl(dropped).unwrap_or(0);
            Ipv6Addr::from_bits(v6.to_bits() & mask).into()
        }
    }
}

/// The one client `address` is taken for: itself, or its /64 in IPv6, which is one subscriber's.
/// An IPv4 address written as an IPv6 one is the IPv4 one.
pub(crate) fn subscriber(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        v4 @ IpAddr::V4(_) => v4,
        v6 @ IpAddr::V6(_) => first_bits(v6, 64),
    }
}

/// A client or a network: the first bits of the address, and how many they are.
pub(crate) type Name = (IpAddr, u8);

/// The network `address` is in: its /24, or its /48 in IPv6.
pub(crate) fn network(address: IpAddr) -> Name {
    let own = subscriber(address);
    let kept = if own.is_ipv4() { 24 } else { 48 };
    (first_bits(own, kept), kept)
}

/// The operator's reverse proxies: addresses, and how many of their first bits count.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proxies(Vec<(IpAddr, u8)>);

impl Proxies {
    /// Believes these networks, besides this machine.
    #[must_use]
    pub fn new(networks: Vec<(IpAddr, u8)>) -> Self {
        Self(networks)
    }

    /// Whether the operator named `address`.
    pub(crate) fn names(&self, address: IpAddr) -> bool {
        let address = address.to_canonical();
        self.0.iter().any(|&(network, kept)| {
            network.is_ipv4() == address.is_ipv4()
                && first_bits(network, kept) == first_bits(address, kept)
        })
    }

    /// Whether what `peer` says about whom it was asked by is believed.
    pub(super) fn believes(&self, peer: IpAddr) -> bool {
        peer.to_canonical().is_loopback() || self.names(peer)
    }

    /// Who asks: `peer`, or while the one asking is a proxy believed, whom it says it was asked
    /// by. What a client writes in the header itself is before what the proxies add, so it is
    /// never reached. Clients of this machine have the private address, so one that comes to the
    /// public one from here is a proxy.
    pub(super) fn client(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        let mut client = peer.to_canonical();
        let said = headers.get_all(FORWARDED).iter().rev();
        let hops = said.flat_map(|line| line.to_str().unwrap_or_default().rsplit(','));
        for hop in hops {
            if !self.believes(client) {
                break;
            }
            let Some(asked_by) = read_hop(hop.trim()) else {
                break;
            };
            client = asked_by.to_canonical();
        }
        client
    }
}

/// An address as proxies write it, some with its port.
fn read_hop(hop: &str) -> Option<IpAddr> {
    let with_port = || hop.parse().ok().map(|a: std::net::SocketAddr| a.ip());
    hop.parse().ok().or_else(with_port)
}

#[cfg(test)]
#[path = "address_tests.rs"]
mod tests;
