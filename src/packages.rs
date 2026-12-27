//! Private copies of Python packages the IDE uses, fetched from PyPI only after asking.
use crate::msg::Msg;
use anyhow::{bail, Context, Result};
use std::os::unix::fs::DirBuilderExt;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::SyncSender,
    thread,
};

const PYPI: &str = "https://pypi.org/simple";

#[derive(Debug)]
pub struct Package {
    /// Folder name, which includes the version.
    folder: &'static str,
    /// Name, version and the SHA-256 of its wheel. Always the wheel that works on every
    /// system and Python: the project may use another Python than the one that downloads.
    wheels: &'static [(&'static str, &'static str)],
    /// All present once the package is complete.
    probes: &'static [&'static str],
}

pub static DEBUGPY: Package =
    Package {
        folder: "debugpy-1.8.21",
        wheels: &[("debugpy==1.8.21", "b1e37d333663c8851516a47364ef473da127f9caebe4417e6df6f5825a7e9a92")],
        probes: &["debugpy/adapter"],
    };
pub static JEDI: Package =
    Package {
        folder: "jedi-0.19.2",
        wheels: &[
            ("jedi==0.19.2", "a8ef22bde8490f57fe5c7681a3c83cb58874daf72b4784de3cce5b6ef6edb5b9"),
            ("parso==0.8.4", "a418670a20291dacd2dddc80c377c5c3791378ee1e8d12bffc35420643d43f18"),
        ],
        probes: &["jedi/api", "parso/python"],
    };

impl Package {
    fn home(&self) -> Option<PathBuf> {
        let data = env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
        let data = data.or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".local/share")))?;
        Some(data.join("bbcode").join(self.folder))
    }

    /// The folder to import it from, if it has been installed.
    pub fn installed(&self) -> Option<PathBuf> {
        self.home().filter(|d| self.complete(d))
    }

    fn complete(&self, dir: &Path) -> bool {
        self.probes.iter().all(|p| dir.join(p).is_dir())
    }

    /// Download with the first of these that has pip; reports `Msg::Installed`. They must be
    /// the user's own: a project's Python would run code from the project.
    pub fn install(&'static self, pythons: Vec<PathBuf>, tx: SyncSender<Msg>) {
        thread::spawn(move || {
            let r = self.home().context("HOME is not set").and_then(|home| self.fetch(&home, &pythons, PYPI)).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Installed(self.folder, r));
        });
    }

    pub fn is(&self, folder: &str) -> bool { self.folder == folder }

    fn fetch(&self, home: &Path, pythons: &[PathBuf], index: &str) -> Result<PathBuf> {
        let parent = home.parent().context("bad data folder")?;
        fs::create_dir_all(parent)?;
        let work = (0..100)
            .map(|n| parent.join(format!("download-{}-{}-{n}", self.folder, std::process::id())))
            .find(|d| fs::DirBuilder::new().mode(0o700).create(d).is_ok())
            .context("cannot create a folder for the download")?;
        let done = self.fetch_in(&work, home, pythons, index);
        let _ = fs::remove_dir_all(&work);
        done
    }

    fn fetch_in(&self, work: &Path, home: &Path, pythons: &[PathBuf], index: &str) -> Result<PathBuf> {
        let list: String = self.wheels.iter().map(|(name, sha)| format!("{name} --hash=sha256:{sha}\n")).collect();
        fs::write(work.join("wanted.txt"), list)?;
        let new = work.join("files");
        let mut why = String::from("no Python with pip was found");
        for py in pythons {
            // Exactly these files from exactly this place: no pip settings, no modules from the
            // current folder, nothing built from source, and every checksum must match.
            let out = Command::new(py)
                .args(["-I", "-m", "pip", "install", "--isolated", "--quiet", "--disable-pip-version-check", "--no-deps"])
                .args(["--only-binary", ":all:", "--require-hashes", "--index-url", index, "-r", "wanted.txt", "--target"])
                .arg(&new)
                .env("PIP_CONFIG_FILE", "/dev/null")
                .current_dir(work)
                .stdin(Stdio::null())
                .output();
            match out {
                Ok(o) if o.status.success() && self.complete(&new) => {
                    // Renamed only when complete, so a broken download is never used.
                    let moved = fs::rename(&new, home);
                    if self.complete(home) {
                        return Ok(home.into());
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
            let _ = fs::remove_dir_all(&new);
        }
        bail!("{why}")
    }
}

/// Runs the real pip on a small index in a folder, so nothing is downloaded.
#[test]
fn takes_only_the_file_with_the_right_checksum() {
    const MAKE: &str = r#"
import hashlib, os, sys, zipfile
root = sys.argv[1]
os.makedirs(root + "/simple/tiny")
name = "tiny-1.0-py3-none-any.whl"
with zipfile.ZipFile(root + "/simple/tiny/" + name, "w") as z:
    info = zipfile.ZipInfo("tiny/core/__init__.py", (2020, 1, 1, 0, 0, 0))
    z.writestr(info, "x = 1\n")
    for f, text in [("METADATA", "Metadata-Version: 2.1\nName: tiny\nVersion: 1.0\n"),
                    ("WHEEL", "Wheel-Version: 1.0\nGenerator: t\nRoot-Is-Purelib: true\nTag: py3-none-any\n"), ("RECORD", "")]:
        z.writestr(zipfile.ZipInfo("tiny-1.0.dist-info/" + f, (2020, 1, 1, 0, 0, 0)), text)
open(root + "/simple/tiny/index.html", "w").write('<a href="%s">%s</a>' % (name, name))
print(hashlib.sha256(open(root + "/simple/tiny/" + name, "rb").read()).hexdigest())
"#;
    let d = tempfile::tempdir().unwrap();
    let pythons = crate::run::runner::pythons_on_path();
    let made = Command::new(&pythons[0]).args(["-I", "-c", MAKE]).arg(d.path()).output().unwrap();
    let sha: &'static str = String::from_utf8(made.stdout).unwrap().trim().to_string().leak();
    let index = format!("file://{}/simple", d.path().display());
    let package = |sha| Package { folder: "tiny-1.0", wheels: vec![("tiny==1.0", sha)].leak(), probes: &["tiny/core"] };
    let home = d.path().join("data/tiny-1.0");
    let wrong = package("b1e37d333663c8851516a47364ef473da127f9caebe4417e6df6f5825a7e9a92").fetch(&home, &pythons[..1], &index);
    assert!(wrong.is_err() && !home.exists(), "{wrong:?}");
    assert_eq!(package(sha).fetch(&home, &pythons[..1], &index).unwrap(), home);
    assert_eq!(fs::read_dir(d.path().join("data")).unwrap().count(), 1, "work folder left behind");
}
