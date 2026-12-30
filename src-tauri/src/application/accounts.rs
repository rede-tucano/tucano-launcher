use crate::{
    domain::{
        accounts::{missing, nickname, Account, Kind, Registry, Status},
        contracts::{Nickname, PublicError, UInt},
    },
    infrastructure::{
        client_id,
        microsoft::{self, Session},
        store::{unavailable, Paths, Store},
        vault::{Tokens, Vault},
    },
};
use serde::Serialize;
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::{oneshot, Mutex};
use uuid::Uuid;
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, PublicError>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    accounts: Vec<Account>,
    active_account_id: Option<Uuid>,
    microsoft_configured: bool,
    settings_revision: UInt,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeviceInfo {
    flow_id: Uuid,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    interval: u64,
}
#[derive(Serialize, Clone, Copy)]
pub(crate) struct Progress {
    status: &'static str,
}
#[derive(Serialize)]
pub(crate) struct SessionStatus {
    status: Status,
}

fn now() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(unavailable)?
        .as_secs())
}
fn timestamp() -> Result<UInt> {
    serde_json::from_value(now()?.into()).map_err(unavailable)
}
fn configured() -> Result<String> {
    client_id().ok_or_else(|| {
        PublicError::permanent(
            "unconfigured",
            "A entrada com Microsoft ainda não foi configurada.",
        )
    })
}

pub(crate) fn list(store: &mut Store) -> Result<Snapshot> {
    let mut registry = store.registry()?;
    let active_account_id = registry.active(&store.settings);
    if registry.accounts.iter().any(|a| a.kind == Kind::Microsoft) {
        let vault = store.vault().ok();
        for account in &mut registry.accounts {
            if account.kind == Kind::Microsoft
                && vault.as_ref().and_then(|v| v.verified(account)).is_none()
            {
                account.status = Status::NeedsReauth;
            }
        }
    }
    Ok(Snapshot {
        accounts: registry.accounts,
        active_account_id,
        microsoft_configured: client_id().is_some(),
        settings_revision: store.settings.revision.clone(),
    })
}

fn commit(
    store: &mut Store,
    mut registry: Registry,
    selected: Option<Uuid>,
    vault: Option<Vault>,
) -> Result<()> {
    if let Some(id) = selected {
        registry.find(id)?;
        if let Some(pos) = registry.accounts.iter().position(|a| a.id == id) {
            registry.accounts[..=pos].rotate_right(1);
        }
    }
    store.settings.selected_account_id = selected
        .map(|id| serde_json::from_value(id.to_string().into()))
        .transpose()
        .map_err(unavailable)?;
    store.settings.offline_history = registry
        .accounts
        .iter()
        .filter(|a| a.kind == Kind::Offline)
        .map(|a| a.nick.clone())
        .collect();
    store.commit(registry, vault)
}

pub(crate) fn save_offline(
    store: &mut Store,
    revision: UInt,
    nick: String,
    id: Option<Uuid>,
) -> Result<Snapshot> {
    store.check(&revision)?;
    let mut registry = store.registry()?;
    let id = registry.offline(id, nickname(&nick)?, timestamp()?)?;
    commit(store, registry, Some(id), None)?;
    list(store)
}

pub(crate) fn select(store: &mut Store, revision: UInt, id: Uuid) -> Result<Snapshot> {
    store.check(&revision)?;
    let registry = store.registry()?;
    registry.find(id)?;
    commit(store, registry, Some(id), None)?;
    list(store)
}

pub(crate) fn remove(store: &mut Store, revision: UInt, id: Uuid) -> Result<Snapshot> {
    store.check(&revision)?;
    let mut registry = store.registry()?;
    let active = registry.active(&store.settings);
    let kind = registry.find(id)?.kind;
    let vault = if kind == Kind::Microsoft {
        let mut vault = store.vault()?;
        vault.remove(id);
        Some(vault)
    } else {
        None
    };
    registry.accounts.retain(|a| a.id != id);
    // Não trocar silenciosamente um perfil autenticado por uma identidade offline.
    let selected = if active == Some(id) {
        registry
            .accounts
            .iter()
            .find(|a| {
                a.kind == kind
                    && a.status == Status::Ready
                    && vault.as_ref().is_none_or(|v| v.verified(a).is_some())
            })
            .map(|a| a.id)
    } else {
        active
    };
    commit(store, registry, selected, vault)?;
    list(store)
}

fn tokens(session: Session) -> Tokens {
    Tokens {
        uuid: session.uuid,
        nick: session.nick,
        access_token: session.access_token,
        refresh_token: session.refresh_token,
        expires_at: session.expires_at,
    }
}
fn login(store: &mut Store, session: Session) -> Result<()> {
    let mut registry = store.registry()?;
    let mut vault = store.vault()?;
    let nick = nickname(&session.nick)?;
    let time = timestamp()?;
    let id = if let Some(account) = registry
        .accounts
        .iter_mut()
        .find(|a| a.kind == Kind::Microsoft && a.uuid == session.uuid)
    {
        account.nick = nick;
        account.updated_at = time;
        account.status = Status::Ready;
        account.id
    } else {
        let id = Uuid::new_v4();
        registry.accounts.push(Account {
            id,
            uuid: session.uuid,
            kind: Kind::Microsoft,
            nick,
            owns_java: Some(true),
            status: Status::Ready,
            created_at: time.clone(),
            updated_at: time,
        });
        id
    };
    vault.insert(id, tokens(session));
    commit(store, registry, Some(id), Some(vault))
}

struct Flow {
    id: Uuid,
    uri: String,
    cancel: Option<oneshot::Sender<()>>,
    result: Result<Progress>,
}
fn inactive() -> PublicError {
    PublicError::permanent("loginInactive", "Este login não está mais ativo.")
}

#[derive(Default, Clone)]
pub(crate) struct Logins {
    flow: Arc<Mutex<Option<Flow>>>,
    write: Arc<Mutex<HashMap<Uuid, Weak<()>>>>,
}
impl Logins {
    pub(crate) async fn reserve(&self) -> Uuid {
        let id = Uuid::new_v4();
        *self.flow.lock().await = Some(Flow {
            id,
            uri: String::new(),
            cancel: None,
            result: Ok(Progress { status: "pending" }),
        });
        id
    }
    async fn activate(&self, id: Uuid, uri: String) -> Result<oneshot::Receiver<()>> {
        let mut pending = self.flow.lock().await;
        let flow = pending
            .as_mut()
            .filter(|f| f.id == id)
            .ok_or_else(inactive)?;
        let (tx, rx) = oneshot::channel();
        flow.uri = uri;
        flow.cancel = Some(tx);
        Ok(rx)
    }
    pub async fn start(&self, paths: Paths, id: Uuid) -> Result<DeviceInfo> {
        let client = configured()?;
        let device = microsoft::start(&client).await?;
        let info = DeviceInfo {
            flow_id: id,
            user_code: device.user_code.clone(),
            verification_uri: device.verification_uri.clone(),
            expires_in: device.expires_in,
            interval: device.interval,
        };
        let rx = self.activate(id, device.verification_uri.clone()).await?;
        let state = self.clone();
        tauri::async_runtime::spawn(async move {
            let result = tokio::select! {
                biased;
                _=rx=>return,
                result=microsoft::complete(&client,device)=>result,
            };
            let _write = state.write.lock().await;
            let mut pending = state.flow.lock().await;
            if let Some(flow) = pending
                .as_mut()
                .filter(|f| f.id == id && f.cancel.is_some())
            {
                flow.result = match result {
                    Ok(session) => paths
                        .run(move |store| login(store, session))
                        .await
                        .map(|_| Progress {
                            status: "completed",
                        }),
                    Err(error) => Err(error),
                };
                flow.cancel = None;
            }
        });
        Ok(info)
    }
    pub async fn status(&self, id: Uuid) -> Result<Progress> {
        self.flow
            .lock()
            .await
            .as_ref()
            .filter(|f| f.id == id)
            .ok_or_else(inactive)?
            .result
            .clone()
    }
    pub async fn open(&self, id: Uuid) -> Result<()> {
        let uri = self
            .flow
            .lock()
            .await
            .as_ref()
            .filter(|f| f.id == id && f.cancel.is_some())
            .ok_or_else(inactive)?
            .uri
            .clone();
        tauri::async_runtime::spawn_blocking(move || microsoft::open(&uri))
            .await
            .map_err(unavailable)?
    }
    pub async fn cancel(&self, id: Uuid) -> Result<()> {
        let mut state = self.flow.lock().await;
        let flow = state.as_mut().filter(|f| f.id == id).ok_or_else(inactive)?;
        if let Some(sender) = flow.cancel.take() {
            let _ = sender.send(());
            flow.result = Ok(Progress {
                status: "cancelled",
            });
        }
        Ok(())
    }
    pub async fn delete_all_local_data(&self, paths: &Paths) -> Result<()> {
        let mut renewing = self.write.lock().await;
        renewing.clear();
        // O descarte do emissor também interrompe a tarefa de polling.
        *self.flow.lock().await = None;
        let paths = paths.clone();
        tauri::async_runtime::spawn_blocking(move || paths.delete_all_local_data())
            .await
            .map_err(unavailable)?
    }
    pub async fn refresh(&self, paths: Paths, id: Uuid) -> Result<SessionStatus> {
        self.renew(&paths, id)
            .await
            .map(|status| SessionStatus { status })
    }
    async fn renew(&self, paths: &Paths, id: Uuid) -> Result<Status> {
        self.renew_with(paths, id, async |token| {
            microsoft::refresh(&configured()?, token).await
        })
        .await
    }

    async fn renew_with(
        &self,
        paths: &Paths,
        id: Uuid,
        exchange: impl AsyncFnOnce(&str) -> Result<Session>,
    ) -> Result<Status> {
        let mut renewing = self.write.lock().await;
        // Uma reserva por conta expira inclusive se a tarefa for cancelada na rede.
        renewing.retain(|_, owner| owner.strong_count() != 0);
        if renewing.contains_key(&id) {
            return Err(crate::infrastructure::store::error(
                "preferencesBusy",
                "Renovação em andamento. Tente novamente.",
            ));
        }
        let refresh = paths
            .run(move |store| {
                let registry = store.registry()?;
                let account = registry.find(id)?;
                if account.kind == Kind::Offline {
                    return Ok(Ok(Status::Ready));
                }
                if account.status != Status::Ready {
                    return Ok(Ok(Status::NeedsReauth));
                }
                let vault = store.vault()?;
                let Some(record) = vault.verified(account) else {
                    return Ok(Ok(Status::NeedsReauth));
                };
                if record.expires_at > now()?.saturating_add(120) {
                    return Ok(Ok(Status::Ready));
                }
                Ok(Err((
                    record.refresh_token.clone(),
                    store.settings.revision.clone(),
                )))
            })
            .await?;
        let (token, revision) = match refresh {
            Ok(status) => return Ok(status),
            Err(token) => token,
        };
        let owner = Arc::new(());
        renewing.insert(id, Arc::downgrade(&owner));
        drop(renewing);
        let result = exchange(&token).await;
        let mut renewing = self.write.lock().await;
        if !renewing
            .get(&id)
            .is_some_and(|current| current.ptr_eq(&Arc::downgrade(&owner)))
        {
            return Err(reauth());
        }
        renewing.remove(&id);
        paths
            .run(move |store| {
                store.check(&revision)?;
                finish_refresh(store, id, &token, result)
            })
            .await
    }

    // Exclusivo do processo do jogo. Sem Serialize, Debug ou comando IPC.
    pub(crate) async fn launch_auth(&self, paths: &Paths) -> Result<LaunchAuth> {
        let id = paths
            .run(|store| {
                store
                    .registry()?
                    .active(&store.settings)
                    .ok_or_else(missing)
            })
            .await?;
        if self.renew(paths, id).await? != Status::Ready {
            return Err(reauth());
        }
        let _serial = self.write.lock().await;
        paths
            .run(move |store| {
                let registry = store.registry()?;
                if registry.active(&store.settings) != Some(id) {
                    return Err(missing());
                }
                let account = registry.find(id)?;
                let access_token = match account.kind {
                    Kind::Offline => None,
                    Kind::Microsoft => {
                        let vault = store.vault()?;
                        let time = now()?;
                        let record = vault
                            .verified(account)
                            .filter(|r| account.status == Status::Ready && r.expires_at > time)
                            .ok_or_else(reauth)?;
                        Some(record.access_token.clone())
                    }
                };
                Ok(LaunchAuth {
                    nick: account.nick.clone(),
                    uuid: account.uuid,
                    access_token,
                })
            })
            .await
    }
}

fn reauth() -> PublicError {
    PublicError::permanent(
        "MICROSOFT_REAUTH",
        "Entre novamente com sua conta Microsoft.",
    )
}
pub(crate) struct LaunchAuth {
    pub nick: Nickname,
    pub uuid: Uuid,
    pub access_token: Option<Zeroizing<String>>,
}

fn finish_refresh(
    store: &mut Store,
    id: Uuid,
    previous: &str,
    result: Result<Session>,
) -> Result<Status> {
    let mut registry = store.registry()?;
    let mut vault = store.vault()?;
    let active = registry.active(&store.settings);
    let account = registry
        .accounts
        .iter_mut()
        .find(|a| a.id == id && a.kind == Kind::Microsoft)
        .ok_or_else(missing)?;
    // Releitura após a rede impede ressuscitar uma conta removida ou reverter um token rotacionado.
    if !vault
        .verified(account)
        .is_some_and(|r| r.refresh_token.as_str() == previous)
    {
        return Err(reauth());
    }
    let status = match result {
        Ok(session) if session.uuid == account.uuid => {
            account.nick = nickname(&session.nick)?;
            vault.insert(id, tokens(session));
            Status::Ready
        }
        Err(e)
            if !matches!(
                e.code.as_str(),
                "MICROSOFT_REAUTH" | "JAVA_NOT_OWNED" | "JAVA_PROFILE_MISSING"
            ) =>
        {
            return Err(e)
        }
        _ => {
            vault.remove(id);
            Status::NeedsReauth
        }
    };
    account.status = status;
    account.updated_at = timestamp()?;
    commit(store, registry, active, Some(vault))?;
    Ok(status)
}

#[cfg(test)]
mod tests;
