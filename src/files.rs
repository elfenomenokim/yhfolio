//! Where the settings and the saved sessions live, and private file writing.
use crate::Result;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct Paths {
    /// config.json and accounts.json.
    pub config_dir: PathBuf,
    /// Saved sessions, the request pacing and the sign-in window's browser data.
    pub state_dir: PathBuf,
}

impl Paths {
    pub fn under_home(home: &Path) -> Self {
        Self {
            config_dir: home.join(".config/yhfolio"),
            state_dir: home.join(".local/state/yhfolio"),
        }
    }

    pub fn from_env() -> Result<Self> {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .ok_or("HOME is not set")?;
        Ok(Self::under_home(Path::new(&home)))
    }

    /// The state folder, created and readable by its owner only.
    pub(crate) fn state(&self) -> Result<&Path> {
        private_dir(&self.state_dir)?;
        Ok(&self.state_dir)
    }

    pub(crate) fn session_file(&self, profile: &str) -> Result<PathBuf> {
        check_profile_name(profile)?;
        Ok(self.state_dir.join(format!("{profile}.json")))
    }
}

/// A profile name becomes a file name.
pub fn check_profile_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.starts_with('.')
        || name == "chart-cache"
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return Err(format!("{name:?} cannot be a profile name").into());
    }
    Ok(())
}

pub(crate) fn private_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Writes a file that only its owner can read, whole or not at all.
pub fn save_private(path: &Path, text: &str) -> Result<()> {
    let part = path.with_extension("part");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&part)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    Ok(fs::rename(part, path)?)
}
