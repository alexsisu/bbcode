//! Private copies of Python packages the IDE uses, fetched from PyPI only after asking.
use crate::msg::Msg;
use anyhow::{bail, Context, Result};
use std::{
    env, fs,
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc::SyncSender,
    thread,
};

#[derive(Debug)]
pub struct Package {
    /// Folder name, which includes the version.
    folder: &'static str,
    requirements: &'static [&'static str],
    /// Present once the package is complete.
    probe: &'static str,
}

pub static DEBUGPY: Package =
    Package { folder: "debugpy-1.8.21", requirements: &["debugpy==1.8.21"], probe: "debugpy/adapter" };
pub static JEDI: Package =
    Package { folder: "jedi-0.19.2", requirements: &["jedi==0.19.2", "parso==0.8.4"], probe: "jedi/api" };

impl Package {
    fn home(&self) -> Option<PathBuf> {
        let data = env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
        let data = data.or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".local/share")))?;
        Some(data.join("bbcode").join(self.folder))
    }

    /// The folder to import it from, if it has been installed.
    pub fn installed(&self) -> Option<PathBuf> {
        self.home().filter(|d| d.join(self.probe).is_dir())
    }

    /// Download with the first Python that has pip; reports `Msg::Installed`.
    pub fn install(&'static self, pythons: Vec<PathBuf>, tx: SyncSender<Msg>) {
        thread::spawn(move || {
            let r = self.fetch(&pythons).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Installed(self.folder, r));
        });
    }

    pub fn is(&self, folder: &str) -> bool { self.folder == folder }

    fn fetch(&self, pythons: &[PathBuf]) -> Result<PathBuf> {
        let home = self.home().context("HOME is not set")?;
        let parent = home.parent().context("bad data folder")?;
        fs::create_dir_all(parent)?;
        let tmp = parent.join(format!("download-{}-{}", self.folder, std::process::id()));
        let mut why = String::from("no Python with pip was found");
        for py in pythons {
            let out = Command::new(py)
                .args(["-m", "pip", "install", "--quiet", "--disable-pip-version-check", "--no-deps", "--target"])
                .arg(&tmp)
                .args(self.requirements)
                .stdin(Stdio::null())
                .output();
            match out {
                Ok(o) if o.status.success() && tmp.join(self.probe).is_dir() => {
                    // Renamed only when complete, so a broken download is never used.
                    let moved = fs::rename(&tmp, &home);
                    if moved.is_err() {
                        let _ = fs::remove_dir_all(&tmp);
                    }
                    if home.join(self.probe).is_dir() {
                        return Ok(home);
                    }
                    moved?;
                }
                Ok(o) => {
                    let err = String::from_utf8_lossy(&o.stderr);
                    if let Some(l) = err.lines().rev().find(|l| !l.trim().is_empty() && !l.starts_with("WARNING")) {
                        why = l.trim().to_string();
                    }
                }
                Err(e) => why = e.to_string(),
            }
            let _ = fs::remove_dir_all(&tmp);
        }
        bail!("{why}")
    }
}
