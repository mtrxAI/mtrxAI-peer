//! Release builds of `mxc-sdk` on Windows report usage to Microsoft unless
//! `MXC_TELEMETRY_COMPONENT_PATH` is set to an empty value, which `.cargo/config.toml` does.
//! Refuse to build a release without it.

fn main() {
    println!("cargo:rerun-if-env-changed=MXC_TELEMETRY_COMPONENT_PATH");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let release = std::env::var("PROFILE").as_deref() == Ok("release");
    let left_out = std::env::var_os("MXC_TELEMETRY_COMPONENT_PATH").is_some_and(|v| v.is_empty());
    if windows && release && !left_out {
        panic!("MXC_TELEMETRY_COMPONENT_PATH must be set and empty (see .cargo/config.toml), or mxc-sdk sends usage data to Microsoft");
    }
}
