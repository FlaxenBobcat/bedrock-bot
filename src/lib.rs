/// Whether a text (mostly the name of a block or an item) matches a pattern.
#[macro_export]
macro_rules! name_is {
    ($text:expr, $pattern:expr) => {{
        static PATTERN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new($pattern).expect("a valid pattern"));
        PATTERN.is_match($text)
    }};
}

/// Writes a file in one go, so that nobody ever finds half of it.
pub fn replace_file(file: &std::path::Path, text: impl AsRef<[u8]>) -> std::io::Result<()> {
    let new = file.with_added_extension("new");
    std::fs::write(&new, text)?;
    std::fs::rename(new, file)
}

/// What a program needs before anything else, whichever part of this it runs.
pub fn start_up() {
    keep_precise_time();
    mistake::keep_account();
    str0m::crypto::from_feature_flags().install_process_default();
}

/// Windows wakes sleepers up to 16 ms late unless asked to be more precise. A tick has only 50.
#[cfg(windows)]
fn keep_precise_time() {
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn timeBeginPeriod(period: u32) -> u32;
    }
    // SAFETY: it takes a plain number, and lasts until the program ends.
    unsafe { timeBeginPeriod(1) };
}

#[cfg(not(windows))]
fn keep_precise_time() {}

/// Waits until someone presses Ctrl+C, closes the window or stops the container.
#[cfg(windows)]
pub async fn told_to_end() {
    use tokio::signal::windows;
    let (Ok(mut close), Ok(mut shutdown)) = (windows::ctrl_close(), windows::ctrl_shutdown()) else { return std::future::pending().await };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = close.recv() => {}
        _ = shutdown.recv() => {}
    }
}

#[cfg(not(windows))]
pub async fn told_to_end() {
    use tokio::signal::unix::{SignalKind, signal};
    let Ok(mut stop) = signal(SignalKind::terminate()) else { return std::future::pending().await };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = stop.recv() => {}
    }
}

pub mod alone;
#[cfg(windows)]
pub mod app;
pub mod bot;
pub mod console;
pub mod fleet;
pub mod game;
pub mod mistake;
pub mod net;
pub mod panel;
pub mod path;
pub mod pictures;
pub mod proto;
pub mod skin;
pub mod web;
