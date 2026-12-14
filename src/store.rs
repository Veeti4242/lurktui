//! Files in `%APPDATA%\lurktui`: `config.toml` is written by the user only,
//! `state.json` by the program only. For `extras.txt`, see `extras.rs`.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::{
    chat::{ChatApp, Named},
    target::Target,
    twitch::Game,
};

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Stream quality passed to streamlink, e.g. `best` or `720p60,720p,best`.
    pub quality: String,
    /// Twitch low latency; unset leaves it to streamlink's own config.
    pub low_latency: Option<bool>,
    /// Segments to load from the live position; unset as above.
    pub live_edge: Option<u8>,
    /// Seconds between live status updates in the list.
    pub refresh_secs: u64,
    /// What opens the chat.
    pub chat: ChatApp,
    /// Open the chat together with every stream.
    pub open_chat: bool,
    /// Show the category's cover next to the list.
    pub covers: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            quality: "best".into(),
            low_latency: None,
            live_edge: None,
            refresh_secs: 60,
            chat: ChatApp::Named(Named::Auto),
            open_chat: false,
            covers: true,
        }
    }
}

impl Config {
    pub fn load() -> Result<Self> {
        let path = dir()?.join("config.toml");
        let mut config: Self = match fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).with_context(|| format!("in {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
        };
        config.refresh_secs = config.refresh_secs.max(15);
        Ok(config)
    }
}

/// How to play a stream. Unset values fall back to the config.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Playback {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub low_latency: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_edge: Option<u8>,
}

impl Playback {
    fn or(&self, config: &Config) -> Self {
        let quality = self.quality.as_ref().unwrap_or(&config.quality);
        Self {
            quality: Some(quality.clone()),
            low_latency: self.low_latency.or(config.low_latency),
            live_edge: self.live_edge.or(config.live_edge),
        }
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Client ID of the user's own Twitch app, if not the built-in one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Twitch logins, lower case.
    pub favourites: Vec<String>,
    /// Favourite categories.
    pub categories: Vec<Game>,
    /// Twitch logins to notify about when they go live.
    pub bells: Vec<String>,
    /// Links from `extras.txt` to show first.
    pub extra_favourites: Vec<String>,
    /// Links from `extras.txt` to notify about.
    pub extra_bells: Vec<String>,
    /// Playback settings by target label.
    pub channels: BTreeMap<String, Playback>,
}

impl State {
    /// How to play this target: its own settings, then the config.
    pub fn playback(&self, target: &Target, config: &Config) -> Playback {
        let own = self.channels.get(&target.label);
        own.unwrap_or(&Playback::default()).or(config)
    }

    /// For a removed link, or its star and bell would be back if it is added
    /// again.
    pub fn forget_extra(&mut self, url: &str) {
        self.extra_favourites.retain(|e| e != url);
        self.extra_bells.retain(|e| e != url);
    }

    pub fn load() -> Result<Self> {
        let path = dir()?.join("state.json");
        match fs::read_to_string(&path) {
            Ok(text) => {
                serde_json::from_str(&text).with_context(|| format!("in {}", path.display()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    /// Re-reads the file, applies `change` and saves, so two open windows do
    /// not overwrite each other's changes.
    pub fn update(change: impl FnOnce(&mut Self)) -> Result<Self> {
        let mut state = Self::load()?;
        change(&mut state);
        let text = serde_json::to_string_pretty(&state)?;
        write(&dir()?.join("state.json"), &text)?;
        Ok(state)
    }
}

/// Replaces the file in one step, so it is never left half written.
pub fn write(path: &Path, text: &str) -> Result<()> {
    fs::create_dir_all(dir()?)?;
    let tmp = path.with_added_extension("tmp");
    fs::write(&tmp, text)
        .and_then(|()| fs::rename(&tmp, path))
        .with_context(|| format!("cannot save {}", path.display()))
}

pub fn dir() -> Result<PathBuf> {
    Ok(dirs::config_dir()
        .context("no AppData folder")?
        .join("lurktui"))
}

pub fn local_dir() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .context("no local AppData folder")?
        .join("lurktui"))
}
