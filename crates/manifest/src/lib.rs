//! What a user transaction's manifest says before it runs, by the rules of the Radix Engine
//! Toolkit the Gateway asks: the classes it is of, and the accounts and resources it uses.
//!
//! Of a V2 transaction only the root intent's manifest is read, as the Gateway does.
#![warn(missing_docs)]

mod classes;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
mod uses;

pub use classes::{ManifestClass, manifest_classes};
pub use uses::{ManifestUses, manifest_uses};
