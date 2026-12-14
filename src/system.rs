//! What differs between Windows and Linux: starting and stopping programs,
//! mpv's control pipe, and where the Twitch login is kept.

use std::{
    path::PathBuf,
    process::{Child, Command},
};

pub use imp::*;

/// How to get a missing program.
pub fn install_hint(winget: &str, linux: &str) -> String {
    if cfg!(windows) {
        format!("install it: winget install {winget}")
    } else {
        format!("install {linux} with your package manager")
    }
}

/// Finds a program in a folder of `PATH`, or else in one of `others`.
fn find(file: &str, others: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(others)
        .map(|dir| dir.join(file))
        .find(|program| program.is_file())
}

#[cfg(windows)]
mod imp {
    use std::{
        fs::{self, OpenOptions},
        io::{self, Write},
        os::windows::process::CommandExt,
        process::Stdio,
    };

    use anyhow::{Context, Result};

    use super::{Child, Command, PathBuf, find};

    const PIPES: &str = r"\\.\pipe\";

    /// `installed` are the folders the installers use, for all users or only
    /// this one. A terminal or browser from before has an old `PATH`.
    pub fn find_program(name: &str, installed: &[&str]) -> Option<PathBuf> {
        let machine = std::env::var_os("ProgramFiles").map(PathBuf::from);
        let user = dirs::data_local_dir().map(|d| d.join("Programs"));
        let roots = [machine, user].into_iter().flatten();
        let dirs = roots.flat_map(|root| installed.iter().map(move |i| root.join(i)));
        find(&format!("{name}.exe"), dirs)
    }

    /// Lets a program go on when the terminal is closed, without a window for
    /// its output.
    pub fn detach(command: &mut Command) -> &mut Command {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        keep_output();
        command.creation_flags(CREATE_NO_WINDOW)
    }

    /// Windows hands every inheritable handle to a new program, also when it
    /// gets other output. Whoever reads this program's output through a pipe
    /// would then wait until the player is closed.
    fn keep_output() {
        use windows_sys::Win32::{
            Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation},
            System::Console::{
                GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
            },
        };

        for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            // SAFETY: plain calls on this process's own standard handles. They
            // stay open; a missing one only makes the call fail.
            unsafe { SetHandleInformation(GetStdHandle(id), HANDLE_FLAG_INHERIT, 0) };
        }
    }

    /// Stops a program and everything it has started: `streamlink.exe` only
    /// starts Python, which starts the player.
    pub fn stop_all(child: &Child) {
        let mut command = Command::new("taskkill");
        command
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = detach(&mut command).status();
    }

    /// Names of the control pipes that start with `prefix`.
    pub fn pipes(prefix: &str) -> Result<Vec<String>> {
        Ok(fs::read_dir(PIPES)
            .context("cannot look for open players")?
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| name.starts_with(prefix))
            .collect())
    }

    pub fn pipe_path(name: &str) -> String {
        format!("{PIPES}{name}")
    }

    /// The pipe as mpv gets it, which adds the folder itself.
    pub fn pipe_argument(name: &str) -> String {
        name.to_owned()
    }

    pub fn write_pipe(path: &str, text: &str) -> io::Result<()> {
        let mut pipe = OpenOptions::new().read(true).write(true).open(path)?;
        pipe.write_all(text.as_bytes())
    }

    fn login() -> Result<keyring::Entry> {
        keyring::Entry::new("lurktui", "twitch").context("cannot open the Credential Manager")
    }

    pub fn load_login() -> Result<Option<String>> {
        match login()?.get_password() {
            Ok(text) => Ok(Some(text)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e).context("cannot read the Twitch login"),
        }
    }

    pub fn save_login(text: &str) -> Result<()> {
        login()?
            .set_password(text)
            .context("cannot save the Twitch login")
    }

    pub fn delete_login() -> Result<()> {
        login()?
            .delete_credential()
            .context("cannot delete the Twitch login")
    }
}

#[cfg(unix)]
mod imp {
    use std::{
        fs::{self, OpenOptions},
        io::{self, ErrorKind, Write},
        os::unix::{fs::OpenOptionsExt, net::UnixStream, process::CommandExt},
        time::Duration,
    };

    use anyhow::{Context, Result};

    use super::{Child, Command, PathBuf, find};
    use crate::store;

    /// Programs started by a browser may have a `PATH` without the folder that
    /// pip and pipx install to, and Flatpak's are never in it.
    pub fn find_program(name: &str, _installed: &[&str]) -> Option<PathBuf> {
        let home = dirs::home_dir().unwrap_or_default();
        let dirs = [
            home.join(".local/bin"),
            "/usr/local/bin".into(),
            home.join(".local/share/flatpak/exports/bin"),
            "/var/lib/flatpak/exports/bin".into(),
        ];
        find(name, dirs)
    }

    /// Lets a program go on when the terminal is closed, and keeps its hands
    /// off the terminal: mpv would read the keys meant for the list.
    pub fn detach(command: &mut Command) -> &mut Command {
        // SAFETY: `setsid` may be called between fork and exec. It fails only
        // for the leader of a group, which a new process is not.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            })
        }
    }

    /// Stops a program started with [`detach`] and everything it has started.
    pub fn stop_all(child: &Child) {
        if let Ok(group) = i32::try_from(child.id()) {
            // SAFETY: a plain call. The child has not been waited for, so its
            // number is not in use again; being detached, it leads its group.
            unsafe { libc::kill(-group, libc::SIGTERM) };
        }
    }

    fn pipe_dir() -> Result<PathBuf> {
        match dirs::runtime_dir() {
            Some(dir) => Ok(dir),
            None => store::local_dir(),
        }
    }

    /// Names of the control sockets that start with `prefix`.
    pub fn pipes(prefix: &str) -> Result<Vec<String>> {
        let dir = pipe_dir()?;
        let mut names = Vec::new();
        for entry in fs::read_dir(&dir).context("cannot look for open players")? {
            let Ok(entry) = entry else { continue };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !name.starts_with(prefix) {
                continue;
            }
            match UnixStream::connect(entry.path()) {
                Ok(_) => names.push(name),
                // Left over from a player that was killed. A new one may only
                // be a moment from listening.
                Err(e) if e.kind() == ErrorKind::ConnectionRefused => {
                    let made = entry.metadata().and_then(|m| m.modified()).ok();
                    let age = made.and_then(|m| m.elapsed().ok());
                    if age.is_some_and(|age| age > Duration::from_secs(60)) {
                        let _ = fs::remove_file(entry.path());
                    }
                }
                Err(_) => {}
            }
        }
        Ok(names)
    }

    pub fn pipe_path(name: &str) -> String {
        let dir = pipe_dir().unwrap_or_default();
        dir.join(name).to_string_lossy().into_owned()
    }

    /// The socket as mpv gets it, in quotes for streamlink.
    pub fn pipe_argument(name: &str) -> String {
        format!("\"{}\"", pipe_path(name))
    }

    pub fn write_pipe(path: &str, text: &str) -> io::Result<()> {
        UnixStream::connect(path)?.write_all(text.as_bytes())
    }

    fn login_file() -> Result<PathBuf> {
        Ok(store::local_dir()?.join("login.json"))
    }

    pub fn load_login() -> Result<Option<String>> {
        match fs::read_to_string(login_file()?) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).context("cannot read the Twitch login"),
        }
    }

    /// Saves it in a file only this user can read. Not every Linux has a
    /// running password service.
    pub fn save_login(text: &str) -> Result<()> {
        let path = login_file()?;
        let new = path.with_extension("new");
        fs::create_dir_all(store::local_dir()?)?;
        let _ = fs::remove_file(&new); // it may have other permissions
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&new)
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .and_then(|()| fs::rename(&new, &path))
            .context("cannot save the Twitch login")
    }

    pub fn delete_login() -> Result<()> {
        fs::remove_file(login_file()?).context("cannot delete the Twitch login")
    }
}
