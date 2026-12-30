pub(crate) mod accounts;
pub(crate) mod java;
pub(crate) mod launch;
pub(crate) mod pack;
pub(crate) mod updater;
use serde::Deserialize;
use tauri::{
    ipc::{InvokeBody, Request},
    State, WebviewWindow,
};

use crate::{
    application,
    domain::{
        contracts::{ProfileRequest, ProfileSnapshot, PublicError},
        ProfileError,
    },
};

#[derive(Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
struct Envelope {
    request: ProfileRequest,
}

crate::strict::json_objects!(Envelope);

#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub(crate) struct Empty {}
crate::strict::json_objects!(Empty);

#[tauri::command]
pub(crate) fn open_discord(window: WebviewWindow, request: Request<'_>) -> Result<(), PublicError> {
    payload::<Empty>(&window, &request)?;
    crate::infrastructure::microsoft::discord()
}

#[tauri::command]
pub(crate) fn open_gitbook(window: WebviewWindow, request: Request<'_>) -> Result<(), PublicError> {
    payload::<Empty>(&window, &request)?;
    crate::infrastructure::microsoft::gitbook()
}

pub(crate) fn payload<T: serde::de::DeserializeOwned>(
    window: &WebviewWindow,
    request: &Request<'_>,
) -> Result<T, PublicError> {
    if window.label() != "main" {
        return Err(PublicError::permanent("ACCESS_DENIED", "Acesso negado."));
    }
    parse(request.body()).ok_or_else(invalid)
}

fn invalid() -> PublicError {
    PublicError::permanent("INVALID_REQUEST", "Solicitação inválida.")
}

// Tauri já normalizou Json. Só o objeto vazio é permitido nessa via.
// Nos demais comandos, o derive estrito lê os bytes originais, inclusive duplicatas.
fn parse<T: serde::de::DeserializeOwned>(body: &InvokeBody) -> Option<T> {
    match body {
        InvokeBody::Json(v) if v.as_object()?.is_empty() => T::deserialize(v).ok(),
        InvokeBody::Raw(bytes) if bytes.len() <= 4096 => {
            let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
            crate::strict::bounded(&value, 4).then(|| serde_json::from_slice(bytes).ok())?
        }
        _ => None,
    }
}

static LOCAL: tokio::sync::RwLock<()> = tokio::sync::RwLock::const_new(());
pub(crate) fn local() -> Result<tokio::sync::RwLockReadGuard<'static, ()>, PublicError> {
    LOCAL
        .try_read()
        .map_err(|_| PublicError::permanent("busy", "Exclusão em andamento."))
}

#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
struct Delete {
    request: Confirmation,
}
#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
struct Confirmation {
    confirmed: bool,
}
crate::strict::json_objects!(Delete, Confirmation);

#[tauri::command]
pub(crate) async fn clear_cache(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<(), PublicError> {
    use tauri::Manager;
    payload::<Empty>(&window, &request)?;
    let _guard = local()?;
    crate::heads::clear(window.app_handle()).await
}

#[tauri::command]
pub(crate) async fn delete_all_local_data(
    window: WebviewWindow,
    request: Request<'_>,
    logins: State<'_, application::accounts::Logins>,
) -> Result<(), PublicError> {
    use tauri::Manager;
    if !payload::<Delete>(&window, &request)?.request.confirmed {
        return Err(invalid());
    }
    let jobs = window.state::<crate::jobs::Registry>();
    let _reset = jobs.reset()?;
    let _exclusive = LOCAL.write().await;
    jobs.clear();
    let app = window.app_handle();
    let paths = crate::infrastructure::store::Paths::app(app)?;
    let result = logins.delete_all_local_data(&paths).await;
    crate::slp::reset().await;
    let cache = crate::heads::clear(app).await;
    result.and(cache)
}

impl PublicError {
    pub(crate) fn permanent(code: &str, message: &str) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            retryable: false,
            job_id: None,
        }
    }
}

impl From<ProfileError> for PublicError {
    fn from(error: ProfileError) -> Self {
        match error {
            ProfileError::NotFound => {
                Self::permanent("PROFILE_NOT_FOUND", "Perfil não encontrado.")
            }
        }
    }
}

fn decode(body: &InvokeBody) -> Result<ProfileRequest, PublicError> {
    let invalid = || PublicError::permanent("INVALID_REQUEST", "Solicitação de perfil inválida.");
    let InvokeBody::Json(value) = body else {
        return Err(invalid());
    };
    if !crate::strict::bounded(value, 4)
        || serde_json::to_vec(value).map_or(true, |v| v.len() > 4096)
    {
        return Err(invalid());
    }
    <Envelope as Deserialize>::deserialize(value)
        .map(|envelope| envelope.request)
        .map_err(|_| invalid())
}

#[tauri::command]
pub(crate) fn profile_snapshot(
    window: WebviewWindow,
    request: Request<'_>,
    profile: State<'_, ProfileSnapshot>,
) -> Result<ProfileSnapshot, PublicError> {
    if window.label() != "main" {
        return Err(PublicError::permanent("ACCESS_DENIED", "Acesso negado."));
    }
    application::profile_snapshot(&profile, decode(request.body())?).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure;
    use serde_json::json;

    #[test]
    fn limits_and_confirmation_at_ipc_boundary() {
        let decode = |s: &str| parse::<Delete>(&InvokeBody::Raw(s.as_bytes().to_vec()));
        let valid = r#"{"request":{"confirmed":true}}"#;
        assert!(decode(valid).is_some_and(|d| d.request.confirmed));
        assert!(decode(&format!("{valid:4097}")).is_none());
        assert!(decode(r#"{"request":{"confirmed":false,"confirmed":true}}"#).is_none());
        assert!(
            parse::<Delete>(&InvokeBody::Json(json!({"request":{"confirmed":true}}))).is_none()
        );
        assert!(parse::<Empty>(&InvokeBody::Json(json!({}))).is_some());
        assert!(!crate::strict::bounded(&json!([[[[[]]]]]), 4));
        assert!(!crate::strict::bounded(&json!(vec![0; 17]), 4));
    }

    #[test]
    fn raw_envelope_rejects_duplicate_keys() {
        let raw = r#"{"request":{"profileId":"x","profileId":"x"}}"#;
        assert!(serde_json::from_str::<Envelope>(raw).is_err());
    }

    #[test]
    fn snapshot_is_local_and_has_no_jobs_or_endpoints() -> anyhow::Result<()> {
        let profile = infrastructure::load_profile()?;
        let request = decode(&InvokeBody::Json(json!({
            "request": { "profileId": "tucano-cobblemon" }
        })))
        .expect("requisição de teste válida");
        let snapshot = application::profile_snapshot(&profile, request)?;
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../../../../config/launcher.json"))?;
        assert_eq!(
            serde_json::to_value(snapshot)?,
            json!({
                "profileId": "tucano-cobblemon", "revision": 0, "activeJobs": [],
                "minecraft": config["minecraft"], "loader": config["loader"],
                "cobblemon": config["cobblemon"]
            })
        );
        Ok(())
    }

    #[test]
    fn rejects_invalid_requests_without_echoing_input() {
        for raw in [
            json!({"request": {"profileId":"tucano-cobblemon", "extra":"private"}}),
            json!({"request": {"profileId":"tucano-cobblemon"}, "extra":"private"}),
            json!({"request":["private"]}),
            json!([{"profileId":"tucano-cobblemon"}]),
            json!({"request":{"profileId":null}}),
            json!({}),
        ] {
            let error = decode(&InvokeBody::Json(raw)).expect_err("requisição inválida");
            assert_eq!(error.code, "INVALID_REQUEST");
            assert!(!error.message.contains("private"));
        }
    }
}
