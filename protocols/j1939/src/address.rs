// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

pub const SAE_J1939_ADDR_GLOBAL: u8 = 255;
pub const SAE_J1939_ADDR_NULL: u8 = 254;
pub const SAE_J1939_ADDR_MAX: u8 = 253;

// Preferred source addresses for the industry-group-0 (global) functions, per
// the SAE J1939 address assignments (J1939 Digital Annex / formerly J1939-71
// Appendix B, "Addresses and NAMEs").
/// Preferred source address for Engine #1.
pub const SAE_J1939_ADDR_ENGINE_1: u8 = 0x00;
/// Preferred source address for Transmission #1.
pub const SAE_J1939_ADDR_TRANSMISSION_1: u8 = 0x03;
/// Preferred source address for Brakes - System Controller.
pub const SAE_J1939_ADDR_BRAKES: u8 = 0x0B;

pub const SAE_J1939_ACD_WAIT_TIME_MS: u64 = 250;

/// A J1939 local identity: either a NAME (dynamic addressing - the source
/// address is claimed separately, e.g. by `hcan-acd`, and resolved by the
/// kernel) or a fixed source address (static, no claiming).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Identity {
    Name(u64),
    Address(u8),
}

#[cfg(not(feature = "std"))]
use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
#[cfg(feature = "std")]
use std::{
    format,
    string::{String, ToString},
    vec::Vec,
};

/// Parse an unsigned integer that is either `0x`/`0X`-prefixed hexadecimal or
/// plain decimal. Strict: rejects signs, whitespace, an empty value, a doubled
/// prefix, and any stray character - so `+5`, `-1`, ` 5`, `0x`, `0x0x80`,
/// `5.0`, `1_0` all error rather than being silently coerced.
fn parse_uint(val: &str) -> Result<u64, String> {
    if let Some(hex) = val.strip_prefix("0x").or_else(|| val.strip_prefix("0X")) {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("'{val}': invalid hexadecimal number"));
        }
        u64::from_str_radix(hex, 16).map_err(|_| format!("'{val}': value too large"))
    } else {
        if val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("'{val}': expected a 0x-hex or decimal number"));
        }
        val.parse::<u64>()
            .map_err(|_| format!("'{val}': value too large"))
    }
}

/// Parse a single claimable J1939 source address, accepting hex (`0x80`) or
/// decimal (`128`). Rejects the reserved Null (254) and Broadcast (255)
/// addresses; only unicast addresses `0..=253` are claimable.
pub fn parse_address(val: &str) -> Result<u8, String> {
    match parse_uint(val)? {
        254 => Err("Cannot claim address 254 (0xFE), the reserved Null Address.".to_string()),
        255 => Err("Cannot claim address 255 (0xFF), the Broadcast Address.".to_string()),
        n @ 0..=253 => Ok(n as u8),
        n => Err(format!("address {n} out of range (valid 0-253)")),
    }
}

/// Parse a 64-bit J1939 NAME from hex (`0x2100000000000137`) or decimal.
///
/// NAMEs must be represented as strings (not integers) because the top bit
/// (Arbitrary-Address-Capable) is commonly set, which overflows a signed 64-bit
/// integer such as a TOML integer. `0` (the reserved No-Name) is rejected.
pub fn parse_name(val: &str) -> Result<u64, String> {
    let name = parse_uint(val)?;
    if name == 0 {
        return Err("J1939 NAME must be non-zero (0 is the reserved No-Name).".to_string());
    }
    Ok(name)
}

/// Parse a can-utils-style J1939 endpoint `IFACE:SA|NAME` into a device name
/// and its [`Identity`], matching `libj1939_str2addr()`: the value is raw hex
/// with no `0x` prefix, and **exactly two hex digits is a source address**,
/// anything else is a NAME.
pub fn parse_endpoint(s: &str) -> Result<(String, Identity), String> {
    let (iface, value) = s
        .split_once(':')
        .ok_or_else(|| format!("expected IFACE:SA|NAME, got '{s}'"))?;
    if iface.is_empty() {
        return Err(format!("empty interface in '{s}'"));
    }
    // Linux IFNAMSIZ is 16 (including the NUL terminator), so an interface name
    // is at most 15 characters - matches libj1939_str2addr()'s check.
    if iface.len() > 15 {
        return Err(format!(
            "interface name '{iface}' too long (max 15 characters)"
        ));
    }
    if value.is_empty() {
        return Err(format!("missing SA|NAME in '{s}'"));
    }
    // Unlike can-utils `IFACE:SA[,PGN]`, an endpoint here is identity-only.
    // Reject a trailing `,PGN` (or any other field) rather than ignoring it.
    if let Some((_, rest)) = value.split_once(',') {
        return Err(format!(
            "unexpected ',{rest}': expected IFACE:SA|NAME only (no PGN or extra fields)"
        ));
    }
    if value.starts_with("0x") || value.starts_with("0X") {
        return Err(format!(
            "'{value}': use raw hex without 0x (two digits = address, more = NAME)"
        ));
    }
    // Value must be hex digits only - rejects a stray ':' (e.g. IFACE::NAME),
    // whitespace, or any other trailing character.
    if !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "'{value}': SA|NAME must be hex digits only (unexpected character)"
        ));
    }
    let parsed = u64::from_str_radix(value, 16)
        .map_err(|_| format!("'{value}' overflows a 64-bit J1939 NAME"))?;
    let identity = if value.len() == 2 {
        let addr = parsed as u8;
        if addr == SAE_J1939_ADDR_NULL || addr == SAE_J1939_ADDR_GLOBAL {
            return Err(format!(
                "0x{addr:02X} is reserved (Null/Broadcast), not a usable source address"
            ));
        }
        Identity::Address(addr)
    } else {
        if parsed == 0 {
            return Err(format!("'{value}': NAME must be non-zero"));
        }
        Identity::Name(parsed)
    };
    Ok((iface.to_string(), identity))
}

/// Parse a J1939 address claim set. Matches can-utils `j1939acd -r`: a
/// comma/semicolon-separated list of tokens, each either a single address
/// (`80`, `0x80`) or an inclusive range (`50-100`). Returns the de-duplicated
/// union of claimable addresses in first-seen (preferred) order.
///
/// Ported from `parse_range()` in can-utils `j1939acd.c`, with two intentional
/// deviations, both safety/clarity improvements: each address is validated via
/// [`parse_address`] (0..=253; 254/255 rejected) instead of the reference's
/// unchecked write that runs past `addr[254]` for a bare `255`; and a reversed
/// range is rejected rather than silently clamped.
pub fn parse_claim_set(val: &str) -> Result<Vec<u8>, String> {
    let mut addrs = Vec::new();
    for tok in val
        .split([',', ';'])
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        let (start, end) = match tok.split_once('-') {
            Some((a, b)) => (parse_address(a)?, parse_address(b)?),
            None => {
                let a = parse_address(tok)?;
                (a, a)
            }
        };
        if start > end {
            return Err(format!(
                "Invalid range '{tok}': start address must be <= end address."
            ));
        }
        for a in start..=end {
            if !addrs.contains(&a) {
                addrs.push(a);
            }
        }
    }
    if addrs.is_empty() {
        return Err("no claimable addresses in range".to_string());
    }
    Ok(addrs)
}

#[cfg(test)]
mod tests {
    #[cfg(not(feature = "std"))]
    use alloc::vec;
    #[cfg(feature = "std")]
    use std::vec;

    use super::{Identity, parse_address, parse_claim_set, parse_endpoint, parse_name};

    #[test]
    fn name_hex_decimal_and_full_64bit_range() {
        assert_eq!(parse_name("0x2100000000000137"), Ok(0x2100000000000137));
        assert_eq!(parse_name("256"), Ok(256));
        // MSB set (arbitrary-address-capable) - overflows i64/TOML integers.
        assert_eq!(parse_name("0xF000000000000000"), Ok(0xF000000000000000));
        assert!(parse_name("nope").is_err());
    }

    #[test]
    fn address_and_name_reject_invalid_cli_input() {
        // Signs, whitespace, stray chars, doubled prefix, empty - all rejected
        // by both parsers rather than being silently coerced.
        for bad in [
            "+80", "-1", " 80", "80 ", "0x0x80", "0x", "", "5.0", "0xZZ", "1_0",
        ] {
            assert!(parse_address(bad).is_err(), "address accepted {bad:?}");
            assert!(parse_name(bad).is_err(), "name accepted {bad:?}");
        }
        // NAME 0 (No-Name) is invalid; address 0 is valid.
        assert!(parse_name("0").is_err());
        assert!(parse_name("0x0").is_err());
        assert_eq!(parse_address("0"), Ok(0));
        // Valid forms still parse.
        assert_eq!(parse_address("0x80"), Ok(0x80));
        assert_eq!(parse_address("128"), Ok(128));
        assert_eq!(parse_name("0x2100000000000137"), Ok(0x2100000000000137));
        assert_eq!(parse_name("256"), Ok(256));
    }

    #[test]
    fn endpoint_two_digits_is_source_address() {
        assert_eq!(
            parse_endpoint("vcan-pt:FB"),
            Ok(("vcan-pt".into(), Identity::Address(0xFB)))
        );
        assert_eq!(
            parse_endpoint("can0:00"),
            Ok(("can0".into(), Identity::Address(0x00)))
        );
    }

    #[test]
    fn endpoint_wider_is_name() {
        assert_eq!(
            parse_endpoint("vcan-iso:2100000000000137"),
            Ok(("vcan-iso".into(), Identity::Name(0x2100000000000137)))
        );
        // Per the strict ==2 rule, three digits is a NAME, not an address.
        assert_eq!(
            parse_endpoint("can0:100"),
            Ok(("can0".into(), Identity::Name(0x100)))
        );
    }

    #[test]
    fn endpoint_rejections() {
        assert!(parse_endpoint("noColon").is_err());
        assert!(parse_endpoint("vcan-pt:0xFB").is_err()); // 0x not allowed
        assert!(parse_endpoint("vcan-pt:FE").is_err()); // Null address
        assert!(parse_endpoint("vcan-pt:FF").is_err()); // Broadcast
        assert!(parse_endpoint(":FB").is_err()); // empty interface
        assert!(parse_endpoint("vcan-pt:").is_err()); // missing value
    }

    #[test]
    fn endpoint_rejects_trailing_fields() {
        // can-utils accepts IFACE:SA,PGN - an identity endpoint must not.
        assert!(parse_endpoint("vcan-pt:FB,F004").is_err()); // ,PGN
        assert!(parse_endpoint("vcan-iso:2100000000000137,0x1234").is_err());
        assert!(parse_endpoint("vcan-pt:FB:extra").is_err()); // extra colon field
        assert!(parse_endpoint("vcan-pt:FB ").is_err()); // trailing space
        assert!(parse_endpoint("vcan-pt:F B").is_err()); // embedded space
        assert!(parse_endpoint("vcan-pt:FBZ").is_err()); // trailing non-hex
        assert!(parse_endpoint("vcan-pt::2100000000000137").is_err()); // IFACE::NAME
        assert!(parse_endpoint("vcan-pt::").is_err()); // double colon, no value
        assert!(parse_endpoint("vcan-pt:8:0").is_err()); // extra ':field'
    }

    #[test]
    fn overflow_inputs_error_not_panic() {
        // 16 hex digits is u64::MAX - the widest valid NAME.
        assert_eq!(parse_name("0xFFFFFFFFFFFFFFFF"), Ok(u64::MAX));
        assert_eq!(
            parse_endpoint("can0:FFFFFFFFFFFFFFFF"),
            Ok(("can0".into(), Identity::Name(u64::MAX)))
        );

        // 17+ hex digits / huge decimal overflow u64 -> Err, no panic.
        assert!(parse_name("0x1FFFFFFFFFFFFFFFF").is_err());
        assert!(parse_name("99999999999999999999999999").is_err());
        assert!(parse_endpoint("can0:1FFFFFFFFFFFFFFFF").is_err());

        // Address parser: overflow u16, and in-range-but-not-a-valid-address.
        assert!(parse_address("0x10000").is_err()); // 65536 > u16::MAX
        assert!(parse_address("99999").is_err()); // decimal overflows u16
        assert!(parse_address("0x1FF").is_err()); // 511: fits u16, out of 0..=253

        // Overflow inside a claim-set token propagates as an error.
        assert!(parse_claim_set("0x80-0x10000").is_err());
        assert!(parse_claim_set("999999").is_err());
    }

    #[test]
    fn overlong_interface_name_errors_not_panic() {
        // 15 chars is the maximum valid interface name (IFNAMSIZ - 1).
        let ok15 = "a".repeat(15);
        assert_eq!(
            parse_endpoint(&(ok15.clone() + ":FB")),
            Ok((ok15, Identity::Address(0xFB)))
        );
        // 16 and far-too-long names must error, not panic.
        assert!(parse_endpoint(&("a".repeat(16) + ":FB")).is_err());
        assert!(parse_endpoint(&("x".repeat(64) + ":2100000000000137")).is_err());
    }

    #[test]
    fn single_address_decimal_and_hex() {
        assert_eq!(parse_claim_set("128"), Ok(vec![128]));
        assert_eq!(parse_claim_set("0x80"), Ok(vec![0x80]));
    }

    #[test]
    fn inclusive_range() {
        assert_eq!(parse_claim_set("0x80-0x82"), Ok(vec![0x80, 0x81, 0x82]));
        assert_eq!(parse_claim_set("0x80-0xfd").map(|v| v.len()), Ok(126)); // reference default
    }

    #[test]
    fn mixed_singles_and_ranges_reference_example() {
        // can-utils help example "80,50-100,200-210" (decimal), preferred order.
        let v = parse_claim_set("80,50-100,200-210").expect("valid");
        assert_eq!(v[0], 80); // first token stays first (preferred)
        assert!(v.contains(&50) && v.contains(&100) && v.contains(&200) && v.contains(&210));
        assert_eq!(v.len(), 1 + (100 - 50 + 1 - 1) + (210 - 200 + 1)); // 80 dedup'd from 50-100
    }

    #[test]
    fn semicolon_separator_and_whitespace() {
        assert_eq!(parse_claim_set(" 10 ; 12-13 "), Ok(vec![10, 12, 13]));
    }

    #[test]
    fn dedup_keeps_first_seen_order() {
        assert_eq!(parse_claim_set("80,80-81"), Ok(vec![80, 81]));
    }

    #[test]
    fn rejects_reserved_reversed_and_empty() {
        assert!(parse_claim_set("254").is_err()); // null address
        assert!(parse_claim_set("255").is_err()); // broadcast
        assert!(parse_claim_set("100-80").is_err()); // reversed
        assert!(parse_claim_set("").is_err()); // empty
        assert!(parse_claim_set("128-300").is_err()); // end out of range (no C-style OOB)
    }
}
