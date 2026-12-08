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

    fn unreachable(&self, url: &str) -> String {
        self.catalog.text(
            "mcp-node-unreachable",
            &[("url", radixd_i18n::Arg::Text(url))],
        )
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
        let status = parse_status(&answer)
            .map_err(|code| crate::node_cmd::refusal_text(&code, self.catalog))?;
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

    fn sync(&self) -> Result<Value, String> {
        let checked = self.checked()?;
        let health_url = checked.config.health_url();
        let base = crate::mcp_reads::system_base(health_url);
        let sync = self.host.get(&format!("{base}/network-sync-status"));
        let health = self.host.get(health_url);
        crate::mcp_reads::sync_summary(sync.as_deref(), health.as_deref())
            .ok_or_else(|| self.unreachable(base))
    }

    fn peers(&self) -> Result<Value, String> {
        let checked = self.checked()?;
        let base = crate::mcp_reads::system_base(checked.config.health_url());
        let body = self.host.get(&format!("{base}/peers"));
        crate::mcp_reads::peers_summary(body.as_deref()).ok_or_else(|| self.unreachable(base))
    }

    fn metrics(&self, prefix: &str) -> Result<Value, String> {
        let checked = self.checked()?;
        let node_config = checked
            .config
            .java
            .config_file
            .as_deref()
            .and_then(|p| self.host.read(p).ok())
            .unwrap_or_default();
        let url = crate::node_metrics_url(&node_config);
        let text = self.host.get(&url).ok_or_else(|| self.unreachable(&url))?;
        Ok(crate::mcp_reads::metrics_summary(&text, prefix))
    }

    /// The service runs as the node's user: a file and a folder that only root may write (what
    /// `init` makes) cannot be changed by it. Anything unreadable is left to the service to say.
    fn config_writable(&self) -> bool {
        use std::os::unix::fs::MetadataExt as _;
        let path = std::path::Path::new(&self.path);
        let folder = path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(std::path::Path::new("."));
        let (Ok(file), Ok(folder)) = (std::fs::metadata(path), std::fs::metadata(folder)) else {
            return true;
        };
        !root_only(file.uid(), folder.uid(), folder.mode())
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

/// A file root owns in a folder only root may change: the service cannot replace it.
const fn root_only(file_uid: u32, folder_uid: u32, folder_mode: u32) -> bool {
    file_uid == 0 && folder_uid == 0 && folder_mode & 0o022 == 0
}

#[cfg(test)]
#[path = "mcp_cmd_tests.rs"]
mod tests;
