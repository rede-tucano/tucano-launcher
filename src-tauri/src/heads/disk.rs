//! Cache privado de pixels RGBA. A data interna expira a imagem, mtime ordena gravações.
use super::{Pixels, SIZE, TTL};
use crate::infrastructure::store::{is_temporary, pin_directory as pin, temporary};
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const ENTRY: u64 = SIZE as u64 + 8;
const BUDGET: u64 = 16 * 1024 * 1024;

fn safe(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

fn checked(path: &Path, directory: bool) -> io::Result<fs::Metadata> {
    let meta = path.symlink_metadata()?;
    if !safe(&meta) || (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(meta)
}

pub(super) fn present(root: &Path) -> bool {
    pin(root, false).is_ok_and(|_root| checked(&root.join("heads-v1"), true).is_ok())
}

fn access<T>(root: &Path, create: bool, run: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
    let _root = pin(root, create)?;
    let dir = root.join("heads-v1");
    let _dir = pin(&dir, create)?;
    let lock = open_local(&dir.join(".lock"), true)?;
    lock.try_lock().map_err(io::Error::other)?;
    run(&dir)
}

fn open_local(path: &Path, create: bool) -> io::Result<fs::File> {
    match checked(path, false) {
        Err(e) if create && e.kind() == io::ErrorKind::NotFound => {}
        other => {
            other?;
        }
    }
    let mut options = fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
        if create {
            options.share_mode(0x3);
        }
    }
    // Apenas o arquivo de trava requer escrita. Nunca altere metadados ao ler pixels.
    let file = options.read(true).write(create).create(create).open(path)?;
    let meta = file.metadata()?;
    if !safe(&meta) || !meta.is_file() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

fn remove(path: &Path) -> io::Result<()> {
    checked(path, false)?;
    fs::remove_file(path)
}

fn remaining(file: &mut fs::File) -> io::Result<Option<std::time::Duration>> {
    if file.metadata()?.len() != ENTRY {
        return Ok(None);
    }
    let mut stamp = [0; 8];
    file.read_exact(&mut stamp)?;
    let left = UNIX_EPOCH
        .checked_add(std::time::Duration::from_secs(u64::from_le_bytes(stamp)))
        .and_then(|born| born.elapsed().ok())
        .and_then(|elapsed| TTL.checked_sub(elapsed))
        .filter(|ttl| !ttl.is_zero());
    Ok(left)
}

pub(super) fn read(root: &Path, id: Uuid) -> Option<(Pixels, std::time::Duration)> {
    access(root, false, |dir| {
        let path = dir.join(id.to_string());
        let mut file = open_local(&path, false)?;
        let Some(left) = remaining(&mut file)? else {
            drop(file);
            remove(&path)?;
            return Ok(None);
        };
        let mut pixels = vec![0; SIZE];
        file.read_exact(&mut pixels)?;
        Ok(Some((pixels, left)))
    })
    .ok()
    .flatten()
}

fn entry(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| Uuid::try_parse(n).is_ok_and(|id| id.to_string().eq_ignore_ascii_case(n)))
}

// Nunca percorra subpastas nem exclua arquivos alheios ao cache.
pub(super) fn purge(root: &Path, all: bool) -> io::Result<()> {
    match access(root, false, |dir| {
        let mut failure = None;
        for item in dir.read_dir()? {
            let path = item?.path();
            let orphan = is_temporary(&path, "head");
            if !orphan && !entry(&path) {
                continue;
            }
            let clean = || {
                if orphan || all || remaining(&mut open_local(&path, false)?)?.is_none() {
                    remove(&path)?;
                }
                Ok(())
            };
            if let Err(e) = clean() {
                failure = Some(e);
            }
        }
        failure.map_or(Ok(()), Err)
    }) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub(super) fn save(root: &Path, id: Uuid, pixels: &[u8]) -> io::Result<()> {
    access(root, true, |dir| {
        let target = dir.join(id.to_string());
        let mut entries = Vec::new();
        for item in dir.read_dir()? {
            let path = item?.path();
            if entry(&path) {
                let meta = checked(&path, false)?;
                if path != target {
                    entries.push((meta.modified()?, path, meta.len()));
                }
            }
        }
        let mut bytes = entries
            .iter()
            .fold(0u64, |sum, (_, _, len)| sum.saturating_add(*len));
        entries.sort_unstable();
        for (_, path, len) in entries {
            if bytes <= BUDGET - ENTRY {
                break;
            }
            remove(&path)?;
            bytes = bytes.saturating_sub(len);
        }
        let mut tmp = temporary(dir, "head")?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?;
        tmp.write_all(&now.as_secs().to_le_bytes())?;
        tmp.write_all(pixels)?;
        match checked(&target, false) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            other => {
                other?;
            }
        }
        tmp.persist(target)?;
        Ok(())
    })
}
#[test]
fn purge_removes_expired_pixels_but_preserves_fresh_and_unrelated_files() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let dir = root.join("heads-v1");
    let old = Uuid::new_v4();
    let fresh = Uuid::new_v4();
    save(root, old, &vec![5; SIZE])?;
    save(root, fresh, &vec![6; SIZE])?;
    let expired = dir.join(old.to_string());
    let unrelated = dir.join(".tucano-head-other.tmp");
    let (_, orphan) = temporary(&dir, "head")?.keep()?;
    fs::write(&unrelated, b"keep")?;
    fs::write(&expired, vec![0; ENTRY as usize])?;
    purge(root, false)?;
    assert!(!orphan.try_exists()?);
    assert!(!expired.try_exists()?);
    assert!(read(root, fresh).is_some());
    fs::write(&expired, vec![0; ENTRY as usize])?;
    assert!(read(root, old).is_none());
    assert!(!expired.try_exists()?);
    purge(root, true)?;
    assert!(!dir.join(fresh.to_string()).try_exists()?);
    assert_eq!(fs::read(unrelated)?, b"keep");
    Ok(())
}

#[cfg(all(test, any(unix, windows)))]
#[test]
fn cache_does_not_follow_directory_links() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    let id = Uuid::new_v4();
    let external = outside.path().join(id.to_string());
    fs::write(&external, b"keep")?;
    let link = root.path().join("heads-v1");
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), &link)?;
    #[cfg(windows)]
    if let Err(err) = std::os::windows::fs::symlink_dir(outside.path(), &link) {
        // Windows sem modo de desenvolvedor ou SeCreateSymbolicLinkPrivilege.
        if err.raw_os_error() == Some(1314) {
            return Ok(());
        }
        return Err(err);
    }
    assert!(read(root.path(), id).is_none());
    assert!(save(root.path(), id, &vec![0; SIZE]).is_err());
    assert!(purge(root.path(), true).is_err());
    assert_eq!(fs::read(&external)?, b"keep");
    Ok(())
}

#[test]
fn reading_pixels_leaves_hardlink_mtime_untouched() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    let id = Uuid::new_v4();
    save(root.path(), id, &vec![5; SIZE])?;
    let external = outside.path().join("sentinel");
    fs::hard_link(root.path().join("heads-v1").join(id.to_string()), &external)?;
    fs::File::options()
        .write(true)
        .open(&external)?
        .set_modified(UNIX_EPOCH)?;
    let before = external.metadata()?.modified()?;
    let _pixels = read(root.path(), id);
    assert_eq!(external.metadata()?.modified()?, before);
    Ok(())
}

#[test]
fn round_trip_and_reject_truncation() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let id = Uuid::nil();
    save(tmp.path(), id, &vec![7; SIZE])?;
    assert_eq!(read(tmp.path(), id).map(|v| v.0), Some(vec![7; SIZE]));
    fs::write(tmp.path().join("heads-v1").join(id.to_string()), [0; 8])?;
    assert!(read(tmp.path(), id).is_none());
    let held = open_local(&tmp.path().join("heads-v1").join(".lock"), false)?;
    held.lock()?;
    assert!(save(tmp.path(), id, &vec![1; SIZE]).is_err());
    Ok(())
}
