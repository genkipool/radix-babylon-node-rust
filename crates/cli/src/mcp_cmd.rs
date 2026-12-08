//! The MCP tools' answers, read the same way the CLI reads them (plan §3.7: one core for both).

use std::ffi::OsString;

use radixd_admin_core::{Request, encode, parse_status};
use radixd_i18n::Catalog;
use serde_json::{Value, json};

use crate::{Host, load_config};

/// [`radixd_mcp::Tools`] over the real configuration and service.
pub struct HostTools<'a> {
    /// Files and the service socket.
    pub host: &'a dyn Host,
    /// The configuration file.
    pub path: String,
    /// The environment, for `RADIXD_…` overrides.
    pub vars: Vec<(OsString, OsString)>,
    /// For refusal sentences.
    pub catalog: &'a Catalog,
}

impl std::fmt::Debug for HostTools<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostTools")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl HostTools<'_> {
    fn checked(&self) -> Result<radixd_config::Checked, String> {
        load_config(&self.path, self.vars.clone(), self.catalog, &|p| {
            self.host.read(p)
        })
        .map_err(|refused| refused.stderr.trim_end().to_owned())
    }
}

impl radixd_mcp::Tools for HostTools<'_> {
    fn status(&self) -> Result<Value, String> {
        let checked = self.checked()?;
        let socket = checked.config.admin_socket();
        let answer = self
            .host
            .ask(socket, &encode(&Request::Status))
            .map_err(|e| {
                self.catalog.text(
                    e.message_id(),
                    &[("socket", radixd_i18n::Arg::Text(socket))],
                )
            })?;
        let status = parse_status(&answer).map_err(|code| format!("refused: {code}"))?;
        serde_json::to_value(status).map_err(|_| "encode".to_owned())
    }

    fn storage(&self) -> Result<Value, String> {
        crate::storage_cmd::gather(&self.path, self.vars.clone(), self.catalog, self.host)
            .map(|s| crate::storage_cmd::storage_json(&s))
            .map_err(|refused| refused.stderr.trim_end().to_owned())
    }

    fn doctor(&self) -> Result<Value, String> {
        let out = crate::doctor_cmd::doctor(
            true,
            Some(&self.path),
            self.vars.clone(),
            self.catalog,
            self.host,
        );
        serde_json::from_str(out.stdout.trim()).map_err(|_| out.stderr.trim_end().to_owned())
    }

    fn act(&self, op: &radixd_mcp::Operation) -> Result<Value, String> {
        let request = match op {
            radixd_mcp::Operation::Restart => Request::NodeRestart,
            radixd_mcp::Operation::Stop => Request::NodeStop,
            radixd_mcp::Operation::Start => Request::NodeStart,
            radixd_mcp::Operation::ConfigSet { key, value } => Request::ConfigSet {
                key: key.clone(),
                value: value.clone(),
            },
        };
        let done = crate::node_cmd::ask_action(
            &request,
            &self.path,
            self.vars.clone(),
            self.catalog,
            self.host,
        )?;
        serde_json::to_value(done).map_err(|_| "encode".to_owned())
    }

    fn config(&self) -> Result<Value, String> {
        let checked = self.checked()?;
        let values: serde_json::Map<String, Value> = radixd_config::effective(&checked.config)
            .into_iter()
            .map(|(k, v)| {
                let origin = match checked.origins.get(&k) {
                    Some(radixd_config::Origin::File) => "file",
                    Some(radixd_config::Origin::Env) => "env",
                    None => "default",
                };
                (k, json!({ "value": v, "origin": origin }))
            })
            .collect();
        let warnings: Vec<&str> = checked.warnings.iter().map(|w| w.code()).collect();
        Ok(json!({ "values": values, "warnings": warnings }))
    }
}

#[cfg(test)]
#[path = "mcp_cmd_tests.rs"]
mod tests;
