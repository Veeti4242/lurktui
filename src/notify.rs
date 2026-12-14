//! Notifications when a channel goes live.

use std::sync::mpsc;

use anyhow::Result;

use crate::{target::Target, twitch::LiveStream};

/// Shows a notification; clicking it sends the channel to `clicked`.
#[cfg(windows)]
pub fn live(stream: &LiveStream, clicked: &mpsc::Sender<Target>) -> Result<()> {
    use anyhow::Context;
    use tauri_winrt_notification::{Sound, Toast};

    const APP_ID: &str = "lurktui";
    // Windows shows notifications only for known apps; this names ours.
    let (key, _) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .create_subkey(format!(r"Software\Classes\AppUserModelId\{APP_ID}"))
        .context("cannot register for notifications")?;
    key.set_value("DisplayName", &"lurktui")?;

    let target = Target::twitch(&stream.login)?;
    let clicked = clicked.clone();
    Toast::new(APP_ID)
        .title(&format!("{} is live", stream.name))
        .text1(&stream.title)
        .text2(&stream.game)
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
pub fn live(stream: &LiveStream, clicked: &mpsc::Sender<Target>) -> Result<()> {
    use std::{
        process::{Command, Stdio},
        thread,
    };

    use anyhow::Context;

    let target = Target::twitch(&stream.login)?;
    let clicked = clicked.clone();
    // The text may hold markup, which strangers should not write.
    let text = format!("{}\n{}", stream.title, stream.game)
        .replace('&', "&amp;")
        .replace('<', "&lt;");
    let child = Command::new("notify-send")
        .args(["--app-name=lurktui", "--action=default=Watch", "--"])
        .arg(format!("{} is live", stream.name))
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
