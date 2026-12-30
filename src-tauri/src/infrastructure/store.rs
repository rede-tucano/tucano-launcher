use super::{vault::Vault, PROFILE_ID};
use crate::domain::{
    accounts::Registry,
    contracts::{PublicError, SchemaV1, Settings, UInt},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, Manager};
use tempfile::NamedTempFile;

const MIN_GIB: u64 = 4;
const MAX_SETTINGS_BYTES: u64 = 256 * 1024;
const MAX_REGISTRY: u64 = 2 * 1024 * 1024;
const MAX_VAULT: u64 = 4 * 1024 * 1024;
const JOURNAL: &str = "accounts.commit";
const PENDING: &str = "tokens.pending";
const VAULT: &str = "tokens.bin";
static WRITER: Mutex<()> = Mutex::new(());

#[derive(Clone)]
pub(crate) struct Paths {
    pub local: PathBuf,
    pub data: PathBuf,
}
impl Paths {
    pub fn app(app: &AppHandle) -> Result<Self, PublicError> {
        Ok(Self {
            local: app.path().app_local_data_dir().map_err(unavailable)?,
            data: app.path().app_data_dir().map_err(unavailable)?,
        })
    }
    pub async fn run<R: Send + 'static>(
        &self,
        action: impl FnOnce(&mut Store) -> Result<R, PublicError> + Send + 'static,
    ) -> Result<R, PublicError> {
        let paths = self.clone();
        tauri::async_runtime::spawn_blocking(move || paths.with(action))
            .await
            .map_err(unavailable)?
    }
    fn locked<R>(
        &self,
        action: impl FnOnce(PathBuf) -> Result<R, PublicError>,
    ) -> Result<R, PublicError> {
        let _guard = WRITER.lock().map_err(unavailable)?;
        let (dir, _profile) = pin_profile(&self.local).map_err(unavailable)?;
        let _data = pin_directory(&self.data, true).map_err(unavailable)?;
        // Trava estável entre processos, independente da troca atômica de settings.json.
        let path = dir.join("settings.lock");
        match check_path(&path, false) {
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            result => result.map_err(unavailable)?,
        }
        let lock = open_profile_file(&path, true).map_err(unavailable)?;
        lock.try_lock()
            .map_err(|_| error("preferencesBusy", "Preferências em uso. Tente novamente."))?;
        action(dir)
    }

    // A exclusão também precisa funcionar com preferências ou diário ilegíveis.
    pub(crate) fn delete_all_local_data(&self) -> Result<(), PublicError> {
        self.locked(|dir| {
            let files = [
                dir.join(JOURNAL),
                self.data.join(PENDING),
                self.data.join(VAULT),
                self.data.join("accounts.json"),
                dir.join("settings.json"),
                dir.join("launch.json"),
            ];
            for file in &files {
                check_optional_file(file)?;
            }
            // Nunca deixar o diário recriar dados após uma exclusão parcial.
            remove_if_present(&files[0])?;
            let mut result = super::vault::delete_master_key();
            result = result.and(crate::sync::purge(&self.data));
            result = result.and(crate::runtime::purge(&self.data).map_err(unavailable));
            for file in &files[1..] {
                result = result.and(remove_if_present(file));
            }
            result = result.and(remove_temporaries(
                &dir,
                &[JOURNAL, "settings.json", "launch.json"],
            ));
            result = result.and(remove_temporaries(
                &self.data,
                &[PENDING, VAULT, "accounts.json"],
            ));
            result.map_err(|_| error("unavailable", "Exclusão incompleta. Tente novamente."))
        })
    }

    pub fn with<R>(
        &self,
        action: impl FnOnce(&mut Store) -> Result<R, PublicError>,
    ) -> Result<R, PublicError> {
        self.locked(|dir| {
            let mut store = Store {
                settings: load(&dir).map_err(unavailable)?,
                dir,
                data: self.data.clone(),
            };
            if let Some(bytes) = read(
                &store.dir.join(JOURNAL),
                MAX_REGISTRY + MAX_SETTINGS_BYTES + 256,
            )? {
                let journal: Journal = serde_json::from_slice(&bytes).map_err(unavailable)?;
                store.apply(journal)?;
            }
            action(&mut store)
        })
    }
}
#[cfg(test)]
impl From<&Path> for Paths {
    fn from(root: &Path) -> Self {
        Self {
            local: root.into(),
            data: root.join("roaming"),
        }
    }
}

pub(crate) struct Store {
    pub settings: Settings,
    pub(crate) dir: PathBuf,
    data: PathBuf,
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
struct Journal {
    schema_version: SchemaV1,
    settings: Settings,
    registry: Registry,
    vault_tag: Vec<u8>,
}
crate::strict::json_objects!(Journal);
crate::strict::serialize_remote!(Journal);

pub(crate) fn read(path: &Path, max: u64) -> Result<Option<Vec<u8>>, PublicError> {
    match check_path(path, false) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        other => other.map_err(unavailable)?,
    }
    let mut bytes = Vec::new();
    open_profile_file(path, false)
        .map_err(unavailable)?
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(unavailable)?;
    if bytes.len() as u64 > max {
        return Err(unavailable(()));
    }
    Ok(Some(bytes))
}
fn check_optional_file(path: &Path) -> Result<(), PublicError> {
    match check_path(path, false) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        result => result.map_err(unavailable),
    }
}
fn remove_if_present(path: &Path) -> Result<(), PublicError> {
    check_optional_file(path)?;
    match fs::remove_file(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        result => result.map_err(unavailable),
    }
}
const RANDOM_LEN: usize = 16;

pub(crate) fn temporary(dir: &Path, name: &str) -> io::Result<NamedTempFile> {
    tempfile::Builder::new()
        .prefix(&format!(".tucano-{name}-"))
        .rand_bytes(RANDOM_LEN)
        .suffix(".tmp")
        .tempfile_in(dir)
}

pub(crate) fn is_temporary(path: &Path, name: &str) -> bool {
    path.file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix(".tucano-"))
        .and_then(|s| s.strip_prefix(name))
        .and_then(|s| s.strip_prefix('-'))
        .and_then(|s| s.strip_suffix(".tmp"))
        .is_some_and(|s| s.len() == RANDOM_LEN && s.bytes().all(|b| b.is_ascii_alphanumeric()))
}

pub(crate) fn remove_temporaries(dir: &Path, names: &[&str]) -> Result<(), PublicError> {
    for item in dir.read_dir().map_err(unavailable)? {
        let path = item.map_err(unavailable)?.path();
        if names.iter().any(|name| is_temporary(&path, name)) {
            remove_if_present(&path)?;
        }
    }
    Ok(())
}

pub(crate) fn atomic(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), PublicError> {
    let dest = dir.join(name);
    check_optional_file(&dest)?;
    let mut tmp = temporary(dir, name).map_err(unavailable)?;
    tmp.write_all(bytes).map_err(unavailable)?;
    tmp.as_file().sync_all().map_err(unavailable)?;
    tmp.persist(dest).map_err(unavailable)?;
    Ok(())
}
impl Store {
    fn data_dir(&self) -> Result<&Path, PublicError> {
        check_path(&self.data, true).map_err(unavailable)?;
        Ok(&self.data)
    }
    pub fn registry(&self) -> Result<Registry, PublicError> {
        if let Some(bytes) = read(&self.data_dir()?.join("accounts.json"), MAX_REGISTRY)? {
            let registry: Registry = serde_json::from_slice(&bytes).map_err(unavailable)?;
            if !registry.valid() {
                return Err(unavailable(()));
            }
            return Ok(registry);
        }
        let mut registry = Registry {
            schema_version: self.settings.schema_version.clone(),
            accounts: Vec::new(),
        };
        for nick in &self.settings.offline_history {
            if !registry
                .accounts
                .iter()
                .any(|a| a.nick.as_str().eq_ignore_ascii_case(nick.as_str()))
            {
                registry.offline(None, nick.clone(), UInt::ZERO)?;
            }
        }
        Ok(registry)
    }
    pub fn vault(&self) -> Result<Vault, PublicError> {
        Vault::load(read(&self.data_dir()?.join(VAULT), MAX_VAULT)?.as_deref())
    }
    pub fn check(&self, revision: &UInt) -> Result<(), PublicError> {
        if revision != &self.settings.revision {
            return Err(error(
                "revisionConflict",
                "As preferências mudaram. Atualize e tente novamente.",
            ));
        }
        Ok(())
    }
    fn next(&self) -> Result<UInt, PublicError> {
        serde_json::from_value((u64::from(&self.settings.revision) + 1).into()).map_err(unavailable)
    }
    pub fn save_preferences(&mut self) -> Result<(), PublicError> {
        self.settings.revision = self.next()?;
        persist(&self.dir, &self.settings).map_err(unavailable)
    }
    // O marcador só aparece após o staging do cofre autenticado. Sem nomes de arquivo fornecidos pelo JSON.
    pub fn commit(&mut self, registry: Registry, vault: Option<Vault>) -> Result<(), PublicError> {
        let mut settings = self.settings.clone();
        settings.revision = self.next()?;
        let staged = vault.as_ref().map(Vault::encode).transpose()?;
        let journal = Journal {
            schema_version: settings.schema_version.clone(),
            settings,
            registry,
            vault_tag: match &staged {
                Some(bytes) => Vault::write_tag(bytes)
                    .ok_or_else(|| unavailable(()))?
                    .to_vec(),
                None => Vec::new(),
            },
        };
        validate(&journal)?;
        if let Some(bytes) = staged {
            atomic(self.data_dir()?, PENDING, &bytes)?;
        }
        atomic(
            &self.dir,
            JOURNAL,
            &serde_json::to_vec(&journal).map_err(unavailable)?,
        )?;
        self.apply(journal)
    }
    fn apply(&mut self, journal: Journal) -> Result<(), PublicError> {
        validate(&journal)?;
        if self.settings.revision != journal.settings.revision
            && self.next()? != journal.settings.revision
        {
            return Err(unavailable(()));
        }
        let data = self.data_dir()?;
        if !journal.vault_tag.is_empty() {
            let current = read(&data.join(VAULT), MAX_VAULT)?;
            // A tag identifica a gravação, mas não autentica o conteúdo sozinha.
            Vault::load(current.as_deref())?;
            if current.as_deref().and_then(Vault::write_tag) != Some(&journal.vault_tag) {
                if self.settings.revision == journal.settings.revision {
                    return Err(unavailable(()));
                }
                let pending = read(&data.join(PENDING), MAX_VAULT)?;
                let checked = pending
                    .as_deref()
                    .filter(|b| Vault::write_tag(b) == Some(&journal.vault_tag))
                    .ok_or_else(|| {
                        PublicError::permanent("vaultUnavailable", "Cofre pendente inválido.")
                    })
                    .and_then(|b| {
                        Vault::load(Some(b))?;
                        Ok(b)
                    });
                match checked {
                    Ok(bytes) => atomic(data, VAULT, bytes)?,
                    Err(error) if error.retryable => return Err(error),
                    Err(error) => {
                        // Apenas o staging incorreto pode ser descartado antes da promoção.
                        remove_if_present(&data.join(PENDING))?;
                        remove_if_present(&self.dir.join(JOURNAL))?;
                        return Err(error);
                    }
                }
            }
        }
        atomic(
            data,
            "accounts.json",
            &serde_json::to_vec(&journal.registry).map_err(unavailable)?,
        )?;
        persist(&self.dir, &journal.settings).map_err(unavailable)?;
        if !journal.vault_tag.is_empty() {
            remove_if_present(&data.join(PENDING))?;
        }
        remove_if_present(&self.dir.join(JOURNAL))?;
        self.settings = journal.settings;
        Ok(())
    }
}
fn validate(j: &Journal) -> Result<(), PublicError> {
    if j.settings.profile_id.as_str() != PROFILE_ID
        || !matches!(j.vault_tag.len(), 0 | 16)
        || !j.registry.valid()
        || serde_json::to_vec(&j.settings).map_err(unavailable)?.len() as u64 > MAX_SETTINGS_BYTES
        || serde_json::to_vec(&j.registry).map_err(unavailable)?.len() as u64 > MAX_REGISTRY
    {
        return Err(unavailable(()));
    }
    Ok(())
}

fn check_path(path: &Path, directory: bool) -> io::Result<()> {
    validate_metadata(fs::symlink_metadata(path)?, directory)
}

pub(crate) fn open_profile_file(path: &Path, lock: bool) -> io::Result<File> {
    let mut options = File::options();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
        if lock {
            options.share_mode(0x3);
        }
    }
    let file = options.read(true).write(lock).create(lock).open(path)?;
    validate_metadata(file.metadata()?, false)?;
    Ok(file)
}

fn validate_metadata(meta: fs::Metadata, directory: bool) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(ErrorKind::PermissionDenied.into());
        }
    }
    if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(())
}

pub(crate) fn pin_directory(path: &Path, create: bool) -> io::Result<File> {
    if create {
        match fs::create_dir(path) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            other => other?,
        }
    }
    check_path(path, true)?;
    let mut options = File::options();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // BACKUP_SEMANTICS | OPEN_REPARSE_POINT, sem FILE_SHARE_DELETE até o fim da operação.
        options.custom_flags(0x02200000).share_mode(0x3);
    }
    let handle = options.read(true).open(path)?;
    validate_metadata(handle.metadata()?, true)?;
    Ok(handle)
}

fn pin_profile(root: &Path) -> io::Result<(PathBuf, [File; 3])> {
    let local = pin_directory(root, true)?;
    let mut dir = root.join("profiles");
    let profiles = pin_directory(&dir, true)?;
    dir.push(PROFILE_ID);
    let profile = pin_directory(&dir, true)?;
    Ok((dir, [local, profiles, profile]))
}

#[cfg(test)]
pub(crate) fn directory(root: &Path) -> io::Result<PathBuf> {
    Ok(pin_profile(root)?.0)
}

pub(crate) fn load(dir: &Path) -> io::Result<Settings> {
    let path = dir.join("settings.json");
    match check_path(&path, false) {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(serde_json::from_value(serde_json::json!({
                "schemaVersion": 1,
                "profileId": PROFILE_ID,
                "revision": 0,
                "ramGiB": MIN_GIB,
                "offlineHistory": [],
                "headsEnabled": false,
                "quickPlay": true
            }))?);
        }
        result => result?,
    }
    let mut bytes = Vec::new();
    open_profile_file(&path, false)?
        .take(MAX_SETTINGS_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SETTINGS_BYTES {
        return Err(ErrorKind::InvalidData.into());
    }
    let settings: Settings = serde_json::from_slice(&bytes)?;
    if settings.profile_id.as_str() != PROFILE_ID {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(settings)
}

fn persist(dir: &Path, settings: &Settings) -> io::Result<()> {
    let mut temp = temporary(dir, "settings.json")?;
    serde_json::to_writer(&mut temp, settings)?;
    if temp.as_file().metadata()?.len() > MAX_SETTINGS_BYTES {
        return Err(ErrorKind::InvalidData.into());
    }
    temp.as_file().sync_all()?;
    temp.persist(dir.join("settings.json"))
        .map_err(|error| error.error)?;
    Ok(())
}

pub(crate) fn error(code: &str, message: &str) -> PublicError {
    PublicError {
        code: code.into(),
        message: message.into(),
        retryable: true,
        job_id: None,
    }
}

pub(crate) fn unavailable<T>(_: T) -> PublicError {
    error(
        "unavailable",
        "Não foi possível consultar a memória ou acessar as preferências.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn locked_store_blocks_concurrent_directory_replacement() -> Result<(), PublicError> {
        let root = tempfile::tempdir().map_err(unavailable)?;
        let paths = Paths {
            local: root.path().join("local"),
            data: root.path().join("data"),
        };
        let target = root.path().join("moved");
        paths.with(|store| {
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    for path in [
                        &paths.local,
                        &paths.local.join("profiles"),
                        &store.dir,
                        &paths.data,
                    ] {
                        assert!(fs::rename(path, &target).is_err());
                    }
                });
            });
            Ok(())
        })?;
        fs::rename(&paths.data, target).map_err(unavailable)
    }

    #[test]
    fn delete_removes_only_known_staging_files() -> Result<(), PublicError> {
        let root = tempfile::tempdir().map_err(unavailable)?;
        let paths = Paths::from(root.path());
        let profile = directory(&paths.local).map_err(unavailable)?;
        let stage = |dir: &Path, name| {
            let (_, path) = temporary(dir, name)
                .map_err(unavailable)?
                .keep()
                .map_err(unavailable)?;
            Ok::<_, PublicError>(path)
        };
        paths.with(|_| Ok(()))?;
        let orphans = [
            stage(&profile, JOURNAL)?,
            stage(&profile, "settings.json")?,
            stage(&paths.data, PENDING)?,
            stage(&paths.data, VAULT)?,
            stage(&paths.data, "accounts.json")?,
        ];
        let unrelated = stage(&paths.data, "unrelated")?;
        let partial = profile.join(".tucano-settings.json-old.tmp");
        fs::write(&partial, b"keep").map_err(unavailable)?;
        let profile_id = crate::infrastructure::PROFILE_ID;
        let instances = paths.data.join("instances");
        let config = instances.join(profile_id).join("config");
        fs::create_dir_all(&config).map_err(unavailable)?;
        fs::write(config.join("test.json"), b"a").map_err(unavailable)?;
        let inventory = paths.data.join("inventory.json");
        fs::write(&inventory,serde_json::json!({"schemaVersion":1,"profileId":profile_id,"channel":"stable","releaseSeq":1,"version":"1","revision":1,"manifestSha256":"a".repeat(64),"files":[{"path":"config/test.json","size":1,"sha256":"ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb"}]}).to_string()).map_err(unavailable)?;
        paths.delete_all_local_data()?;
        assert!(!instances.exists() && !inventory.exists());
        assert!(orphans.iter().all(|path| !path.exists()));
        assert!(unrelated.is_file());
        assert_eq!(fs::read(partial).map_err(unavailable)?, b"keep");
        Ok(())
    }

    #[test]
    fn delete_all_preflights_paths_and_reports_partial_keyring_failure() -> Result<(), PublicError>
    {
        let root = tempfile::tempdir().map_err(unavailable)?;
        let paths = Paths::from(root.path());
        let profile = directory(&paths.local).map_err(unavailable)?;
        let journal = profile.join(JOURNAL);
        let unknown = profile.join("other.txt");
        let invalid = paths.data.join(VAULT);
        fs::create_dir_all(&invalid).map_err(unavailable)?;
        fs::write(&journal, b"broken").map_err(unavailable)?;
        fs::write(&unknown, b"keep").map_err(unavailable)?;
        super::super::vault::FAIL_NEXT_DELETE.set(true);
        assert!(paths.delete_all_local_data().is_err());
        assert!(journal.is_file());
        fs::remove_dir(&invalid).map_err(unavailable)?;
        fs::write(&invalid, b"broken").map_err(unavailable)?;
        assert!(paths.delete_all_local_data().unwrap_err().retryable);
        assert!(!journal.exists());
        assert!(!invalid.exists());
        paths.delete_all_local_data()?;
        assert_eq!(fs::read(unknown).map_err(unavailable)?, b"keep");
        Ok(())
    }

    #[test]
    fn recovery_reauthenticates_matching_tag_and_preserves_journal_on_io_failure(
    ) -> Result<(), PublicError> {
        for stage in [
            "matching_tag_tampered",
            "pending_io",
            "cleanup_io",
            "key_io",
        ] {
            let root = tempfile::tempdir().map_err(unavailable)?;
            let paths = Paths::from(root.path());
            let after = Vault::load(None)?.encode()?;
            let dir = paths.with(|store| {
                let data = store.data_dir()?;
                let mut current = after.clone();
                match stage {
                    "matching_tag_tampered" => current[15] ^= 1,
                    "pending_io" => current = Vault::load(None)?.encode()?,
                    _ => (),
                }
                if stage == "key_io" {
                    atomic(data, PENDING, &after)?;
                } else {
                    atomic(data, VAULT, &current)?;
                }
                if matches!(stage, "pending_io" | "cleanup_io") {
                    fs::create_dir(data.join(PENDING)).map_err(unavailable)?;
                }
                let mut settings = store.settings.clone();
                settings.revision = store.next()?;
                settings.heads_enabled = true;
                let journal = Journal {
                    schema_version: settings.schema_version.clone(),
                    settings,
                    registry: store.registry()?,
                    vault_tag: Vault::write_tag(&after)
                        .ok_or_else(|| unavailable(()))?
                        .to_vec(),
                };
                atomic(
                    &store.dir,
                    JOURNAL,
                    &serde_json::to_vec(&journal).map_err(unavailable)?,
                )?;
                Ok(store.dir.clone())
            })?;
            if stage == "key_io" {
                crate::infrastructure::vault::FAIL_NEXT_READ.set(true);
            }
            let error = paths.with(|_| Ok(())).unwrap_err();
            assert_eq!(error.retryable, stage != "matching_tag_tampered");
            assert!(dir.join(JOURNAL).is_file());
            if stage != "cleanup_io" {
                assert!(!dir.join("settings.json").exists());
                assert!(!paths.data.join("accounts.json").exists());
            }
            if stage == "matching_tag_tampered" {
                atomic(&paths.data, VAULT, &after)?;
            } else if stage != "key_io" {
                fs::remove_dir(paths.data.join(PENDING)).map_err(unavailable)?;
                atomic(&paths.data, PENDING, &after)?;
            }
            paths.with(|store| {
                assert!(store.settings.heads_enabled);
                assert!(!dir.join(JOURNAL).exists());
                assert!(!paths.data.join(PENDING).exists());
                Ok(())
            })?;
        }
        Ok(())
    }

    #[test]
    fn interrupted_commit_recovers_or_aborts_before_touching_preferences() -> Result<(), PublicError>
    {
        for stage in ["staged", "promoted", "missing", "tampered"] {
            let root = tempfile::tempdir().map_err(unavailable)?;
            let paths = Paths::from(root.path());
            let before = Vault::load(None)?.encode()?;
            let after = Vault::load(None)?.encode()?;
            paths.with(|store| {
                let data = store.data_dir()?;
                atomic(
                    data,
                    VAULT,
                    if stage == "promoted" { &after } else { &before },
                )?;
                if stage == "staged" || stage == "tampered" {
                    let mut pending = after.clone();
                    if stage == "tampered" {
                        pending[15] ^= 1;
                    }
                    atomic(data, PENDING, &pending)?;
                }
                let mut settings = store.settings.clone();
                settings.revision = store.next()?;
                settings.heads_enabled = true;
                let journal = Journal {
                    schema_version: settings.schema_version.clone(),
                    settings,
                    registry: store.registry()?,
                    vault_tag: Vault::write_tag(&after)
                        .ok_or_else(|| unavailable(()))?
                        .to_vec(),
                };
                atomic(
                    &store.dir,
                    JOURNAL,
                    &serde_json::to_vec(&journal).map_err(unavailable)?,
                )
            })?;
            let success = matches!(stage, "staged" | "promoted");
            assert_eq!(paths.with(|_| Ok(())).is_ok(), success);
            paths.with(|store| {
                assert_eq!(store.settings.heads_enabled, success);
                assert_eq!(u64::from(&store.settings.revision), u64::from(success));
                assert_eq!(
                    fs::read(store.data.join(VAULT)).map_err(unavailable)?,
                    if success { after } else { before }
                );
                store.save_preferences()
            })?;
        }
        Ok(())
    }
}
