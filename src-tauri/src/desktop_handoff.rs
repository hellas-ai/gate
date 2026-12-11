//! Native desktop interactions for browser login and private access files.
use crate::error::{ApiError, ApiResult};
use std::path::PathBuf;
use tauri::Manager as _;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use tokio::sync::oneshot;

#[tauri::command]
pub async fn open_codex_page(app: tauri::AppHandle, code: Option<String>) -> ApiResult<()> {
    #[cfg(target_os = "macos")]
    {
        let code = code
            .map(std::ffi::CString::new)
            .transpose()
            .map_err(ApiError::internal)?;
        on_main(&app, move || {
            // The optional UTF-8 string lives until the AppKit call returns.
            let opened = unsafe {
                mac::hellas_gate_open_codex_page(
                    code.as_ref().map_or(std::ptr::null(), |code| code.as_ptr()),
                )
            };
            opened.then_some(()).ok_or_else(|| {
                ApiError::new("browser", "Gate could not open the OpenAI sign-in page.")
            })
        })
        .await?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, code);
        let url = "https://auth.openai.com/codex/device";
        #[cfg(target_os = "windows")]
        let mut command = {
            let mut command = std::process::Command::new("rundll32");
            command.arg("url.dll,FileProtocolHandler");
            command
        };
        #[cfg(not(target_os = "windows"))]
        let mut command = std::process::Command::new("xdg-open");
        command.arg(url).spawn().map_err(|_| {
            ApiError::new("browser", "Gate could not open the OpenAI sign-in page.")
        })?;
        Ok(())
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
async fn on_main<R: Send + 'static>(
    app: &tauri::AppHandle,
    action: impl FnOnce() -> R + Send + 'static,
) -> ApiResult<R> {
    let (send, receive) = oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = send.send(action());
    })
    .map_err(ApiError::internal)?;
    receive.await.map_err(ApiError::internal)
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use std::ffi::{CStr, c_char, c_void};

    type SaveReply = Option<PathBuf>;
    unsafe extern "C" {
        pub fn hellas_gate_open_codex_page(code: *const c_char) -> bool;
        fn hellas_gate_access_save_panel(
            context: *mut c_void,
            complete: extern "C" fn(*mut c_void, *const c_char),
        );
        fn hellas_gate_share_access(window: *mut c_void, bytes: *const u8, length: usize) -> bool;
    }

    extern "C" fn save_result(context: *mut c_void, path: *const c_char) {
        use std::os::unix::ffi::OsStrExt as _;
        // The panel calls back exactly once, including on cancellation.
        let send = unsafe { Box::from_raw(context.cast::<oneshot::Sender<SaveReply>>()) };
        let path = (!path.is_null()).then(|| {
            let bytes = unsafe { CStr::from_ptr(path) }.to_bytes();
            PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
        });
        let _ = send.send(path);
    }

    pub async fn save_path(_app: &tauri::AppHandle) -> ApiResult<SaveReply> {
        let (send, receive) = oneshot::channel::<SaveReply>();
        // AppKit dispatches to the main queue and takes the sender until completion.
        unsafe { hellas_gate_access_save_panel(Box::into_raw(Box::new(send)).cast(), save_result) };
        receive.await.map_err(ApiError::internal)
    }

    pub async fn share(app: &tauri::AppHandle, encoded: String) -> ApiResult<bool> {
        let bytes = crate::contacts::decode_access_file(&zeroize::Zeroizing::new(encoded))
            .map_err(ApiError::internal)?;
        let window = app
            .get_webview_window("main")
            .ok_or_else(|| ApiError::new("share", "The Gate window is unavailable."))?;
        on_main(app, move || {
            let window = window.ns_window().map_err(ApiError::internal)?;
            // The window stays alive on the main thread and the picker writes
            // a private temporary file before returning.
            if unsafe { hellas_gate_share_access(window, bytes.as_ptr(), bytes.len()) } {
                Ok(true)
            } else {
                Err(ApiError::new(
                    "share",
                    "Gate could not open the macOS share menu.",
                ))
            }
        })
        .await?
    }
}

#[cfg(target_os = "macos")]
use mac::save_path;

#[cfg(target_os = "linux")]
async fn save_path(app: &tauri::AppHandle) -> ApiResult<Option<PathBuf>> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| ApiError::new("save", "The Gate window is unavailable."))?;
    on_main(app, move || {
        use gtk::prelude::*;
        let parent = window.gtk_window().map_err(ApiError::internal)?;
        let dialog = gtk::FileChooserNative::new(
            Some("Save device access"),
            Some(&parent),
            gtk::FileChooserAction::Save,
            Some("Save"),
            Some("Cancel"),
        );
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Hellas access"));
        filter.add_pattern("*.access");
        dialog.add_filter(filter);
        dialog.set_current_name("hellas.access");
        dialog.set_do_overwrite_confirmation(true);
        let accepted = dialog.run() == gtk::ResponseType::Accept;
        Ok(accepted.then(|| dialog.filename()).flatten())
    })
    .await?
}

#[cfg(target_os = "windows")]
async fn save_path(app: &tauri::AppHandle) -> ApiResult<Option<PathBuf>> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| ApiError::new("save", "The Gate window is unavailable."))?;
    Ok(rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Save device access")
        .set_file_name("hellas.access")
        .add_filter("Hellas access", &["access"])
        .save_file()
        .await
        .map(|file| file.path().to_path_buf()))
}

#[tauri::command]
pub async fn save_access_file(app: tauri::AppHandle, encoded: String) -> ApiResult<bool> {
    let encoded = zeroize::Zeroizing::new(encoded);
    let Some(path) = save_path(&app).await? else {
        return Ok(false);
    };
    crate::contacts::write_access_file(&path, &encoded).map_err(ApiError::internal)?;
    Ok(true)
}

#[tauri::command]
pub async fn show_access_share_menu(app: tauri::AppHandle, encoded: String) -> ApiResult<bool> {
    #[cfg(target_os = "macos")]
    {
        mac::share(&app, encoded).await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, encoded);
        Err(ApiError::new(
            "platform",
            "The native share menu is available on macOS.",
        ))
    }
}
