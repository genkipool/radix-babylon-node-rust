//! One `Tools` for every test, unit and integration alike: fixed answers that tell each tool
//! apart, a node that is up or down, and, when asked, the operations it received.

use std::cell::RefCell;

use serde_json::{Value, json};

use crate::{Operation, Tools};

/// A `Tools` with fixed answers. Built with [`FakeTools::running`], [`FakeTools::stopped`] or
/// [`FakeTools::recording`].
#[derive(Debug)]
pub struct FakeTools {
    running: bool,
    asked: Option<RefCell<Vec<Operation>>>,
}

impl FakeTools {
    /// A node that is up and a service that can write its file.
    #[must_use]
    pub const fn running() -> Self {
        Self {
            running: true,
            asked: None,
        }
    }

    /// A node that is down; it also stands for a service that cannot write its file.
    #[must_use]
    pub const fn stopped() -> Self {
        Self {
            running: false,
            asked: None,
        }
    }

    /// A running node that keeps every operation it is asked (so a long run should not use it).
    #[must_use]
    pub const fn recording() -> Self {
        Self {
            running: true,
            asked: Some(RefCell::new(Vec::new())),
        }
    }

    /// The operations asked so far, oldest first (none unless built with `recording`).
    #[must_use]
    pub fn asked(&self) -> Vec<Operation> {
        self.asked
            .as_ref()
            .map_or_else(Vec::new, |a| a.borrow().clone())
    }
}

impl Tools for FakeTools {
    fn config_writable(&self) -> bool {
        self.running
    }

    fn status(&self) -> Result<Value, String> {
        if self.running {
            Ok(json!({ "schema": 1, "phase": "running", "health": "up" }))
        } else {
            Err("radixd is not running".to_owned())
        }
    }

    fn config(&self) -> Result<Value, String> {
        Ok(
            json!({ "values": { "node_type": { "value": "full", "origin": "file" } }, "warnings": [] }),
        )
    }

    fn storage(&self) -> Result<Value, String> {
        Ok(json!({ "schema": 1, "pruning": { "first_kept_version": 7 } }))
    }

    fn doctor(&self) -> Result<Value, String> {
        Ok(json!({ "schema": 1, "worst": "warning", "findings": [] }))
    }

    fn sync(&self) -> Result<Value, String> {
        Ok(json!({ "versions_behind": 0 }))
    }

    fn peers(&self) -> Result<Value, String> {
        Ok(json!({ "peers": 3 }))
    }

    fn metrics(&self, prefix: &str) -> Result<Value, String> {
        Ok(json!({ "prefix": prefix }))
    }

    /// Opening `public_http` is refused as the service refuses it to a user who is not root;
    /// anything else is done, and the answer names it.
    fn act(&self, op: &Operation) -> Result<Value, String> {
        if let Some(asked) = &self.asked {
            asked.borrow_mut().push(op.clone());
        }
        match op {
            Operation::ConfigSet { key, .. } if key == "public_http" => {
                Err("refused: not-root".to_owned())
            }
            other => Ok(json!({ "done": format!("{other:?}") })),
        }
    }
}
