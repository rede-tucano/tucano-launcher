use super::{invalid, java::profile, local, payload};
use crate::{
    domain::contracts::{JobSnapshot, PublicError},
    infrastructure::{
        store::{pin_directory, unavailable, Paths},
        PROFILE_ID,
    },
    jobs::{error, Registry},
    launch::{
        runner::{self, Game, Instance, Status},
        OnLaunch, Preferences, Preset, Resolution,
    },
};
use serde::Deserialize;
use tauri::{ipc::Request, Emitter, Manager, State, WebviewWindow};

#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
struct Change {
    request: Update,
}
#[derive(Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
struct Update {
    profile_id: String,
    on_launch: OnLaunch,
    jvm_preset: Preset,
    resolution: Resolution,
    quick_play: bool,
}
#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
struct Open {
    request: Target,
}
#[derive(Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase", deny_unknown_fields)]
struct Target {
    profile_id: String,
    folder: Folder,
}
#[derive(Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase")]
enum Folder {
    Instance,
    Mods,
    Logs,
    CrashReports,
}
crate::strict::json_strings!(Folder);
crate::strict::json_objects!(Change, Update, Open, Target);

#[tauri::command]
pub(crate) async fn launch_prefs_get(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<Preferences, PublicError> {
    profile(&window, &request)?;
    let _local = local()?;
    Paths::app(window.app_handle())?
        .run(Preferences::load)
        .await
}
#[tauri::command]
pub(crate) async fn launch_prefs_set(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<Preferences, PublicError> {
    let u = payload::<Change>(&window, &request)?.request;
    if u.profile_id != PROFILE_ID {
        return Err(invalid());
    }
    let _local = local()?;
    let prefs = Preferences {
        on_launch: u.on_launch,
        jvm_preset: u.jvm_preset,
        resolution: u.resolution,
        quick_play: u.quick_play,
    };
    Paths::app(window.app_handle())?
        .run(move |s| prefs.save(s))
        .await
}
#[tauri::command]
pub(crate) async fn launch_game(
    window: WebviewWindow,
    request: Request<'_>,
    jobs: State<'_, Registry>,
) -> Result<JobSnapshot, PublicError> {
    profile(&window, &request)?;
    let guard = local()?;
    let app = window.app_handle().clone();
    let paths = Paths::app(&app)?;
    let events = app.clone();
    let job = jobs.reserve(move |s| {
        let _ = events.emit_to("main", "job-progress", s);
    })?;
    let initial = job.snapshot();
    tauri::async_runtime::spawn(async move {
        let result = tokio::spawn(runner::launch(app, paths, job.clone()))
            .await
            .unwrap_or_else(|_| {
                Err(error(
                    "launchFailed",
                    "Não foi possível iniciar o Minecraft.",
                ))
            });
        job.finish(result);
        drop(guard);
    });
    Ok(initial)
}
#[tauri::command]
pub(crate) fn game_status(
    window: WebviewWindow,
    request: Request<'_>,
    game: State<'_, Game>,
) -> Result<Status, PublicError> {
    profile(&window, &request)?;
    Ok(game.status())
}
#[tauri::command]
pub(crate) fn stop_game(
    window: WebviewWindow,
    request: Request<'_>,
    game: State<'_, Game>,
) -> Result<(), PublicError> {
    profile(&window, &request)?;
    game.stop();
    Ok(())
}
#[tauri::command]
pub(crate) async fn open_instance_folder(
    window: WebviewWindow,
    request: Request<'_>,
) -> Result<(), PublicError> {
    let target = payload::<Open>(&window, &request)?.request;
    if target.profile_id != PROFILE_ID {
        return Err(invalid());
    }
    let _guard = local()?;
    let instance = Instance::open(&Paths::app(window.app_handle())?.data)?;
    let dir = match target.folder {
        Folder::Instance => instance.dir.clone(),
        Folder::Mods => instance.dir.join("mods"),
        Folder::Logs => instance.dir.join("logs"),
        Folder::CrashReports => instance.dir.join("crash-reports"),
    };
    let _pin = pin_directory(&dir, true).map_err(unavailable)?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        let path: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: pasta local fixada, verbo e caminho UTF-16 terminados em NUL, sem argumentos.
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                windows_sys::core::w!("open"),
                path.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if result as isize > 32 {
            return Ok(());
        }
    }
    Err(unavailable(()))
}
