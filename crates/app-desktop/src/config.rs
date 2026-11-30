//! User configuration: preferences, custom themes and layouts (RON files in
//! the platform config directory). Everything read from disk is size-limited
//! and validated; invalid files are reported and ignored, never fatal.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use quasar_core::layout::{LayoutDoc, default_layout};
use quasar_core::theme::{self, Theme};
use serde::{Deserialize, Serialize};

/// Largest configuration file accepted, in bytes.
pub(crate) const MAX_FILE_LEN: u64 = 256 * 1024;

/// An agent this device has paired with. Its key is pinned: a different key
/// at the same address is treated as an impersonation attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KnownHost {
    /// Display name (agent host name).
    pub(crate) name: String,
    /// Last known address.
    pub(crate) addr: SocketAddr,
    /// Agent public key, hex.
    pub(crate) key: String,
}

/// Maximum number of remembered hosts.
pub(crate) const MAX_HOSTS: usize = 64;

/// Persisted preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Prefs {
    /// Name of the selected theme.
    pub(crate) theme: String,
    /// Name of the selected layout (file stem in `layouts/`), or the built-in.
    pub(crate) layout: String,
    /// Paired agents.
    pub(crate) hosts: Vec<KnownHost>,
    /// Key (hex) of the host shown at start-up.
    pub(crate) active: Option<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: theme::dark().name,
            layout: default_layout().name,
            hosts: Vec::new(),
            active: None,
        }
    }
}

impl Prefs {
    /// Adds or updates a host (matched by key) and makes it active.
    pub(crate) fn remember(&mut self, host: KnownHost) {
        self.hosts.retain(|h| h.key != host.key);
        self.hosts.insert(0, host);
        self.hosts.truncate(MAX_HOSTS);
        self.active = self.hosts.first().map(|h| h.key.clone());
    }

    /// The active host, if any.
    pub(crate) fn active_host(&self) -> Option<&KnownHost> {
        let key = self.active.as_ref()?;
        self.hosts.iter().find(|h| &h.key == key)
    }
}

/// Paths of the configuration files.
#[derive(Debug, Clone)]
pub(crate) struct ConfigDir {
    root: PathBuf,
}

/// Errors while reading configuration files.
#[derive(Debug)]
pub(crate) enum ConfigError {
    /// File system error.
    Io(std::io::Error),
    /// File larger than [`MAX_FILE_LEN`].
    TooLarge(u64),
    /// RON syntax or schema error.
    Parse(ron::error::SpannedError),
    /// Content outside the allowed limits.
    Invalid(quasar_core::metrics::ValidationError),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::TooLarge(n) => write!(f, "file too large ({n} bytes, max {MAX_FILE_LEN})"),
            Self::Parse(e) => write!(f, "{e}"),
            Self::Invalid(e) => write!(f, "invalid content: {e}"),
        }
    }
}

impl std::error::Error for ConfigError {}

fn read_limited(path: &Path) -> Result<String, ConfigError> {
    let len = std::fs::metadata(path).map_err(ConfigError::Io)?.len();
    if len > MAX_FILE_LEN {
        return Err(ConfigError::TooLarge(len));
    }
    std::fs::read_to_string(path).map_err(ConfigError::Io)
}

/// Parses and validates a layout document.
///
/// # Errors
/// Syntax or validation errors.
pub(crate) fn parse_layout(text: &str) -> Result<LayoutDoc, ConfigError> {
    let doc: LayoutDoc = ron::from_str(text).map_err(ConfigError::Parse)?;
    doc.validate().map_err(ConfigError::Invalid)?;
    Ok(doc)
}

/// Parses and validates a theme.
///
/// # Errors
/// Syntax or validation errors.
pub(crate) fn parse_theme(text: &str) -> Result<Theme, ConfigError> {
    let t: Theme = ron::from_str(text).map_err(ConfigError::Parse)?;
    t.validate().map_err(ConfigError::Invalid)?;
    Ok(t)
}

/// Pretty RON used for every file we write.
pub(crate) fn to_ron<T: Serialize>(value: &T) -> Result<String, ron::Error> {
    ron::ser::to_string_pretty(value, ron::ser::PrettyConfig::default().struct_names(true))
}

impl ConfigDir {
    /// Uses `root` as configuration directory.
    pub(crate) fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// The platform default (`~/.config/quasar`, `%APPDATA%\quasar\Quasar\config`, …).
    pub(crate) fn platform() -> Option<Self> {
        directories::ProjectDirs::from("dev", "quasar", "Quasar")
            .map(|d| Self::new(d.config_dir().to_path_buf()))
    }

    /// The configuration directory.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    fn prefs_path(&self) -> PathBuf {
        self.root.join("prefs.ron")
    }

    /// Loads the preferences, falling back to defaults on any error.
    pub(crate) fn load_prefs(&self) -> Prefs {
        let path = self.prefs_path();
        if !path.exists() {
            return Prefs::default();
        }
        match read_limited(&path).and_then(|t| ron::from_str(&t).map_err(ConfigError::Parse)) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "ignoring invalid preferences");
                Prefs::default()
            }
        }
    }

    /// Saves the preferences atomically (write to a temp file, then rename).
    ///
    /// # Errors
    /// File system errors.
    pub(crate) fn save_prefs(&self, prefs: &Prefs) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        let text = to_ron(prefs).map_err(std::io::Error::other)?;
        let tmp = self.root.join("prefs.ron.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, self.prefs_path())
    }

    fn load_dir<T>(
        &self,
        sub: &str,
        parse: fn(&str) -> Result<T, ConfigError>,
    ) -> Vec<(String, T)> {
        let dir = self.root.join(sub);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Vec::new();
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "ron"))
            .collect();
        paths.sort();
        paths.truncate(64);
        paths
            .into_iter()
            .filter_map(|p| {
                let stem = p.file_stem()?.to_string_lossy().into_owned();
                match read_limited(&p).and_then(|t| parse(&t)) {
                    Ok(v) => Some((stem, v)),
                    Err(e) => {
                        tracing::warn!(path = %p.display(), error = %e, "ignoring invalid file");
                        None
                    }
                }
            })
            .collect()
    }

    /// Built-in themes followed by valid user themes from `themes/*.ron`.
    pub(crate) fn themes(&self) -> Vec<Theme> {
        let mut all: Vec<Theme> = theme::builtin().into();
        all.extend(
            self.load_dir("themes", parse_theme)
                .into_iter()
                .map(|(_, t)| t),
        );
        all
    }

    /// The layout named `name` (file stem in `layouts/`), or the built-in one.
    pub(crate) fn layout(&self, name: &str) -> LayoutDoc {
        self.load_dir("layouts", parse_layout)
            .into_iter()
            .find(|(stem, doc)| stem == name || doc.name == name)
            .map_or_else(default_layout, |(_, d)| d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_roundtrip_and_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = ConfigDir::new(dir.path().to_path_buf());
        assert_eq!(cfg.load_prefs(), Prefs::default());
        let mut p = Prefs {
            theme: "Light".into(),
            ..Prefs::default()
        };
        p.remember(KnownHost {
            name: "server".into(),
            addr: "192.168.1.10:7878".parse().unwrap(),
            key: "ab".repeat(32),
        });
        cfg.save_prefs(&p).unwrap();
        assert_eq!(cfg.load_prefs(), p);
        assert_eq!(cfg.load_prefs().active_host().unwrap().name, "server");
        std::fs::write(dir.path().join("prefs.ron"), "not ron").unwrap();
        assert_eq!(cfg.load_prefs(), Prefs::default());
    }

    #[test]
    fn user_files_are_validated() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = ConfigDir::new(dir.path().to_path_buf());
        std::fs::create_dir_all(dir.path().join("themes")).unwrap();
        std::fs::create_dir_all(dir.path().join("layouts")).unwrap();

        let mut good = theme::light();
        good.name = "Mine".into();
        std::fs::write(dir.path().join("themes/mine.ron"), to_ron(&good).unwrap()).unwrap();
        let mut bad = theme::dark();
        bad.typography.base_size_dp = 0;
        std::fs::write(dir.path().join("themes/bad.ron"), to_ron(&bad).unwrap()).unwrap();
        std::fs::write(dir.path().join("themes/huge.ron"), "x".repeat(300_000)).unwrap();
        let names: Vec<String> = cfg.themes().into_iter().map(|t| t.name).collect();
        assert_eq!(names, ["Dark", "Light", "High contrast", "Mine"]);

        let mut layout = default_layout();
        layout.name = "Custom".into();
        layout.variants.truncate(1);
        std::fs::write(
            dir.path().join("layouts/custom.ron"),
            to_ron(&layout).unwrap(),
        )
        .unwrap();
        assert_eq!(cfg.layout("custom"), layout);
        assert_eq!(cfg.layout("missing"), default_layout());
    }

    /// The example files in `docs/examples` are generated from the built-ins
    /// and must parse back. Run with `UPDATE_EXAMPLES=1` to regenerate them.
    #[test]
    fn docs_examples_are_up_to_date() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples");
        let files = [
            ("overview.layout.ron", to_ron(&default_layout()).unwrap()),
            ("dark.theme.ron", to_ron(&theme::dark()).unwrap()),
            ("light.theme.ron", to_ron(&theme::light()).unwrap()),
            (
                "high-contrast.theme.ron",
                to_ron(&theme::high_contrast()).unwrap(),
            ),
        ];
        for (name, expected) in files {
            let path = root.join(name);
            if std::env::var_os("UPDATE_EXAMPLES").is_some() {
                std::fs::create_dir_all(&root).unwrap();
                std::fs::write(&path, &expected).unwrap();
            }
            let actual = std::fs::read_to_string(&path)
                .unwrap_or_else(|_| panic!("{name} missing: run with UPDATE_EXAMPLES=1"));
            assert_eq!(
                actual, expected,
                "{name} is stale: run with UPDATE_EXAMPLES=1"
            );
            if name.ends_with("layout.ron") {
                parse_layout(&actual).unwrap();
            } else {
                parse_theme(&actual).unwrap();
            }
        }
    }
}

#[cfg(test)]
mod short_form_tests {
    use super::parse_layout;

    /// Hand-written layouts may omit spans (1), minimum sizes (0) and open
    /// breakpoint bounds.
    #[test]
    fn short_form_layout() {
        let doc = parse_layout(
            r#"LayoutDoc(
                version: 1,
                name: "Mini",
                variants: [LayoutVariant(
                    name: "any",
                    when: Breakpoint(),
                    grid: Grid(columns: 2, rows: 1, gap_dp: 4, padding_dp: 4),
                    widgets: [
                        WidgetSlot(widget: CpuGauge, col: 0, row: 0),
                        WidgetSlot(widget: Processes(rows: 5), col: 1, row: 0),
                    ],
                )],
            )"#,
        )
        .unwrap();
        assert_eq!(doc.variants[0].widgets[1].col_span, 1);
    }
}
