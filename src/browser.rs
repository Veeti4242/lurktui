//! The browser extension: installs it, and answers it when the browser starts
//! this program for a message ("native messaging").

use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{Read, Write},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::json;

use crate::{
    chat, extras,
    launch::{Launch, Status},
    store::{self, Config, State},
    target::{Chat, Target},
};

/// Follows from the `key` in the extension's manifest.
const ORIGIN: &str = "chrome-extension://gfngojbbilhnihimnciepgklbebldjcn/";
/// As in `background.js`.
const HOST: &str = "lurktui";
const FILES: &[(&str, &[u8])] = &[
    (
        "manifest.json",
        include_bytes!("../extension/manifest.json"),
    ),
    (
        "background.js",
        include_bytes!("../extension/background.js"),
    ),
    ("icon16.png", include_bytes!("../extension/icon16.png")),
    ("icon32.png", include_bytes!("../extension/icon32.png")),
    ("icon48.png", include_bytes!("../extension/icon48.png")),
    ("icon128.png", include_bytes!("../extension/icon128.png")),
];

#[derive(Deserialize)]
struct Request {
    url: String,
    /// Add it to the user's list instead of opening it.
    #[serde(default)]
    add: bool,
}

/// `stream extension`: writes the extension and tells the browsers about this program.
pub fn install() -> Result<()> {
    let dir = store::local_dir()?;
    let extension = dir.join("extension");
    fs::create_dir_all(&extension)?;
    for (name, content) in FILES {
        fs::write(extension.join(name), content)
            .with_context(|| format!("cannot write {name} to {}", extension.display()))?;
    }
    let manifest = dir.join("native-host.json");
    let program = std::env::current_exe().context("cannot tell where this program is")?;
    let content = json!({
        "name": HOST,
        "description": "Opens livestreams in mpv",
        "path": program,
        "type": "stdio",
        "allowed_origins": [ORIGIN],
    });
    fs::write(&manifest, serde_json::to_string_pretty(&content)?)?;
    register(manifest.as_os_str())?;

    println!("The extension is in");
    println!("  {}", extension.display());
    println!();
    println!("To add it to Opera, Chrome, Edge or Brave:");
    println!("  1. Open the extensions page (Ctrl+Shift+E in Opera, or chrome://extensions)");
    println!("  2. Turn on Developer mode");
    println!("  3. Load unpacked, and choose the folder above");
    println!();
    println!("If it is there already, press its reload button.");
    Ok(())
}

#[cfg(windows)]
fn register(manifest: &OsStr) -> Result<()> {
    // Opera and Brave read Chrome's entry.
    for browser in ["Google\\Chrome", "Microsoft\\Edge", "Chromium"] {
        winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .create_subkey(format!("Software\\{browser}\\NativeMessagingHosts\\{HOST}"))
            .and_then(|(key, _)| key.set_value("", &manifest))
            .context("cannot register with the browsers")?;
    }
    Ok(())
}

/// Each browser has a folder of its own, which is there once it has been used.
#[cfg(not(windows))]
fn register(manifest: &OsStr) -> Result<()> {
    let config = dirs::config_dir().context("no settings folder")?;
    let mut found = false;
    for browser in [
        "google-chrome",
        "chromium",
        "BraveSoftware/Brave-Browser",
        "microsoft-edge",
        "opera",
        "vivaldi",
    ] {
        let dir = config.join(browser);
        if dir.is_dir() {
            let hosts = dir.join("NativeMessagingHosts");
            fs::create_dir_all(&hosts)?;
            fs::copy(manifest, hosts.join(format!("{HOST}.json")))
                .context("cannot register with the browsers")?;
            found = true;
        }
    }
    if !found {
        bail!("no supported browser was found; start it once, then run this again");
    }
    Ok(())
}

/// Whether the browser started this program for the extension.
pub fn is_caller(first_argument: Option<&OsStr>) -> bool {
    first_argument.is_some_and(|a| a == ORIGIN)
}

/// Opens or adds the stream the extension asks for, and answers once it plays
/// or is in the list.
pub fn serve() -> Result<()> {
    let (mut input, mut output) = take_pipes()?;
    let done = read(&mut input).and_then(|request| {
        let target = Target::parse(&request.url)?;
        if request.add {
            add(&target)
        } else {
            open(&target)
        }
    });
    let answer = match done {
        Ok(()) => json!({ "done": true }),
        Err(e) => json!({ "error": format!("{e:#}") }),
    };
    write(&mut output, &answer)
}

/// Twitch channels become favourites, the others extras.
fn add(target: &Target) -> Result<()> {
    if let Chat::Twitch(login) = &target.chat {
        return State::update(|state| {
            if !state.favourites.contains(login) {
                state.favourites.push(login.clone());
            }
        })
        .map(drop);
    }
    extras::add(target, "").map(drop)
}

fn open(target: &Target) -> Result<()> {
    let config = Config::load()?;
    let mut launch = Launch::start(target, &State::load()?.playback(target, &config))?;
    loop {
        match launch.status() {
            Status::Opening(_) => thread::sleep(Duration::from_millis(100)),
            Status::Failed(reason) => bail!("{}: {reason}", target.label),
            Status::Playing | Status::Closed | Status::Ended => break,
        }
    }
    if config.open_chat {
        chat::open(target, &config.chat)?;
    }
    Ok(())
}

/// A message is its length in 4 bytes, then JSON.
fn read(input: &mut impl Read) -> Result<Request> {
    let mut length = [0; 4];
    input.read_exact(&mut length)?;
    let length = u32::from_ne_bytes(length);
    if length > 100_000 {
        bail!("the message from the browser is too long");
    }
    let mut text = Vec::new();
    input.take(length.into()).read_to_end(&mut text)?;
    serde_json::from_slice(&text).context("cannot read the message from the browser")
}

fn write(output: &mut impl Write, answer: &serde_json::Value) -> Result<()> {
    let text = answer.to_string();
    output.write_all(&u32::try_from(text.len())?.to_ne_bytes())?;
    output.write_all(text.as_bytes())?;
    Ok(output.flush()?)
}

/// Takes the pipes to the browser away from this program's standard input and
/// output, so the player and the chat do not get them too.
#[cfg(windows)]
fn take_pipes() -> Result<(File, File)> {
    use std::{io, os::windows::io::AsHandle, ptr};
    use windows_sys::Win32::{
        Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation},
        System::Console::{GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle},
    };

    let input = io::stdin().as_handle().try_clone_to_owned()?;
    let output = io::stdout().as_handle().try_clone_to_owned()?;
    for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE] {
        // SAFETY: plain calls on this process's own standard handles. They are
        // not closed, and nothing else uses them at this point.
        unsafe {
            SetHandleInformation(GetStdHandle(id), HANDLE_FLAG_INHERIT, 0);
            SetStdHandle(id, ptr::null_mut());
        }
    }
    Ok((input.into(), output.into()))
}

#[cfg(not(windows))]
fn take_pipes() -> Result<(File, File)> {
    use std::{
        io,
        os::fd::{AsFd, AsRawFd},
    };

    // The copies are closed in programs that are started later.
    let input = io::stdin().as_fd().try_clone_to_owned()?;
    let output = io::stdout().as_fd().try_clone_to_owned()?;
    let null = File::options().read(true).write(true).open("/dev/null")?;
    for id in [libc::STDIN_FILENO, libc::STDOUT_FILENO] {
        // SAFETY: both are open, and nothing else uses them at this point.
        if unsafe { libc::dup2(null.as_raw_fd(), id) } < 0 {
            return Err(io::Error::last_os_error().into());
        }
    }
    Ok((input.into(), output.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages() {
        let mut message = 27_u32.to_ne_bytes().to_vec();
        message.extend(br#"{"url":"https://a.b/c?d=1"}"#);
        message.extend(b"left over");
        let request = read(&mut &message[..]).unwrap();
        assert_eq!(
            (request.url.as_str(), request.add),
            ("https://a.b/c?d=1", false)
        );
        assert!(read(&mut &message[..10]).is_err());
        assert!(read(&mut &[0xff_u8; 8][..]).is_err());

        let mut out = Vec::new();
        write(&mut out, &json!({ "error": "é" })).unwrap();
        assert_eq!(out[..4], 14_u32.to_ne_bytes());
        assert_eq!(&out[4..], r#"{"error":"é"}"#.as_bytes());
    }

    #[test]
    fn only_the_extension_is_answered() {
        assert!(is_caller(Some(OsStr::new(ORIGIN))));
        assert!(!is_caller(Some(OsStr::new("chrome-extension://other/"))));
        assert!(!is_caller(None));
    }
}
