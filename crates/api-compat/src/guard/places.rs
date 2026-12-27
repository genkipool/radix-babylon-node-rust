//! Who holds the connections: how many each client has, and which one to close so that whoever
//! holds few still gets in when all of them are taken.

use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::Notify;

use crate::public::{Name, network};

/// One open connection.
#[derive(Debug)]
struct Holder {
    client: IpAddr,
    leave: Arc<Notify>,
}

/// The open connections of each network, by the order they came in.
#[derive(Debug, Default)]
struct Table {
    next: u64,
    networks: HashMap<Name, BTreeMap<u64, Holder>>,
}

impl Table {
    fn remove(&mut self, network: Name, id: u64) -> Option<Holder> {
        let held = self.networks.get_mut(&network)?;
        let holder = held.remove(&id);
        if held.is_empty() {
            self.networks.remove(&network);
        }
        holder
    }
}

/// The connections that count for someone.
#[derive(Debug, Clone, Default)]
pub(super) struct Places(Arc<Mutex<Table>>);

impl Places {
    fn table(&self) -> MutexGuard<'_, Table> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A place for `client`, unless it already has `most`.
    pub(super) fn take(&self, client: IpAddr, most: usize) -> Option<Place> {
        let mut table = self.table();
        let network = network(client);
        let of_client = |held: &BTreeMap<u64, Holder>| {
            let own = held.values().filter(|holder| holder.client == client);
            own.count()
        };
        if table.networks.get(&network).map_or(0, of_client) >= most {
            return None;
        }
        let id = table.next;
        table.next += 1;
        let leave = Arc::new(Notify::new());
        let holder = Holder {
            client,
            leave: Arc::clone(&leave),
        };
        table
            .networks
            .entry(network)
            .or_default()
            .insert(id, holder);
        Some(Place {
            places: self.clone(),
            network,
            id,
            leave,
        })
    }

    /// Asks one connection to leave so that the one in `place` can stay: the oldest of the
    /// client with most, in the network with most. `false`, and nobody leaves, unless that
    /// network has more than the one of `place`; so whoever has one connection never loses it.
    pub(super) fn make_room(&self, place: Option<&Place>) -> bool {
        let mut table = self.table();
        let own = place.and_then(|place| table.networks.get(&place.network));
        let own = own.map_or(1, BTreeMap::len);
        let most = table.networks.iter().max_by_key(|(_, held)| held.len());
        let Some((&network, held)) = most.filter(|(_, held)| held.len() > own) else {
            return false;
        };
        let mut clients: HashMap<IpAddr, (usize, u64)> = HashMap::new();
        for (&id, holder) in held {
            clients.entry(holder.client).or_insert((0, id)).0 += 1;
        }
        let Some(&(_, oldest)) = clients.values().max_by_key(|(count, _)| *count) else {
            return false;
        };
        let leaving = table.remove(network, oldest);
        leaving
            .inspect(|holder| holder.leave.notify_one())
            .is_some()
    }
}

/// One connection's place, given back when it ends.
#[derive(Debug)]
pub(super) struct Place {
    places: Places,
    network: Name,
    id: u64,
    leave: Arc<Notify>,
}

impl Place {
    /// Notified when the connection has to end to make room.
    pub(super) fn leave(&self) -> Arc<Notify> {
        Arc::clone(&self.leave)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.places.table().remove(self.network, self.id);
    }
}

#[cfg(test)]
#[path = "places_tests.rs"]
mod tests;
