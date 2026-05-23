// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Node-level J1939 topology description, validation, and systemd generation.
//!
//! A topology has two kinds of entry:
//!
//! * `[group.*]` - a **NAME identity** on a segment, claimed and defended by one `hcan-acd`.
//!   Function daemons bind this NAME with `--local-name` and inherit the claimed address from the
//!   kernel. See `docs/address-claiming.md`.
//! * `[unit.*]` - a **daemon instance** = one systemd service. Its identity is one of: a `group`
//!   (NAME, acd-backed), a static `address` (`IFACE:SA`, no acd), or `groups` (a multi-segment
//!   gateway such as `tecud`, binding each via `--bind`).
//!
//! [`Topology::generate`] lowers this to hardened systemd units: a per-group (or
//! per-gateway) `.slice` and `.target`, the `acd` service (ordered *after* its
//! data daemons so they are bound and ready the instant the address is claimed),
//! and the daemon services - all path-free, with BSP paths supplied at generation.

use std::collections::BTreeMap;

use anyhow::{Context, Result, anyhow, bail};
use j1939::address::Identity;
use serde::Deserialize;

/// Function daemons that bind a single identity with `--local-name` /
/// `--local-address` (a `group` or static `address` unit).
pub const FUNCTION_DAEMONS: &[&str] = &[
    "eecd",
    "et1d",
    "ddd",
    "hoursd",
    "ccvsd",
    "vdhrd",
    "etc2d",
    "air1d",
    "ptod",
    "hitchd",
    "cabd",
    "dm1d",
    "pdmd",
    "timedated",
];

/// Gateway daemons that span segments and bind their identities with `--bind`
/// (a `groups` unit).
pub const GATEWAY_DAEMONS: &[&str] = &["tecud"];

/// Daemons that implement `sd_notify` (READY + watchdog), so their service is
/// emitted as `Type=notify` with `WatchdogSec=`. All current daemons do: `acd`
/// and `timedated` (their own epoll loops), the Component/`run<C>` emitters, and
/// `tecud` (via `supervise`).
fn daemon_supports_notify(daemon: &str) -> bool {
    daemon == "acd" || daemon == "tecud" || FUNCTION_DAEMONS.contains(&daemon)
}

/// `address = IFACE:SA`: a function daemon bound to a static source address
/// (not a NAME - a NAME identity must use `group`).
fn validate_address_form(uid: &str, u: &Unit, addr: &str) -> Result<()> {
    if !FUNCTION_DAEMONS.contains(&u.daemon.as_str()) {
        bail!(
            "unit '{uid}': daemon '{}' is not a function daemon",
            u.daemon
        );
    }
    let (_dev, ident) = j1939::address::parse_endpoint(addr)
        .map_err(|e| anyhow!("unit '{uid}': invalid address \"{addr}\": {e}"))?;
    if !matches!(ident, Identity::Address(_)) {
        bail!(
            "unit '{uid}': `address` must be IFACE:SA (a static source address); \
             use `group` for a NAME identity"
        );
    }
    Ok(())
}

/// The hardened systemd sandbox applied to every generated service. Needs only
/// CAP_NET_RAW; `RestrictAddressFamilies` must allow AF_CAN plus AF_INET/INET6
/// for `if_nametoindex()`; getrandom keeps us free of any `/dev` dependency.
const SANDBOX: &str = "\
DynamicUser=yes
NoNewPrivileges=yes
CapabilityBoundingSet=CAP_NET_RAW
AmbientCapabilities=CAP_NET_RAW
RestrictSUIDSGID=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectProc=invisible
ProcSubset=pid
ProtectControlGroups=yes
UMask=0077
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
MemoryDenyWriteExecute=yes
LockPersonality=yes
RestrictRealtime=yes
RestrictNamespaces=yes
RemoveIPC=yes
RestrictAddressFamilies=AF_CAN AF_UNIX AF_INET AF_INET6 AF_NETLINK
IPAddressDeny=any
SystemCallArchitectures=native
SystemCallFilter=@system-service
SystemCallFilter=~@privileged @resources @obsolete @cpu-emulation @debug @mount @reboot @swap";

/// A node's J1939 topology.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Topology {
    /// NAME identities, keyed by a caller-chosen id.
    #[serde(default)]
    pub group: BTreeMap<String, Group>,
    /// Daemon instances, keyed by a caller-chosen id (names the generated units).
    #[serde(default)]
    pub unit: BTreeMap<String, Unit>,
}

/// A NAME identity on a segment, claimed by one `acd`.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Group {
    /// CAN interface, e.g. `"vcan-pt"`.
    pub device: String,
    /// 64-bit J1939 NAME as a string (`"0x..."` or decimal), so an
    /// Arbitrary-Address-Capable (MSB-set) NAME does not overflow a TOML integer.
    pub j1939_name: String,
    /// Claim set in can-utils `j1939acd -r` syntax; first address is preferred.
    pub addresses: String,
}

/// A daemon instance. Exactly one identity form (`group`, `address`, or `groups`)
/// must be set.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Unit {
    /// Daemon binary suffix, e.g. `"eecd"` or `"tecud"` (runs `hcan-<daemon>`).
    pub daemon: String,
    /// Name identity: the `[group.*]` whose NAME this unit binds (`--local-name`).
    #[serde(default)]
    pub group: Option<String>,
    /// Static-address identity in `IFACE:SA` form (`--local-address`); no acd.
    #[serde(default)]
    pub address: Option<String>,
    /// Gateway identities: the groups this unit binds via `--bind`, one per segment.
    #[serde(default)]
    pub groups: Option<Vec<String>>,
    /// Extra CLI arguments appended to the daemon invocation.
    #[serde(default)]
    pub args: Vec<String>,
    /// Gateway bridge/translate config file (logical name; resolved under
    /// `--config-dir` at generation time).
    #[serde(default)]
    pub bridge: Option<String>,
}

/// BSP-specific paths supplied at generation time (kept out of the portable
/// topology description).
#[derive(Debug, Clone)]
pub struct GenOptions {
    /// Directory holding the `hcan-*` binaries, e.g. `/usr/bin`.
    pub bin_dir: String,
    /// Directory holding daemon config files (e.g. a gateway `--bridge` file).
    pub config_dir: String,
    /// Emit units for the unprivileged `systemd --user` manager (rootless
    /// smoke-testing): drop the capability/namespace/filesystem hardening that
    /// needs `CAP_SETPCAP`, and ordering against system units. **Not for
    /// production** - the dropped directives are the privilege sandbox.
    pub user: bool,
}

/// A generated systemd unit file.
#[derive(Debug, PartialEq)]
pub struct GeneratedUnit {
    pub filename: String,
    pub contents: String,
}

impl Topology {
    /// Parse a topology from TOML source.
    pub fn from_toml(src: &str) -> Result<Self> {
        toml::from_str(src).context("parsing topology TOML")
    }

    /// Validate semantics beyond serde's structural checks.
    pub fn validate(&self) -> Result<()> {
        if self.group.is_empty() && self.unit.is_empty() {
            bail!("topology is empty (no [group.*] or [unit.*] entries)");
        }

        // Groups.
        let mut claimed: BTreeMap<(&str, u64), &str> = BTreeMap::new();
        for (id, g) in &self.group {
            if g.device.trim().is_empty() {
                bail!("group '{id}': device must not be empty");
            }
            let name = j1939::address::parse_name(&g.j1939_name)
                .map_err(|e| anyhow!("group '{id}': {e}"))?;
            j1939::address::parse_claim_set(&g.addresses)
                .map_err(|e| anyhow!("group '{id}': invalid addresses \"{}\": {e}", g.addresses))?;
            if let Some(prev) = claimed.insert((g.device.as_str(), name), id) {
                bail!(
                    "groups '{prev}' and '{id}' both claim NAME 0x{name:016X} on '{}'",
                    g.device
                );
            }
        }

        // Which groups are owned by a gateway (their acd lives in the gateway
        // slice)? This also rejects a group claimed by two gateway units.
        let gateway_owned = self.gateway_owned_groups()?;

        // Units.
        for (uid, u) in &self.unit {
            self.validate_unit(uid, u, &gateway_owned)?;
        }
        Ok(())
    }

    /// Map each gateway-owned group id -> the gateway unit id that owns it.
    /// Errors if two gateway units claim the same group.
    fn gateway_owned_groups(&self) -> Result<BTreeMap<&str, &str>> {
        let mut owned: BTreeMap<&str, &str> = BTreeMap::new();
        for (uid, u) in &self.unit {
            let Some(groups) = &u.groups else {
                continue;
            };
            for g in groups {
                if let Some(prev) = owned.insert(g.as_str(), uid) {
                    bail!("group '{g}' is used by two gateway units '{prev}' and '{uid}'");
                }
            }
        }
        Ok(owned)
    }

    /// Validate a single unit: exactly one identity form, a daemon of the right
    /// class for that form, and references that resolve.
    fn validate_unit(
        &self,
        uid: &str,
        u: &Unit,
        gateway_owned: &BTreeMap<&str, &str>,
    ) -> Result<()> {
        let forms = u.group.is_some() as u8 + u.address.is_some() as u8 + u.groups.is_some() as u8;
        if forms != 1 {
            bail!(
                "unit '{uid}': set exactly one of `group`, `address`, or `groups` (found {forms})"
            );
        }

        match (&u.group, &u.address, &u.groups) {
            (Some(gid), _, _) => self.validate_group_form(uid, u, gid, gateway_owned),
            (_, Some(addr), _) => validate_address_form(uid, u, addr),
            (_, _, Some(groups)) => self.validate_groups_form(uid, u, groups),
            _ => unreachable!("exactly-one form enforced above"),
        }
    }

    /// `group = ...`: a function daemon bound to a known, un-gateway-owned group.
    fn validate_group_form(
        &self,
        uid: &str,
        u: &Unit,
        gid: &str,
        gateway_owned: &BTreeMap<&str, &str>,
    ) -> Result<()> {
        if !FUNCTION_DAEMONS.contains(&u.daemon.as_str()) {
            bail!(
                "unit '{uid}': daemon '{}' is not a function daemon",
                u.daemon
            );
        }
        if !self.group.contains_key(gid) {
            bail!("unit '{uid}': unknown group '{gid}'");
        }
        if gateway_owned.contains_key(gid) {
            bail!("unit '{uid}': group '{gid}' is already owned by a gateway");
        }
        Ok(())
    }

    /// `groups = [...]`: a gateway daemon owning a non-empty list of known groups.
    fn validate_groups_form(&self, uid: &str, u: &Unit, groups: &[String]) -> Result<()> {
        if !GATEWAY_DAEMONS.contains(&u.daemon.as_str()) {
            bail!(
                "unit '{uid}': daemon '{}' is not a gateway daemon",
                u.daemon
            );
        }
        if groups.is_empty() {
            bail!("unit '{uid}': `groups` must list at least one group");
        }
        for g in groups {
            if !self.group.contains_key(g) {
                bail!("unit '{uid}': unknown group '{g}'");
            }
        }
        Ok(())
    }

    /// Validate and lower the topology into hardened systemd unit files.
    pub fn generate(&self, opts: &GenOptions) -> Result<Vec<GeneratedUnit>> {
        self.validate()?;
        let mut out = Vec::new();

        // group id -> gateway unit id that owns it (validated above).
        let gateway_owned = self.gateway_owned_groups()?;
        // group id -> function unit ids referencing it.
        let mut group_units: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (uid, u) in &self.unit {
            if let Some(g) = &u.group {
                group_units.entry(g.as_str()).or_default().push(uid);
            }
        }

        // 1) Name-based groups not owned by a gateway: slice + target + acd (after its data
        //    daemons) + the function-daemon services.
        for (gid, g) in &self.group {
            if gateway_owned.contains_key(gid.as_str()) {
                continue; // emitted with its gateway (step 3)
            }
            let name = j1939::address::parse_name(&g.j1939_name).map_err(|e| anyhow!("{e}"))?;
            let claim =
                j1939::address::parse_claim_set(&g.addresses).map_err(|e| anyhow!("{e}"))?;
            let preferred = claim[0];

            let slice = format!("hcan-{gid}.slice");
            let target = format!("hcan-{gid}.target");
            let acd_file = format!("hcan-{gid}-acd.service");
            let units = group_units.get(gid.as_str()).cloned().unwrap_or_default();
            let unit_files: Vec<String> =
                units.iter().map(|u| format!("hcan-{u}.service")).collect();

            out.push(render_slice(&slice, &format!("heavy-can group '{gid}'")));

            let mut wants = vec![acd_file.clone()];
            wants.extend(unit_files.clone());
            out.push(render_target(
                &target,
                &format!(
                    "heavy-can group '{gid}' on {} (NAME 0x{name:016X})",
                    g.device
                ),
                &wants,
            ));

            // acd starts *after* the data daemons so they are ready to transmit
            // the instant the claim maps in the kernel.
            let acd_exec = format!(
                "{}/hcan-acd -i {} -n 0x{name:016X} -a 0x{preferred:02X} -r {}",
                opts.bin_dir, g.device, g.addresses
            );
            out.push(render_service(
                &acd_file,
                &format!("J1939 address claiming for group '{gid}' on {}", g.device),
                &[&g.device],
                &slice,
                &target,
                &unit_files,
                &acd_exec,
                true, // acd implements sd_notify
            ));

            for uid in &units {
                let u = &self.unit[*uid];
                let exec = function_exec(opts, u, &g.device, Identity::Name(name));
                out.push(render_service(
                    &format!("hcan-{uid}.service"),
                    &format!("{} (group '{gid}') on {}", u.daemon, g.device),
                    &[&g.device],
                    &slice,
                    &target,
                    &[],
                    &exec,
                    daemon_supports_notify(&u.daemon),
                ));
            }
        }

        // 2) Static-address function units: own slice + target + service, no acd.
        for (uid, u) in &self.unit {
            let Some(addr) = &u.address else { continue };
            let (device, ident) =
                j1939::address::parse_endpoint(addr).map_err(|e| anyhow!("{e}"))?;
            let slice = format!("hcan-{uid}.slice");
            let target = format!("hcan-{uid}.target");
            let file = format!("hcan-{uid}.service");

            out.push(render_slice(&slice, &format!("heavy-can unit '{uid}'")));
            out.push(render_target(
                &target,
                &format!("heavy-can unit '{uid}' (static address) on {device}"),
                std::slice::from_ref(&file),
            ));
            let exec = function_exec(opts, u, &device, ident);
            out.push(render_service(
                &file,
                &format!("{} (static address) on {device}", u.daemon),
                &[device.as_str()],
                &slice,
                &target,
                &[],
                &exec,
                daemon_supports_notify(&u.daemon),
            ));
        }

        // 3) Gateway units: own slice + target + gateway service + one acd per referenced group (in
        //    the gateway slice, ordered after the gateway).
        for (uid, u) in &self.unit {
            let Some(groups) = &u.groups else { continue };
            let slice = format!("hcan-{uid}.slice");
            let target = format!("hcan-{uid}.target");
            let gw_file = format!("hcan-{uid}.service");

            // Distinct devices across the gateway's groups.
            let mut devices: Vec<&str> = groups
                .iter()
                .map(|g| self.group[g].device.as_str())
                .collect();
            devices.sort_unstable();
            devices.dedup();

            // --bind IFACE:NAME per group (NAME rendered 16-wide so the width rule
            // never mistakes it for a source address).
            let mut binds = Vec::new();
            for g in groups {
                let grp = &self.group[g];
                let n = j1939::address::parse_name(&grp.j1939_name).map_err(|e| anyhow!("{e}"))?;
                binds.push(format!("--bind {}:{n:016X}", grp.device));
            }
            let bridge = u
                .bridge
                .as_ref()
                .map(|b| format!(" --config {}/{}", opts.config_dir, b))
                .unwrap_or_default();
            let extra = if u.args.is_empty() {
                String::new()
            } else {
                format!(" {}", u.args.join(" "))
            };
            let gw_exec = format!(
                "{}/hcan-{} {}{bridge}{extra}",
                opts.bin_dir,
                u.daemon,
                binds.join(" ")
            );

            out.push(render_slice(&slice, &format!("heavy-can gateway '{uid}'")));

            let mut acd_files = Vec::new();
            for g in groups {
                acd_files.push(format!("hcan-{uid}-{g}-acd.service"));
            }
            let mut wants = vec![gw_file.clone()];
            wants.extend(acd_files.clone());
            out.push(render_target(
                &target,
                &format!("heavy-can gateway '{uid}'"),
                &wants,
            ));

            out.push(render_service(
                &gw_file,
                &format!("gateway '{uid}' ({})", u.daemon),
                &devices,
                &slice,
                &target,
                &[],
                &gw_exec,
                daemon_supports_notify(&u.daemon),
            ));

            // Each group's acd claims on behalf of the gateway, ordered *after*
            // the gateway so it is bound before the claim maps.
            for g in groups {
                let grp = &self.group[g];
                let n = j1939::address::parse_name(&grp.j1939_name).map_err(|e| anyhow!("{e}"))?;
                let claim =
                    j1939::address::parse_claim_set(&grp.addresses).map_err(|e| anyhow!("{e}"))?;
                let acd_exec = format!(
                    "{}/hcan-acd -i {} -n 0x{n:016X} -a 0x{:02X} -r {}",
                    opts.bin_dir, grp.device, claim[0], grp.addresses
                );
                out.push(render_service(
                    &format!("hcan-{uid}-{g}-acd.service"),
                    &format!(
                        "J1939 address claiming for gateway '{uid}' group '{g}' on {}",
                        grp.device
                    ),
                    &[grp.device.as_str()],
                    &slice,
                    &target,
                    std::slice::from_ref(&gw_file),
                    &acd_exec,
                    true, // acd implements sd_notify
                ));
            }
        }

        if opts.user {
            out = out.into_iter().map(to_user_unit).collect();
        }
        Ok(out)
    }
}

/// Directives an unprivileged `systemd --user` manager cannot apply - they need
/// `CAP_SETPCAP` (they set or trim the capability bounding/ambient set, directly
/// or implicitly). Dropped in `--user` mode.
const USER_DROP: &[&str] = &[
    "DynamicUser",
    "CapabilityBoundingSet",
    "AmbientCapabilities",
    "RestrictSUIDSGID",
    "RestrictRealtime",
    "RestrictNamespaces",
    "ProtectSystem",
    "ProtectHome",
    "ProtectProc",
    "ProcSubset",
    "ProtectControlGroups",
    "ProtectKernelTunables",
    "ProtectKernelModules",
    "ProtectKernelLogs",
    "PrivateTmp",
    "PrivateDevices",
    "MemoryDenyWriteExecute",
    "LockPersonality",
    "RemoveIPC",
    "IPAddressDeny",
    "UMask",
];

/// Rewrite a generated unit for the unprivileged `systemd --user` manager: drop
/// the privilege sandbox ([`USER_DROP`]), drop ordering against system units
/// (`systemd-networkd.service` and `.device` units the user manager can't see),
/// and target the user default. The seccomp filter, `RestrictAddressFamilies`,
/// `NoNewPrivileges`, `Slice=`, and the inter-unit ordering (e.g. acd after its
/// data daemons) are kept. For rootless smoke-testing only.
fn to_user_unit(u: GeneratedUnit) -> GeneratedUnit {
    let mut lines: Vec<String> = Vec::new();
    for line in u.contents.lines() {
        let key = line.split('=').next().unwrap_or("").trim();
        if USER_DROP.contains(&key) {
            continue;
        }
        if key == "After" || key == "Wants" {
            let value = &line[key.len() + 1..];
            let kept: Vec<&str> = value
                .split_whitespace()
                .filter(|t| {
                    *t != "systemd-networkd.service" && !t.starts_with("sys-subsystem-net-devices-")
                })
                .collect();
            if kept.is_empty() {
                continue; // no dependency left - drop the line entirely
            }
            lines.push(format!("{key}={}", kept.join(" ")));
            continue;
        }
        if line == "WantedBy=multi-user.target" {
            lines.push("WantedBy=default.target".to_string());
            continue;
        }
        lines.push(line.to_string());
    }
    let mut contents = lines.join("\n");
    contents.push('\n');
    GeneratedUnit {
        filename: u.filename,
        contents,
    }
}

/// Build the `hcan-<daemon> -i <device> --local-name/--local-address ...` invocation.
fn function_exec(opts: &GenOptions, u: &Unit, device: &str, ident: Identity) -> String {
    let id_arg = match ident {
        Identity::Name(n) => format!("--local-name 0x{n:016X}"),
        Identity::Address(a) => format!("--local-address 0x{a:02X}"),
    };
    let extra = if u.args.is_empty() {
        String::new()
    } else {
        format!(" {}", u.args.join(" "))
    };
    format!(
        "{}/hcan-{} -i {device} {id_arg}{extra}",
        opts.bin_dir, u.daemon
    )
}

/// Escape a network interface name for a `sys-subsystem-net-devices-<iface>.device`
/// unit, per systemd's unit-name escaping (e.g. `vcan-pt` -> `vcan\x2dpt`).
fn escape_device(iface: &str) -> String {
    let mut s = String::new();
    for (i, c) in iface.chars().enumerate() {
        match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '_' => s.push(c),
            '.' if i != 0 => s.push('.'),
            _ => s.push_str(&format!("\\x{:02x}", c as u32)),
        }
    }
    s
}

fn render_slice(name: &str, desc: &str) -> GeneratedUnit {
    GeneratedUnit {
        filename: name.to_string(),
        contents: format!(
            "# Generated by hcan-topology — do not edit.\n[Unit]\nDescription={desc}\n"
        ),
    }
}

fn render_target(name: &str, desc: &str, wants: &[String]) -> GeneratedUnit {
    GeneratedUnit {
        filename: name.to_string(),
        contents: format!(
            "# Generated by hcan-topology — do not edit.\n[Unit]\nDescription={desc}\nWants={}\n\n[Install]\nWantedBy=multi-user.target\n",
            wants.join(" ")
        ),
    }
}

/// Render a hardened service. `after_units` names services this one must start
/// after (an `acd` lists its data daemons; a gateway's acd lists the gateway).
/// `notify` selects `Type=notify` + watchdog for daemons that implement
/// `sd_notify` ([`daemon_supports_notify`]); others stay `Type=simple`.
#[allow(clippy::too_many_arguments)] // internal unit-file builder
fn render_service(
    name: &str,
    desc: &str,
    devices: &[&str],
    slice: &str,
    target: &str,
    after_units: &[String],
    exec: &str,
    notify: bool,
) -> GeneratedUnit {
    let mut after = vec!["systemd-networkd.service".to_string()];
    for d in devices {
        after.push(format!(
            "sys-subsystem-net-devices-{}.device",
            escape_device(d)
        ));
    }
    after.extend(after_units.iter().cloned());
    let wants: Vec<String> = devices
        .iter()
        .map(|d| format!("sys-subsystem-net-devices-{}.device", escape_device(d)))
        .collect();

    // sd_notify: the daemon signals READY when it is up and pings the watchdog;
    // WatchdogSec turns a hang (not just a crash) into a restart. Requires
    // AF_UNIX in the sandbox (the notify socket) - see SANDBOX above.
    let type_block = if notify {
        "Type=notify\nNotifyAccess=main\nWatchdogSec=30\n"
    } else {
        "Type=simple\n"
    };
    let contents = format!(
        "# Generated by hcan-topology — do not edit.\n\
         [Unit]\n\
         Description={desc}\n\
         After={}\n\
         Wants={}\n\
         PartOf={target}\n\
         \n\
         [Service]\n\
         {type_block}\
         Slice={slice}\n\
         ExecStart={exec}\n\
         Restart=on-failure\n\
         RestartSec=2\n\
         {SANDBOX}\n",
        after.join(" "),
        wants.join(" "),
    );
    GeneratedUnit {
        filename: name.to_string(),
        contents,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
[group.engine]
device = "vcan-pt"
j1939_name = "0x2000000000000100"
addresses = "0x00"

[group.tecu-pt]
device = "vcan-pt"
j1939_name = "0x2000000000000001"
addresses = "0xFB"

[group.tecu-iso]
device = "vcan-iso"
j1939_name = "0x2100000000000137"
addresses = "0x80-0xF7"

[unit.engine-eec]
daemon = "eecd"
group = "engine"
args = ["--verbose"]

[unit.engine-ccvs]
daemon = "ccvsd"
group = "engine"

[unit.cab-static]
daemon = "cabd"
address = "vcan-cab:21"

[unit.tecu]
daemon = "tecud"
groups = ["tecu-pt", "tecu-iso"]
bridge = "tecu-bridge.toml"
"#;

    fn opts() -> GenOptions {
        GenOptions {
            bin_dir: "/usr/bin".into(),
            config_dir: "/etc/heavy-can".into(),
            user: false,
        }
    }

    fn find<'a>(units: &'a [GeneratedUnit], name: &str) -> &'a GeneratedUnit {
        units
            .iter()
            .find(|u| u.filename == name)
            .unwrap_or_else(|| panic!("missing unit {name}; got: {:?}", filenames(units)))
    }

    fn filenames(units: &[GeneratedUnit]) -> Vec<&str> {
        units.iter().map(|u| u.filename.as_str()).collect()
    }

    #[test]
    fn parses_and_validates() {
        Topology::from_toml(SAMPLE).unwrap().validate().unwrap();
    }

    #[test]
    fn name_group_acd_starts_after_its_daemons() {
        let units = Topology::from_toml(SAMPLE)
            .unwrap()
            .generate(&opts())
            .unwrap();

        // Slice + target + acd + two function services for the engine group.
        find(&units, "hcan-engine.slice");
        find(&units, "hcan-engine.target");
        let acd = find(&units, "hcan-engine-acd.service");
        assert!(
            acd.contents
                .contains("hcan-acd -i vcan-pt -n 0x2000000000000100 -a 0x00 -r 0x00")
        );
        // acd is ordered After the group's data daemons (daemons-before-acd).
        assert!(
            acd.contents.contains("After=") && acd.contents.contains("hcan-engine-eec.service")
        );
        assert!(acd.contents.contains("Slice=hcan-engine.slice"));

        let eec = find(&units, "hcan-engine-eec.service");
        assert!(
            eec.contents
                .contains("hcan-eecd -i vcan-pt --local-name 0x2000000000000100 --verbose")
        );
        assert!(eec.contents.contains("Slice=hcan-engine.slice"));
        // Sandbox + interface escaping present.
        assert!(eec.contents.contains("CapabilityBoundingSet=CAP_NET_RAW"));
        assert!(
            eec.contents
                .contains("sys-subsystem-net-devices-vcan\\x2dpt.device")
        );
    }

    #[test]
    fn static_address_unit_has_no_acd() {
        let units = Topology::from_toml(SAMPLE)
            .unwrap()
            .generate(&opts())
            .unwrap();
        let cab = find(&units, "hcan-cab-static.service");
        assert!(
            cab.contents
                .contains("hcan-cabd -i vcan-cab --local-address 0x21")
        );
        // No acd file for a static-address unit.
        assert!(
            !filenames(&units)
                .iter()
                .any(|f| f.contains("cab-static-acd"))
        );
    }

    #[test]
    fn gateway_binds_each_group_and_owns_their_acds() {
        let units = Topology::from_toml(SAMPLE)
            .unwrap()
            .generate(&opts())
            .unwrap();
        let gw = find(&units, "hcan-tecu.service");
        assert!(gw.contents.contains("--bind vcan-pt:2000000000000001"));
        assert!(gw.contents.contains("--bind vcan-iso:2100000000000137"));
        assert!(
            gw.contents
                .contains("--config /etc/heavy-can/tecu-bridge.toml")
        );
        assert!(gw.contents.contains("Slice=hcan-tecu.slice"));

        // The gateway's group acds live in the gateway slice and start after it.
        let acd = find(&units, "hcan-tecu-tecu-iso-acd.service");
        assert!(acd.contents.contains("Slice=hcan-tecu.slice"));
        assert!(acd.contents.contains("hcan-tecu.service")); // After the gateway
        // The gateway-owned groups did NOT also get a standalone group slice.
        assert!(!filenames(&units).contains(&"hcan-tecu-iso.slice"));
    }

    #[test]
    fn services_are_notify_with_watchdog() {
        let units = Topology::from_toml(SAMPLE)
            .unwrap()
            .generate(&opts())
            .unwrap();
        // acd (epoll), an emitter (run<C>), and the gateway (supervise) all
        // implement sd_notify.
        for f in [
            "hcan-engine-acd.service",
            "hcan-engine-eec.service",
            "hcan-tecu.service",
        ] {
            let u = find(&units, f);
            assert!(u.contents.contains("Type=notify"), "{f} not Type=notify");
            assert!(
                u.contents.contains("WatchdogSec="),
                "{f} has no WatchdogSec"
            );
        }
        // The notify socket is AF_UNIX - the sandbox must allow it.
        let acd = find(&units, "hcan-engine-acd.service");
        assert!(acd.contents.contains("NotifyAccess=main"));
        assert!(
            acd.contents
                .contains("RestrictAddressFamilies=AF_CAN AF_UNIX")
        );
    }

    #[test]
    fn user_mode_strips_privilege_sandbox_but_keeps_ordering() {
        let mut o = opts();
        o.user = true;
        let units = Topology::from_toml(SAMPLE).unwrap().generate(&o).unwrap();

        let eec = find(&units, "hcan-engine-eec.service");
        // Privilege sandbox (needs CAP_SETPCAP) is gone...
        for dropped in [
            "DynamicUser",
            "CapabilityBoundingSet",
            "AmbientCapabilities",
            "ProtectKernelTunables",
            "PrivateDevices",
            "MemoryDenyWriteExecute",
            "IPAddressDeny",
        ] {
            assert!(!eec.contents.contains(dropped), "still has {dropped}");
        }
        // ...but the user-applicable hardening stays.
        assert!(eec.contents.contains("NoNewPrivileges=yes"));
        assert!(eec.contents.contains("RestrictAddressFamilies=AF_CAN"));
        assert!(eec.contents.contains("SystemCallFilter=@system-service"));
        assert!(eec.contents.contains("Slice=hcan-engine.slice"));
        // No ordering against system units the user manager can't see.
        assert!(!eec.contents.contains("systemd-networkd.service"));
        assert!(!eec.contents.contains("sys-subsystem-net-devices"));

        // acd keeps its ordering after the data daemons (that's the point).
        let acd = find(&units, "hcan-engine-acd.service");
        assert!(acd.contents.contains("After=hcan-engine-ccvs.service"));
        assert!(!acd.contents.contains("systemd-networkd.service"));

        // Target enables via the user default.
        let target = find(&units, "hcan-engine.target");
        assert!(target.contents.contains("WantedBy=default.target"));
    }

    #[test]
    fn rejects_two_identity_forms_and_unknown_refs() {
        assert!(
            Topology::from_toml("[unit.x]\ndaemon=\"eecd\"\ngroup=\"g\"\naddress=\"vcan-pt:10\"\n")
                .unwrap()
                .validate()
                .is_err()
        );
        assert!(
            Topology::from_toml("[unit.x]\ndaemon=\"eecd\"\ngroup=\"nope\"\n")
                .unwrap()
                .validate()
                .is_err()
        );
        // `address` must be a static SA, not a NAME.
        assert!(
            Topology::from_toml(
                "[unit.x]\ndaemon=\"eecd\"\naddress=\"vcan-pt:2100000000000137\"\n"
            )
            .unwrap()
            .validate()
            .is_err()
        );
        // tecud cannot be a plain function unit.
        assert!(
            Topology::from_toml(
                "[group.g]\ndevice=\"vcan-pt\"\nj1939_name=\"0x1\"\naddresses=\"0x10\"\n[unit.x]\ndaemon=\"tecud\"\ngroup=\"g\"\n"
            )
            .unwrap()
            .validate()
            .is_err()
        );
    }
}
