#![forbid(unsafe_code)]
// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

mod bridge;
mod config;
mod tecu;

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Parser;
use heavy_can_core::diag::{Verbosity, init_logging};
use heavy_can_daemon::{Worker, supervise};
use j1939::address::Identity;

#[derive(Parser, Debug)]
#[command(
    name = "hcan-tecud",
    about = "TECU and J1939 Gateway Daemon",
    arg_required_else_help = true
)]
struct Args {
    /// Path to the configuration file (tecud.toml)
    #[arg(short, long, default_value = "tecud.toml")]
    config: PathBuf,

    /// Bind a J1939 identity to an interface, can-utils style: IFACE:SA|NAME
    /// (repeatable). Two hex digits (no 0x) is a static source address; a wider
    /// value is a NAME, whose address is claimed elsewhere (e.g. by hcan-acd).
    /// Overrides identities from the config file.
    /// Example: --bind vcan-pt:FB --bind vcan-iso:2100000000000137
    #[arg(long = "bind", value_name = "IFACE:SA|NAME", value_parser = parse_bind)]
    bind: Vec<BindArg>,

    /// Quiet mode: no logging.
    #[arg(short = 'q', long = "quiet", conflicts_with = "verbose")]
    quiet: bool,

    /// Increase verbosity: -v for debug, -vv for trace.
    #[arg(short = 'v', long = "verbose", action = clap::ArgAction::Count)]
    verbose: u8,
}

/// A `--bind IFACE:SA|NAME` mapping of a device to the identity to use on it.
#[derive(Clone, Debug)]
struct BindArg {
    device: String,
    identity: Identity,
}

fn parse_bind(val: &str) -> Result<BindArg, String> {
    let (device, identity) = j1939::address::parse_endpoint(val)?;
    Ok(BindArg { device, identity })
}

/// Resolve a device's J1939 identity: `--bind` first (the portable,
/// topology-owned source), then the config file's `[interfaces]` (preferring
/// the NAME) for backward compatibility. `None` if neither provides one.
fn iface_identity(
    binds: &HashMap<String, Identity>,
    config: &config::Config,
    device: &str,
) -> Option<Identity> {
    if let Some(&id) = binds.get(device) {
        return Some(id);
    }
    for iface in config.interfaces.values() {
        if iface.device == device {
            return Some(if iface.j1939_name != 0 {
                Identity::Name(iface.j1939_name)
            } else {
                Identity::Address(iface.claim_address)
            });
        }
    }
    None
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();

    let verbosity = Verbosity::from_flags(args.quiet, args.verbose);
    init_logging(verbosity);

    log::info!("hcan-tecud starting...");

    let config_path = args.config.to_str().unwrap_or("tecud.toml");
    let config = config::Config::load(config_path)
        .with_context(|| format!("Failed to load config from {}", config_path))?;

    log::debug!("Loaded configuration:\n{:#?}", config);

    // Identities from --bind (portable, topology-owned) take precedence over
    // any identity in the config file.
    let binds: HashMap<String, Identity> = args
        .bind
        .iter()
        .map(|b| (b.device.clone(), b.identity))
        .collect();

    let mut workers: Vec<Worker> = Vec::new();
    build_bridge_workers(&config, &mut workers);
    build_translate_workers(&config, &binds, &mut workers);

    supervise(workers, "hcan-tecud").await
}

/// Append a bridge worker for each configured bridge route.
fn build_bridge_workers(config: &config::Config, workers: &mut Vec<Worker>) {
    let Some(bridge) = &config.bridge else {
        return;
    };
    for route in &bridge.route {
        let src = route.src_if.clone();
        let dst = route.dst_if.clone();
        let pgns = route.pass_pgns.clone();
        let name = format!("bridge:{src}->{dst}");
        workers.push(Worker::new(name, async move {
            bridge::worker::run_bridge(&src, &dst, &pgns).await
        }));
    }
}

/// Append a translate worker for each configured plugin that resolves an
/// identity and names a known module.
fn build_translate_workers(
    config: &config::Config,
    binds: &HashMap<String, Identity>,
    workers: &mut Vec<Worker>,
) {
    let Some(translate) = &config.translate else {
        return;
    };
    for plugin in &translate.plugin {
        let Some(identity) = iface_identity(binds, config, &plugin.tx_if) else {
            log::error!(
                "skipping plugin '{}': no identity (--bind or config) for tx interface '{}'",
                plugin.module,
                plugin.tx_if
            );
            continue;
        };
        match make_translate_worker(plugin, identity) {
            Some(worker) => workers.push(worker),
            None => log::warn!("Unknown translate module '{}', ignoring", plugin.module),
        }
    }
}

/// The first two bytes of a language code (ISO 639-1), padding with `en` if the
/// configured string is shorter than two characters.
fn language_code_bytes(code: &str) -> [u8; 2] {
    let b = code.as_bytes();
    [
        b.first().copied().unwrap_or(b'e'),
        b.get(1).copied().unwrap_or(b'n'),
    ]
}

/// Build the worker for a single translate plugin, or `None` if the module name
/// is not recognised.
fn make_translate_worker(plugin: &config::TranslatePlugin, identity: Identity) -> Option<Worker> {
    let rx_if = plugin.rx_if.clone();
    let tx_if = plugin.tx_if.clone();
    let listen_pgns = plugin.listen_pgns.clone();
    // ISO 11783-9 tractor class (1/2/3), defaulting to Class 1.
    let tractor_class = plugin.tractor_class.unwrap_or(1);
    // Two-letter language code for the Language Command (65039), default "en".
    let language_code = language_code_bytes(plugin.language.as_deref().unwrap_or("en"));
    // Maximum time of tractor power (A.12), minutes; default 2 min.
    let max_power_time_min = plugin.max_power_time_min.unwrap_or(2);
    match plugin.module.as_str() {
        "iso11783_9" => {
            let name = format!("iso11783_9:{rx_if}->{tx_if}");
            Some(Worker::new(name, async move {
                tecu::plugins::iso11783_9::run_tecu_plugin(
                    &rx_if,
                    &tx_if,
                    identity,
                    listen_pgns,
                    tractor_class,
                    language_code,
                    max_power_time_min,
                )
                .await
            }))
        }
        "generic_j1939_snat" => {
            let name = format!("generic_snat:{rx_if}->{tx_if}");
            Some(Worker::new(name, async move {
                tecu::plugins::generic_j1939_snat::run_generic_snat(
                    &rx_if,
                    &tx_if,
                    identity,
                    listen_pgns,
                )
                .await
            }))
        }
        _ => None,
    }
}
