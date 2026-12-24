use std::env::var;
use std::process::Command;

fn main() {
    println!("cargo::rerun-if-changed=src/relay.rs");
    println!("cargo::rerun-if-changed=assets/vditerm.ico");
    let out = var("OUT_DIR").unwrap();
    let os = var("CARGO_CFG_TARGET_OS").unwrap();
    relay(&out, &os);
    if os == "windows" {
        icon(&out);
    }
}

/// The program that runs in WSL becomes a part of VDITerm.exe.
fn relay(out: &str, os: &str) {
    let mut rustc = Command::new(var("RUSTC").unwrap());
    let arch = if os == "linux" { var("CARGO_CFG_TARGET_ARCH").unwrap() } else { "x86_64".into() };
    let target = format!("--target={arch}-unknown-linux-musl");
    rustc.args(["src/relay.rs", "--edition=2024", &target, "-Dwarnings"]);
    rustc.args(["-Copt-level=s", "-Cpanic=abort", "-Cstrip=symbols", "-Clinker=rust-lld", "-Clink-self-contained=yes"]);
    assert!(rustc.args(["-o", &format!("{out}/relay")]).status().unwrap().success(), "cannot compile src/relay.rs");
}

/// The first icon is the one that Windows shows for VDITerm.exe.
fn icon(out: &str) {
    let (script, resource) = (format!("{out}/icon.rc"), format!("{out}/icon.o"));
    std::fs::write(&script, "1 ICON \"assets/vditerm.ico\"\n").unwrap();
    let mut zig = Command::new("zig");
    zig.args(["rc", "/:output-format", "coff", "/:target", "x86_64", "/fo", &resource, "--", &script]);
    zig.env("DEVELOPER_DIR", "/nonexistent");
    assert!(zig.status().expect("zig is installed").success(), "cannot make the icon a part of VDITerm.exe");
    println!("cargo::rustc-link-arg-bins={resource}");
}
