#[cfg(test)]
use crate::infrastructure::store::{directory, load, open_profile_file};
use crate::infrastructure::store::{error, unavailable, Paths};
#[cfg(test)]
use std::fs;
use std::io;
#[cfg(not(windows))]
use std::io::ErrorKind;

use serde::{Deserialize, Serialize};
use tauri::{ipc::Request, AppHandle, Manager, WebviewWindow};

use crate::{
    adapters::tauri::payload,
    domain::contracts::{PublicError, Settings, UInt},
};

pub(crate) fn heap_mib(settings: &Settings) -> Result<u64, PublicError> {
    let limits = physical().map_err(unavailable)?.limits(settings);
    effective_heap_mib(&limits)
}

fn effective_heap_mib(limits: &Limits) -> Result<u64, PublicError> {
    if limits.max_gib < MIN_GIB {
        return Err(error(
            "memoryInsufficient",
            "Memória insuficiente para iniciar o Cobblemon.",
        ));
    }
    let selected = limits.ram_gib.clamp(MIN_GIB, limits.max_gib);
    Ok((selected * 1024).min(limits.usable_mib))
}

const GIB: u64 = 1 << 30;
const MIN_GIB: u64 = 2;

#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
struct MemoryEnvelope {
    request: MemoryRequest,
}

#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
struct MemoryRequest {
    revision: UInt,
    #[serde(rename = "ramGiB")]
    ram_gib: u64,
}

#[derive(Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
struct HeadsRequest {
    revision: UInt,
    heads_enabled: bool,
}

#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
struct HeadsEnvelope {
    request: HeadsRequest,
}

crate::strict::json_objects!(
    Empty,
    MemoryEnvelope,
    MemoryRequest,
    HeadsEnvelope,
    HeadsRequest
);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Limits {
    #[serde(rename = "totalGiB")]
    total_gib: u64,
    #[serde(rename = "usableMiB")]
    usable_mib: u64,
    #[serde(rename = "availableMiB")]
    available_mib: u64,
    cdn_base_url: String,
    #[serde(rename = "availableGiB")]
    available_gib: u64,
    #[serde(rename = "minGiB")]
    min_gib: u64,
    #[serde(rename = "maxGiB")]
    max_gib: u64,
    #[serde(rename = "ramGiB")]
    ram_gib: u64,
    revision: UInt,
    heads_enabled: bool,
}

#[derive(Clone, Copy)]
struct Physical {
    installed_kib: u64,
    total: u64,
    available: u64,
}

impl Physical {
    fn limits(self, settings: &Settings) -> Limits {
        let usable = self.total / GIB;
        let total_gib = if self.installed_kib == 0 {
            self.total.saturating_add(GIB / 2) / GIB
        } else {
            self.installed_kib.saturating_add(1 << 19) >> 20
        };
        let available_gib = self.available / GIB;
        // O Windows reserva uma fração da RAM física. Permita o último GB
        // arredondado, sem exceder a instalação nem elevar PCs abaixo do piso.
        let usable_mib = self.total >> 20;
        let max_gib = if usable < MIN_GIB {
            usable
        } else {
            total_gib.min((usable_mib + 512) / 1024)
        };
        // Queda transitória da RAM livre não apaga a preferência persistida.
        let ram_gib = u64::from(&settings.ram_gib);
        Limits {
            total_gib,
            usable_mib,
            available_mib: self.available >> 20,
            cdn_base_url: String::new(),
            available_gib,
            min_gib: MIN_GIB,
            max_gib,
            ram_gib,
            revision: settings.revision.clone(),
            heads_enabled: settings.heads_enabled,
        }
    }
}

#[cfg(windows)]
fn physical() -> io::Result<Physical> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: estrutura inicializada com o tamanho da ABI, mutável e válida durante a chamada.
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return Err(io::Error::last_os_error());
    }
    use windows_sys::Win32::System::SystemInformation::GetPhysicallyInstalledSystemMemory;
    let mut installed_kib = 0;
    // SAFETY: o ponteiro de saída referencia um u64 gravável durante a chamada.
    if unsafe { GetPhysicallyInstalledSystemMemory(&mut installed_kib) } == 0 {
        installed_kib = 0;
    }
    Ok(Physical {
        installed_kib,
        total: status.ullTotalPhys,
        available: status.ullAvailPhys,
    })
}

#[cfg(not(windows))]
fn physical() -> io::Result<Physical> {
    Err(ErrorKind::Unsupported.into())
}

enum Change {
    Memory(MemoryRequest),
    Heads(HeadsRequest),
}

fn update(
    root: impl Into<Paths>,
    change: Option<Change>,
    measure: impl FnOnce() -> io::Result<Physical>,
) -> Result<Limits, PublicError> {
    root.into().with(|store| {
        let cdn = crate::infrastructure::cdn_base_url().map_err(unavailable)?;
        let sample = measure().map_err(unavailable)?;
        if let Some(change) = change {
            let revision = match &change {
                Change::Memory(request) => &request.revision,
                Change::Heads(request) => &request.revision,
            };
            store.check(revision)?;
            let settings = &mut store.settings;
            match &change {
                Change::Memory(request) => {
                    let limits = sample.limits(settings);
                    if !(limits.min_gib..=limits.max_gib).contains(&request.ram_gib) {
                        return Err(error(
                            "invalidMemory",
                            "Memória fora do limite disponível. Atualize e tente novamente.",
                        ));
                    }
                    settings.ram_gib =
                        serde_json::from_value(request.ram_gib.into()).map_err(unavailable)?;
                }
                Change::Heads(request) => settings.heads_enabled = request.heads_enabled,
            }
            store.save_preferences()?;
        }
        let mut limits = sample.limits(&store.settings);
        limits.cdn_base_url = cdn;
        Ok(limits)
    })
}
async fn run(app: &AppHandle, change: Option<Change>) -> Result<Limits, PublicError> {
    let root = Paths::app(app)?;
    tauri::async_runtime::spawn_blocking(move || update(root, change, physical))
        .await
        .map_err(unavailable)?
}

#[derive(Clone)]
pub(crate) enum HeadSource {
    Official,
    Offline(crate::domain::contracts::Nickname),
}

fn head_source(
    store: &mut crate::infrastructure::store::Store,
    id: uuid::Uuid,
    listed: bool,
) -> Result<Option<HeadSource>, PublicError> {
    use crate::domain::accounts::{Kind, Status};
    if !store.settings.heads_enabled {
        return Ok(None);
    }
    if listed && id.get_version_num() == 4 {
        return Ok(Some(HeadSource::Official));
    }
    let r = store.registry()?;
    let active = r.active(&store.settings);
    let Some(a) = r
        .accounts
        .iter()
        .find(|a| Some(a.id) == active && a.uuid == id && a.status == Status::Ready)
    else {
        return Ok(None);
    };
    Ok(match a.kind {
        Kind::Offline => Some(HeadSource::Offline(a.nick.clone())),
        Kind::Microsoft if store.vault().is_ok_and(|v| v.verified(a).is_some()) => {
            Some(HeadSource::Official)
        }
        _ => None,
    })
}

pub(crate) async fn authorized(
    app: &AppHandle,
    id: uuid::Uuid,
    listed: bool,
) -> Option<HeadSource> {
    Paths::app(app)
        .ok()?
        .run(move |store| head_source(store, id, listed))
        .await
        .ok()?
}
#[tauri::command]
pub(crate) async fn memory_limits(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<Limits, PublicError> {
    payload::<Empty>(&window, &request)?;
    run(window.app_handle(), None).await
}

#[tauri::command]
pub(crate) async fn set_memory(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<Limits, PublicError> {
    let _guard = crate::adapters::tauri::local()?;
    let body = payload::<MemoryEnvelope>(&window, &request)?;
    run(window.app_handle(), Some(Change::Memory(body.request))).await
}

#[tauri::command]
pub(crate) async fn set_heads_enabled(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<Limits, PublicError> {
    let _guard = crate::adapters::tauri::local()?;
    let body = payload::<HeadsEnvelope>(&window, &request)?;
    let revoke = !body.request.heads_enabled;
    let limits = run(window.app_handle(), Some(Change::Heads(body.request))).await?;
    if revoke {
        crate::heads::clear(window.app_handle()).await?;
    }
    Ok(limits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> io::Result<Physical> {
        Ok(Physical {
            installed_kib: 0,
            total: 16 * GIB,
            available: 12 * GIB,
        })
    }

    fn change(ram_gib: u64) -> Option<Change> {
        Some(Change::Memory(MemoryRequest {
            revision: UInt::ZERO,
            ram_gib,
        }))
    }

    #[test]
    fn rounds_small_hardware_reservations_without_exceeding_installed_ram() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let settings = load(root.path())?;
        for (total, available) in [(3, 2), (4, 2), (15, 6), (16, 0), (31, 15)] {
            let limits = Physical {
                installed_kib: 0,
                total: (total + 1) * GIB - 1,
                available: (available + 1) * GIB - 1,
            }
            .limits(&settings);
            assert_eq!(
                (limits.total_gib, limits.available_gib, limits.max_gib),
                (total + 1, available, total + 1)
            );
            assert_eq!(limits.min_gib, 2);
            assert!(!limits.heads_enabled);
        }
        Ok(())
    }

    #[test]
    fn saves_installed_capacity_and_caps_heap_at_usable_mib() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let measure = || {
            Ok(Physical {
                installed_kib: 16 << 20,
                total: 16_320 << 20,
                available: 3 * GIB,
            })
        };
        let saved = update(root.path(), change(16), measure).unwrap();
        assert_eq!(
            (saved.total_gib, saved.max_gib, saved.ram_gib),
            (16, 16, 16)
        );
        let reloaded = update(root.path(), None, measure).unwrap();
        assert_eq!(reloaded.ram_gib, 16);
        assert_eq!(effective_heap_mib(&reloaded).unwrap(), 16_320);
        Ok(())
    }

    #[test]
    fn rejects_forged_ipc_payloads() {
        for bad in [
            r#"{"request":[0,4]}"#,
            r#"{"request":{"revision":0,"ramGiB":-4}}"#,
            r#"{"request":{"revision":0,"ramGiB":4.5}}"#,
            r#"{"request":{"revision":0,"ramGiB":5,"maxGiB":128}}"#,
            r#"{"request":{"revision":0,"ramGiB":5},"profileId":"other"}"#,
        ] {
            assert!(serde_json::from_str::<MemoryEnvelope>(bad).is_err());
        }
        assert!(serde_json::from_str::<HeadsEnvelope>(
            r#"{"request":{"revision":0,"headsEnabled":1}}"#
        )
        .is_err());
    }

    #[test]
    fn accepts_low_available_memory_and_preserves_invalid_settings() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let dir = directory(root.path())?;
        let path = dir.join("settings.json");
        for ram in [0, 1, 17, u64::MAX] {
            assert_eq!(
                update(root.path(), change(ram), sample).unwrap_err().code,
                "invalidMemory"
            );
        }
        let low = || {
            Ok(Physical {
                installed_kib: 0,
                total: 16 * GIB,
                available: 4 * GIB,
            })
        };
        assert_eq!(update(root.path(), change(8), low).unwrap().ram_gib, 8);
        for installed_kib in [0, 16 << 20] {
            let limits = Physical {
                installed_kib,
                total: 159 * GIB / 10,
                available: GIB,
            }
            .limits(&load(&dir)?);
            assert_eq!(
                (limits.total_gib, limits.max_gib, limits.ram_gib),
                (16, 16, 8)
            );
        }
        fs::write(&path, b"{}")?;
        assert_eq!(
            update(root.path(), change(4), sample).unwrap_err().code,
            "unavailable"
        );
        assert_eq!(fs::read(path)?, b"{}");
        Ok(())
    }

    #[test]
    fn busy_lock_is_retryable() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let lock = open_profile_file(&directory(root.path())?.join("settings.lock"), true)?;
        lock.try_lock()?;
        let err = update(root.path(), change(5), sample).unwrap_err();
        assert_eq!(err.code, "preferencesBusy");
        assert!(err.retryable);
        Ok(())
    }

    #[test]
    fn accounts_share_revision_with_ram_and_privacy() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let saved = update(root.path(), change(5), sample).unwrap();
        let paths = Paths::from(root.path());
        paths
            .with(|s| {
                crate::application::accounts::save_offline(s, saved.revision, "Steve".into(), None)
            })
            .unwrap();
        assert_eq!(
            update(root.path(), change(6), sample).unwrap_err().code,
            "revisionConflict"
        );
        let id = uuid::Uuid::parse_str("5627dd98-e6be-3c21-b8a8-e92344183641")?;
        assert!(paths.with(|s| head_source(s, id, false)).unwrap().is_none());
        assert!(paths
            .with(|s| head_source(s, uuid::Uuid::new_v4(), true))
            .unwrap()
            .is_none());
        let heads = Change::Heads(HeadsRequest {
            revision: serde_json::from_value(2.into())?,
            heads_enabled: true,
        });
        update(root.path(), Some(heads), sample).unwrap();
        let stored = load(&directory(root.path())?)?;
        assert!(stored.heads_enabled);
        assert!(
            matches!(paths.with(|s| head_source(s,id,false)).unwrap(),Some(HeadSource::Offline(nick)) if nick.as_str()=="Steve")
        );
        assert!(paths
            .with(|s| head_source(s, uuid::Uuid::new_v4(), false))
            .unwrap()
            .is_none());
        assert_eq!(u64::from(&stored.ram_gib), 5);
        assert_eq!(u64::from(&stored.revision), 3);
        assert_eq!(stored.offline_history[0].as_str(), "Steve");
        assert_eq!(
            stored.selected_account_id.unwrap().as_str(),
            "5627dd98-e6be-3c21-b8a8-e92344183641"
        );
        Ok(())
    }
    #[test]
    fn one_writer_per_revision_and_heads_preserve_saved_ram() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let save = |ram| update(root.path(), change(ram), sample);
        let (a, b) = std::thread::scope(|scope| {
            let first = scope.spawn(|| save(5));
            let second = scope.spawn(|| save(6));
            (first.join().unwrap(), second.join().unwrap())
        });
        let (saved, conflict) = match (a, b) {
            (Ok(saved), Err(err)) | (Err(err), Ok(saved)) => (saved, err),
            other => anyhow::bail!("expected exactly one successful write: {other:?}"),
        };
        assert!(matches!(
            conflict.code.as_str(),
            "revisionConflict" | "preferencesBusy"
        ));
        assert_eq!(save(5).unwrap_err().code, "revisionConflict");
        assert_eq!(u64::from(&saved.revision), 1);
        let heads = Change::Heads(HeadsRequest {
            revision: saved.revision,
            heads_enabled: true,
        });
        update(root.path(), Some(heads), sample).map_err(|e| anyhow::anyhow!(e.message))?;
        let stored = load(&directory(root.path())?)?;
        assert!(stored.heads_enabled);
        assert_eq!(u64::from(&stored.revision), 2);
        assert_eq!(u64::from(&stored.ram_gib), saved.ram_gib);
        Ok(())
    }
}
