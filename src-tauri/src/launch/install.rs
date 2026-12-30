//! Instalação por conteúdo. Nenhum argumento ou caminho remoto vai para o processo.
mod metadata;
#[cfg(test)]
mod tests;

use crate::{
    domain::contracts::{PublicError, UInt},
    infrastructure::{config, net::GameClient, store::pin_directory},
    jobs::{error, Job},
    runtime::{archive::extract_natives, tree::plain},
};
use metadata::{digest, Artifact};
use sha1::{Digest, Sha1};
use std::{
    ffi::OsString,
    fs::File,
    io::{ErrorKind, Read, Seek},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::task::{spawn_blocking, JoinSet};

type Result<T> = std::result::Result<T, PublicError>;

pub(crate) struct Installation {
    pub classpath: OsString,
    pub natives: PathBuf,
    pub assets: PathBuf,
    pub asset_index: String,
    pub main_class: String,
    pub version: String,
    // Manter os arquivos de código abertos sem compartilhamento de escrita no Windows.
    _handles: Vec<File>,
    _native_dir: tempfile::TempDir,
}

fn invalid() -> PublicError {
    error(
        "integrityFailed",
        "Os arquivos do Minecraft ou do Fabric não passaram na verificação.",
    )
}

fn storage(_: impl std::fmt::Debug) -> PublicError {
    error(
        "storageFailed",
        "Não foi possível preparar a pasta do Minecraft.",
    )
}

fn verified(path: &Path, artifact: &Artifact, job: &Job) -> Result<Option<File>> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(storage(e)),
        Ok(_) => {}
    }
    let mut input = plain(path).map_err(storage)?;
    if input.metadata().map_err(storage)?.len() != artifact.size {
        return Ok(None);
    }
    let mut hash = Sha1::new();
    let mut block = [0; 65536];
    loop {
        job.check()?;
        let count = input.read(&mut block).map_err(storage)?;
        if count == 0 {
            break;
        }
        hash.update(&block[..count]);
    }
    if format!("{:x}", hash.finalize()) != artifact.sha1 {
        return Ok(None);
    }
    input.rewind().map_err(storage)?;
    Ok(Some(input))
}

async fn checked_handle(path: &Path, file: &Artifact, job: &Job) -> Result<Option<File>> {
    let path = path.to_owned();
    let job = job.clone();
    let file = file.clone();
    spawn_blocking(move || verified(&path, &file, &job))
        .await
        .map_err(storage)?
}

async fn ensure(client: &GameClient, job: &Job, file: &Artifact, path: &Path) -> Result<File> {
    job.check()?;
    let directory = path.parent().ok_or_else(invalid)?;
    let _guard = pin_directory(directory, true).map_err(storage)?;
    if let Some(handle) = checked_handle(path, file, job).await? {
        job.pack_progress(file.size, 1);
        return Ok(handle);
    }
    let (output, temp) = tempfile::NamedTempFile::new_in(directory)
        .map_err(storage)?
        .into_parts();
    let mut output = tokio::fs::File::from_std(output);
    client
        .fetch(
            job,
            &file.url,
            &mut output,
            file.size,
            Some((file.size, &file.sha1)),
            true,
        )
        .await?;
    output.sync_all().await.map_err(storage)?;
    drop(output);
    job.check()?;
    temp.persist(path).map_err(storage)?;
    // Revalidar pelo handle que seguirá aberto, inclusive se houver troca após persist.
    let handle = checked_handle(path, file, job).await?.ok_or_else(invalid)?;
    job.pack_progress(0, 1);
    Ok(handle)
}

async fn objects(
    client: Arc<GameClient>,
    job: &Job,
    root: &Path,
    entries: std::collections::BTreeMap<String, u64>,
) -> Result<()> {
    let mut workers = JoinSet::new();
    for (sha1, size) in entries {
        job.check()?;
        if workers.len() >= 8 {
            workers
                .join_next()
                .await
                .ok_or_else(invalid)?
                .map_err(storage)??;
        }
        let path = root.join(&sha1[..2]).join(&sha1);
        let url = format!(
            "https://resources.download.minecraft.net/{}/{sha1}",
            &sha1[..2]
        );
        let client = client.clone();
        let job = job.clone();
        workers.spawn(async move {
            ensure(&client, &job, &Artifact { url, size, sha1 }, &path)
                .await
                .map(drop)
        });
    }
    while let Some(task) = workers.join_next().await {
        task.map_err(storage)??;
    }
    Ok(())
}

pub(crate) async fn install(data: &Path, job: &Job) -> Result<Installation> {
    let cfg = config().map_err(|_| invalid())?;
    let client = Arc::new(GameClient::default());
    let runtime = data.join("runtime-mc");
    let metadata_dir = runtime.join("metadata");
    let mut handles = Vec::new();
    for dir in [data, &runtime, &metadata_dir] {
        handles.push(pin_directory(dir, true).map_err(storage)?);
    }
    let plan = metadata::resolve(
        &client,
        job,
        &metadata_dir,
        cfg.minecraft.as_str(),
        cfg.loader.version.as_str(),
    )
    .await?;
    let mut total = 0u64;
    for jar in plan.classpath.iter().chain(&plan.natives) {
        if !digest(&jar.sha1) || !(1..=128 << 20).contains(&jar.size) {
            return Err(invalid());
        }
        total = total.checked_add(jar.size).ok_or_else(invalid)?;
    }
    for &size in plan.objects.values() {
        if size > 64 << 20 {
            return Err(invalid());
        }
        total = total.checked_add(size).ok_or_else(invalid)?;
    }
    if total > 4 << 30 {
        return Err(invalid());
    }
    let assets = runtime.join("assets");
    let indexes = assets.join("indexes");
    let objects_dir = assets.join("objects");
    let jars = runtime.join("libraries");
    for dir in [&assets, &indexes, &objects_dir, &jars] {
        handles.push(pin_directory(dir, true).map_err(storage)?);
    }
    let index = indexes.join(format!("{}.json", plan.index));
    let mut stage = tempfile::NamedTempFile::new_in(&indexes).map_err(storage)?;
    std::io::Write::write_all(&mut stage, &plan.index_bytes).map_err(storage)?;
    stage.as_file().sync_all().map_err(storage)?;
    job.pack_start(UInt::new(total).ok_or_else(invalid)?);
    let mut paths = Vec::new();
    for jar in plan.classpath {
        let path = jars.join(format!("{}.jar", jar.sha1));
        handles.push(ensure(&client, job, &jar, &path).await?);
        paths.push(path);
    }
    let classpath = std::env::join_paths(paths).map_err(storage)?;
    let native_dir = tempfile::Builder::new()
        .prefix("natives-")
        .tempdir_in(&runtime)
        .map_err(storage)?;
    let natives = native_dir.path().to_owned();
    handles.push(pin_directory(&natives, false).map_err(storage)?);
    for jar in plan.natives {
        let path = jars.join(format!("{}.jar", jar.sha1));
        let file = ensure(&client, job, &jar, &path).await?;
        let dir = natives.clone();
        let check = job.clone();
        let result = spawn_blocking(move || extract_natives(file, &dir, || check.check().is_ok()))
            .await
            .map_err(storage)?;
        job.check()?;
        result.map_err(|_| invalid())?;
    }
    objects(client, job, &objects_dir, plan.objects).await?;
    job.check()?;
    stage.into_temp_path().persist(&index).map_err(storage)?;
    handles.push(plain(&index).map_err(storage)?);
    job.verifying();
    Ok(Installation {
        classpath,
        natives,
        assets,
        asset_index: plan.index,
        version: plan.version,
        main_class: plan.main_class,
        _handles: handles,
        _native_dir: native_dir,
    })
}
