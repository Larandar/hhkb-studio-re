//! Linker arguments for a cortex-m-rt binary. `memory.x` comes from
//! `hhkb-studio-re-board`'s build script.
fn main() {
    println!("cargo:rustc-link-arg-bins=--nmagic");
    println!("cargo:rustc-link-arg-bins=-Tlink.x");
    println!("cargo:rerun-if-changed=build.rs");
}
