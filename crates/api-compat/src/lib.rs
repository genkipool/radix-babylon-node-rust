//! The Gateway API's routes answered from radixd's index (F3), in the JSON the Gateway's
//! clients read today (models of `babylon-gateway`, checked against recorded answers and the
//! live Gateway).
//!
//! [`model`] holds the answers' shapes; each route has a module that builds its answer from
//! the index without I/O beyond reading it, so the HTTP layer only parses and serialises.

pub mod account_rules;
pub mod at_ledger;
pub mod blueprint_json;
pub mod blueprints;
pub mod codes;
pub mod details;
pub mod details_state;
pub mod fungibles;
pub mod guard;
pub mod host;
pub mod http;
pub mod kv;
pub mod ledger;
pub mod location;
pub mod lockers;
pub mod metadata;
pub mod metadata_value;
pub mod minted;
pub mod model;
pub mod newtonsoft;
pub mod nf_data;
pub mod non_fungibles;
pub mod sbor_json;
pub mod serve;
pub mod shapes;
pub mod status;
pub mod substates;
pub mod supply;
#[cfg(test)]
mod support_tests;
pub mod validation;
pub mod vault_details;

pub use fungibles::{FungiblesError, FungiblesRequest, fungibles_page, page_from_rows};
pub use ledger::{LedgerStateError, iso_millis, ledger_state, ledger_state_at};
pub use model::LedgerState;
