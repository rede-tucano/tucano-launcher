use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};

use super::{archive::MAX_ENTRIES, pin_directory};

pub(crate) fn plain(path: &Path) -> Result<File> {
    open_plain(path, false)
}

pub(crate) fn open_plain(path: &Path, delete: bool) -> Result<File> {
    #[cfg(not(windows))]
    let _ = delete;
    ensure!(path.symlink_metadata()?.is_file());
    let mut options = File::options();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ apenas.
        options.custom_flags(0x00200000).share_mode(1);
        if delete {
            // GENERIC_READ | DELETE para verificar e excluir pelo mesmo handle.
            options.access_mode(0x8001_0000);
        }
    }
    let handle = options.read(true).open(path)?;
    ensure!(handle.metadata()?.is_file());
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: handle permanece aberto e info aponta para a estrutura de saída válida.
        let success = unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut info) };
        ensure!(success != 0 && info.nNumberOfLinks == 1 && info.dwFileAttributes & 0x400 == 0);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(handle.metadata()?.nlink() == 1);
    }
    Ok(handle)
}

pub(super) struct Tree {
    pub entries: Entries,
    pub guards: Vec<File>,
}

// Diretórios (inclusive os implícitos) usam None. Arquivos usam o hash do
// conteúdo, calculado separadamente no fluxo autenticado e na leitura do disco.
pub(super) type Entries = BTreeMap<PathBuf, Option<[u8; 32]>>;

pub(super) fn digest(entries: &Entries) -> String {
    let mut hasher = Sha256::new();
    for (path, hash) in entries {
        let name = path.as_os_str().as_encoded_bytes();
        hasher.update((name.len() as u64).to_le_bytes());
        hasher.update(name);
        hasher.update([u8::from(hash.is_some())]);
        if let Some(hash) = hash {
            hasher.update(hash);
        }
    }
    format!("{:x}", hasher.finalize())
}

// Ordem e enquadramento determinísticos permitem detectar corrupção também nas DLLs.
// Os handles permanecem abertos durante a sondagem da JVM.
pub(super) fn inspect(root: &Path, check: impl Fn() -> bool) -> Result<Tree> {
    let mut guards = Vec::new();
    let mut entries = Entries::new();
    let mut remaining = 512_u64 << 20;
    let mut pending = vec![PathBuf::new()];
    let mut buffer = [0; 64 * 1024];
    while let Some(relative) = pending.pop() {
        ensure!(check() && relative.components().count() <= 24);
        let path = root.join(&relative);
        let name = relative.to_str().context("nome inválido")?.as_bytes();
        ensure!(name.is_ascii() && name.len() <= 240);
        if path.symlink_metadata()?.is_dir() {
            guards.push(pin_directory(&path, false)?);
            entries.insert(relative.clone(), None);
            for entry in path.read_dir()? {
                ensure!(pending.len() + guards.len() < MAX_ENTRIES * 2);
                pending.push(relative.join(entry?.file_name()));
            }
        } else {
            let mut file = plain(&path)?;
            let length = file.metadata()?.len();
            ensure!(length <= remaining && length <= 192 << 20);
            let mut hasher = Sha256::new();
            let mut read = 0;
            loop {
                ensure!(check());
                let n = file.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                read += n as u64;
                ensure!(read <= length);
                hasher.update(&buffer[..n]);
            }
            ensure!(read == length);
            entries.insert(relative, Some(hasher.finalize().into()));
            remaining -= read;
            guards.push(file);
        }
    }
    // Confronte o conjunto novamente após a leitura dos arquivos grandes.
    // Todos os handles continuam fixados até a sondagem ou a publicação.
    let mut count = 1;
    for (dir, _) in entries.iter().filter(|(_, hash)| hash.is_none()) {
        ensure!(check());
        for child in root.join(dir).read_dir()? {
            ensure!(entries.contains_key(&dir.join(child?.file_name())));
            count += 1;
            ensure!(count <= entries.len());
        }
    }
    ensure!(count == entries.len());
    Ok(Tree { entries, guards })
}

// Valide cada componente e recuse junções, links e arquivos especiais, inclusive
// em um staging abandonado. remove_dir_all não segue links simbólicos.
fn check_removal(dir: &Path, depth: usize) -> Result<()> {
    ensure!(depth <= 32);
    let _pin = pin_directory(dir, false)?;
    for entry in dir.read_dir()? {
        let path = entry?.path();
        if path.symlink_metadata()?.is_dir() {
            check_removal(&path, depth + 1)?;
        } else {
            plain(&path)?;
        }
    }
    Ok(())
}

pub(super) fn remove(dir: &Path) -> Result<()> {
    check_removal(dir, 0)?;
    fs::remove_dir_all(dir)?;
    Ok(())
}
