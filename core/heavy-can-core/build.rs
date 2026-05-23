// SPDX-License-Identifier: LGPL-2.1-only
// SPDX-FileCopyrightText: 2026 Oleksij Rempel <linux@rempel-privat.de>

//! Build script for kernel UAPI validation
//!
//! This build script provides optional bindgen-based validation for kernel maintainers
//! who want to verify heavy-can-core against bleeding-edge kernel UAPI headers.
//!
//! ## Usage Modes
//!
//! ### 1. Normal Build (default)
//! ```bash
//! cargo build
//! ```
//! Uses stable libc crate, no bindgen required.
//!
//! ### 2. UAPI Validation Mode (for kernel maintainers)
//! ```bash
//! HEAVY_CAN_VALIDATE_UAPI=1 cargo build --features uapi-validation
//! ```
//! Runs bindgen on headers in `uapi/` directory and generates validation module.
//!
//! ### 3. Drop Latest Kernel Headers
//! ```bash
//! # Copy from your kernel tree:
//! cp $KERNEL_SRC/include/uapi/linux/can/j1939.h core/heavy-can-core/uapi/linux/can/
//! cp $KERNEL_SRC/include/uapi/linux/can.h core/heavy-can-core/uapi/linux/
//! cp $KERNEL_SRC/include/uapi/linux/socket.h core/heavy-can-core/uapi/linux/
//!
//! # Validate:
//! HEAVY_CAN_VALIDATE_UAPI=1 cargo test --features uapi-validation
//! ```

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=uapi/");

    // Run bindgen when uapi-validation feature is enabled
    #[cfg(feature = "uapi-validation")]
    {
        use std::env;
        let should_validate = env::var("HEAVY_CAN_VALIDATE_UAPI").is_ok();
        if should_validate {
            generate_uapi_bindings();
        } else {
            println!(
                "cargo:warning=uapi-validation feature enabled but HEAVY_CAN_VALIDATE_UAPI not set"
            );
            println!("cargo:warning=Set: HEAVY_CAN_VALIDATE_UAPI=1 to run validation");
        }
    }
}

#[cfg(feature = "uapi-validation")]
fn generate_uapi_bindings() {
    use std::env;
    use std::fs;
    use std::path::PathBuf;

    let uapi_dir = PathBuf::from("uapi");
    let out_path = PathBuf::from(env::var("OUT_DIR").unwrap()).join("uapi_bindings.rs");

    // Check if uapi headers exist
    let j1939_header = uapi_dir.join("linux/can/j1939.h");
    if !j1939_header.exists() {
        println!("cargo:warning=UAPI header not found: {:?}", j1939_header);
        println!("cargo:warning=Copy kernel headers to uapi/ directory");
        return;
    }

    println!("cargo:rerun-if-changed={}", j1939_header.display());
    println!(
        "cargo:warning=Generating UAPI bindings from: {:?}",
        j1939_header
    );

    // Create wrapper header for bindgen
    let wrapper_path = PathBuf::from(env::var("OUT_DIR").unwrap()).join("wrapper.h");
    fs::write(
        &wrapper_path,
        r#"
#include <linux/can/j1939.h>
#include <linux/can.h>
"#,
    )
    .expect("Failed to create wrapper.h");

    // Generate bindings
    let bindings = bindgen::Builder::default()
        .header(wrapper_path.to_str().unwrap())
        .clang_arg(format!("-I{}", uapi_dir.display()))
        // Allowlist only J1939 and CAN types
        .allowlist_type("j1939_filter")
        .allowlist_type("sockaddr_can")
        .allowlist_type("pgn_t")
        .allowlist_type("name_t")
        .allowlist_type("priority_t")
        // Allowlist constants
        .allowlist_var("J1939_.*")
        .allowlist_var("SO_J1939_.*")
        .allowlist_var("SOL_CAN_.*")
        .allowlist_var("CAN_J1939")
        .allowlist_var("AF_CAN")
        // Derive Debug for all types
        .derive_debug(true)
        .derive_default(true)
        // Use core instead of std (for potential no_std support)
        .use_core()
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()))
        .generate()
        .expect("Unable to generate bindings");

    bindings
        .write_to_file(&out_path)
        .expect("Couldn't write bindings!");

    println!("cargo:warning=UAPI bindings generated: {:?}", out_path);
}
