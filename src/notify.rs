//! Windows notifications when a channel goes live.

use std::sync::mpsc;

use anyhow::Result;

use crate::{target::Target, twitch::LiveStream};

/// Shows a notification; clicking it sends the channel to `clicked`.
#[cfg(windows)]
pub fn live(stream: &LiveStream, clicked: &mpsc::Sender<Target>) -> Result<()> {
    use anyhow::Context;
    use tauri_winrt_notification::{Sound, Toast};

    const APP_ID: &str = "stream-tui";
    // Windows shows notifications only for known apps; this names ours.
    let (key, _) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .create_subkey(format!(r"Software\Classes\AppUserModelId\{APP_ID}"))
        .context("cannot register for notifications")?;
    key.set_value("DisplayName", &"stream")?;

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

#[cfg(not(windows))]
pub fn live(_: &LiveStream, _: &mpsc::Sender<Target>) -> Result<()> {
    anyhow::bail!("notifications are only supported on Windows")
}
