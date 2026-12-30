use super::{local, payload, Empty};
use crate::{
    domain::contracts::PublicError,
    infrastructure::net,
    jobs::{error, Registry},
};
use serde::Serialize;
use std::time::Duration;
use tauri::{ipc::Request, Manager, WebviewWindow};
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::time::timeout;

const BASE: &str = "https://tucano-cdn.viniciuscvb3.workers.dev/updates/";
const MAX: u64 = 25 * 1024 * 1024 - 1;
static CHECK: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

#[derive(Serialize)]
pub(crate) struct Status {
    version: String,
    available: Option<String>,
}
fn failed() -> PublicError {
    error(
        "updateFailed",
        "Não foi possível verificar a atualização assinada do launcher.",
    )
}
fn allowed(url: &str, version: &str) -> bool {
    version.len() <= 64
        && semver::Version::parse(version).is_ok()
        && url == format!("{BASE}Tucano-Cobblemon-{version}-x64-setup.exe")
}
async fn check(window: &WebviewWindow) -> Result<Option<Update>, PublicError> {
    let _check = CHECK.try_acquire().map_err(|_| failed())?;
    let feed = timeout(
        Duration::from_secs(12),
        net::updater_bytes(&format!("{BASE}latest.json"), 65536),
    )
    .await
    .map_err(|_| failed())??;
    let json = serde_json::from_slice(&feed).map_err(|_| failed())?;
    // restore_update aplica a comparação SemVer e exige que a assinatura
    // contenha a versão anunciada. A URL nunca vem da WebView.
    let update = window
        .app_handle()
        .updater()
        .and_then(|u| u.restore_update(json))
        .map_err(|_| failed())?;
    if let Some(u) = &update {
        if !allowed(u.download_url.as_str(), &u.version) || !(1..=4096).contains(&u.signature.len())
        {
            return Err(failed());
        }
    }
    Ok(update)
}
#[tauri::command]
pub(crate) async fn check_update(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<Status, PublicError> {
    payload::<Empty>(&window, &request)?;
    Ok(Status {
        version: window.package_info().version.to_string(),
        available: check(&window).await?.map(|u| u.version),
    })
}
#[tauri::command]
pub(crate) async fn install_update(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<(), PublicError> {
    payload::<Empty>(&window, &request)?;
    let _guard = local()?;
    let _lease = window.state::<Registry>().lease(None)?;
    let update = check(&window).await?.ok_or_else(failed)?;
    let bytes = timeout(
        Duration::from_secs(180),
        net::updater_bytes(update.download_url.as_str(), MAX),
    )
    .await
    .map_err(|_| failed())??;
    // Em 2.14.1 install verifica Ed25519 antes de extrair ou iniciar o NSIS.
    tauri::async_runtime::spawn_blocking(move || update.install(bytes))
        .await
        .map_err(|_| failed())?
        .map_err(|_| failed())
}

#[test]
fn package_url_is_bound_to_origin_arch_and_version() {
    let url = format!("{BASE}Tucano-Cobblemon-0.1.0-beta.1-x64-setup.exe");
    assert!(allowed(&url, "0.1.0-beta.1"));
    for bad in [
        url.replace("workers.dev", "workers.dev.evil"),
        url.replace("https:", "http:"),
        url.replace("x64", "arm"),
        format!("{url}?redirect"),
        url.replace("beta.1", "beta.2"),
    ] {
        assert!(!allowed(&bad, "0.1.0-beta.1"));
    }
}
