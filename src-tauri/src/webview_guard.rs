/*! © 2026 HP Media (hpvn.media) — HP Screen. Bảo lưu mọi quyền. HP không có đại lý khác, không hợp tác với đơn vị nào, mọi sao chép đều là vi phạm. */
//! Recovers when WebView2, the Windows component that draws every HP Screen window, dies.
//!
//! WebView2 runs in processes of its own. When one ends (graphics driver reset, low memory, a
//! cleaning tool), the window it drew stays on screen, empty: the compact bar turns into a white
//! strip above everything else. Nothing in Tauri reacts to that, so it is done here:
//! - only the page's process ended: the page is loaded again;
//! - the whole browser ended: no window can be drawn any more, so they are hidden at once and
//!   HP Screen restarts, showing again what was on screen. Recording, exporting and speech
//!   recognition do not need WebView2, so the restart waits for them.
use crate::{edit_cmds, paths, shell, subs_cmds};
use crate::commands::AppState;
use hp_core::state::RecState;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, WebviewWindow};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, ICoreWebView2,
};
use webview2_com::ProcessFailedEventHandler;

/// A restart never comes sooner than this after the start, so a PC where WebView2 keeps failing
/// does not see HP Screen flash open and closed without end.
const MIN_UPTIME: Duration = Duration::from_secs(30);
/// A page that dies again this soon after being reloaded needs the restart.
const RELOAD_GAP: Duration = Duration::from_secs(10);

static STARTED: OnceLock<Instant> = OnceLock::new();
/// The browser is gone: windows must stay hidden until the restart.
static DEAD: AtomicBool = AtomicBool::new(false);

pub fn is_dead() -> bool {
    DEAD.load(Ordering::SeqCst)
}

/// What was on screen, carried over the restart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    Main,
    /// The compact bar, with its position.
    Compact(i32, i32),
    Tray,
}

impl View {
    fn to_text(self) -> String {
        match self {
            View::Main => "main".into(),
            View::Compact(x, y) => format!("compact {x} {y}"),
            View::Tray => "tray".into(),
        }
    }

    fn parse(text: &str) -> Option<View> {
        let mut words = text.split_whitespace();
        match words.next()? {
            "main" => Some(View::Main),
            "tray" => Some(View::Tray),
            "compact" => Some(View::Compact(words.next()?.parse().ok()?, words.next()?.parse().ok()?)),
            _ => None,
        }
    }
}

fn view_file(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_local_data_dir().ok()?.join("restore-view.txt"))
}

/// What to show after a restart made here; `None` on a normal start.
pub fn take_saved_view(app: &AppHandle) -> Option<View> {
    let file = view_file(app)?;
    let text = std::fs::read_to_string(&file).ok()?;
    let _ = std::fs::remove_file(&file);
    View::parse(&text)
}

/// Watches the processes behind a window that lives as long as the app.
pub fn watch(window: &WebviewWindow) {
    STARTED.get_or_init(Instant::now);
    let app = window.app_handle().clone();
    let label = window.label().to_string();
    let _ = window.with_webview(move |webview| {
        let mut last_reload: Option<Instant> = None;
        let log_app = app.clone();
        let handler = ProcessFailedEventHandler::create(Box::new(move |sender, args| {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            if let Some(args) = args {
                // SAFETY: the out pointer is valid for the call.
                unsafe { args.ProcessFailedKind(&mut kind)? };
            }
            paths::log_error(&app, &format!("WebView2 process failed in window {label}: kind {}", kind.0));
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                restart_when_free(&app);
            } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                let again = last_reload.is_some_and(|t| t.elapsed() < RELOAD_GAP);
                last_reload = Some(Instant::now());
                if again || !reload(sender) {
                    restart_when_free(&app);
                }
            }
            Ok(())
        }));
        let mut token = 0;
        // SAFETY: called on the window's own thread; WebView2 keeps the handler alive.
        let added = unsafe { webview.controller().CoreWebView2().and_then(|core| core.add_ProcessFailed(&handler, &mut token)) };
        if let Err(e) = added {
            paths::log_error(&log_app, &format!("Cannot watch WebView2: {e}"));
        }
    });
}

fn reload(core: Option<ICoreWebView2>) -> bool {
    // SAFETY: WebView2 calls the handler on the window's own thread.
    core.is_some_and(|core| unsafe { core.Reload() }.is_ok())
}

fn busy(app: &AppHandle) -> bool {
    app.try_state::<AppState>().is_some_and(|s| s.recorder.status().state != RecState::Idle)
        || app.try_state::<edit_cmds::ExportState>().is_some_and(|s| s.busy())
        || app.try_state::<subs_cmds::AsrState>().is_some_and(|s| s.busy())
}

fn restart_when_free(app: &AppHandle) {
    // Every watched window reports the same failure.
    if DEAD.swap(true, Ordering::SeqCst) {
        return;
    }
    let view = shell::current_view(app);
    paths::log_diag(app, &format!("WebView2 ended while showing {view:?}"));
    for window in app.webview_windows().values() {
        let _ = window.hide();
    }
    let app = app.clone();
    std::thread::spawn(move || {
        while busy(&app) || STARTED.get().is_some_and(|t| t.elapsed() < MIN_UPTIME) {
            std::thread::sleep(Duration::from_millis(500));
        }
        if let Some(file) = view_file(&app) {
            let _ = std::fs::write(file, view.to_text());
        }
        paths::log_error(&app, "Restarting because WebView2 ended");
        app.restart();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_survives_the_restart_file() {
        for view in [View::Main, View::Tray, View::Compact(-1200, 40)] {
            assert_eq!(View::parse(&view.to_text()), Some(view));
        }
    }

    #[test]
    fn a_damaged_restart_file_means_a_normal_start() {
        for text in ["", "compact", "compact 1", "compact a b", "other"] {
            assert_eq!(View::parse(text), None);
        }
    }
}
