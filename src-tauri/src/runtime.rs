pub(crate) mod archive;
mod package;
mod probe;
#[cfg(test)]
mod tests;
pub(crate) mod tree;

use std::{
    fs::{self, File},
    io::{ErrorKind, Read},
    path::Path,
};

use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;
use tokio::task::spawn_blocking;
use uuid::Uuid;

use crate::{
    domain::contracts::PublicError,
    infrastructure::{
        net,
        store::{open_profile_file, pin_directory},
    },
    jobs::{error, Job},
};
use tree::plain;

const POINTER: &str = "runtime.json";
const HOME: &str = "java-21";

#[derive(Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
struct Runtime {
    schema_version: u8,
    build: String,
    version: String,
    sha256: String,
    tree_hash: String,
}
crate::strict::json_objects!(Runtime);
crate::strict::serialize_remote!(Runtime);

fn read_pointer(dir: &Path) -> Result<Runtime> {
    let mut data = Vec::new();
    plain(&dir.join(POINTER))?
        .take(4097)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= 4096);
    let runtime: Runtime = serde_json::from_slice(&data)?;
    let id = Uuid::parse_str(&runtime.build)?;
    ensure!(
        runtime.schema_version == 1
            && id.to_string() == runtime.build
            && id.get_version_num() == 4
            && id.get_variant() == uuid::Variant::RFC4122
    );
    for hash in [&runtime.sha256, &runtime.tree_hash] {
        ensure!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()));
    }
    ensure!(probe::valid_version(&runtime.version));
    Ok(runtime)
}

async fn managed(
    data: &Path,
    present: &mut bool,
) -> Result<(String, std::path::PathBuf, tree::Tree)> {
    let _data = pin_directory(data, false)?;
    let runtimes = data.join("runtimes");
    let _runtimes = pin_directory(&runtimes, false)?;
    let dir = runtimes.join(HOME);
    let _dir = pin_directory(&dir, false)?;
    *present =
        !matches!(dir.join(POINTER).symlink_metadata(), Err(e) if e.kind()==ErrorKind::NotFound);
    let record = read_pointer(&dir)?;
    let root = dir.join(&record.build);
    let path = root.clone();
    let tree = spawn_blocking(move || tree::inspect(&path, || true)).await??;
    ensure!(tree::digest(&tree.entries) == record.tree_hash);
    let version = probe::version(&root).await?;
    ensure!(version == record.version);
    let java = root.join("bin/javaw.exe");
    plain(&java)?;
    Ok((version, java, tree))
}

pub(crate) async fn ensure_java(
    data: &Path,
    job: &Job,
) -> Result<(std::path::PathBuf, impl Send), PublicError> {
    job.check()?;
    let (_, java, guard) = match managed(data, &mut false).await {
        Ok(valid) => valid,
        Err(_) => {
            install(data, job).await?;
            managed(data, &mut false).await.map_err(invalid)?
        }
    };
    Ok((java, guard))
}

pub(crate) async fn status(data: &Path) -> (Option<String>, Option<String>, bool) {
    let mut present = false;
    let version = managed(data, &mut present).await.ok().map(|v| v.0);
    (version, probe::system().await, present)
}

fn writer(data: &Path) -> Result<File> {
    let lock = open_profile_file(&data.join("runtime.lock"), true)?;
    lock.try_lock()?;
    Ok(lock)
}

pub(crate) fn purge(data: &Path) -> Result<()> {
    let _data = match pin_directory(data, false) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    let mc = data.join("runtime-mc");
    match mc.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        result => {
            result?;
            tree::remove(&mc)?;
        }
    }
    let dir = data.join("runtimes");
    match dir.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    let _lock = writer(data)?;
    tree::remove(&dir)
}

fn invalid<T>(_: T) -> PublicError {
    error(
        "runtimeInvalid",
        "Não foi possível validar ou instalar o Java 21.",
    )
}

// A troca de runtime.json ativa uma árvore inteira por uma única substituição
// no mesmo volume. Até então, leitores continuam usando a versão anterior.
fn publish(dir: &Path, root: &Path, record: &Runtime, job: &Job) -> Result<(), PublicError> {
    let pointer = dir.join(POINTER);
    let old = match pointer.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        _ => {
            plain(&pointer).map_err(invalid)?;
            read_pointer(dir).ok()
        }
    };
    let mut temp = NamedTempFile::new_in(dir).map_err(invalid)?;
    serde_json::to_writer(&mut temp, record).map_err(invalid)?;
    temp.as_file().sync_all().map_err(invalid)?;
    let target = dir.join(&record.build);
    job.check()?;
    fs::rename(root, &target).map_err(invalid)?;
    // A renomeação no Windows exige soltar os handles da árvore anterior.
    // Revalidar no destino e manter os handles até ativar o ponteiro.
    let result = (|| {
        let inspected = tree::inspect(&target, || job.check().is_ok());
        job.check()?;
        let pinned = inspected.map_err(invalid)?;
        if tree::digest(&pinned.entries) != record.tree_hash {
            return Err(invalid(()));
        }
        job.commit()?;
        temp.persist(pointer).map_err(invalid)?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = tree::remove(&target);
        return Err(error);
    }
    if let Some(previous) = old.filter(|p| p.build != record.build) {
        let _ = tree::remove(&dir.join(previous.build));
    }
    Ok(())
}

pub(crate) async fn install(data: &Path, job: &Job) -> Result<(), PublicError> {
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return Err(PublicError::permanent(
            "unsupportedPlatform",
            "Java gerenciado requer Windows x64.",
        ));
    }
    job.check()?;
    let _data = pin_directory(data, true).map_err(invalid)?;
    let _lock = writer(data).map_err(invalid)?;
    let runtimes = data.join("runtimes");
    let _runtimes = pin_directory(&runtimes, true).map_err(invalid)?;
    let dir = runtimes.join(HOME);
    let _dir = pin_directory(&dir, true).map_err(invalid)?;
    let package = package::parse(&net::metadata(job).await?).map_err(invalid)?;
    let staging = tempfile::Builder::new()
        .prefix(".java-")
        .tempdir_in(&runtimes)
        .map_err(invalid)?;
    let _pin = pin_directory(staging.path(), false).map_err(invalid)?;
    let zip = staging.path().join("jre.tmp");
    net::download(job, &package.link, &zip, package.size, &package.checksum).await?;
    job.verifying();
    let stage = staging.path().to_path_buf();
    let token = job.clone();
    let checksum = package.checksum.clone();
    let result = spawn_blocking(move || -> Result<_> {
        let check = || token.check().is_ok();
        let source = archive::verified(&zip, package.size, &checksum, check)?;
        let extracted = archive::extract(source, &stage, check)?;
        let tree = extracted.validate(check)?;
        Ok((extracted.root, tree))
    })
    .await
    .map_err(invalid)?;
    job.check()?;
    let (root, tree) = result.map_err(invalid)?;
    let version = tokio::select! {
        _=job.cancelled()=>return job.check(),
        result=probe::version(&root)=>result.map_err(invalid)?,
    };
    let record = Runtime {
        schema_version: 1,
        build: Uuid::new_v4().to_string(),
        version,
        sha256: package.checksum,
        tree_hash: tree::digest(&tree.entries),
    };
    let token = job.clone();
    drop(tree.guards);
    spawn_blocking(move || publish(&dir, &root, &record, &token))
        .await
        .map_err(invalid)?
}
