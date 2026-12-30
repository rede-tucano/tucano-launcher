use crate::infrastructure::store::{open_profile_file, pin_directory};
use std::{fs::File, io, path::Path};

// O polling Microsoft pode sobreviver a uma transação de disco. Mantenha
// a exclusividade até o fim da sessão, inclusive durante a exclusão local.
pub(crate) struct Instance {
    _lock: File,
    _root: File,
}

impl Instance {
    pub(crate) fn acquire(data: &Path) -> io::Result<Self> {
        let root = pin_directory(data, true)?;
        let lock = open_profile_file(&data.join("launcher.lock"), true)?;
        lock.try_lock().map_err(io::Error::other)?;
        Ok(Self {
            _lock: lock,
            _root: root,
        })
    }
}

#[test]
fn second_session_must_wait_until_the_first_exits() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let first = Instance::acquire(root.path())?;
    assert!(Instance::acquire(root.path()).is_err());
    drop(first);
    Instance::acquire(root.path())?;
    Ok(())
}
