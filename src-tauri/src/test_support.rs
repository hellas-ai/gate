//! The commonware runtime context Gate's tests run against.
#![allow(clippy::unwrap_used, clippy::expect_used)]

/// A context of the real commonware tokio runtime; it does not simulate time.
/// The runtime starts once per test process on its own thread and is never
/// dropped, so no context outlives it. Timers armed through a context run on
/// the caller's tokio runtime, so a paused tokio clock still governs them.
pub(crate) fn context() -> commonware_runtime::tokio::Context {
    use commonware_runtime::{Runner as _, Supervisor as _};
    static ROOT: std::sync::OnceLock<commonware_runtime::tokio::Context> =
        std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        let (sender, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            commonware_runtime::tokio::Runner::default().start(|context| async move {
                sender
                    .send(context)
                    .expect("the test is waiting for its context");
                std::future::pending::<()>().await;
            });
        });
        received.recv().expect("the test runtime started")
    })
    .child("test")
}

/// The current time of [`context`]'s clock.
pub(crate) fn now() -> hellas_auth::authority::UnixMillis {
    crate::control::now(&context())
}
