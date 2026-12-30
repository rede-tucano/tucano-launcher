use super::{java::profile, local};
use crate::{
    domain::contracts::{JobSnapshot, PublicError},
    infrastructure::store::Paths,
    jobs::{error, Registry},
    sync,
};
use tauri::{ipc::Request, Emitter, Manager, State, WebviewWindow};

#[tauri::command]
pub(crate) async fn sync_status(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<sync::Status, PublicError> {
    profile(&window, &request)?;
    let guard = local()?;
    let access = sync::acquire()?;
    let data = Paths::app(window.app_handle())?.data;
    tokio::task::spawn_blocking(move || {
        let _guards = (guard, access);
        sync::status(&data)
    })
    .await
    .map_err(|_| error("packInvalid", "Falha ao consultar o pack."))?
}

#[tauri::command]
pub(crate) async fn list_installed_mods(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<sync::InstalledMods, PublicError> {
    profile(&window, &request)?;
    let guard = local()?;
    let access = sync::acquire()?;
    let data = Paths::app(window.app_handle())?.data;
    tokio::task::spawn_blocking(move || {
        let _guards = (guard, access);
        sync::list_installed_mods(&data)
    })
    .await
    .map_err(|_| error("packInvalid", "Falha ao consultar os mods."))?
}

#[tauri::command]
pub(crate) async fn check_modpack(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<sync::Check, PublicError> {
    profile(&window, &request)?;
    let _guard = local()?;
    sync::check(Paths::app(window.app_handle())?.data).await
}

#[tauri::command]
pub(crate) async fn sync_modpack(
    window: WebviewWindow,
    request: Request<'_>,
    jobs: State<'_, Registry>,
) -> Result<JobSnapshot, PublicError> {
    profile(&window, &request)?;
    let guard = local()?;
    let access = sync::acquire()?;
    let app = window.app_handle().clone();
    let data = Paths::app(&app)?.data;
    let job = jobs.reserve(move |s| {
        let _ = app.emit_to("main", "job-progress", s);
    })?;
    let initial = job.snapshot();
    tauri::async_runtime::spawn(async move {
        let worker = job.clone();
        let result = tokio::spawn(async move { sync::install(data, &worker).await })
            .await
            .unwrap_or_else(|_| Err(error("packInvalid", "Não foi possível atualizar o pack.")));
        drop(access);
        job.finish(result);
        drop(guard);
    });
    Ok(initial)
}
