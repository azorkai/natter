//! Desktop notifications. Shown by the OS notification centre (toast on Windows, Notification
//! Center on macOS, a freedesktop daemon on Linux); they never raise or focus natter's window.

use crate::state::Notify;

/// Shows a notification on a short-lived thread so a slow notification daemon can't stall the UI.
pub fn show(n: &Notify) {
    let title = n.title.clone();
    let body = n.body.clone();
    std::thread::Builder::new()
        .name("natter-notify".into())
        .spawn(move || {
            let mut note = notify_rust::Notification::new();
            note.summary(&title).body(&body).appname("natter");
            if let Err(e) = note.show() {
                log::info!("notification not shown: {e}");
            }
        })
        .ok();
}
