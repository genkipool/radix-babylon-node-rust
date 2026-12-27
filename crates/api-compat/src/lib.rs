//! The Gateway API's routes answered from radixd's index (F3), in the JSON the Gateway's
//! clients read today (models of `babylon-gateway`, checked against recorded answers and the
//! live Gateway).
//!
//! The `model` module holds the answers' shapes; each route has a module that builds its answer
//! from the index without I/O beyond reading it, so the HTTP layer only parses and serialises.
#![warn(missing_docs)]

pub(crate) mod account_rules;
pub(crate) mod address;
pub(crate) mod at_ledger;
pub(crate) mod blueprint_json;
pub(crate) mod blueprints;
pub(crate) mod codes;
pub(crate) mod cost;
pub mod details;
pub(crate) mod details_state;
pub(crate) mod dotnet_base64;
pub(crate) mod entity_schemas;
pub mod faults;
pub mod fungibles;
pub mod guard;
pub(crate) mod holders;
pub mod host;
pub mod http;
pub(crate) mod implicit;
pub(crate) mod kv;
pub mod ledger;
pub(crate) mod location;
pub(crate) mod lockers;
pub(crate) mod metadata;
pub(crate) mod metadata_value;
pub(crate) mod minted;
pub(crate) mod model;
pub(crate) mod newtonsoft;
pub(crate) mod nf_data;
pub(crate) mod node_said;
pub(crate) mod non_fungibles;
pub(crate) mod package_touches;
pub(crate) mod paging;
pub mod public;
pub(crate) mod role_badges;
pub(crate) mod rounds;
pub mod sbor_json;
pub mod serve;
pub(crate) mod shapes;
pub(crate) mod status;
pub(crate) mod submissions;
pub(crate) mod substates;
pub(crate) mod supply;
#[cfg(test)]
mod support_tests;
pub mod tls;
pub(crate) mod turns;
pub(crate) mod tx_details;
pub(crate) mod tx_status;
pub(crate) mod tx_stream;
pub(crate) mod uptime;
pub(crate) mod validation;
pub(crate) mod validators;
pub(crate) mod vault_details;

pub use fungibles::{FungiblesError, FungiblesRequest, page_from_rows};
pub use ledger::{LedgerStateError, iso_millis, ledger_state, ledger_state_at};
pub use model::LedgerState;
pub use nf_data::DataError;
