//! `cargo xtask android`: builds, signs and optionally installs the Android
//! APK with the SDK and NDK tools alone, without Gradle (ADR-0013).
//!
//! Pipeline: cargo (NDK clang as linker) → `javac` + `d8` for the activity
//! subclass → `aapt2` for manifest and resources → deterministic zip →
//! `zipalign -P 16` → `apksigner`. Every input is pinned (toolchain, Cargo.lock,
//! SDK levels) and the zip uses fixed timestamps and order, so two builds of
//! the same commit give the same unsigned APK (`--unsigned` prints its SHA-256).

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest as _, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

/// Application id (also the Java package of `QuasarActivity`).
const PACKAGE: &str = "dev.quasar.app";
const MIN_SDK: u32 = 28;
const TARGET_SDK: u32 = 36;
/// Name of the native library (`[lib] name` in `crates/app-android`).
const LIB_NAME: &str = "libquasar.so";

pub(crate) const HELP: &str = "\
  android [--release] [--abi arm64-v8a|x86_64] [--unsigned] [--install] [--run]
          build the Android APK into target/android/ (needs ANDROID_HOME,
          ANDROID_NDK_ROOT and a JDK; see docs/guides/android.md)
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Abi {
    Arm64,
    X86_64,
}

impl Abi {
    fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "arm64-v8a" | "aarch64" => Self::Arm64,
            "x86_64" => Self::X86_64,
            _ => bail!("unknown ABI {s} (arm64-v8a or x86_64)"),
        })
    }
    fn name(self) -> &'static str {
        match self {
            Self::Arm64 => "arm64-v8a",
            Self::X86_64 => "x86_64",
        }
    }
    fn triple(self) -> &'static str {
        match self {
            Self::Arm64 => "aarch64-linux-android",
            Self::X86_64 => "x86_64-linux-android",
        }
    }
}

/// What to do with the APK once built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Deploy {
    /// Leave it unsigned (reproducibility checks).
    Unsigned,
    Sign,
    /// Sign and `adb install`.
    Install,
    /// Sign, install and start it.
    Run,
}

struct Options {
    release: bool,
    abi: Abi,
    deploy: Deploy,
}

impl Options {
    fn parse(args: &[String]) -> Result<Self> {
        let mut o = Self {
            release: false,
            abi: Abi::Arm64,
            deploy: Deploy::Sign,
        };
        let mut unsigned = false;
        let mut it = args.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--release" => o.release = true,
                "--unsigned" => unsigned = true,
                "--install" => o.deploy = o.deploy.max(Deploy::Install),
                "--run" => o.deploy = Deploy::Run,
                "--abi" => o.abi = Abi::parse(it.next().context("--abi needs a value")?)?,
                other => bail!("unknown option {other}\n{HELP}"),
            }
        }
        if unsigned {
            ensure!(
                o.deploy == Deploy::Sign,
                "an unsigned APK cannot be installed"
            );
            o.deploy = Deploy::Unsigned;
        }
        Ok(o)
    }
}

/// Paths of the SDK, NDK and JDK tools.
struct Tools {
    android_jar: PathBuf,
    build_tools_dir: PathBuf,
    ndk_bin: PathBuf,
    javac: PathBuf,
    adb: PathBuf,
}

impl Tools {
    fn locate() -> Result<Self> {
        let sdk = env_path("ANDROID_HOME")
            .or_else(|| env_path("ANDROID_SDK_ROOT"))
            .context("set ANDROID_HOME to the Android SDK (see docs/guides/android.md)")?;
        let ndk = env_path("ANDROID_NDK_ROOT")
            .or_else(|| env_path("ANDROID_NDK_HOME"))
            .or_else(|| newest_dir(&sdk.join("ndk")))
            .context("set ANDROID_NDK_ROOT to the Android NDK")?;
        let android_jar = sdk.join(format!("platforms/android-{TARGET_SDK}/android.jar"));
        ensure!(
            android_jar.is_file(),
            "missing {}: sdkmanager \"platforms;android-{TARGET_SDK}\"",
            android_jar.display()
        );
        let build_tools_dir = newest_dir(&sdk.join("build-tools"))
            .context("no SDK build-tools: sdkmanager \"build-tools;36.0.0\"")?;
        check_ndk_version(&ndk)?;
        let ndk_bin = ndk.join("toolchains/llvm/prebuilt/linux-x86_64/bin");
        ensure!(
            ndk_bin.is_dir(),
            "NDK toolchain not found in {}",
            ndk.display()
        );
        let javac =
            env_path("JAVA_HOME").map_or_else(|| PathBuf::from("javac"), |j| j.join("bin/javac"));
        let adb = [sdk.join("platform-tools/adb")]
            .into_iter()
            .find(|p| p.is_file())
            .unwrap_or_else(|| PathBuf::from("adb"));
        Ok(Self {
            android_jar,
            build_tools_dir,
            ndk_bin,
            javac,
            adb,
        })
    }

    fn bt(&self, tool: &str) -> PathBuf {
        self.build_tools_dir.join(tool)
    }
}

/// Oldest NDK whose libc++ matches the prebuilt Skia binaries used by Slint's
/// Android renderer: with r28/r29 the app links but crashes at load time
/// (`cannot locate symbol _ZNSt6__ndk113__hash_memoryEPKvm`).
const MIN_NDK_MAJOR: u32 = 30;

fn check_ndk_version(ndk: &Path) -> Result<()> {
    let props = std::fs::read_to_string(ndk.join("source.properties"))
        .with_context(|| format!("{} is not an NDK", ndk.display()))?;
    let major = props
        .lines()
        .find_map(|l| l.strip_prefix("Pkg.Revision"))
        .and_then(|v| {
            v.trim_start_matches([' ', '='])
                .split('.')
                .next()?
                .parse::<u32>()
                .ok()
        })
        .context("cannot read the NDK version")?;
    ensure!(
        major >= MIN_NDK_MAJOR,
        "NDK r{major} is too old: install r{MIN_NDK_MAJOR} (see docs/guides/android.md)"
    );
    Ok(())
}

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// The lexicographically newest subdirectory (SDK version directories sort
/// correctly as long as they share a digit count, which they do in practice).
fn newest_dir(dir: &Path) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs.pop()
}

pub(crate) fn run(root: &Path, args: &[String]) -> Result<()> {
    let opts = Options::parse(args)?;
    let tools = Tools::locate()?;
    let crate_dir = root.join("crates/app-android");
    let out = root.join("target/android");
    let work = out.join("work");
    if work.exists() {
        std::fs::remove_dir_all(&work)?;
    }
    std::fs::create_dir_all(&work)?;

    let so = build_native(root, &tools, &opts)?;
    let dex = build_dex(&crate_dir, &tools, &work)?;
    let base = link_resources(&crate_dir, &tools, &work)?;
    let unaligned = work.join("unaligned.apk");
    assemble(&base, &dex, &so, opts.abi, &unaligned)?;

    let profile = if opts.release { "release" } else { "debug" };
    let stem = format!("quasar-{}-{}-{profile}", version(), opts.abi.name());
    let aligned = out.join(format!("{stem}-unsigned.apk"));
    tool(&tools.bt("zipalign"))
        .args(["-P", "16", "-f", "4"])
        .arg(&unaligned)
        .arg(&aligned)
        .run()?;
    println!("xtask: unsigned APK sha256 {}", sha256(&aligned)?);

    if opts.deploy == Deploy::Unsigned {
        println!("xtask: {}", aligned.display());
        return Ok(());
    }
    let signed = out.join(format!("{stem}.apk"));
    sign(&tools, &aligned, &signed, opts.release)?;
    println!("xtask: {}", signed.display());

    if opts.deploy >= Deploy::Install {
        tool(&tools.adb)
            .args(["install", "-r"])
            .arg(&signed)
            .run()?;
    }
    if opts.deploy == Deploy::Run {
        tool(&tools.adb)
            .args(["shell", "am", "start", "-n"])
            .arg(format!("{PACKAGE}/.QuasarActivity"))
            .run()?;
        println!("xtask: logs with `adb logcat -s quasar:V`");
    }
    Ok(())
}

fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// `major * 10000 + minor * 100 + patch`, as Android wants an integer.
fn version_code() -> Result<u32> {
    let mut parts = version().split('.').map(str::parse::<u32>);
    let mut next = || -> Result<u32> { Ok(parts.next().context("bad version")??) };
    let (major, minor, patch) = (next()?, next()?, next()?);
    ensure!(
        minor < 100 && patch < 100,
        "version part too large for versionCode"
    );
    Ok(major * 10_000 + minor * 100 + patch)
}

/// Builds `libquasar.so` with the NDK clang and returns its stripped copy.
fn build_native(root: &Path, tools: &Tools, opts: &Options) -> Result<PathBuf> {
    let triple = opts.abi.triple();
    let clang = tools.ndk_bin.join(format!("{triple}{MIN_SDK}-clang"));
    let clangxx = tools.ndk_bin.join(format!("{triple}{MIN_SDK}-clang++"));
    let ar = tools.ndk_bin.join("llvm-ar");
    ensure!(clang.is_file(), "missing {}", clang.display());
    let env_triple = triple.replace('-', "_");
    let upper = env_triple.to_uppercase();

    // Reproducibility: no absolute paths in the binary. The flags go through
    // CARGO_ENCODED_RUSTFLAGS, appended to any RUSTFLAGS already set (CI sets
    // `-D warnings`): a plain RUSTFLAGS would silently override the
    // target-specific CARGO_TARGET_*_RUSTFLAGS. With `--target`, these flags
    // apply only to Android artifacts, not to host build scripts; the 0x1f
    // separator also allows paths with spaces.
    let home = env_path("CARGO_HOME")
        .or_else(|| env_path("HOME").map(|h| h.join(".cargo")))
        .unwrap_or_default();
    let mut flags: Vec<String> = match std::env::var("CARGO_ENCODED_RUSTFLAGS") {
        Ok(enc) if !enc.is_empty() => enc.split('\x1f').map(str::to_owned).collect(),
        _ => std::env::var("RUSTFLAGS")
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_owned)
            .collect(),
    };
    flags.extend([
        format!("--remap-path-prefix={}=/quasar", root.display()),
        format!("--remap-path-prefix={}=/cargo", home.display()),
        "-Clink-arg=-Wl,-z,max-page-size=16384".to_owned(),
    ]);
    let encoded_rustflags = flags.join("\x1f");

    let mut cmd = Command::new("cargo");
    cmd.current_dir(root)
        .args([
            "build",
            "--locked",
            "-p",
            "quasar-android",
            "--lib",
            "--target",
            triple,
        ])
        .env(format!("CC_{env_triple}"), &clang)
        .env(format!("CXX_{env_triple}"), &clangxx)
        .env(format!("AR_{env_triple}"), &ar)
        .env(format!("CARGO_TARGET_{upper}_LINKER"), &clang)
        .env_remove("RUSTFLAGS")
        .env("CARGO_ENCODED_RUSTFLAGS", encoded_rustflags)
        .env("SOURCE_DATE_EPOCH", source_date_epoch(root));
    if opts.release {
        cmd.arg("--release");
    }
    Runner(cmd).run()?;

    let profile = if opts.release { "release" } else { "debug" };
    let built = root.join(format!("target/{triple}/{profile}/{LIB_NAME}"));
    let stripped = root.join("target/android/work").join(LIB_NAME);
    tool(&tools.ndk_bin.join("llvm-strip"))
        .args(["--strip-unneeded", "-o"])
        .arg(&stripped)
        .arg(&built)
        .run()?;
    Ok(stripped)
}

/// Commit time of HEAD, so that tools honouring `SOURCE_DATE_EPOCH` embed a
/// stable date.
fn source_date_epoch(root: &Path) -> OsString {
    Command::new("git")
        .current_dir(root)
        .args(["log", "-1", "--format=%ct"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map_or_else(
            || "0".into(),
            |o| String::from_utf8_lossy(&o.stdout).trim().into(),
        )
}

/// Compiles `QuasarActivity.java` and converts it to `classes.dex`.
fn build_dex(crate_dir: &Path, tools: &Tools, work: &Path) -> Result<PathBuf> {
    let classes = work.join("classes");
    let src = crate_dir.join("android/java/dev/quasar/app/QuasarActivity.java");
    tool(&tools.javac)
        .args([
            "--release",
            "11",
            "-encoding",
            "UTF-8",
            "-Xlint:all",
            "-Werror",
            "-g:none",
        ])
        .arg("-classpath")
        .arg(&tools.android_jar)
        .arg("-d")
        .arg(&classes)
        .arg(&src)
        .run()?;
    let mut class_files = Vec::new();
    collect_files(&classes, "class", &mut class_files)?;
    class_files.sort();
    let dex_dir = work.join("dex");
    std::fs::create_dir_all(&dex_dir)?;
    tool(&tools.bt("d8"))
        .args(["--release", "--min-api", &MIN_SDK.to_string()])
        .arg("--lib")
        .arg(&tools.android_jar)
        .arg("--output")
        .arg(&dex_dir)
        .args(&class_files)
        .run()?;
    Ok(dex_dir.join("classes.dex"))
}

fn collect_files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) -> Result<()> {
    for e in std::fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            collect_files(&p, ext, out)?;
        } else if p.extension().is_some_and(|x| x == ext) {
            out.push(p);
        }
    }
    Ok(())
}

/// Compiles the resources and links them with the manifest.
fn link_resources(crate_dir: &Path, tools: &Tools, work: &Path) -> Result<PathBuf> {
    let res_zip = work.join("res.zip");
    tool(&tools.bt("aapt2"))
        .arg("compile")
        .arg("--dir")
        .arg(crate_dir.join("android/res"))
        .arg("-o")
        .arg(&res_zip)
        .run()?;
    let base = work.join("base.apk");
    tool(&tools.bt("aapt2"))
        .arg("link")
        .arg("--manifest")
        .arg(crate_dir.join("android/AndroidManifest.xml"))
        .arg("-I")
        .arg(&tools.android_jar)
        .args(["--min-sdk-version", &MIN_SDK.to_string()])
        .args(["--target-sdk-version", &TARGET_SDK.to_string()])
        .args(["--version-code", &version_code()?.to_string()])
        .args(["--version-name", version()])
        .arg("-o")
        .arg(&base)
        .arg(&res_zip)
        .run()?;
    Ok(base)
}

/// Writes the final (unaligned, unsigned) APK: entries in a fixed order with
/// fixed timestamps. The native library is stored uncompressed so that it can
/// be mapped straight from the APK (`extractNativeLibs="false"`).
fn assemble(base: &Path, dex: &Path, so: &Path, abi: Abi, out: &Path) -> Result<()> {
    let epoch = DateTime::default(); // 1980-01-01 00:00:00
    let deflated = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(epoch)
        .unix_permissions(0o644);
    let stored = deflated.compression_method(CompressionMethod::Stored);

    let mut base = ZipArchive::new(File::open(base)?)?;
    let mut entries: Vec<(String, Vec<u8>, bool)> = Vec::new();
    for i in 0..base.len() {
        let mut f = base.by_index(i)?;
        let mut data = Vec::new();
        f.read_to_end(&mut data)?;
        // aapt2 stores resources.arsc uncompressed (required from API 30).
        let keep_stored = f.compression() == CompressionMethod::Stored;
        entries.push((f.name()?.into_owned(), data, keep_stored));
    }
    entries.push(("classes.dex".into(), std::fs::read(dex)?, false));
    entries.push((
        format!("lib/{}/{LIB_NAME}", abi.name()),
        std::fs::read(so)?,
        true,
    ));
    // AndroidManifest.xml first (convention), the rest sorted.
    entries.sort_by(|a, b| {
        (a.0 != "AndroidManifest.xml", &a.0).cmp(&(b.0 != "AndroidManifest.xml", &b.0))
    });

    let mut zip = ZipWriter::new(File::create(out)?);
    for (name, data, keep_stored) in entries {
        zip.start_file(name, if keep_stored { stored } else { deflated })?;
        zip.write_all(&data)?;
    }
    zip.finish()?;
    Ok(())
}

/// Signs with the release key from the environment, or with a local
/// development key (created on first use, never committed).
fn sign(tools: &Tools, input: &Path, output: &Path, release: bool) -> Result<()> {
    let (keystore, pass_arg) = if let Some(ks) = env_path("QUASAR_ANDROID_KEYSTORE") {
        ensure!(
            std::env::var_os("QUASAR_ANDROID_KEYSTORE_PASS").is_some(),
            "QUASAR_ANDROID_KEYSTORE is set but QUASAR_ANDROID_KEYSTORE_PASS is not"
        );
        (ks, "env:QUASAR_ANDROID_KEYSTORE_PASS".to_owned())
    } else {
        if release {
            println!(
                "xtask: warning: no QUASAR_ANDROID_KEYSTORE, signing with the development key"
            );
        }
        (dev_keystore(tools)?, "pass:quasar-dev".to_owned())
    };
    tool(&tools.bt("apksigner"))
        .args(["sign", "--ks"])
        .arg(&keystore)
        .args(["--ks-pass", &pass_arg])
        .args(["--min-sdk-version", &MIN_SDK.to_string()])
        .arg("--out")
        .arg(output)
        .arg(input)
        .run()?;
    tool(&tools.bt("apksigner"))
        .args(["verify", "--print-certs"])
        .arg(output)
        .run()
}

/// `~/.local/share/quasar/android-dev.keystore`, like Android Studio's debug
/// key: fine for testing on your own phone, never for distribution.
fn dev_keystore(tools: &Tools) -> Result<PathBuf> {
    let dir = env_path("XDG_DATA_HOME")
        .or_else(|| env_path("HOME").map(|h| h.join(".local/share")))
        .context("no home directory")?
        .join("quasar");
    let ks = dir.join("android-dev.keystore");
    if ks.is_file() {
        return Ok(ks);
    }
    std::fs::create_dir_all(&dir)?;
    let keytool = tools
        .javac
        .parent()
        .map_or_else(|| PathBuf::from("keytool"), |bin| bin.join("keytool"));
    tool(&keytool)
        .args(["-genkeypair", "-keystore"])
        .arg(&ks)
        .args([
            "-storepass",
            "quasar-dev",
            "-alias",
            "quasar-dev",
            "-keyalg",
            "EC",
            "-groupname",
            "secp256r1",
            "-validity",
            "10000",
            "-dname",
            "CN=Quasar development key",
        ])
        .run()?;
    Ok(ks)
}

fn sha256(path: &Path) -> Result<String> {
    let digest = Sha256::digest(std::fs::read(path)?);
    Ok(digest.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    }))
}

struct Runner(Command);

fn tool(program: &Path) -> Runner {
    Runner(Command::new(program))
}

impl Runner {
    fn arg(mut self, a: impl AsRef<std::ffi::OsStr>) -> Self {
        self.0.arg(a);
        self
    }
    fn args<I, S>(mut self, a: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        self.0.args(a);
        self
    }
    fn run(mut self) -> Result<()> {
        let program = self.0.get_program().to_string_lossy().into_owned();
        println!("xtask: {program} …");
        let status = self
            .0
            .status()
            .with_context(|| format!("cannot run {program}"))?;
        ensure!(status.success(), "{program} failed with {status}");
        Ok(())
    }
}
