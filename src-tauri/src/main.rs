#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![recursion_limit = "256"]

use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

use commonware_runtime::{Runner as _, Supervisor as _};
use hellas_gate::commands;
use hellas_gate::desktop_handoff;
use hellas_gate::state::AppState;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{Manager, WindowEvent};

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "hellas_gate=info".into()),
        )
        .init();
    let workers = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    // Hellas runs on the commonware runtime and takes its clock and timers
    // from a context of it. The root future runs on this (main) thread, which
    // the UI event loop needs; every other task runs on the runtime's workers.
    commonware_runtime::tokio::Runner::new(
        commonware_runtime::tokio::Config::new().with_worker_threads(workers),
    )
    .start(|context| async move {
        // Tauri's commands and tasks run on the same runtime, so the context
        // serves them too.
        tauri::async_runtime::set(tokio::runtime::Handle::current());
        run(context);
    });
}

/// Build and run the UI; returns only when the process exits.
fn run(context: commonware_runtime::tokio::Context) {
    let result = tauri::Builder::default()
        .setup(move |app| {
            let data_dir = match std::env::var_os("HELLAS_GATE_DATA_DIR") {
                Some(path) => {
                    let path = std::path::PathBuf::from(path);
                    if !path.is_absolute() {
                        return Err("HELLAS_GATE_DATA_DIR must be an absolute path".into());
                    }
                    path
                }
                None => app.path().app_data_dir()?,
            };
            create_private_directory(&data_dir)?;
            let state = Arc::new(AppState::open(&data_dir, context.child("gate"))?);
            app.manage(state.clone());

            #[cfg(target_os = "macos")]
            install_macos_menu(app)?;
            install_tray(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::startup_waits_for_keychain,
            desktop_handoff::open_codex_page,
            desktop_handoff::save_access_file,
            desktop_handoff::show_access_share_menu,
            commands::get_status,
            commands::export_contact_card,
            commands::frontend_debug,
            commands::save_listen_port,
            commands::retry_open,
            commands::restart_gate,
            commands::initialize_software,
            commands::initialize_native,
            commands::preview_apply,
            commands::apply_document,
            commands::set_quota,
            commands::get_quota,
            commands::discard_apply,
            commands::issue_admin_access,
            commands::rotate_gateway_key,
            commands::recover_owner,
            commands::bind_provider,
            commands::provider_view,
            commands::configure_provider,
            commands::begin_codex_login,
            commands::finish_codex_login,
            commands::cancel_codex_login,
            commands::forget_codex_login,
            commands::configure_resource,
            commands::set_provider,
            commands::set_gateway,
            commands::gateway_address,
            commands::list_gateway_keys,
            commands::issue_gateway_key,
            commands::reconcile_gateway_key,
            commands::revoke_gateway_key,
            commands::paid_provider,
            commands::save_paid_provider,
            commands::paid_acceptance_defaults,
            commands::configure_paid_serve,
            commands::run_request,
            commands::cancel_run,
            commands::list_contacts,
            commands::add_contact,
            commands::preview_encoded_contact,
            commands::add_encoded_contact,
            commands::list_shares,
            commands::share_access,
            commands::export_access,
            commands::import_access,
            commands::list_access,
            commands::revoke_share,
            commands::pause_allowance,
            commands::list_history,
            commands::delete_history,
            commands::clear_history,
        ])
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if let Err(error) = window.hide() {
                    tracing::warn!(%error, "failed to hide Gate window");
                }
            }
        })
        .build(tauri::generate_context!());
    let app = match result {
        Ok(app) => app,
        Err(error) => {
            tracing::error!(%error, "Gate failed");
            std::process::exit(1);
        }
    };
    // Tauri exit requests (including our Cmd-Q menu and tray) drain the host.
    // The second exit request, emitted after draining, is allowed through.
    let exit = Arc::new(AtomicU8::new(0));
    app.run(move |app, event| {
        #[cfg(target_os = "macos")]
        if matches!(&event, tauri::RunEvent::Reopen { .. }) && exit.load(Ordering::SeqCst) == 0 {
            show_main_window(app);
        }
        if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
            // Tauri cannot prevent restart. restart_gate drains state before
            // requesting it; keep that ordering in every restart call site.
            if code == Some(tauri::RESTART_EXIT_CODE) || exit.load(Ordering::SeqCst) == 2 {
                return;
            }
            api.prevent_exit();
            if exit
                .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return;
            }
            tracing::info!("Gate graceful shutdown requested");
            let app = app.clone();
            let state = app.state::<Arc<AppState>>().inner().clone();
            let exit = exit.clone();
            tauri::async_runtime::spawn(async move {
                let code = match state.shutdown().await {
                    Ok(_) => {
                        tracing::info!("Gate graceful shutdown completed");
                        code.unwrap_or(0)
                    }
                    Err(error) => {
                        tracing::error!(%error, "Gate shutdown failed");
                        1
                    }
                };
                exit.store(2, Ordering::SeqCst);
                app.exit(code);
            });
        }
    });
}

fn show_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Muda's predefined macOS Quit calls NSApplication.terminate directly,
/// bypassing Tauri ExitRequested. Use an ordinary action to enter our drain.
#[cfg(target_os = "macos")]
fn install_macos_menu(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{PredefinedMenuItem, Submenu};
    let menu = Menu::default(app.handle())?;
    // Keep Tauri's Edit/View/Window/Help menus and replace its application menu.
    menu.remove_at(0)?;
    let application = Submenu::with_items(
        app,
        "Hellas Gate",
        true,
        &[
            &PredefinedMenuItem::about(app, Some("About Hellas Gate"), None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::services(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::hide(app, None)?,
            &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "gate-quit", "Quit Hellas Gate", true, Some("Cmd+Q"))?,
        ],
    )?;
    menu.insert(&application, 0)?;
    app.set_menu(menu)?;
    app.on_menu_event(|app, event| {
        if event.id().as_ref() == "gate-quit" {
            app.exit(0);
        }
    });
    Ok(())
}

fn install_tray(app: &mut tauri::App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Gate", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;
    let mut tray = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("Hellas Gate")
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_main_window(app),
            "quit" => app.exit(0),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Mode 0700 on Unix; on Windows an owner-only DACL that everything Gate
/// writes inside (identities, history, the gateway credential) inherits.
fn create_private_directory(path: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    hellas_private::restrict_directory(path)
}
