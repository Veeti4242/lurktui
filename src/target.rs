//! Turns what the user typed (a name or a link) into a stream URL.
//!
//! The URL handed to streamlink is always rebuilt from validated parts and is
//! limited to a few sites, so a link from an untrusted place (such as a
//! browser) cannot smuggle in options or other addresses.

use anyhow::{Result, anyhow, bail};
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Short name for messages and log files.
    pub label: String,
    pub url: String,
    pub chat: Chat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chat {
    /// Channel name.
    Twitch(String),
    /// Video ID.
    YouTube(String),
    /// Channel name.
    Kick(String),
    None,
}

/// First path segments on kick.com that are pages, not channels.
const KICK_PAGES: &[&str] = &[
    "browse",
    "categories",
    "category",
    "clips",
    "dashboard",
    "following",
    "search",
    "settings",
    "video",
];

/// First path segments on twitch.tv that are pages, not channels.
const TWITCH_PAGES: &[&str] = &[
    "directory",
    "downloads",
    "drops",
    "following",
    "inventory",
    "jobs",
    "login",
    "moderator",
    "p",
    "popout",
    "search",
    "settings",
    "signup",
    "subscriptions",
    "turbo",
    "u",
    "wallet",
];

impl Target {
    /// `xqc` is a Twitch channel, `@name` a TikTok one, anything else a link.
    pub fn parse(input: &str) -> Result<Self> {
        let input = input.trim();
        if input.is_empty() {
            bail!("no channel or link given");
        }
        if input.contains(['/', '.']) && !(input.starts_with('@') && !input.contains('/')) {
            return Self::from_link(input);
        }
        match input.strip_prefix('@') {
            Some(name) => Self::tiktok(name),
            None => Self::twitch(input),
        }
    }

    pub fn twitch(name: &str) -> Result<Self> {
        let ok = (1..=25).contains(&name.len())
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if !ok {
            bail!("'{name}' is not a Twitch channel name");
        }
        let login = name.to_ascii_lowercase();
        Ok(Self {
            url: format!("https://www.twitch.tv/{login}"),
            label: login.clone(),
            chat: Chat::Twitch(login),
        })
    }

    /// The channel of a name or link that has to be a Twitch channel.
    pub fn twitch_login(input: &str) -> Result<String> {
        match Self::parse(input)?.chat {
            Chat::Twitch(login) => Ok(login),
            _ => bail!("'{input}' is not a Twitch channel, and this works only for those"),
        }
    }

    /// The site's name in lower case.
    pub fn site(&self) -> &'static str {
        match Url::parse(&self.url).ok().as_ref().and_then(Url::host_str) {
            Some("www.youtube.com") => "youtube",
            Some("www.tiktok.com") => "tiktok",
            Some("kick.com") => "kick",
            _ => "twitch",
        }
    }

    fn kick(name: &str) -> Result<Self> {
        let ok = (1..=64).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        let name = name.to_ascii_lowercase();
        if !ok || KICK_PAGES.contains(&name.as_str()) {
            bail!("'{name}' is not a Kick channel");
        }
        Ok(Self {
            label: format!("kick {name}"),
            url: format!("https://kick.com/{name}"),
            chat: Chat::Kick(name),
        })
    }

    fn tiktok(name: &str) -> Result<Self> {
        let ok = (1..=64).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.');
        if !ok {
            bail!("'@{name}' is not a TikTok name");
        }
        Ok(Self {
            label: format!("@{name}"),
            url: format!("https://www.tiktok.com/@{name}/live"),
            chat: Chat::None,
        })
    }

    fn from_link(input: &str) -> Result<Self> {
        let full = if input.contains("://") {
            input.to_owned()
        } else {
            format!("https://{input}")
        };
        let url = Url::parse(&full).map_err(|_| anyhow!("'{input}' is not a valid link"))?;
        if !matches!(url.scheme(), "http" | "https") {
            bail!("only http(s) links are supported");
        }
        let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
        let path: Vec<&str> = url
            .path_segments()
            .map(|s| s.filter(|p| !p.is_empty()).collect())
            .unwrap_or_default();
        match host.as_str() {
            "twitch.tv" | "www.twitch.tv" | "m.twitch.tv" => Self::twitch_link(&path),
            "tiktok.com" | "www.tiktok.com" | "m.tiktok.com" => match path.as_slice() {
                [user] | [user, "live"] if user.starts_with('@') => Self::tiktok(&user[1..]),
                _ => bail!("not a TikTok live link (expected tiktok.com/@name/live)"),
            },
            "youtube.com" | "www.youtube.com" | "m.youtube.com" => Self::youtube_link(&url, &path),
            "youtu.be" => match path.as_slice() {
                [id] => Self::youtube_video(id),
                _ => bail!("not a YouTube video link"),
            },
            "kick.com" | "www.kick.com" => match path.as_slice() {
                [name] => Self::kick(name),
                _ => bail!("not a Kick channel link (expected kick.com/name)"),
            },
            _ => bail!("unsupported site '{host}' (Twitch, YouTube, TikTok and Kick only)"),
        }
    }

    fn twitch_link(path: &[&str]) -> Result<Self> {
        let is_id = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        match path {
            ["videos", id] | [_, "v" | "video" | "videos", id] if is_id(id) => Ok(Self {
                label: format!("vod {id}"),
                url: format!("https://www.twitch.tv/videos/{id}"),
                chat: Chat::None,
            }),
            ["videos", ..] | ["clip", ..] | [_, "clip", ..] | [] => {
                bail!("not a Twitch channel link")
            }
            [page, ..] if TWITCH_PAGES.contains(&page.to_ascii_lowercase().as_str()) => {
                bail!("twitch.tv/{page} is not a channel")
            }
            [name, ..] => Self::twitch(name),
        }
    }

    fn youtube_link(url: &Url, path: &[&str]) -> Result<Self> {
        // Percent-encoded handles are fine: '%' keeps them a single segment.
        let is_name = |s: &str| {
            !s.is_empty()
                && s.len() <= 300
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.%".contains(&b))
        };
        match path {
            ["watch"] => match url.query_pairs().find(|(k, _)| k == "v") {
                Some((_, id)) => Self::youtube_video(&id),
                None => bail!("the YouTube link has no video ID"),
            },
            ["live" | "v" | "embed", id] => Self::youtube_video(id),
            [handle, ..] if handle.strip_prefix('@').is_some_and(is_name) => Ok(Self {
                label: format!("youtube {handle}"),
                url: format!("https://www.youtube.com/{handle}/live"),
                chat: Chat::None,
            }),
            [kind @ ("channel" | "c" | "user"), name, ..] if is_name(name) => Ok(Self {
                label: format!("youtube {name}"),
                url: format!("https://www.youtube.com/{kind}/{name}/live"),
                chat: Chat::None,
            }),
            _ => bail!("not a YouTube video or channel link"),
        }
    }

    fn youtube_video(id: &str) -> Result<Self> {
        let ok = id.len() == 11
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        if !ok {
            bail!(
                "'{id}' is not a YouTube video ID (it should be 11 characters; is the link cut off?)"
            );
        }
        Ok(Self {
            label: format!("youtube {id}"),
            url: format!("https://www.youtube.com/watch?v={id}"),
            chat: Chat::YouTube(id.to_owned()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> String {
        Target::parse(s).unwrap_or_else(|e| panic!("{s}: {e}")).url
    }

    #[test]
    fn names() {
        assert_eq!(url(" xQc "), "https://www.twitch.tv/xqc");
        assert_eq!(
            url("@grace.asmr"),
            "https://www.tiktok.com/@grace.asmr/live"
        );
    }

    #[test]
    fn twitch_links() {
        for s in [
            "twitch.tv/xqc",
            "https://www.twitch.tv/xqc?referrer=raid",
            "http://m.twitch.tv/XQC/",
            "https://www.twitch.tv/xqc/about",
        ] {
            assert_eq!(url(s), "https://www.twitch.tv/xqc");
        }
        assert_eq!(
            url("https://www.twitch.tv/videos/123?t=1h"),
            "https://www.twitch.tv/videos/123"
        );
    }

    #[test]
    fn tiktok_links() {
        for s in [
            "https://www.tiktok.com/@a.b_1/live?enter_from=x",
            "tiktok.com/@a.b_1",
        ] {
            assert_eq!(url(s), "https://www.tiktok.com/@a.b_1/live");
        }
    }

    #[test]
    fn youtube_links() {
        for s in [
            "https://www.youtube.com/watch?app=desktop&v=W7pvTphFYrA&t=5",
            "https://youtu.be/W7pvTphFYrA?si=abc",
            "youtube.com/live/W7pvTphFYrA",
        ] {
            assert_eq!(url(s), "https://www.youtube.com/watch?v=W7pvTphFYrA");
        }
        assert_eq!(
            url("youtube.com/@Some-One/streams"),
            "https://www.youtube.com/@Some-One/live"
        );
        assert_eq!(
            url("youtube.com/channel/UCabc"),
            "https://www.youtube.com/channel/UCabc/live"
        );
    }

    #[test]
    fn kick_links() {
        assert_eq!(
            url("https://kick.com/Some_One-1?x=2"),
            "https://kick.com/some_one-1"
        );
        assert_eq!(Target::parse("kick.com/a").unwrap().label, "kick a");
    }

    #[test]
    fn sites() {
        let site = |s: &str| Target::parse(s).unwrap().site();
        assert_eq!(site("xqc"), "twitch");
        assert_eq!(site("@someone"), "tiktok");
        assert_eq!(site("youtu.be/W7pvTphFYrA"), "youtube");
        assert_eq!(site("kick.com/a"), "kick");
    }

    #[test]
    fn chats() {
        let chat = |s: &str| Target::parse(s).unwrap().chat;
        assert_eq!(chat("XQC"), Chat::Twitch("xqc".into()));
        assert_eq!(
            chat("youtu.be/W7pvTphFYrA"),
            Chat::YouTube("W7pvTphFYrA".into())
        );
        assert_eq!(chat("kick.com/A"), Chat::Kick("a".into()));
        assert_eq!(chat("twitch.tv/videos/123"), Chat::None);
    }

    #[test]
    fn twitch_logins() {
        let login = |s: &str| Target::twitch_login(s).ok();
        assert_eq!(login("twitch.tv/XQC").as_deref(), Some("xqc"));
        assert_eq!(login("@someone"), None);
        assert_eq!(login("twitch.tv/videos/123"), None);
    }

    #[test]
    fn rejected() {
        for s in [
            "",
            "@",
            "--player=calc",
            "two words",
            "file:///C:/x.mp4",
            "https://evil.com/twitch.tv/xqc",
            "https://twitch.tv.evil.com/xqc",
            "https://twitch.tv@evil.com/xqc",
            "https://www.twitch.tv/directory/all",
            "https://www.twitch.tv/",
            "https://clips.twitch.tv/Abc",
            "https://www.tiktok.com/@a/video/123",
            "https://kick.com/browse",
            "https://kick.com/a/videos/1234",
            // Both were typed for real: an ID missing two characters, and a glued "best".
            "https://www.youtube.com/watch?v=W7pvTphFY",
            "besthttps://www.youtube.com/watch?v=W7pvTphFYrA",
        ] {
            assert!(Target::parse(s).is_err(), "{s} was accepted");
        }
    }
}
