//! Development automation: `cargo xtask <command>`.
//!
//! Mirrors the CI quality gates so they can be run locally before pushing.
#![forbid(unsafe_code)]
#![allow(clippy::print_stdout)] // this is a CLI tool: printing is its job

mod android;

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
  screenshots  render the UI snapshots and refresh docs/img/
";

/// Snapshots copied into `docs/img/` for the README and the user guide.
const DOC_SCREENSHOTS: &[&str] = &[
    "dark-1920x1080",
    "light-1280x720",
    "high-contrast-1024x768",
    "dark-800x480",
    "dark-480x320",
    "dark-1080x1920",
    "containers-view-1280x720",
    "phone-landscape-2400x1080",
    "phone-portrait-pairing-1080x2400",
];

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
        Some("screenshots") => screenshots(),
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
        Some("android") => {
            let args: Vec<String> = std::env::args().skip(2).collect();
            android::run(&workspace_root(), &args)
        }
        _ => {
            print!("{HELP}{}", android::HELP);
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

fn screenshots() -> Result<()> {
    cargo(&["test", "-p", "quasar-ui", "--test", "snapshots"])?;
    cargo(&["test", "-p", "quasar-ui", "--test", "containers_view"])?;
    cargo(&["test", "-p", "quasar-ui", "--test", "phone_window"])?;
    let root = workspace_root();
    let src = root.join("target/tmp/screenshots");
    let dst = root.join("docs/img");
    std::fs::create_dir_all(&dst)?;
    for name in DOC_SCREENSHOTS {
        let file = format!("{name}.png");
        std::fs::copy(src.join(&file), dst.join(&file))
            .with_context(|| format!("copying {file}"))?;
        println!("xtask: docs/img/{file}");
    }
    Ok(())
}

fn workspace_root() -> std::path::PathBuf {
    let xtask = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    xtask.parent().unwrap_or(xtask).to_path_buf()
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
