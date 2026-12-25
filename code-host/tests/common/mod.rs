//! What the tests share: code modules built from their sources for WebAssembly, once per test
//! binary.

#![allow(dead_code)]

use std::sync::OnceLock;

/// The example module `routing`, from `code-examples/routing`.
pub fn routing() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| std::fs::read(crabsim_code::testing::routing()).unwrap())
}

fn built(name: &str) -> Vec<u8> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/modules").join(name);
    std::fs::read(crabsim_code::testing::build(&dir, name)).unwrap()
}

/// The test module `faults`, from `tests/modules/faults`.
pub fn faults() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| built("faults"))
}

/// The test module `tables`, from `tests/modules/tables`.
pub fn tables() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| built("tables"))
}
