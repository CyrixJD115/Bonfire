//! Desktop notifications. On Linux they carry buttons ("Resolve", "Review") that open the
//! matching window; elsewhere they are plain.

use tokio::sync::mpsc::UnboundedSender;

use crate::tray::Action;

/// Show a notification; `button` adds one action that sends `Action` back to the app.
pub fn show(title: &str, body: &str, button: Option<(&str, Action)>, tx: &UnboundedSender<Action>) {
    let (title, body) = (title.to_string(), body.to_string());
    let button = button.map(|(l, a)| (l.to_string(), a));
    let tx = tx.clone();
    // Waiting for a click blocks: give every notification its own small thread.
    std::thread::spawn(move || {
        let mut n = notify_rust::Notification::new();
        n.appname("Bonfire").summary(&title).body(&body).icon("bonfire");
        #[cfg(target_os = "linux")]
        {
            n.action("default", "Open");
            if let Some((label, _)) = &button {
                n.action("button", label);
            }
            match n.show() {
                Ok(handle) => handle.wait_for_action(|a| match a {
                    "button" => {
                        if let Some((_, act)) = &button {
                            let _ = tx.send(*act);
                        }
                    }
                    "default" => {
                        let _ = tx.send(button.as_ref().map_or(Action::Panel, |b| b.1));
                    }
                    _ => {}
                }),
                Err(e) => tracing::debug!("notification failed: {e}"),
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (&button, &tx);
            if let Err(e) = n.show() {
                tracing::debug!("notification failed: {e}");
            }
        }
    });
}
