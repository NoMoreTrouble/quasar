//! Development automation: `cargo xtask <command>`.
//!
//! Mirrors the CI quality gates so they can be run locally before pushing.
#![forbid(unsafe_code)]
#![allow(clippy::print_stdout)] // this is a CLI tool: printing is its job

use std::process::Command;

use anyhow::{Context, Result, bail};

const HELP: &str = "\
cargo xtask <command>

Commands:
  ci      fmt --check, clippy -D warnings, tests, cargo-deny (if installed)
  lint    fmt --check and clippy only
  test    workspace tests
  deny    cargo-deny check (advisories, licences, bans, sources)
  fuzz    run the frame-decoder fuzzer for 60s (needs nightly + cargo-fuzz)
";

fn main() -> Result<()> {
    let task = std::env::args().nth(1);
    match task.as_deref() {
        Some("ci") => {
            lint()?;
            test()?;
            deny(false)
        }
        Some("lint") => lint(),
        Some("test") => test(),
        Some("deny") => deny(true),
        Some("fuzz") => cargo(&[
            "+nightly",
            "fuzz",
            "run",
            "--fuzz-dir",
            "fuzz",
            "decode_frame",
            "--",
            "-max_total_time=60",
        ]),
        _ => {
            print!("{HELP}");
            Ok(())
        }
    }
}

fn lint() -> Result<()> {
    cargo(&["fmt", "--all", "--check"])?;
    cargo(&[
        "clippy",
        "--workspace",
        "--all-targets",
        "--all-features",
        "--",
        "-D",
        "warnings",
    ])
}

fn test() -> Result<()> {
    cargo(&["test", "--workspace", "--all-features"])
}

fn deny(required: bool) -> Result<()> {
    let installed = Command::new("cargo")
        .args(["deny", "--version"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !installed {
        if required {
            bail!("cargo-deny not installed: `cargo install cargo-deny --locked`");
        }
        println!("xtask: cargo-deny not installed, skipping (CI runs it)");
        return Ok(());
    }
    cargo(&["deny", "--all-features", "check"])
}

fn cargo(args: &[&str]) -> Result<()> {
    println!("xtask: cargo {}", args.join(" "));
    let status = Command::new("cargo")
        .args(args)
        .status()
        .with_context(|| format!("failed to spawn cargo {}", args.join(" ")))?;
    if !status.success() {
        bail!("cargo {} failed with {status}", args.join(" "));
    }
    Ok(())
}
