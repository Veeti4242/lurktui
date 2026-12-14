//! Twitch login (device code flow) and the few API calls the list needs.
//!
//! The tokens live in the Windows Credential Manager. Refresh tokens of a
//! "public" Twitch app are single use, so every new pair is saved at once.

use std::{
    fmt,
    io::{self, BufRead, IsTerminal, Write},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use jiff::Timestamp;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::store::State;

/// The Twitch app people log in to. Not a secret: it only names the app, and
/// every user gets a token of their own. Forks should register their own app.
const CLIENT_ID: &str = "35wrh1bp5cjqu7q491wuc8cdjz93x3";
const SCOPE: &str = "user:read:follows";
const TOKEN_URL: &str = "https://id.twitch.tv/oauth2/token";
const API: &str = "https://api.twitch.tv/helix";

#[derive(Debug, Clone, Deserialize)]
pub struct LiveStream {
    #[serde(rename = "user_login")]
    pub login: String,
    #[serde(rename = "user_name")]
    pub name: String,
    /// Empty if the streamer has not set a category.
    pub game_id: String,
    #[serde(rename = "game_name")]
    pub game: String,
    pub title: String,
    #[serde(rename = "viewer_count")]
    pub viewers: u64,
    pub started_at: Timestamp,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Follow {
    #[serde(rename = "broadcaster_login")]
    pub login: String,
    #[serde(rename = "broadcaster_name")]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Game {
    pub id: String,
    pub name: String,
}

#[derive(Deserialize)]
struct FoundChannel {
    broadcaster_login: String,
    display_name: String,
    is_live: bool,
}

/// There is no usable login; the user has to run `stream login`.
#[derive(Debug)]
pub struct NeedLogin;

impl fmt::Display for NeedLogin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not logged in to Twitch (run: stream login)")
    }
}

impl std::error::Error for NeedLogin {}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Session {
    access: String,
    refresh: String,
    user_id: String,
}

impl Session {
    fn entry() -> Result<keyring::Entry> {
        keyring::Entry::new("lurktui", "twitch").context("cannot open the Credential Manager")
    }

    fn load() -> Result<Option<Self>> {
        match Self::entry()?.get_password() {
            Ok(text) => Ok(serde_json::from_str(&text).ok()),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e).context("cannot read the Twitch login"),
        }
    }

    fn save(&self) -> Result<()> {
        Self::entry()?
            .set_password(&serde_json::to_string(self)?)
            .context("cannot save the Twitch login")
    }
}

#[derive(Deserialize)]
struct TokenReply {
    access_token: String,
    refresh_token: String,
}

#[derive(Deserialize)]
struct Page<T> {
    data: Vec<T>,
    #[serde(default)]
    pagination: Cursor,
}

#[derive(Default, Deserialize)]
struct Cursor {
    cursor: Option<String>,
}

/// HTTP error statuses come back as normal replies, so their message can be read.
fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .into()
}

/// Sends a form; `Err` in the inner result holds Twitch's status and message.
fn post(
    agent: &ureq::Agent,
    url: &str,
    form: &[(&str, &str)],
) -> Result<Result<Value, (u16, String)>> {
    let mut reply = agent
        .post(url)
        .send_form(form.iter().copied())
        .context("cannot reach Twitch")?;
    let status = reply.status().as_u16();
    let body: Value = reply.body_mut().read_json().unwrap_or_default();
    Ok(match status {
        200..=299 => Ok(body),
        _ => {
            let message = body["message"].as_str().unwrap_or("unknown error");
            Err((status, message.to_owned()))
        }
    })
}

pub struct Client {
    agent: ureq::Agent,
    client_id: String,
    session: Session,
}

impl Client {
    /// Uses the saved login; fails with [`NeedLogin`] if there is none.
    pub fn open() -> Result<Self> {
        let client_id = State::load()?.client_id.unwrap_or(CLIENT_ID.into());
        let session = Session::load()?.ok_or(NeedLogin)?;
        Ok(Self {
            agent: agent(),
            client_id,
            session,
        })
    }

    /// Live streams of followed channels, plus those of `extra` channels.
    pub fn live(&mut self, extra: &[String]) -> Result<Vec<LiveStream>> {
        let id = self.session.user_id.clone();
        let mut live: Vec<LiveStream> = self.all("streams/followed", &[("user_id", &id)])?;
        let missing: Vec<(&str, &str)> = extra
            .iter()
            .filter(|login| !live.iter().any(|s| s.login == **login))
            .map(|login| ("user_login", login.as_str()))
            .take(100)
            .collect();
        if !missing.is_empty() {
            let mut more: Vec<LiveStream> = self.all("streams", &missing)?;
            live.append(&mut more);
        }
        Ok(live)
    }

    /// The live ones of these channels.
    pub fn live_of(&mut self, logins: &[String]) -> Result<Vec<LiveStream>> {
        let mut live = Vec::new();
        // Twitch takes at most 100 at once.
        for some in logins.chunks(100) {
            let query: Vec<_> = some.iter().map(|l| ("user_login", l.as_str())).collect();
            live.append(&mut self.page("streams", &query, None)?.0);
        }
        Ok(live)
    }

    pub fn follows(&mut self) -> Result<Vec<Follow>> {
        let id = self.session.user_id.clone();
        self.all("channels/followed", &[("user_id", &id)])
    }

    /// One page of live streams, most viewers first, and the cursor of the next.
    pub fn streams(
        &mut self,
        game: Option<&str>,
        after: Option<&str>,
    ) -> Result<(Vec<LiveStream>, Option<String>)> {
        let query: Vec<(&str, &str)> = game.map(|id| ("game_id", id)).into_iter().collect();
        self.page("streams", &query, after)
    }

    /// One page of categories: the most watched ones, or those matching `search`.
    pub fn games(
        &mut self,
        search: &str,
        after: Option<&str>,
    ) -> Result<(Vec<Game>, Option<String>)> {
        if search.is_empty() {
            self.page("games/top", &[], after)
        } else {
            self.page("search/categories", &[("query", search)], after)
        }
    }

    /// Channels matching `search`: the live ones and the offline ones.
    pub fn search(&mut self, search: &str) -> Result<(Vec<LiveStream>, Vec<Follow>)> {
        let (found, _) =
            self.page::<FoundChannel>("search/channels", &[("query", search)], None)?;
        // The search does not tell the viewers, so the live streams are read again.
        let logins: Vec<(&str, &str)> = found
            .iter()
            .filter(|c| c.is_live)
            .map(|c| ("user_login", c.broadcaster_login.as_str()))
            .collect();
        let live: Vec<LiveStream> = if logins.is_empty() {
            Vec::new()
        } else {
            self.page("streams", &logins, None)?.0
        };
        let offline = found
            .iter()
            .filter(|c| !live.iter().any(|s| s.login == c.broadcaster_login))
            .map(|c| Follow {
                login: c.broadcaster_login.clone(),
                name: c.display_name.clone(),
            })
            .collect();
        Ok((live, offline))
    }

    /// Reads every page of a list.
    fn all<T: DeserializeOwned>(&mut self, path: &str, query: &[(&str, &str)]) -> Result<Vec<T>> {
        const MAX_PAGES: usize = 50;
        let mut items = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let (mut page, next) = self.page(path, query, cursor.as_deref())?;
            items.append(&mut page);
            cursor = next;
            if cursor.is_none() {
                break;
            }
        }
        Ok(items)
    }

    fn page<T: DeserializeOwned>(
        &mut self,
        path: &str,
        query: &[(&str, &str)],
        after: Option<&str>,
    ) -> Result<(Vec<T>, Option<String>)> {
        let mut query = query.to_vec();
        query.push(("first", "100"));
        query.extend(after.map(|cursor| ("after", cursor)));
        let page: Page<T> = serde_json::from_value(self.get(path, &query)?)
            .context("unexpected reply from Twitch")?;
        Ok((page.data, page.pagination.cursor.filter(|c| !c.is_empty())))
    }

    fn get(&mut self, path: &str, query: &[(&str, &str)]) -> Result<Value> {
        for attempt in 0..2 {
            let mut reply = self
                .agent
                .get(format!("{API}/{path}"))
                .query_pairs(query.iter().copied())
                .header("Client-Id", &self.client_id)
                .header("Authorization", format!("Bearer {}", self.session.access))
                .call()
                .context("cannot reach Twitch")?;
            match reply.status().as_u16() {
                200 => {
                    return reply
                        .body_mut()
                        .read_json()
                        .context("unexpected reply from Twitch");
                }
                401 if attempt == 0 => self.refresh()?,
                401 => return Err(NeedLogin.into()),
                429 => bail!("Twitch is rate limiting, try again in a minute"),
                status => bail!("Twitch answered with error {status}"),
            }
        }
        unreachable!("the second attempt always returns")
    }

    fn refresh(&mut self) -> Result<()> {
        if self.adopt_saved()? {
            return Ok(());
        }
        let form = [
            ("client_id", self.client_id.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", self.session.refresh.as_str()),
        ];
        match post(&self.agent, TOKEN_URL, &form)? {
            Ok(body) => {
                let reply: TokenReply =
                    serde_json::from_value(body).context("unexpected reply from Twitch")?;
                self.session.access = reply.access_token;
                self.session.refresh = reply.refresh_token;
                self.session.save()
            }
            Err((400 | 401, _)) => {
                // Another window may have used the single-use token a moment ago.
                if self.adopt_saved()? {
                    Ok(())
                } else {
                    Err(NeedLogin.into())
                }
            }
            Err((status, message)) => bail!("Twitch login refresh failed ({status}: {message})"),
        }
    }

    /// Switches to the saved login if another window has renewed it.
    fn adopt_saved(&mut self) -> Result<bool> {
        match Session::load()? {
            Some(saved) if saved != self.session => {
                self.session = saved;
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}

pub fn login(own_app: bool) -> Result<()> {
    let agent = agent();
    // `None` is the built-in app.
    let own_id = if own_app {
        ask_client_id()?
    } else {
        State::load()?.client_id
    };
    let client_id = own_id.clone().unwrap_or(CLIENT_ID.into());

    let form = [("client_id", client_id.as_str()), ("scopes", SCOPE)];
    let device = match post(&agent, "https://id.twitch.tv/oauth2/device", &form)? {
        Ok(body) => body,
        Err((_, message)) if message.contains("invalid client") => {
            bail!("Twitch does not know that Client ID (to enter another: stream login --own-app)")
        }
        Err((status, message)) => bail!("Twitch refused the login ({status}: {message})"),
    };
    let field = |name: &str| {
        device[name]
            .as_str()
            .with_context(|| format!("Twitch's reply has no {name}"))
    };
    let device_code = field("device_code")?;
    let user_code = field("user_code")?;
    let link = field("verification_uri")?;
    State::update(|s| s.client_id = own_id)?;

    println!("\nConfirm the code {user_code} in your browser:\n  {link}\n");
    if link.starts_with("https://www.twitch.tv/") {
        let _ = open::that_detached(link);
    }
    println!("Waiting for Twitch... (Ctrl+C to cancel)");

    let interval = Duration::from_secs(device["interval"].as_u64().unwrap_or(5).max(1));
    let lifetime = Duration::from_secs(device["expires_in"].as_u64().unwrap_or(1800));
    let deadline = Instant::now() + lifetime;
    let form = [
        ("client_id", client_id.as_str()),
        ("scopes", SCOPE),
        ("device_code", device_code),
        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
    ];
    let reply: TokenReply = loop {
        if Instant::now() > deadline {
            bail!("the code expired; run stream login again");
        }
        thread::sleep(interval);
        match post(&agent, TOKEN_URL, &form)? {
            Ok(body) => {
                break serde_json::from_value(body).context("unexpected reply from Twitch")?;
            }
            Err((_, message)) if message == "authorization_pending" => {}
            Err((status, message)) => bail!("Twitch refused the login ({status}: {message})"),
        }
    };

    // Asks who logged in directly: `Client::get` would fall back to an older
    // saved login if this one were refused.
    let mut who = agent
        .get(format!("{API}/users"))
        .header("Client-Id", &client_id)
        .header("Authorization", format!("Bearer {}", reply.access_token))
        .call()
        .context("cannot reach Twitch")?;
    let who: Value = who.body_mut().read_json().unwrap_or_default();
    let me = &who["data"][0];
    let user_id = me["id"]
        .as_str()
        .ok_or_else(|| anyhow!("Twitch did not say who logged in"))?;
    Session {
        access: reply.access_token,
        refresh: reply.refresh_token,
        user_id: user_id.to_owned(),
    }
    .save()?;
    println!(
        "Logged in as {}. Run: stream",
        me["display_name"].as_str().unwrap_or("?")
    );
    Ok(())
}

pub fn logout() -> Result<()> {
    let Some(session) = Session::load()? else {
        println!("Not logged in.");
        return Ok(());
    };
    let client_id = State::load()?.client_id.unwrap_or(CLIENT_ID.into());
    let form = [
        ("client_id", client_id.as_str()),
        ("token", session.access.as_str()),
    ];
    let reply = post(&agent(), "https://id.twitch.tv/oauth2/revoke", &form);
    let revoked = matches!(reply, Ok(Ok(_)));
    Session::entry()?
        .delete_credential()
        .context("cannot delete the Twitch login")?;
    println!("Logged out.");
    if !revoked {
        println!(
            "Twitch did not confirm it; you can also disconnect the app in Twitch's settings."
        );
    }
    Ok(())
}

fn ask_client_id() -> Result<Option<String>> {
    if !io::stdin().is_terminal() {
        bail!("run stream login in a terminal");
    }
    println!(
        "To use a Twitch app of your own:\n\
         \n  1. Open https://dev.twitch.tv/console/apps/create\
         \n  2. Name: anything unique    OAuth Redirect URL: http://localhost:3000\
         \n  3. Category: Application Integration    Client Type: Public\
         \n  4. Create it, open it again with Manage, and copy the Client ID\n\
         \nLeave it empty to go back to the built-in app.\n"
    );
    print!("Client ID: ");
    io::stdout().flush()?;
    let mut id = String::new();
    io::stdin().lock().read_line(&mut id)?;
    let id = id.trim();
    if id.is_empty() {
        return Ok(None);
    }
    if !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        bail!("that does not look like a Client ID (letters and digits only)");
    }
    Ok(Some(id.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_api_replies() {
        let page: Page<LiveStream> = serde_json::from_str(
            r#"{"data":[{"id":"1","user_id":"2","user_login":"xqc","user_name":"xQc","game_id":"3",
                "game_name":"Just Chatting","type":"live","title":"hi","viewer_count":41700,
                "started_at":"2026-12-14T08:00:00Z","language":"en","tags":[],"is_mature":false}],
                "pagination":{"cursor":"abc"}}"#,
        )
        .unwrap();
        assert_eq!(page.data[0].login, "xqc");
        assert_eq!(page.pagination.cursor.as_deref(), Some("abc"));

        let page: Page<Follow> = serde_json::from_str(
            r#"{"total":1,"data":[{"broadcaster_id":"1","broadcaster_login":"vei",
                "broadcaster_name":"Vei","followed_at":"2022-05-24T22:22:08Z"}],"pagination":{}}"#,
        )
        .unwrap();
        assert_eq!(page.data[0].name, "Vei");
        assert!(page.pagination.cursor.is_none());
    }
}
