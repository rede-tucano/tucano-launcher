//! O plano só existe depois da autenticação e da validação de todas as origens.
mod disk;
use crate::{
    domain::contracts::{Inventory, InventoryFile, Manifest, PublicError, UInt},
    infrastructure::{self, manifest_sig, net, PROFILE_ID},
    jobs::{error, Job, Registry},
};
pub(crate) use disk::installed::{list as list_installed_mods, InstalledMods};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use tokio::{
    sync::{Semaphore, SemaphorePermit},
    task::{spawn_blocking, JoinSet},
};

type Result<T> = std::result::Result<T, PublicError>;
fn failure() -> PublicError {
    error(
        "packInvalid",
        "Não foi possível verificar ou atualizar o pack. Confira os arquivos locais.",
    )
}
fn validate_files(files: &[InventoryFile]) -> Result<()> {
    manifest_sig::wire::valid_files(files.iter().map(|f| (f.path.as_str(), u64::from(&f.size))))
        .ok_or_else(failure)
}
pub(crate) fn recover(data: &Path) -> Result<()> {
    disk::recover(data)
}
pub(crate) fn purge(data: &Path) -> Result<()> {
    disk::purge(data)
}

pub(crate) fn acquire() -> Result<SemaphorePermit<'static>> {
    static ACCESS: Semaphore = Semaphore::const_new(1);
    ACCESS
        .try_acquire()
        .map_err(|_| error("jobBusy", "O pack já está em uso."))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    cdn_base_url: String,
    manifest_url: String,
    manifest_key_configured: bool,
    inventory: Option<Summary>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    version: String,
    file_count: usize,
    total_bytes: u64,
}
pub(crate) fn status(data: &Path) -> Result<Status> {
    let base = infrastructure::cdn_base_url().map_err(|_| failure())?;
    let inventory = disk::inventory(data)?.map(|i| Summary {
        version: i.version.as_str().to_owned(),
        file_count: i.files.len(),
        total_bytes: bytes(&i.files),
    });
    Ok(Status {
        manifest_url: format!("{base}manifest.json"),
        cdn_base_url: base,
        manifest_key_configured: manifest_sig::configured(),
        inventory,
    })
}
fn bytes(files: &[InventoryFile]) -> u64 {
    files.iter().map(|f| u64::from(&f.size)).sum()
}

#[derive(Serialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
enum State {
    ManifestKeyUnconfigured,
    ManifestUnavailable,
    ManifestSignatureInvalid,
    UpToDate,
    UpdateAvailable,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Check {
    state: State,
    file_count: usize,
    total_bytes: u64,
}
impl Check {
    fn empty(state: State) -> Self {
        Self {
            state,
            file_count: 0,
            total_bytes: 0,
        }
    }
}
struct Prepared {
    plan: disk::Plan,
    urls: HashMap<String, String>,
}

// SemVer para releases ou sequência decimal com prefixo fixo (ex. test-1).
fn advances(old: &str, new: &str) -> bool {
    fn sem(s: &str) -> Option<semver::Version> {
        s.strip_prefix('v').unwrap_or(s).parse().ok()
    }
    fn numbered(s: &str) -> Option<(&str, u64)> {
        let prefix = s.trim_end_matches(|c: char| c.is_ascii_digit());
        Some((prefix, s[prefix.len()..].parse().ok()?))
    }
    match (sem(old), sem(new)) {
        (Some(a), Some(b)) => b.cmp_precedence(&a).is_gt(),
        (None, None) => {
            matches!((numbered(old),numbered(new)),(Some((a,i)),Some((b,j))) if a==b && j>i)
        }
        _ => false,
    }
}

fn validate_transition(
    prior: Option<&Inventory>,
    version: &str,
    release_seq: u64,
    digest: &str,
) -> Result<()> {
    let Some(prior) = prior else {
        return Ok(());
    };
    let confirmed = u64::from(&prior.release_seq);
    if release_seq < confirmed {
        return Err(failure());
    }
    let current = prior.version.as_str();
    if release_seq == confirmed {
        if current != version || prior.manifest_sha256.as_str() != digest {
            return Err(failure());
        }
    } else if current == version || !advances(current, version) {
        return Err(failure());
    }
    Ok(())
}

fn prepare(data: &Path, manifest: Manifest, digest: String, job: &Job) -> Result<Prepared> {
    if manifest.channel.as_str() != "stable" || manifest.profile_id.as_str() != PROFILE_ID {
        return Err(failure());
    }
    let mut urls = HashMap::new();
    let mut files = Vec::new();
    for f in manifest.files {
        net::validate_pack_url(f.url.as_str())?;
        urls.insert(f.path.as_str().to_owned(), f.url.as_str().to_owned());
        files.push(InventoryFile {
            path: f.path,
            size: f.size,
            sha256: f.sha256,
        });
    }
    validate_files(&files)?;
    job.check()?;
    recover(data)?;
    let prior = disk::inventory(data)?;
    let version = manifest.version;
    let release_seq = manifest.release_seq;
    validate_transition(
        prior.as_ref(),
        version.as_str(),
        u64::from(&release_seq),
        &digest,
    )?;
    let revision = prior.as_ref().map_or(1, |i| u64::from(&i.revision) + 1);
    let next = Inventory {
        schema_version: manifest.schema_version,
        profile_id: manifest.profile_id,
        channel: manifest.channel,
        release_seq,
        version,
        manifest_sha256: serde_json::from_value(digest.into()).map_err(|_| failure())?,
        revision: UInt::new(revision).ok_or_else(failure)?,
        files,
    };
    Ok(Prepared {
        plan: disk::plan(data, next, job)?,
        urls,
    })
}

async fn remote(data: PathBuf, job: &Job) -> Result<Prepared> {
    remote_with_key(data, job, manifest_sig::configured()).await
}

async fn remote_with_key(data: PathBuf, job: &Job, configured: bool) -> Result<Prepared> {
    if !configured {
        return Err(PublicError::permanent(
            "manifestKeyUnconfigured",
            "Chave do pack pendente.",
        ));
    }
    let raw = net::manifest(job, false).await?;
    let signature = net::manifest(job, true).await?;
    let job = job.clone();
    spawn_blocking(move || {
        job.check()?;
        let m = manifest_sig::verify(&raw, Some(&signature))?;
        prepare(&data, m, format!("{:x}", Sha256::digest(&raw)), &job)
    })
    .await
    .map_err(|_| failure())?
}

pub(crate) async fn check(data: PathBuf) -> Result<Check> {
    check_with_key(data, manifest_sig::configured()).await
}

async fn check_with_key(data: PathBuf, configured: bool) -> Result<Check> {
    if !configured {
        return Ok(Check::empty(State::ManifestKeyUnconfigured));
    }
    let _access = acquire()?;
    let job = Registry::default().reserve(|_| {})?;
    match remote(data, &job).await {
        Ok(p) if p.plan.changed => Ok(Check {
            state: State::UpdateAvailable,
            file_count: p.plan.missing.len(),
            total_bytes: bytes(&p.plan.missing),
        }),
        Ok(_) => Ok(Check::empty(State::UpToDate)),
        Err(e) => match e.code.as_str() {
            "manifestUnavailable" => Ok(Check::empty(State::ManifestUnavailable)),
            "manifestSignatureInvalid" => Ok(Check::empty(State::ManifestSignatureInvalid)),
            _ => Err(e),
        },
    }
}

async fn download(p: &Prepared, dir: &Path, job: &Job) -> Result<()> {
    static SLOTS: Semaphore = Semaphore::const_new(4);
    job.pack_start(UInt::new(bytes(&p.plan.missing)).ok_or_else(failure)?);
    let mut tasks = JoinSet::new();
    let result = async {
        for (index, file) in p.plan.missing.iter().enumerate() {
            if tasks.len() == 4 {
                tasks
                    .join_next()
                    .await
                    .ok_or_else(failure)?
                    .map_err(|_| failure())??;
            }
            job.check()?;
            let url = p.urls.get(file.path.as_str()).ok_or_else(failure)?.clone();
            let target = dir.join(index.to_string());
            let job = job.clone();
            let file = file.clone();
            tasks.spawn(async move {
                let _slot = SLOTS.acquire().await.map_err(|_| failure())?;
                net::pack_file(
                    &job,
                    &url,
                    &target,
                    u64::from(&file.size),
                    file.sha256.as_str(),
                )
                .await
            });
        }
        while let Some(result) = tasks.join_next().await {
            result.map_err(|_| failure())??;
        }
        Ok(())
    }
    .await;
    tasks.shutdown().await;
    result
}

pub(crate) async fn install(data: PathBuf, job: &Job) -> Result<()> {
    let prepared = remote(data, job).await?;
    if !prepared.plan.changed {
        return job.check();
    }
    let (prepared, dir) = spawn_blocking(move || {
        let dir = prepared.plan.stage()?;
        Ok::<_, PublicError>((prepared, dir))
    })
    .await
    .map_err(|_| failure())??;
    download(&prepared, &dir, job).await?;
    job.verifying();
    let job = job.clone();
    spawn_blocking(move || prepared.plan.commit(&job))
        .await
        .map_err(|_| failure())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn immutable_versions() {
        assert!(advances("test-9", "test-10"));
        assert!(advances("1.2.9", "1.10.0"));
        for older in ["1.2.9", "1.2.10-rc1", "1.2.10+build", "unknown"] {
            assert!(!advances("1.2.10", older));
        }
    }
    fn inventory(version: &str, release_seq: u64, digest: &str) -> Inventory {
        serde_json::from_value(serde_json::json!({
            "schemaVersion": 1,
            "profileId": PROFILE_ID,
            "channel": "stable",
            "releaseSeq": release_seq,
            "version": version,
            "revision": 1,
            "manifestSha256": digest,
            "files": []
        }))
        .unwrap()
    }

    #[test]
    fn release_seq_and_version_transitions() {
        let prior = inventory("test-2", 2, &"b".repeat(64));
        let next = "c".repeat(64);
        assert!(validate_transition(None, "test-1", 1, &next).is_ok());
        assert!(validate_transition(Some(&prior), "test-2", 2, &"b".repeat(64)).is_ok());
        assert!(validate_transition(Some(&prior), "test-3", 3, &next).is_ok());
        // Regressão de releaseSeq, mesmo com conteúdo já confirmado.
        assert!(validate_transition(Some(&prior), "test-1", 1, &next).is_err());
        assert!(validate_transition(Some(&prior), "test-2", 2, &next).is_err());
        // Mesma releaseSeq só aceita exatamente o mesmo conteúdo/versão.
        assert!(validate_transition(Some(&prior), "test-3", 2, &next).is_err());
        assert!(validate_transition(Some(&prior), "test-2", 2, &next).is_err());
        // Nova releaseSeq exige avanço real de versão e nunca reusa a versão atual.
        assert!(validate_transition(Some(&prior), "test-2", 3, &next).is_err());
        assert!(validate_transition(Some(&prior), "test-1", 3, &next).is_err());
        assert!(validate_transition(Some(&prior), "test-3.0", 3, &next).is_err());
    }

    #[tokio::test]
    async fn null_key_does_not_touch_disk_or_reserve_job() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("absent");
        assert_eq!(
            check_with_key(data.clone(), false).await.unwrap().state,
            State::ManifestKeyUnconfigured
        );
        let registry = Registry::default();
        let java = registry.reserve(|_| {}).unwrap();
        assert_eq!(registry.reserve(|_| {}).err().unwrap().code, "jobBusy");
        java.finish(Ok(()));
        let pack = registry.reserve(|_| {}).unwrap();
        assert_eq!(
            remote_with_key(data.clone(), &pack, false)
                .await
                .err()
                .unwrap()
                .code,
            "manifestKeyUnconfigured"
        );
        assert!(!data.exists());
    }
}
