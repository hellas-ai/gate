//! Native desktop interactions for browser login and private access files.
use crate::error::{ApiError, ApiResult};

#[tauri::command]
pub async fn open_codex_page(app: tauri::AppHandle, code: Option<String>) -> ApiResult<()> {
    #[cfg(target_os = "macos")]
    {
        let code = code
            .map(std::ffi::CString::new)
            .transpose()
            .map_err(ApiError::internal)?;
        mac::on_main(&app, move || {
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

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use base64::Engine as _;
    use std::{
        ffi::{CStr, c_char, c_void},
        path::PathBuf,
    };
    use tauri::Manager as _;
    use tokio::sync::oneshot;
    use zeroize::Zeroizing;

    type SaveReply = Option<PathBuf>;
    unsafe extern "C" {
        pub fn hellas_gate_open_codex_page(code: *const c_char) -> bool;
        fn hellas_gate_access_save_panel(
            context: *mut c_void,
            complete: extern "C" fn(*mut c_void, *const c_char),
        );
        fn hellas_gate_share_access(window: *mut c_void, bytes: *const u8, length: usize) -> bool;
    }

    pub async fn on_main<R: Send + 'static>(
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

    pub async fn save(encoded: String) -> ApiResult<bool> {
        let bytes = decode(encoded)?;
        let (send, receive) = oneshot::channel::<SaveReply>();
        // AppKit dispatches to the main queue and takes the sender until completion.
        unsafe { hellas_gate_access_save_panel(Box::into_raw(Box::new(send)).cast(), save_result) };
        let Some(path) = receive.await.map_err(ApiError::internal)? else {
            return Ok(false);
        };
        if path.extension().and_then(|extension| extension.to_str()) != Some("access") {
            return Err(ApiError::new(
                "save",
                "Choose a filename ending in .access.",
            ));
        }
        hellas_private::write_secret_file(&path, ".access-writing", &bytes)
            .map_err(ApiError::internal)?;
        Ok(true)
    }

    pub async fn share(app: &tauri::AppHandle, encoded: String) -> ApiResult<bool> {
        let bytes = decode(encoded)?;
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

    fn decode(encoded: String) -> ApiResult<Zeroizing<Vec<u8>>> {
        let encoded = Zeroizing::new(encoded);
        if encoded.len() > hellas_sdk::access_bundle::MAX_ACCESS_BUNDLE_BYTES * 2 {
            return Err(ApiError::new("access", "The access file is too large."));
        }
        base64::engine::general_purpose::STANDARD
            .decode(encoded.as_bytes())
            .map(Zeroizing::new)
            .map_err(ApiError::internal)
    }
}

#[tauri::command]
pub async fn save_access_file(encoded: String) -> ApiResult<bool> {
    #[cfg(target_os = "macos")]
    {
        mac::save(encoded).await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = encoded;
        Err(ApiError::new(
            "platform",
            "The native save panel is available on macOS.",
        ))
    }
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
