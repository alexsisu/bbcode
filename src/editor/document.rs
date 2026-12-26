//! A buffer plus the file it belongs to. Bytes the user did not edit survive a load and save.
use super::{buffer::Buffer, highlight::Colors};
use anyhow::{bail, Context, Result};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};

const BOM: &str = "\u{feff}";

pub struct Document {
    /// Unique while the IDE runs.
    pub id: u64,
    pub colors: Colors,
    /// Text revision the debugged program was started from.
    pub started_from: u64,
    pub buffer: Buffer,
    pub path: Option<PathBuf>,
    /// First visible line and screen column.
    pub scroll: (usize, usize),
    crlf: bool,
    bom: bool,
    stamp: Option<Stamp>,
}

/// Enough to notice that another program rewrote the file.
type Stamp = (SystemTime, u64, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let m = fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len(), m.ino()))
}

impl Document {
    fn new(buffer: Buffer, path: Option<PathBuf>, crlf: bool, bom: bool, stamp: Option<Stamp>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        Document { id, colors: Colors::default(), started_from: 0, buffer, path, scroll: (0, 0), crlf, bom, stamp }
    }

    /// Nothing would be missed if this went away.
    pub fn pristine(&self) -> bool {
        self.path.is_none() && !self.buffer.modified()
    }

    pub fn untitled() -> Self {
        Self::new(Buffer::new(""), None, false, false, None)
    }

    /// A path that does not exist yet opens as an empty document, created on save.
    pub fn open(path: &Path) -> Result<Self> {
        let path = std::path::absolute(path)?;
        let show = path.display();
        let before = stamp(&path);
        let bytes = match fs::metadata(&path) {
            Ok(m) if m.is_dir() => bail!("{show} is a folder"),
            Ok(m) if !m.is_file() => bail!("{show} is not a regular file"),
            Ok(_) => fs::read(&path).with_context(|| format!("cannot open {show}"))?,
            Err(e) if e.kind() == ErrorKind::NotFound => vec![],
            Err(e) => return Err(e).with_context(|| format!("cannot open {show}")),
        };
        let Ok(text) = String::from_utf8(bytes) else { bail!("{show} is not UTF-8 text") };
        let bom = text.starts_with(BOM);
        let text = text.strip_prefix(BOM).unwrap_or(&text);
        // Only a consistently CRLF file is converted; in a mixed one stray \r stay in the text.
        let breaks = text.matches('\n').count();
        let crlf = breaks > 0 && text.matches("\r\n").count() == breaks;
        let buffer = if crlf { Buffer::new(&text.replace("\r\n", "\n")) } else { Buffer::new(text) };
        Ok(Self::new(buffer, Some(path), crlf, bom, before))
    }

    pub fn name(&self) -> String {
        match &self.path {
            Some(p) => p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned(),
            None => "NONAME.PY".into(),
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut s = self.buffer.text();
        if self.crlf {
            s = s.replace('\n', "\r\n");
        }
        if self.bom {
            s.insert_str(0, BOM);
        }
        s.into_bytes()
    }

    pub fn changed_on_disk(&self) -> bool {
        self.path.as_deref().is_some_and(|p| {
            let now = stamp(p);
            now.is_some() && now != self.stamp
        })
    }

    pub fn save(&mut self) -> Result<()> {
        let path = self.path.clone().context("the file has no name yet")?;
        write_file(&path, &self.bytes()).with_context(|| format!("cannot save {}", path.display()))?;
        self.stamp = stamp(&path);
        self.buffer.mark_saved();
        Ok(())
    }

    pub fn save_as(&mut self, path: &Path) -> Result<()> {
        let old = self.path.replace(std::path::absolute(path)?);
        self.save().inspect_err(|_| self.path = old)
    }

    /// Last resort when the IDE dies with unsaved work: a new file next to the original.
    pub fn write_recovery(&self) -> Result<PathBuf> {
        let base = self.path.clone().unwrap_or(std::env::current_dir()?.join("NONAME.PY"));
        for dir in [base.parent().map(Path::to_path_buf), Some(std::env::temp_dir())].into_iter().flatten() {
            for n in 1..100 {
                let p = dir.join(format!("{}.recovered{n}", self.name()));
                if let Ok(mut f) = OpenOptions::new().write(true).create_new(true).open(&p) {
                    f.write_all(&self.bytes())?;
                    f.sync_all()?;
                    return Ok(p);
                }
            }
        }
        bail!("no place to write a recovery file")
    }
}

/// Replace a file in one step, so a crash or full disk cannot leave half of it.
fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()); // keep symlinks
    let old = fs::metadata(&target).ok();
    if old.as_ref().is_some_and(|m| m.permissions().readonly()) {
        bail!("the file is read-only");
    }
    let dir = target.parent().context("bad path")?;
    let name = target.file_name().context("bad path")?.to_string_lossy();
    let tmp = dir.join(format!(".{name}.bbcode{}", std::process::id()));
    // Renaming over a hard link would detach it from its other names.
    let linked = old.as_ref().is_some_and(|m| m.nlink() > 1);
    let created = if linked { None } else { OpenOptions::new().write(true).create_new(true).open(&tmp).ok() };
    // Likewise a file owned by someone else would change hands.
    let created = created.filter(|f| match (&old, f.metadata()) {
        (Some(o), Ok(n)) => (o.uid(), o.gid()) == (n.uid(), n.gid()) || {
            let _ = fs::remove_file(&tmp);
            false
        },
        _ => true,
    });
    let Some(mut f) = created else {
        let mut f = File::create(&target)?;
        f.write_all(bytes)?;
        return Ok(f.sync_all()?);
    };
    let done = (|| -> Result<()> {
        f.write_all(bytes)?;
        if let Some(m) = &old {
            f.set_permissions(m.permissions())?;
        }
        f.sync_all()?;
        Ok(fs::rename(&tmp, &target)?)
    })();
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn untouched_bytes_survive() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.py");
        for text in ["", "a", "a\n", "a\r\nb\r\n", "a\r\nb\nc", "\u{feff}a\r\n", "\u{feff}", "a\rb\n\n", "\x0cx\n"] {
            fs::write(&p, text).unwrap();
            let mut doc = Document::open(&p).unwrap();
            doc.save().unwrap();
            assert_eq!(fs::read_to_string(&p).unwrap(), text);
        }
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1, "temp file left behind");
    }

    #[test]
    fn keeps_mode_symlink_and_hard_link() {
        let d = tempfile::tempdir().unwrap();
        let (real, link, hard) = (d.path().join("r.py"), d.path().join("l.py"), d.path().join("h.py"));
        fs::write(&real, "x").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o755)).unwrap();
        symlink(&real, &link).unwrap();
        let mut doc = Document::open(&link).unwrap();
        doc.buffer.type_char('1');
        doc.save().unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "1x");
        assert_eq!(fs::metadata(&real).unwrap().mode() & 0o777, 0o755);
        fs::hard_link(&real, &hard).unwrap();
        doc.buffer.type_char('2');
        doc.save().unwrap();
        assert_eq!(fs::read_to_string(&hard).unwrap(), "12x");
    }

    #[test]
    fn refuses_what_it_would_damage() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.py");
        fs::write(&p, b"\xff\xfe").unwrap();
        assert!(Document::open(&p).err().unwrap().to_string().contains("UTF-8"));
        assert!(Document::open(d.path()).is_err());
        fs::write(&p, "x").unwrap();
        let mut doc = Document::open(&p).unwrap();
        fs::write(&p, "changed").unwrap();
        assert!(doc.changed_on_disk());
        fs::set_permissions(&p, fs::Permissions::from_mode(0o444)).unwrap();
        assert!(doc.save().is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), "changed");
    }
}
