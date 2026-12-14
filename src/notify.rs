//! Notifications when a channel goes live.

use std::sync::mpsc;

use anyhow::Result;

use crate::target::Target;

/// What has gone live.
#[derive(Debug, Clone, PartialEq)]
pub struct News {
    pub target: Target,
    pub name: String,
    pub title: String,
    pub category: String,
}

/// Shows a notification; clicking it sends the channel to `clicked`.
#[cfg(windows)]
pub fn live(news: &News, clicked: &mpsc::Sender<Target>) -> Result<()> {
    use anyhow::Context;
    use tauri_winrt_notification::{Sound, Toast};

    const APP_ID: &str = "lurktui";
    // Windows shows notifications only for known apps; this names ours.
    let (key, _) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .create_subkey(format!(r"Software\Classes\AppUserModelId\{APP_ID}"))
        .context("cannot register for notifications")?;
    key.set_value("DisplayName", &"lurktui")?;

    let target = news.target.clone();
    let clicked = clicked.clone();
    Toast::new(APP_ID)
        .title(&format!("{} is live", news.name))
        .text1(&news.title)
        .text2(&news.category)
        .sound(Some(Sound::Default))
        .on_activated(move |_| {
            let _ = clicked.send(target.clone());
            Ok(())
        })
        .show()
        .context("cannot show a notification")
}

/// `notify-send` is on most desktops, and tells when the notification is clicked.
#[cfg(not(windows))]
pub fn live(news: &News, clicked: &mpsc::Sender<Target>) -> Result<()> {
    use std::{
        process::{Command, Stdio},
        thread,
    };

    use anyhow::Context;

    let target = news.target.clone();
    let clicked = clicked.clone();
    // The text may hold markup, which strangers should not write.
    let text = format!("{}\n{}", news.title, news.category)
        .replace('&', "&amp;")
        .replace('<', "&lt;");
    let child = Command::new("notify-send")
        .args(["--app-name=lurktui", "--action=default=Watch", "--"])
        .arg(format!("{} is live", news.name))
        .arg(text)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot run notify-send")?;
    // It runs until the notification is clicked or gone.
    thread::spawn(move || {
        if child
            .wait_with_output()
            .is_ok_and(|o| o.stdout.starts_with(b"default"))
        {
            let _ = clicked.send(target);
        }
    });
    Ok(())
}
