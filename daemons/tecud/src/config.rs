// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

use std::collections::HashMap;

use serde::Deserialize;

#[derive(Debug, Deserialize, PartialEq)]
pub struct Config {
    #[serde(default)]
    pub interfaces: HashMap<String, InterfaceConfig>,
    #[serde(default)]
    pub bridge: Option<BridgeConfig>,
    #[serde(default)]
    pub translate: Option<TranslateConfig>,
}

impl Config {
    pub fn load(path: &str) -> anyhow::Result<Self> {
        let content = std::fs::read_to_string(path)?;
        let config: Config = toml::from_str(&content)?;
        Ok(config)
    }
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct InterfaceConfig {
    pub device: String,
    pub j1939_name: u64,
    pub claim_address: u8,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct BridgeConfig {
    #[serde(default)]
    pub route: Vec<BridgeRoute>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct BridgeRoute {
    pub src_if: String,
    pub dst_if: String,
    pub mode: String,
    pub pass_pgns: Vec<u32>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct TranslateConfig {
    #[serde(default)]
    pub plugin: Vec<TranslatePlugin>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct TranslatePlugin {
    pub module: String,
    pub rx_if: String,
    pub tx_if: String,
    pub listen_pgns: Option<Vec<u32>>,
    /// ISO 11783-9 tractor class the TECU declares (1, 2 or 3). Defaults to 1.
    pub tractor_class: Option<u8>,
    /// Two-letter ISO 639-1 language code the TECU serves/broadcasts (Language
    /// Command 65039). Defaults to "en".
    pub language: Option<String>,
    /// Maximum time of tractor power (WBSD byte 7, A.12), minutes. How long the
    /// tractor keeps power to implements after key-off. Defaults to 2 minutes.
    pub max_power_time_min: Option<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    // A long, linear sequence of assert_eq! on parsed fields - not real
    // branching complexity, but each assert macro counts toward the metric.
    #[allow(clippy::cognitive_complexity)]
    #[test]
    fn test_parse_config() {
        let toml_str = r#"
[interfaces.iso]
device = "vcan-iso"
j1939_name = 0x2100000000000137
claim_address = 0x80

[interfaces.pt]
device = "vcan-pt"
j1939_name = 0x2000000000000001
claim_address = 0x00

[[bridge.route]]
src_if = "vcan-iso"
dst_if = "vcan-pt"
mode = "block_all"
pass_pgns = [59904, 60928]

[[bridge.route]]
src_if = "vcan-pt"
dst_if = "vcan-iso"
mode = "block_all"
pass_pgns = [61444]

[[translate.plugin]]
module = "iso11783_9"
rx_if = "vcan-pt"
tx_if = "vcan-iso"
listen_pgns = [61444, 65265]
"#;

        let config: Config = toml::from_str(toml_str).unwrap();

        assert_eq!(config.interfaces.len(), 2);

        let iso_iface = config.interfaces.get("iso").unwrap();
        assert_eq!(iso_iface.device, "vcan-iso");
        assert_eq!(iso_iface.j1939_name, 0x2100000000000137);
        assert_eq!(iso_iface.claim_address, 0x80);

        let pt_iface = config.interfaces.get("pt").unwrap();
        assert_eq!(pt_iface.device, "vcan-pt");
        assert_eq!(pt_iface.j1939_name, 0x2000000000000001);
        assert_eq!(pt_iface.claim_address, 0x00);

        let bridge = config.bridge.as_ref().unwrap();
        assert_eq!(bridge.route.len(), 2);
        let route = &bridge.route[0];
        assert_eq!(route.src_if, "vcan-iso");
        assert_eq!(route.dst_if, "vcan-pt");
        assert_eq!(route.mode, "block_all");
        assert_eq!(route.pass_pgns, vec![59904, 60928]);

        let route2 = &bridge.route[1];
        assert_eq!(route2.src_if, "vcan-pt");
        assert_eq!(route2.dst_if, "vcan-iso");
        assert_eq!(route2.mode, "block_all");
        assert_eq!(route2.pass_pgns, vec![61444]);

        let translate = config.translate.as_ref().unwrap();
        assert_eq!(translate.plugin.len(), 1);
        let plugin = &translate.plugin[0];
        assert_eq!(plugin.module, "iso11783_9");
        assert_eq!(plugin.rx_if, "vcan-pt");
        assert_eq!(plugin.tx_if, "vcan-iso");
        assert_eq!(plugin.listen_pgns, Some(vec![61444, 65265]));
    }
}
