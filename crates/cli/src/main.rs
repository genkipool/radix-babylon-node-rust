//! The process shell: reads the outside world, hands it to the library, prints the outcome.

mod admin_server;
mod class_data_fs;
mod export_shell;
#[cfg(feature = "index")]
mod index_service;
#[cfg(not(feature = "index"))]
#[path = "index_off.rs"]
mod index_service;
mod metrics_server;
mod real_host;
mod shell;

use std::ffi::OsString;
use std::io::Write as _;
use std::process::ExitCode;

use radix_babylon_node_rust::export_args::{export_run_args, export_verify_args};
use radix_babylon_node_rust::{
    DEFAULT_CONFIG, KEYSTORE_PASSWORD_FILE_VAR, KEYSTORE_PASSWORD_VAR, Outcome, PasswordSource,
    exit, hand_over_password, launch_refusal, load_config, plan_launch, prompted_password_file,
    run,
};
use radixd_i18n::{Arg, Catalog, Lang};

use real_host::{RealHost, read_file};

fn locale() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
}

fn main() -> ExitCode {
    if let Some(code) = index_service::seed_child(std::env::args_os()) {
        return code;
    }
    let outcome = match Catalog::new(Lang::from_locale(locale().as_deref())) {
        Ok(catalog) => {
            let argv: Vec<OsString> = std::env::args_os().collect();
            if argv.get(1).is_some_and(|a| a == "run") && argv.len() <= 3 {
                serve(argv.get(2), &catalog)
            } else if argv.get(1).is_some_and(|a| a == "export")
                && argv.get(2).is_some_and(|a| a == "run")
            {
                export(&argv[3..], &catalog)
            } else if argv.get(1).is_some_and(|a| a == "export")
                && argv.get(2).is_some_and(|a| a == "verify")
            {
                export_verify(&argv[3..], &catalog)
            } else if argv.get(1).is_some_and(|a| a == "mcp") && argv.len() <= 3 {
                mcp(argv.get(2), &catalog)
            } else {
                run(argv, std::env::vars_os().collect(), &catalog, &RealHost)
            }
        }
        // Only reachable if a catalog compiled into the binary is broken; the tests load each.
        Err(err) => Outcome::err(exit::CRITICAL, format!("{err}\n")),
    };
    // A closed pipe is not worth a panic; the exit status still says what happened.
    let _ = std::io::stdout().write_all(outcome.stdout.as_bytes());
    let _ = std::io::stderr().write_all(outcome.stderr.as_bytes());
    ExitCode::from(outcome.code)
}

/// `radixd run [config]`: check the configuration, work out the launch, supervise the node.
fn serve(path: Option<&OsString>, catalog: &Catalog) -> Outcome {
    let path = path.map_or_else(
        || DEFAULT_CONFIG.to_owned(),
        |p| p.to_string_lossy().into_owned(),
    );
    let checked = match load_config(&path, std::env::vars_os().collect(), catalog, &read_file) {
        Ok(checked) => checked,
        Err(refused) => return refused,
    };
    let env_text = match checked.config.java.environment_file() {
        Some(file) => match read_file(file) {
            Ok(text) => Some(text),
            Err(e) => {
                return refuse(catalog.text(e.message_id(), &[("path", Arg::Text(file))]));
            }
        },
        _ => None,
    };
    match plan_launch(&checked.config, env_text.as_deref()) {
        Ok(mut launch) => {
            let inherited = [KEYSTORE_PASSWORD_VAR, KEYSTORE_PASSWORD_FILE_VAR]
                .iter()
                .any(|v| std::env::var_os(v).is_some());
            let credentials = std::env::var_os("CREDENTIALS_DIRECTORY");
            let runtime = std::env::var_os("RUNTIME_DIRECTORY");
            let source = PasswordSource {
                credentials: credentials.as_deref().map(std::path::Path::new),
                inherited,
                runtime: runtime.as_deref().map(std::path::Path::new),
            };
            let handed = hand_over_password(
                &mut launch,
                &checked.config.java,
                &source,
                &path,
                catalog,
                &read_file,
            );
            // A typed password is read once: it never stays on disk, even when refused.
            if let Some(file) = prompted_password_file(&checked.config.java, &source) {
                let _ = std::fs::remove_file(file);
            }
            if let Err(text) = handed {
                return refuse(text);
            }
            if let Some(archive) = checked.config.java.class_data_archive() {
                class_data_fs::prepare(archive, &mut launch, catalog);
            }
            shell::run(&launch, &checked.config, &path, catalog)
        }
        Err(e) => refuse(launch_refusal(&path, &e, catalog)),
    }
}

fn refuse(text: String) -> Outcome {
    Outcome::err(exit::CRITICAL, format!("{text}\n"))
}

/// `radix-cli mcp [config]`: the MCP server on stdin/stdout, one JSON line each way.
fn mcp(path: Option<&OsString>, catalog: &Catalog) -> Outcome {
    use std::io::{BufRead as _, Read as _, Write as _};
    let tools = radix_babylon_node_rust::HostTools {
        host: &RealHost,
        path: path.map_or_else(
            || DEFAULT_CONFIG.to_owned(),
            |p| p.to_string_lossy().into_owned(),
        ),
        vars: std::env::vars_os().collect(),
        catalog,
    };
    let limit = u64::try_from(radixd_mcp::MAX_LINE_BYTES + 2).unwrap_or(u64::MAX);
    let mut input = std::io::stdin().lock();
    let mut out = std::io::stdout().lock();
    loop {
        let mut line = String::new();
        // A line longer than the limit arrives cut and is answered as an invalid request.
        match (&mut input).take(limit).read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if let Some(answer) = radixd_mcp::handle(line.trim_end(), &tools)
            && writeln!(out, "{answer}")
                .and_then(|()| out.flush())
                .is_err()
        {
            break;
        }
    }
    Outcome::out(exit::OK, String::new())
}

/// `export run --core-api=URL --network=NAME --out=DIR [--max-segments=N] [--retries=N]`.
fn export(words: &[OsString], catalog: &Catalog) -> Outcome {
    match export_run_args(words) {
        Ok(args) => export_shell::run(&args, catalog),
        Err(id) => refuse(catalog.text(id, &[])),
    }
}

/// `export verify --out=DIR [--core-api=URL --network=NAME [--allow-pruning=FILE]] [--sample=N]`.
fn export_verify(words: &[OsString], catalog: &Catalog) -> Outcome {
    let args = match export_verify_args(words) {
        Ok(args) => args,
        Err(id) => return refuse(catalog.text(id, &[])),
    };
    let node = args
        .node
        .as_ref()
        .map(|(api, net)| export_shell::http_pages(api, net, 3));
    let allow = args
        .allow_pruning
        .as_deref()
        .zip(args.node.as_ref())
        .map(|(file, (_, network))| export_shell::Allow { file, network });
    export_shell::verify_export(
        &args.out,
        node.as_ref()
            .map(|n| n as &dyn radixd_history_export::LedgerPages),
        args.sample,
        allow.as_ref(),
        catalog,
    )
}
