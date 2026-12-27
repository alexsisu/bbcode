//! A buffer plus the file it belongs to. Bytes the user did not edit survive a load and save.
use super::{buffer::Buffer, highlight::Colors};
use anyhow::{bail, Context, Result};
use std::{
    fs::{self, File, OpenOptions},
    hash::{DefaultHasher, Hash, Hasher},
    io::{ErrorKind, Seek, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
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
    /// Digest of the file as last read or written; `None` if there was no file.
    on_disk: Option<u64>,
    /// Who may read and write it, in case it has to be made again.
    mode: Option<u32>,
}

fn digest(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// What other programs did to the file since it was last read or written here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Disk { Same, Changed, Gone }

impl Document {
    fn new(buffer: Buffer, path: Option<PathBuf>, crlf: bool, bom: bool, on_disk: Option<u64>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        Document { id, colors: Colors::default(), started_from: 0, buffer, path, scroll: (0, 0), crlf, bom, on_disk, mode: None }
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
        let mut on_disk = None;
        let bytes = match fs::metadata(&path) {
            Ok(m) if m.is_dir() => bail!("{show} is a folder"),
            Ok(m) if !m.is_file() => bail!("{show} is not a regular file"),
            Ok(_) => fs::read(&path).with_context(|| format!("cannot open {show}"))?,
            Err(e) if e.kind() == ErrorKind::NotFound => vec![],
            Err(e) => return Err(e).with_context(|| format!("cannot open {show}")),
        };
        if path.exists() {
            on_disk = Some(digest(&bytes));
        }
        let Ok(text) = String::from_utf8(bytes) else { bail!("{show} is not UTF-8 text") };
        let bom = text.starts_with(BOM);
        let text = text.strip_prefix(BOM).unwrap_or(&text);
        // Only a consistently CRLF file is converted; in a mixed one stray \r stay in the text.
        let breaks = text.matches('\n').count();
        let crlf = breaks > 0 && text.matches("\r\n").count() == breaks;
        let buffer = if crlf { Buffer::new(&text.replace("\r\n", "\n")) } else { Buffer::new(text) };
        let mode = mode_of(&path);
        Ok(Document { mode, ..Self::new(buffer, Some(path), crlf, bom, on_disk) })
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

    /// Compares the bytes: times and sizes can match by accident.
    pub fn disk(&self) -> Disk {
        let Some(p) = &self.path else { return Disk::Same };
        if fs::metadata(p).is_ok_and(|m| !m.is_file()) {
            return Disk::Changed; // reading a pipe could wait for ever
        }
        match (fs::read(p), self.on_disk) {
            (Ok(b), Some(d)) if digest(&b) == d => Disk::Same,
            (Err(e), was) if e.kind() == ErrorKind::NotFound => if was.is_some() { Disk::Gone } else { Disk::Same },
            _ => Disk::Changed,
        }
    }

    pub fn save(&mut self) -> Result<()> {
        let path = self.path.clone().context("the file has no name yet")?;
        let bytes = self.bytes();
        write_file(&path, &bytes, self.mode).with_context(|| format!("cannot save {}", path.display()))?;
        self.on_disk = Some(digest(&bytes));
        self.mode = mode_of(&path);
        self.buffer.mark_saved();
        Ok(())
    }

    pub fn save_as(&mut self, path: &Path) -> Result<()> {
        let old = (self.path.replace(std::path::absolute(path)?), self.mode.take());
        self.save().inspect_err(|_| (self.path, self.mode) = old)
    }

    /// Last resort when the IDE dies with unsaved work: a new file next to the original.
    pub fn write_recovery(&self) -> Result<PathBuf> {
        let beside = match &self.path {
            Some(p) => p.parent().map(Path::to_path_buf),
            None => std::env::current_dir().ok(), // it may have been deleted
        };
        for dir in [beside, Some(std::env::temp_dir())].into_iter().flatten() {
            // The second name is for when the first gets too long.
            for name in [self.name(), "bbcode".into()] {
                let Ok((p, f)) = create_beside(&dir, |n| format!("{name}.recovered{}", n + 1)) else { continue };
                if fill(f, &self.bytes(), None).is_ok() {
                    return Ok(p);
                }
                let _ = fs::remove_file(&p); // half a copy would mislead
            }
        }
        bail!("no place to write a recovery file")
    }
}

/// Create a new file that only this user can read, with the first free name.
fn create_beside(dir: &Path, name: impl Fn(u32) -> String) -> std::io::Result<(PathBuf, File)> {
    let mut n = 0;
    loop {
        let p = dir.join(name(n));
        match OpenOptions::new().write(true).create_new(true).mode(0o600).open(&p) {
            Ok(f) => return Ok((p, f)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists && n < 99 => n += 1,
            Err(e) => return Err(e),
        }
    }
}

fn mode_of(path: &Path) -> Option<u32> {
    fs::metadata(path).ok().map(|m| m.mode() & 0o777)
}

fn fill(mut f: File, bytes: &[u8], mode: Option<fs::Permissions>) -> std::io::Result<()> {
    f.write_all(bytes)?;
    if let Some(m) = mode {
        f.set_permissions(m)?;
    }
    f.sync_all()
}

/// Replace a file in one step, so a crash or full disk cannot leave half of it.
/// `mode` is for a file that is not there.
fn write_file(path: &Path, bytes: &[u8], mode: Option<u32>) -> Result<()> {
    // Write to where a link leads, and keep the link.
    let target = match fs::canonicalize(path) {
        Ok(p) => p,
        Err(_) if path.is_symlink() => bail!("it is a link to a file that is not there"),
        Err(_) => path.to_path_buf(),
    };
    let old = match fs::metadata(&target) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let f = OpenOptions::new().write(true).create_new(true).mode(mode.unwrap_or(0o666)).open(&target)?;
            return fill(f, bytes, None).map_err(|e| {
                let _ = fs::remove_file(&target);
                e.into()
            });
        }
        Err(e) => return Err(e.into()),
    };
    if !old.is_file() {
        bail!("it is not a regular file");
    }
    if old.permissions().readonly() {
        bail!("the file is read-only");
    }
    let dir = target.parent().context("bad path")?;
    // Renaming over a hard link would detach it from its other names.
    if old.nlink() == 1 {
        let tmp = create_beside(dir, |n| format!(".bbcode{}-{n}", std::process::id()));
        if let Ok((tmp, f)) = tmp {
            // Nor must a file that belongs to someone else change hands.
            let ours = f.metadata().is_ok_and(|n| (old.uid(), old.gid()) == (n.uid(), n.gid()));
            let done = if ours {
                fill(f, bytes, Some(old.permissions())).and_then(|_| fs::rename(&tmp, &target))
            } else {
                Ok(())
            };
            if !ours || done.is_err() {
                let _ = fs::remove_file(&tmp);
            }
            if ours {
                return Ok(done?);
            }
        }
    }
    write_in_place(&target, bytes)
}

/// For files that cannot be replaced. A complete copy exists until the new text is safe.
fn write_in_place(target: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new().write(true).open(target)?; // before anything is made or lost
    let old = fs::read(target)?;
    let backup = [target.parent().map(Path::to_path_buf), Some(std::env::temp_dir())].into_iter().flatten().find_map(|dir| {
        let (p, f) = create_beside(&dir, |n| format!(".bbcode-before-save{}-{n}", std::process::id())).ok()?;
        fill(f, &old, None).inspect_err(|_| drop(fs::remove_file(&p))).ok().map(|_| p)
    }).context("there is no room for a safety copy")?;
    let mut put = |b: &[u8]| -> std::io::Result<()> {
        file.set_len(0)?;
        file.rewind()?;
        file.write_all(b)?;
        file.sync_all()
    };
    if let Err(e) = put(bytes) {
        if put(&old).is_err() {
            bail!("{e}; the text from before is in {}", backup.display());
        }
        let _ = fs::remove_file(&backup);
        return Err(e.into());
    }
    let _ = fs::remove_file(&backup);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn long_names_can_be_saved_and_rescued() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("n".repeat(252) + ".py");
        for links in [1, 2] {
            fs::write(&p, "x").unwrap();
            let mut doc = Document::open(&p).unwrap();
            doc.buffer.type_char('1');
            let rescued = doc.write_recovery().unwrap();
            assert_eq!(fs::read_to_string(&rescued).unwrap(), "1x");
            assert_eq!(rescued.parent(), Some(d.path()));
            if links == 2 { fs::hard_link(&p, d.path().join("second")).unwrap() }
            doc.save().unwrap();
            assert_eq!(fs::read_to_string(&p).unwrap(), "1x");
        }
    }

    #[test]
    fn a_deleted_private_file_comes_back_private() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.py");
        fs::write(&p, "secret").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        let mut doc = Document::open(&p).unwrap();
        fs::remove_file(&p).unwrap();
        doc.buffer.type_char('#');
        doc.save().unwrap();
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn only_regular_files_are_replaced() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sock");
        let _socket = std::os::unix::net::UnixListener::bind(&p).unwrap();
        let mut doc = Document::untitled();
        doc.buffer.type_char('x');
        assert!(doc.save_as(&p).is_err() && !p.is_file());
        // A pipe nobody writes to would block whoever reads it.
        let q = d.path().join("a.py");
        fs::write(&q, "x").unwrap();
        let mut doc = Document::open(&q).unwrap();
        fs::remove_file(&q).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(&q).status().unwrap().success());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send((doc.disk(), doc.save().is_err())));
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(2)), Ok((Disk::Changed, true)));
    }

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
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 3, "safety copy left behind");
        // Not writable, although its mode says so.
        if cfg!(target_os = "macos") {
            let flag = |f: &str| assert!(std::process::Command::new("/usr/bin/chflags").arg(f).arg(&hard).status().unwrap().success());
            flag("uchg");
            doc.buffer.type_char('3');
            let e = format!("{:#}", doc.save().unwrap_err());
            flag("nouchg");
            assert!(e.contains("not permitted") && !e.contains("before"), "{e}");
            assert_eq!(fs::read_dir(d.path()).unwrap().count(), 3, "safety copy left behind");
        }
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
        assert_eq!(doc.disk(), Disk::Changed);
        fs::set_permissions(&p, fs::Permissions::from_mode(0o444)).unwrap();
        assert!(doc.save().is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), "changed");
    }

    #[test]
    fn a_name_in_the_way_does_not_make_saving_unsafe() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.py");
        fs::write(&p, "x").unwrap();
        fs::write(d.path().join(format!(".bbcode{}-0", std::process::id())), "mine").unwrap();
        let inode = fs::metadata(&p).unwrap().ino();
        let mut doc = Document::open(&p).unwrap();
        doc.buffer.type_char('1');
        doc.save().unwrap();
        assert_ne!(fs::metadata(&p).unwrap().ino(), inode, "replaced, not rewritten");
        assert_eq!(fs::read_to_string(&p).unwrap(), "1x");
    }

    #[test]
    fn notices_what_others_did() {
        let d = tempfile::tempdir().unwrap();
        let (p, link) = (d.path().join("a.py"), d.path().join("l.py"));
        fs::write(&p, "x = 0").unwrap();
        symlink("a.py", &link).unwrap();
        let mut doc = Document::open(&link).unwrap();
        let time = fs::metadata(&p).unwrap().modified().unwrap();
        fs::write(&p, "x = 1").unwrap();
        File::open(&p).unwrap().set_modified(time).unwrap();
        assert_eq!(doc.disk(), Disk::Changed, "same size and time");
        fs::remove_file(&p).unwrap();
        assert_eq!(doc.disk(), Disk::Gone);
        assert!(doc.save().unwrap_err().to_string().contains("cannot save"));
        assert!(link.is_symlink() && !p.exists());
        assert_eq!(Document::open(&d.path().join("new.py")).unwrap().disk(), Disk::Same);
    }

    #[test]
    fn rescued_text_is_private() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.py");
        fs::write(&p, "secret").unwrap();
        let doc = Document::open(&p).unwrap();
        for n in 1..=2 {
            let r = doc.write_recovery().unwrap();
            assert_eq!(r, d.path().join(format!("a.py.recovered{n}")));
            assert_eq!(fs::metadata(r).unwrap().mode() & 0o777, 0o600);
        }
    }
}
