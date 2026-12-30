//! Todas as operações rodam fora do executor, sob exclusão mútua de job e instância.
use super::{failure, validate_files, Result};
use crate::{
    domain::contracts::{Inventory, InventoryFile, PublicError},
    infrastructure::{store::pin_directory, PROFILE_ID},
    jobs::{error, Job},
    runtime::tree::plain,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub(crate) mod installed;
#[cfg(test)]
mod tests;
mod transaction;

const INVENTORY: &str = "inventory.json";
const JOURNAL: &str = "sync.commit";
const STAGE: &str = "sync.stage";
const MAX_INVENTORY: u64 = 8 << 20;
const MAX_JOURNAL: u64 = 4 * MAX_INVENTORY + 1024;

fn failed<E>(_: E) -> PublicError {
    failure()
}
fn conflict() -> PublicError {
    error("packFileConflict", "Arquivo local alterado ou sem registro de instalação. Mova-o para outro local e tente novamente.")
}
fn require(test: bool) -> Result<()> {
    if test {
        Ok(())
    } else {
        Err(failure())
    }
}
fn exists(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(_) => Err(failure()),
    }
}

fn read<T: DeserializeOwned>(path: &Path, limit: u64) -> Result<Option<T>> {
    if !exists(path)? {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    let n = plain(path)
        .map_err(failed)?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    require(n as u64 <= limit)?;
    serde_json::from_slice(&bytes).map(Some).map_err(failed)
}

fn validate(inv: &Inventory) -> Result<()> {
    require(inv.profile_id.as_str() == PROFILE_ID && inv.channel.as_str() == "stable")?;
    crate::infrastructure::manifest_sig::wire::valid_version(inv.version.as_str())
        .ok_or_else(failure)?;
    validate_files(&inv.files)
}

pub(super) fn inventory(data: &Path) -> Result<Option<Inventory>> {
    if !exists(data)? {
        return Ok(None);
    }
    let _data = pin_directory(data, false).map_err(failed)?;
    let value = read(&data.join(INVENTORY), MAX_INVENTORY)?;
    if let Some(inv) = &value {
        validate(inv)?;
    }
    Ok(value)
}

// Mantém todos os ancestrais abertos, sem FILE_SHARE_DELETE, enquanto o
// chamador usa o caminho. Não canonicalizar nem seguir links ausentes.
struct Target {
    path: PathBuf,
    pins: Vec<File>,
}
fn target(data: &Path, item: &InventoryFile, create: bool) -> Result<Option<Target>> {
    let mut path = data.to_owned();
    let mut pins = Vec::new();
    let (dirs, file) = item.path.as_str().rsplit_once('/').ok_or_else(failure)?;
    for part in ["instances", PROFILE_ID].into_iter().chain(dirs.split('/')) {
        path.push(part);
        if !create && !exists(&path)? {
            return Ok(None);
        }
        pins.push(pin_directory(&path, create).map_err(failed)?);
    }
    path.push(file);
    Ok(Some(Target { path, pins }))
}

fn matches(path: &Path, item: &InventoryFile, job: Option<&Job>) -> Result<bool> {
    matches_handle(&mut plain(path).map_err(failed)?, item, job)
}

fn matches_handle(file: &mut File, item: &InventoryFile, job: Option<&Job>) -> Result<bool> {
    let size = u64::from(&item.size);
    if file.metadata().map_err(failed)?.len() != size {
        return Ok(false);
    }
    let mut hash = Sha256::new();
    let mut buf = [0; 64 * 1024];
    let mut count = 0;
    loop {
        if let Some(j) = job {
            j.check()?;
        }
        let n = file.read(&mut buf).map_err(failed)?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > size {
            return Ok(false);
        }
        hash.update(&buf[..n]);
    }
    Ok(count == size && format!("{:x}", hash.finalize()) == item.sha256.as_str())
}

fn index(files: &[InventoryFile]) -> HashMap<String, &InventoryFile> {
    files
        .iter()
        .map(|f| (f.path.as_str().to_lowercase(), f))
        .collect()
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
struct Journal {
    #[serde(deserialize_with = "Deserialize::deserialize")]
    before: Option<Inventory>,
    after: Inventory,
    writes: Vec<InventoryFile>,
    backups: Vec<InventoryFile>,
}
mod codec {
    use super::Journal;
    crate::strict::json_objects!(Journal);
    crate::strict::serialize_remote!(Journal);
}

fn removable(item: &InventoryFile) -> bool {
    let path = item.path.as_str();
    path.starts_with("mods/") || path.starts_with("resourcepacks/")
}

pub(super) struct Plan {
    pub missing: Vec<InventoryFile>,
    pub changed: bool,
    data: PathBuf,
    _root: File,
    stage: OnceLock<File>,
    journal: Journal,
    unchanged: Vec<InventoryFile>,
}

pub(super) fn plan(data: &Path, mut next: Inventory, job: &Job) -> Result<Plan> {
    validate(&next)?;
    let root = pin_directory(data, true).map_err(failed)?;
    require(!exists(&data.join(JOURNAL))?)?;
    let before = inventory(data)?;
    let mut old = index(before.as_ref().map_or(&[], |inv| inv.files.as_slice()));
    let mut writes = Vec::new();
    let mut backups = Vec::new();
    let mut unchanged = Vec::new();
    for item in std::mem::take(&mut next.files) {
        job.check()?;
        let prior = old.remove(&item.path.as_str().to_lowercase());
        if prior.is_some_and(|f| f.path != item.path) {
            return Err(conflict());
        }
        let live = target(data, &item, false)?;
        if let Some(dest) = live {
            if exists(&dest.path)? {
                if matches(&dest.path, &item, Some(job))? {
                    unchanged.push(item.clone());
                    // Coincidência de bytes não concede propriedade sobre arquivo pessoal.
                    if prior == Some(&item) {
                        next.files.push(item);
                    }
                    continue;
                }
                let prev = prior.ok_or_else(conflict)?;
                if item.path.as_str().starts_with("shaderpacks/")
                    || !matches(&dest.path, prev, Some(job))?
                {
                    return Err(conflict());
                }
                backups.push(prev.clone());
            }
        }
        writes.push(item.clone());
        next.files.push(item);
    }
    for prev in old.into_values().filter(|file| removable(file)) {
        job.check()?;
        if let Some(dest) = target(data, prev, false)? {
            if exists(&dest.path)? && matches(&dest.path, prev, Some(job))? {
                backups.push(prev.clone());
            }
        }
    }
    backups.sort_unstable_by(|a, b| a.path.as_str().cmp(b.path.as_str()));
    let changed = !writes.is_empty()
        || !backups.is_empty()
        || before.as_ref().is_none_or(|b| {
            b.manifest_sha256 != next.manifest_sha256
                || b.version != next.version
                || b.release_seq != next.release_seq
                || b.files != next.files
        });
    Ok(Plan {
        missing: writes.clone(),
        changed,
        data: data.to_owned(),
        _root: root,
        stage: OnceLock::new(),
        unchanged,
        journal: Journal {
            before,
            after: next,
            writes,
            backups,
        },
    })
}

pub(super) use transaction::{purge, recover};
