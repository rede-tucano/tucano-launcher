use super::*;

#[cfg(windows)]
fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

#[cfg(windows)]
fn free_space(path: &Path) -> Result<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut free = 0;
    // SAFETY: caminho UTF-16 terminado em NUL e ponteiro de saída válido durante a chamada.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide(path).as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    require(ok != 0)?;
    Ok(free)
}

#[cfg(not(windows))]
fn free_space(_: &Path) -> Result<u64> {
    // O launcher só provisiona instâncias no Windows.
    Err(failure())
}

fn move_new(from: &Path, to: &Path) -> Result<()> {
    require(!exists(to)?)?;
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};
        // SAFETY: os dois buffers terminados em NUL permanecem vivos. Sem
        // REPLACE_EXISTING: uma corrida no destino nunca sobrescreve arquivo.
        let ok = unsafe {
            MoveFileExW(
                wide(from).as_ptr(),
                wide(to).as_ptr(),
                MOVEFILE_WRITE_THROUGH,
            )
        };
        require(ok != 0)
    }
    #[cfg(not(windows))]
    fs::rename(from, to).map_err(failed)
}

fn atomic(data: &Path, name: &str, value: &impl Serialize, limit: u64) -> Result<()> {
    let bytes = serde_json::to_vec(value).map_err(failed)?;
    require(bytes.len() as u64 <= limit)?;
    let mut tmp = crate::infrastructure::store::temporary(data, name).map_err(failed)?;
    tmp.write_all(&bytes).map_err(failed)?;
    tmp.as_file().sync_all().map_err(failed)?;
    let path = data.join(name);
    if name == INVENTORY && exists(&path)? {
        plain(&path).map_err(failed)?;
        tmp.persist(path).map_err(failed)?;
    } else {
        tmp.persist_noclobber(path).map_err(failed)?;
    }
    Ok(())
}

impl Plan {
    pub(in crate::sync) fn stage(&self) -> Result<PathBuf> {
        let path = self.data.join(STAGE);
        // Backups são renomeados no mesmo volume e não ocupam uma segunda cópia.
        let required = self
            .missing
            .iter()
            .try_fold(MAX_INVENTORY + MAX_JOURNAL, |n, f| {
                n.checked_add(u64::from(&f.size) + 4096).ok_or_else(failure)
            })?;
        if free_space(&self.data)? < required {
            return Err(error(
                "packDiskFull",
                "Espaço em disco insuficiente para atualizar o pack.",
            ));
        }
        fs::create_dir(&path).map_err(failed)?;
        self.stage
            .set(pin_directory(&path, false).map_err(failed)?)
            .map_err(failed)?;
        Ok(path)
    }

    pub(in crate::sync) fn commit(self, job: &Job) -> Result<()> {
        require(self.stage.get().is_some())?;
        let stage = self.data.join(STAGE);
        for (i, f) in self.journal.writes.iter().enumerate() {
            require(matches(&stage.join(i.to_string()), f, Some(job))?)?;
        }
        for file in &self.unchanged {
            let dest = target(&self.data, file, false)?.ok_or_else(conflict)?;
            if !matches(&dest.path, file, Some(job))? {
                return Err(conflict());
            }
        }
        require(inventory(&self.data)? == self.journal.before)?;
        self.journal.validate()?;
        job.commit()?;
        atomic(&self.data, JOURNAL, &self.journal, MAX_JOURNAL)?;
        let outcome = self.journal.apply(&self.data, &stage);
        self.journal.resolve(&self.data, &stage)?;
        outcome
    }
}

impl Drop for Plan {
    fn drop(&mut self) {
        if let Some(pin) = self.stage.take() {
            if matches!(exists(&self.data.join(JOURNAL)), Ok(false)) {
                let _ = clean_stage(&self.data.join(STAGE), pin);
            }
        }
    }
}

impl Journal {
    fn validate(&self) -> Result<()> {
        validate(&self.after)?;
        if let Some(before) = &self.before {
            validate(before)?;
            require(u64::from(&self.after.revision) > u64::from(&before.revision))?;
            require(u64::from(&self.after.release_seq) >= u64::from(&before.release_seq))?;
        }
        validate_files(&self.writes)?;
        validate_files(&self.backups)?;
        let old = index(self.before.as_ref().map_or(&[], |i| i.files.as_slice()));
        let new = index(&self.after.files);
        let writes = index(&self.writes);
        for file in &self.writes {
            require(new.get(&file.path.as_str().to_lowercase()) == Some(&file))?;
        }
        for file in &self.backups {
            let key = file.path.as_str().to_lowercase();
            require(removable(file) || writes.contains_key(&key))?;
            require(old.get(&key) == Some(&file) && new.get(&key) == writes.get(&key))?;
        }
        Ok(())
    }

    fn apply(&self, data: &Path, stage: &Path) -> Result<()> {
        for (i, file) in self.backups.iter().enumerate() {
            let dest = target(data, file, false)?.ok_or_else(conflict)?;
            let backup = stage.join(format!("old-{i}"));
            if !matches(&dest.path, file, None)? {
                return Err(conflict());
            }
            move_new(&dest.path, &backup)?;
            require(matches(&backup, file, None)?)?;
        }
        for (i, file) in self.writes.iter().enumerate() {
            let dest = target(data, file, true)?.ok_or_else(failure)?;
            let part = stage.join(i.to_string());
            require(matches(&part, file, None)?)?;
            move_new(&part, &dest.path)?;
            require(matches(&dest.path, file, None)?)?;
        }
        require(inventory(data)? == self.before)?;
        atomic(data, INVENTORY, &self.after, MAX_INVENTORY)
    }

    // O inventário é o ponto de confirmação. Cada renomeação inversa repõe
    // sua própria pré-condição para suportar nova queda durante o rollback.
    fn resolve(&self, data: &Path, stage: &Path) -> Result<()> {
        let current = inventory(data)?;
        if current.as_ref() == Some(&self.after) {
            for (i, file) in self.backups.iter().enumerate() {
                let backup = stage.join(format!("old-{i}"));
                if exists(&backup)? {
                    require(remove_verified(&backup, file)?)?;
                }
            }
        } else {
            require(current == self.before)?;
            for (i, file) in self.writes.iter().enumerate().rev() {
                let part = stage.join(i.to_string());
                if !exists(&part)? {
                    let dest = target(data, file, false)?.ok_or_else(failure)?;
                    require(matches(&dest.path, file, None)?)?;
                    move_new(&dest.path, &part)?;
                }
                // Uma retomada também precisa provar a origem do arquivo movido.
                require(matches(&part, file, None)?)?;
            }
            for (i, file) in self.backups.iter().enumerate().rev() {
                let backup = stage.join(format!("old-{i}"));
                if exists(&backup)? {
                    let dest = target(data, file, true)?.ok_or_else(failure)?;
                    require(matches(&backup, file, None)?)?;
                    move_new(&backup, &dest.path)?;
                }
            }
        }
        plain(&data.join(JOURNAL)).map_err(failed)?;
        fs::remove_file(data.join(JOURNAL)).map_err(failed)
    }
}

fn clean_stage(stage: &Path, pin: File) -> Result<()> {
    for entry in fs::read_dir(stage).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(failure)?;
        let partial = name
            .strip_prefix("part-")
            .and_then(|s| s.strip_suffix(".tmp"))
            .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_alphanumeric()));
        require(partial || (!name.is_empty() && name.bytes().all(|b| b.is_ascii_digit())))?;
        plain(&entry.path()).map_err(failed)?;
        fs::remove_file(entry.path()).map_err(failed)?;
    }
    drop(pin);
    fs::remove_dir(stage).map_err(failed)
}

pub(in crate::sync) fn recover(data: &Path) -> Result<()> {
    if !exists(data)? {
        return Ok(());
    }
    let _root = pin_directory(data, false).map_err(failed)?;
    crate::infrastructure::store::remove_temporaries(data, &[JOURNAL, INVENTORY])?;
    let journal = read::<Journal>(&data.join(JOURNAL), MAX_JOURNAL)?;
    let stage = data.join(STAGE);
    if journal.is_none() && !exists(&stage)? {
        return Ok(());
    }
    let pin = pin_directory(&stage, false).map_err(failed)?;
    if let Some(journal) = journal {
        journal.validate()?;
        journal.resolve(data, &stage)?;
    }
    clean_stage(&stage, pin)
}

// Nunca enumera a instância do jogador. rmdir recusa qualquer diretório
// ainda ocupado, inclusive se um SideMod surgir durante a limpeza.
fn prune(mut dest: Target) -> Result<()> {
    dest.path.pop();
    while let Some(pin) = dest.pins.pop() {
        drop(pin);
        match fs::remove_dir(&dest.path) {
            Ok(()) => {
                dest.path.pop();
            }
            Err(e) if e.kind() == ErrorKind::DirectoryNotEmpty => break,
            Err(_) => return Err(failure()),
        }
    }
    Ok(())
}

fn remove_verified(path: &Path, item: &InventoryFile) -> Result<bool> {
    let mut handle = crate::runtime::tree::open_plain(path, true).map_err(failed)?;
    if !matches_handle(&mut handle, item, None)? {
        return Ok(false);
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
        };
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
        // SAFETY: estrutura válida pelo tempo da chamada e handle exclusivo para escrita
        // e renomeação desde a abertura anterior ao hash até a exclusão no fechamento.
        let ok = unsafe {
            SetFileInformationByHandle(
                handle.as_raw_handle(),
                FileDispositionInfo,
                std::ptr::from_ref(&disposition).cast(),
                std::mem::size_of_val(&disposition) as u32,
            )
        };
        require(ok != 0)?;
    }
    #[cfg(not(windows))]
    fs::remove_file(path).map_err(failed)?;
    Ok(true)
}

pub(in crate::sync) fn purge(data: &Path) -> Result<()> {
    recover(data)?;
    if !exists(data)? {
        return Ok(());
    }
    let _root = pin_directory(data, false).map_err(failed)?;
    if let Some(inv) = inventory(data)? {
        for file in inv
            .files
            .iter()
            .filter(|file| !file.path.as_str().starts_with("shaderpacks/"))
        {
            if let Some(dest) = target(data, file, false)? {
                if exists(&dest.path)? {
                    remove_verified(&dest.path, file)?;
                }
                prune(dest)?;
            }
        }
        plain(&data.join(INVENTORY)).map_err(failed)?;
        fs::remove_file(data.join(INVENTORY)).map_err(failed)?;
    }
    Ok(())
}
