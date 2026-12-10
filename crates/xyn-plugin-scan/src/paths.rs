//! Ordered, canonical plug-in search roots for Linux and Nix profiles.
use std::{
    collections::BTreeSet,
    env,
    ffi::{OsStr, OsString},
    fs, io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use crate::discovery::open_directory;

#[derive(Debug, Default)]
pub struct Environment {
    pub home: Option<PathBuf>,
    pub data_home: Option<PathBuf>,
    pub nix_profiles: Option<OsString>,
    pub vst3_path: Option<OsString>,
    pub lv2_path: Option<OsString>,
    pub clap_path: Option<OsString>,
}

impl Environment {
    pub fn read() -> Self {
        Self {
            home: env::var_os("HOME").map(PathBuf::from),
            data_home: env::var_os("XDG_DATA_HOME").map(PathBuf::from),
            nix_profiles: env::var_os("NIX_PROFILES"),
            vst3_path: env::var_os("VST3_PATH"),
            lv2_path: env::var_os("LV2_PATH"),
            clap_path: env::var_os("CLAP_PATH"),
        }
    }

    pub fn registry_file(&self) -> Option<PathBuf> {
        self.data_home
            .as_ref()
            .filter(|path| path.is_absolute())
            .cloned()
            .or_else(|| {
                self.home
                    .as_ref()
                    .filter(|path| path.is_absolute())
                    .map(|home| home.join(".local/share"))
            })
            .map(|base| base.join("xyn/plugins.json"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchPaths {
    roots: Vec<PathBuf>,
    store: Option<PathBuf>,
}

fn directory(path: &Path) -> io::Result<Option<PathBuf>> {
    if !path.is_absolute() {
        return Ok(None);
    }
    match fs::canonicalize(path) {
        Ok(real) => match open_directory(&real) {
            Ok(_) => Ok(Some(real)),
            Err(error) if error.kind() == io::ErrorKind::NotADirectory => Ok(None),
            Err(error) => Err(error),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

impl SearchPaths {
    /// O(path components + roots log roots). First explicit per-format
    /// overrides, then home directories, then profiles in their listed order.
    pub fn resolve(environment: &Environment, nix_store: &Path) -> io::Result<Self> {
        let store = directory(nix_store)?;
        let mut roots = Vec::new();
        let mut seen = BTreeSet::new();
        let mut append = |path: &Path, profile: Option<&Path>| -> io::Result<()> {
            if let Some(real) = directory(path)?
                && profile.is_none_or(|profile| {
                    real.starts_with(profile)
                        || store
                            .as_ref()
                            .is_some_and(|store| real != *store && real.starts_with(store))
                })
                && seen.insert(real.clone())
            {
                roots.push(real);
            }
            Ok(())
        };
        for value in [
            &environment.vst3_path,
            &environment.lv2_path,
            &environment.clap_path,
        ]
        .into_iter()
        .flatten()
        {
            for root in env::split_paths(value) {
                append(&root, None)?;
            }
        }
        if let Some(home) = environment.home.as_ref().filter(|home| home.is_absolute()) {
            for name in [".vst3", ".lv2", ".clap"] {
                append(&home.join(name), None)?;
            }
        }
        if let Some(profiles) = &environment.nix_profiles {
            for profile in profiles.as_bytes().split(|byte| byte.is_ascii_whitespace()) {
                if let Some(profile) = directory(Path::new(OsStr::from_bytes(profile)))? {
                    for name in ["lib/vst3", "lib/lv2", "lib/clap"] {
                        append(&profile.join(name), Some(&profile))?;
                    }
                }
            }
        }
        Ok(Self { roots, store })
    }

    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    pub(crate) fn store(&self) -> Option<&Path> {
        self.store.as_deref()
    }
}
