//! `api` and `api set`: where the node's APIs, and radixd's metrics, listen.
//!
//! The node's APIs are set in its own `.config` (`api.<name>.bind_address` and `.port`); radixd's
//! metrics in `radixd.toml`. Opening a node API to the network needs `--yes`, after saying what it
//! exposes; the metrics stay on this machine until they can ask for a token.

use std::ffi::OsString;
use std::fmt::Write as _;

use radixd_i18n::{Arg, Catalog};

use crate::api_listen::{Listen, METRICS, Ports, parse_listen};
use crate::node_config::{NODE_APIS, read_properties, set_property};
use crate::{Host, Outcome, exit, line, load_config, prefixed_env};

struct Request<'a> {
    api: &'a str,
    address: &'a str,
    yes: bool,
    path: &'a str,
}

fn parse_set<'a>(words: &[&'a str]) -> Option<Request<'a>> {
    let yes = words.contains(&"--yes");
    let rest: Vec<&str> = words.iter().copied().filter(|w| *w != "--yes").collect();
    let (api, address, path) = match rest.as_slice() {
        [api, address] => (*api, *address, crate::DEFAULT_CONFIG),
        [api, address, path] => (*api, *address, *path),
        _ => return None,
    };
    Some(Request {
        api,
        address,
        yes,
        path,
    })
}

/// `api [PATH]`: where every API listens, and whether the network can reach it.
pub(crate) fn api_list(
    path: &str,
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let checked = match load_config(path, vars, catalog, &|p| host.read(p)) {
        Ok(c) => c,
        Err(refused) => return refused,
    };
    let node_text = match node_config_text(&checked.config, catalog, host) {
        Ok(t) => t,
        Err(refused) => return refused,
    };
    let metrics = parse_listen(checked.config.metrics_bind(), 0);
    let node = read_properties(&node_text);
    let rows = NODE_APIS
        .iter()
        .map(|(api, _)| ((*api).to_owned(), node.listen(api)))
        .chain([(format!("{METRICS} (radixd)"), metrics)]);
    let mut out = String::new();
    let mut open = false;
    for (name, listen) in rows {
        let Some(listen) = listen else { continue };
        open |= !listen.is_local();
        let reach = catalog.text(
            if listen.is_local() {
                "api-local"
            } else {
                "api-open"
            },
            &[],
        );
        let _ = writeln!(out, "{name:<18} {:<24} {reach}", listen.address());
    }
    Outcome::out(if open { exit::WARNING } else { exit::OK }, out)
}

fn node_config_text(
    config: &radixd_config::Config,
    catalog: &Catalog,
    host: &dyn Host,
) -> Result<String, Outcome> {
    let Some(node_path) = config.java.config_file() else {
        return Err(Outcome::refused(
            exit::CRITICAL,
            catalog,
            "api-no-node-config",
            &[],
        ));
    };
    host.read(node_path).map_err(|e| {
        Outcome::refused(
            exit::CRITICAL,
            catalog,
            e.message_id(),
            &[("path", Arg::Text(node_path))],
        )
    })
}

/// `api set NAME ADDRESS [--yes] [PATH]`.
pub(crate) fn api_set(
    words: &[&str],
    vars: Vec<(OsString, OsString)>,
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let Some(req) = parse_set(words) else {
        return Outcome::refused(exit::USAGE, catalog, "api-set-usage", &[]);
    };
    let env = match prefixed_env(vars.clone()) {
        Ok(env) => env,
        Err(bad) => {
            return Outcome::refused(
                exit::CRITICAL,
                catalog,
                "env-not-text",
                &[("name", Arg::Text(&bad))],
            );
        }
    };
    // The text that was checked is the text edited: the file is read once (`load_config` reads
    // only the file it is given).
    let toml_text = std::cell::RefCell::new(String::new());
    let read = |p: &str| {
        let text = host.read(p)?;
        toml_text.replace(text.clone());
        Ok(text)
    };
    let checked = match load_config(req.path, vars, catalog, &read) {
        Ok(c) => c,
        Err(refused) => return refused,
    };
    let toml = Toml {
        path: req.path,
        text: toml_text.into_inner(),
    };
    let node_text = match node_config_text(&checked.config, catalog, host) {
        Ok(t) => t,
        Err(refused) => return refused,
    };
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let ports = Ports::of(&node_text, checked.config.metrics_bind());
    if req.api == METRICS {
        set_metrics(&req, &ports, &toml, &env, catalog, host)
    } else if let Some(current) = read_properties(&node_text).listen(req.api) {
        let node_path = checked.config.java.config_file().unwrap_or_default();
        let Some(new) = parse_listen(req.address, current.port) else {
            return bad_address(&req, catalog);
        };
        if new == current {
            return unchanged(&req, &new, catalog);
        }
        if let Some(taken_by) = ports.taken(new.port, req.api) {
            return port_taken(&new, taken_by, catalog);
        }
        if !new.is_local() && !req.yes {
            return needs_yes(&req, &new, catalog);
        }
        let set = NodeSet {
            node_path,
            node_text: &node_text,
            toml: &toml,
            config: &checked.config,
            env: &env,
        };
        set.apply(&req, &new, catalog, host)
    } else {
        Outcome::refused(
            exit::USAGE,
            catalog,
            "api-unknown",
            &[("api", Arg::Text(req.api))],
        )
    }
}

fn bad_address(req: &Request<'_>, catalog: &Catalog) -> Outcome {
    Outcome::refused(
        exit::USAGE,
        catalog,
        "api-bad-address",
        &[("address", Arg::Text(req.address))],
    )
}

fn unchanged(req: &Request<'_>, new: &Listen, catalog: &Catalog) -> Outcome {
    let address = new.address();
    Outcome::out(
        exit::OK,
        line(catalog.text(
            "api-unchanged",
            &[
                ("api", Arg::Text(req.api)),
                ("address", Arg::Text(&address)),
            ],
        )),
    )
}

fn port_taken(new: &Listen, owner: &str, catalog: &Catalog) -> Outcome {
    Outcome::refused(
        exit::USAGE,
        catalog,
        "api-port-taken",
        &[
            ("port", Arg::Count(u64::from(new.port))),
            ("owner", Arg::Text(owner)),
        ],
    )
}

fn needs_yes(req: &Request<'_>, new: &Listen, catalog: &Catalog) -> Outcome {
    let address = new.address();
    let mut text = line(catalog.text(
        "api-open-needs-yes",
        &[
            ("api", Arg::Text(req.api)),
            ("address", Arg::Text(&address)),
        ],
    ));
    text.push_str(&line(
        catalog.text(&format!("api-exposes-{}", req.api), &[]),
    ));
    Outcome::err(exit::USAGE, text)
}

fn set_metrics(
    req: &Request<'_>,
    ports: &Ports,
    toml: &Toml<'_>,
    env: &[(&str, &str)],
    catalog: &Catalog,
    host: &dyn Host,
) -> Outcome {
    let current = ports
        .0
        .iter()
        .find(|(o, _)| o == METRICS)
        .map_or(0, |(_, p)| *p);
    let Some(new) = parse_listen(req.address, current) else {
        return bad_address(req, catalog);
    };
    if !new.is_local() {
        return Outcome::refused(exit::USAGE, catalog, "api-metrics-local-only", &[]);
    }
    if let Some(taken_by) = ports.taken(new.port, METRICS) {
        return port_taken(&new, taken_by, catalog);
    }
    match write_toml(toml, "metrics.bind", &new.address(), env, catalog, host) {
        Ok(()) => done(req, req.path, &new, catalog),
        Err(refused) => refused,
    }
}

/// `radixd.toml`, by path, with the text `load_config` checked.
struct Toml<'a> {
    path: &'a str,
    text: String,
}

fn write_toml(
    toml: &Toml<'_>,
    key: &str,
    value: &str,
    env: &[(&str, &str)],
    catalog: &Catalog,
    host: &dyn Host,
) -> Result<(), Outcome> {
    let path = toml.path;
    let edited = radixd_config::set_key(&toml.text, key, value, env).map_err(|_| {
        Outcome::refused(
            exit::CRITICAL,
            catalog,
            "api-config-refused",
            &[("path", Arg::Text(path))],
        )
    })?;
    host.replace(path, &edited.text).map_err(|e| {
        Outcome::refused(
            exit::CRITICAL,
            catalog,
            e.message_id(),
            &[("path", Arg::Text(path))],
        )
    })
}

struct NodeSet<'a> {
    node_path: &'a str,
    node_text: &'a str,
    toml: &'a Toml<'a>,
    config: &'a radixd_config::Config,
    env: &'a [(&'a str, &'a str)],
}

impl NodeSet<'_> {
    fn apply(
        &self,
        req: &Request<'_>,
        new: &Listen,
        catalog: &Catalog,
        host: &dyn Host,
    ) -> Outcome {
        let bind_key = format!("api.{}.bind_address", req.api);
        let port_key = format!("api.{}.port", req.api);
        let text = set_property(self.node_text, &bind_key, &new.host);
        let text = set_property(&text, &port_key, &new.port.to_string());
        if let Err(e) = host.replace(self.node_path, &text) {
            return Outcome::refused(
                exit::CRITICAL,
                catalog,
                e.message_id(),
                &[("path", Arg::Text(self.node_path))],
            );
        }
        let mut out = done(req, self.node_path, new, catalog);
        // radixd probes health on the System API: it follows the API, unless the operator chose
        // another health URL by hand.
        let old_url = read_properties(self.node_text).system_health_url();
        let new_url = read_properties(&text).system_health_url();
        if req.api == "system" && self.config.health_url() == old_url && new_url != old_url {
            match write_toml(
                self.toml,
                "java.health_url",
                &new_url,
                self.env,
                catalog,
                host,
            ) {
                Ok(()) => out.stdout.push_str(&line(
                    catalog.text("api-health-followed", &[("url", Arg::Text(&new_url))]),
                )),
                Err(refused) => {
                    out.code = refused.code;
                    out.stderr = refused.stderr;
                }
            }
        }
        if !new.is_local() {
            out.code = out.code.max(exit::WARNING);
            out.stdout.push_str(&line(
                catalog.text(&format!("api-exposes-{}", req.api), &[]),
            ));
        }
        out
    }
}

fn done(req: &Request<'_>, path: &str, new: &Listen, catalog: &Catalog) -> Outcome {
    let address = new.address();
    Outcome::out(
        exit::OK,
        line(catalog.text(
            "api-set-done",
            &[
                ("api", Arg::Text(req.api)),
                ("address", Arg::Text(&address)),
                ("path", Arg::Text(path)),
            ],
        )),
    )
}

#[cfg(test)]
#[path = "api_cmd_tests.rs"]
mod tests;
