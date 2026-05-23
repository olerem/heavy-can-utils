// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! `hcan-topology` - validate a node J1939 topology and generate systemd units.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use topology::{GenOptions, Topology};

#[derive(Parser)]
#[command(
    name = "hcan-topology",
    about = "Validate a heavy-can node J1939 topology and generate systemd units",
    arg_required_else_help = true
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Validate a topology description.
    Validate {
        /// Path to topology.toml
        file: PathBuf,
    },
    /// Generate hardened systemd units from a topology description.
    Generate {
        /// Path to topology.toml
        file: PathBuf,
        /// Directory the hcan-* binaries are installed in.
        #[arg(long, default_value = "/usr/bin")]
        bin_dir: String,
        /// Directory holding daemon config files (e.g. a gateway --bridge file).
        #[arg(long, default_value = "/etc/heavy-can")]
        config_dir: String,
        /// Emit units for the unprivileged `systemctl --user` manager (rootless
        /// smoke-testing); drops the privilege sandbox. Not for production.
        #[arg(long)]
        user: bool,
        /// Write unit files here instead of printing them to stdout.
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

fn load(file: &Path) -> Result<Topology> {
    let src =
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    Topology::from_toml(&src)
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Validate { file } => {
            let topo = load(&file)?;
            topo.validate()?;
            println!(
                "OK: {} group(s), {} unit(s)",
                topo.group.len(),
                topo.unit.len()
            );
        }
        Cmd::Generate {
            file,
            bin_dir,
            config_dir,
            user,
            out,
        } => {
            let topo = load(&file)?;
            let opts = GenOptions {
                bin_dir,
                config_dir,
                user,
            };
            let units = topo.generate(&opts)?;
            match out {
                Some(dir) => {
                    std::fs::create_dir_all(&dir)
                        .with_context(|| format!("creating {}", dir.display()))?;
                    for u in &units {
                        let path = dir.join(&u.filename);
                        std::fs::write(&path, &u.contents)
                            .with_context(|| format!("writing {}", path.display()))?;
                    }
                    eprintln!("Wrote {} unit(s) to {}", units.len(), dir.display());
                }
                None => {
                    for u in &units {
                        println!("# ==> {} <==", u.filename);
                        print!("{}", u.contents);
                        println!();
                    }
                }
            }
        }
    }
    Ok(())
}
