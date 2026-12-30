use super::{invalid, local, payload, Envelope};
use crate::{
    domain::contracts::{JobSnapshot, PublicError},
    infrastructure::{manifest_sig, store::Paths, PROFILE_ID},
    jobs::{error, Registry},
    runtime,
};
use serde::{Deserialize, Serialize};
use tauri::{ipc::Request, Emitter, Manager, State, WebviewWindow};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    managed_version: Option<String>,
    system_version: Option<String>,
    managed_present: bool,
    manifest_key_configured: bool,
    supported: bool,
}

pub(super) fn profile(window: &WebviewWindow, request: &Request<'_>) -> Result<(), PublicError> {
    if payload::<Envelope>(window, request)?
        .request
        .profile_id
        .as_str()
        != PROFILE_ID
    {
        return Err(invalid());
    }
    Ok(())
}
#[tauri::command]
pub(crate) async fn runtime_status(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<Status, PublicError> {
    profile(&window, &request)?;
    static PROBE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _permit = PROBE
        .try_acquire()
        .map_err(|_| error("jobBusy", "A verificação do Java já está em andamento."))?;
    let _guard = local()?;
    let data = Paths::app(window.app_handle())?.data;
    let (managed_version, system_version, managed_present) = runtime::status(&data).await;
    Ok(Status {
        managed_version,
        system_version,
        managed_present,
        manifest_key_configured: manifest_sig::configured(),
        supported: cfg!(all(windows, target_arch = "x86_64")),
    })
}
#[tauri::command]
pub(crate) async fn install_java21(
    window: WebviewWindow,
    request: Request<'_>,
    jobs: State<'_, Registry>,
) -> Result<JobSnapshot, PublicError> {
    profile(&window, &request)?;
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return Err(PublicError::permanent(
            "unsupportedPlatform",
            "Java gerenciado requer Windows x64.",
        ));
    }
    let guard = local()?;
    let app = window.app_handle().clone();
    let data = Paths::app(&app)?.data;
    let job = jobs.reserve(move |s| {
        let _ = app.emit_to("main", "job-progress", s);
    })?;
    let initial = job.snapshot();
    tauri::async_runtime::spawn(async move {
        let worker = job.clone();
        let result = tokio::spawn(async move { runtime::install(&data, &worker).await })
            .await
            .unwrap_or_else(|_| Err(error("runtimeInvalid", "Não foi possível preparar o Java.")));
        job.finish(result);
        drop(guard);
    });
    Ok(initial)
}
#[tauri::command]
pub(crate) async fn active_job(
    window: WebviewWindow,
    request: Request<'_>,
    jobs: State<'_, Registry>,
) -> Result<Option<JobSnapshot>, PublicError> {
    profile(&window, &request)?;
    Ok(jobs.snapshot())
}
#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
struct Cancel {
    request: Target,
}
#[derive(Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
struct Target {
    profile_id: String,
    job_id: String,
}
crate::strict::json_objects!(Cancel, Target);
impl Target {
    fn valid(&self) -> bool {
        self.profile_id == PROFILE_ID
            && uuid::Uuid::parse_str(&self.job_id).is_ok_and(|id| {
                id.get_version_num() == 4
                    && id.get_variant() == uuid::Variant::RFC4122
                    && id.to_string() == self.job_id
            })
    }
}
#[tauri::command]
pub(crate) async fn cancel_job(
    window: WebviewWindow,
    request: Request<'_>,
    jobs: State<'_, Registry>,
) -> Result<(), PublicError> {
    let target = payload::<Cancel>(&window, &request)?.request;
    if !target.valid() {
        return Err(invalid());
    }
    jobs.cancel(&target.job_id);
    Ok(())
}
#[test]
fn cancel_requires_strict_bound_profile() {
    let id = uuid::Uuid::new_v4();
    let valid = format!(r#"{{"request":{{"profileId":"{PROFILE_ID}","jobId":"{id}"}}}}"#);
    let accepts = |s: &str| {
        super::parse::<Cancel>(&tauri::ipc::InvokeBody::Raw(s.as_bytes().to_vec()))
            .is_some_and(|c| c.request.valid())
    };
    assert!(accepts(&valid));
    for bad in [
        valid.replace(PROFILE_ID, "other"),
        valid.replace(&id.to_string(), "x"),
        valid.replace("\"jobId\"", r#""jobId":"x","jobId""#),
        valid.replace("\"request\"", r#""path":"x","request""#),
        format!("{valid}{}", " ".repeat(4096)),
    ] {
        assert!(!accepts(&bad))
    }
}
