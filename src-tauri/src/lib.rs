mod adapters;
mod application;
pub mod domain;
mod heads;
mod infrastructure;
mod jobs;
mod launch;
mod memory;
mod runtime;
mod session;
mod slp;
mod strict;
mod sync;

use anyhow::Context;

pub fn run() -> anyhow::Result<()> {
    let profile = infrastructure::load_profile()?;
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            use tauri::Manager;
            let session = session::Instance::acquire(&app.path().app_data_dir()?)
                .context("Launcher já aberto ou diretório de dados indisponível.")?;
            sync::recover(&app.path().app_data_dir()?)
                .map_err(|_| anyhow::anyhow!("Falha ao recuperar a atualização do pack."))?;
            app.manage(session);
            heads::startup(app.handle());
            // Se a WebView falhar antes do primeiro paint, a janela ainda deve aparecer.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                if let Some(window) = handle.get_webview_window("main") {
                    if matches!(window.is_visible(), Ok(false))
                        && matches!(window.is_minimized(), Ok(false))
                    {
                        let _ = window.show();
                    }
                }
            });
            Ok(())
        })
        .manage(launch::runner::Game::default())
        .on_window_event(|window, event| {
            use tauri::Manager;
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.state::<launch::runner::Game>().close_requested() {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .manage(profile)
        .manage(jobs::Registry::default())
        .manage(application::accounts::Logins::default())
        .invoke_handler(tauri::generate_handler![
            adapters::tauri::accounts::list_accounts,
            adapters::tauri::accounts::save_offline_account,
            adapters::tauri::accounts::select_account,
            adapters::tauri::accounts::remove_account,
            adapters::tauri::accounts::start_microsoft_login,
            adapters::tauri::accounts::microsoft_login_status,
            adapters::tauri::accounts::open_microsoft_login,
            adapters::tauri::accounts::cancel_microsoft_login,
            adapters::tauri::accounts::refresh_account,
            adapters::tauri::profile_snapshot,
            adapters::tauri::open_discord,
            adapters::tauri::open_gitbook,
            adapters::tauri::pack::list_installed_mods,
            adapters::tauri::updater::check_update,
            adapters::tauri::updater::install_update,
            adapters::tauri::launch::launch_game,
            adapters::tauri::launch::launch_prefs_get,
            adapters::tauri::launch::launch_prefs_set,
            adapters::tauri::launch::game_status,
            adapters::tauri::launch::stop_game,
            adapters::tauri::launch::open_instance_folder,
            adapters::tauri::clear_cache,
            adapters::tauri::delete_all_local_data,
            adapters::tauri::java::runtime_status,
            adapters::tauri::pack::sync_status,
            adapters::tauri::pack::check_modpack,
            adapters::tauri::pack::sync_modpack,
            adapters::tauri::java::install_java21,
            adapters::tauri::java::active_job,
            adapters::tauri::java::cancel_job,
            memory::memory_limits,
            memory::set_memory,
            memory::set_heads_enabled,
            slp::server_status,
            heads::player_head
        ])
        .run(tauri::generate_context!())
        .context("Não foi possível abrir o launcher.")
}
