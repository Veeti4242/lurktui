//! `stream chat`: prints a Twitch channel's chat. Reads it like the website
//! does without a login, which needs no account and cannot write.

use std::{
    fmt,
    io::{BufRead, BufReader, ErrorKind, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde_json::json;

use crate::{
    print::{self, json_line, plain},
    target::Target,
};

const HOST: &str = "irc.chat.twitch.tv";
/// Any name that starts with "justinfan" can read without a login.
const NICK: &str = "justinfan12345";
/// Twitch sends something at least every five minutes.
const SILENCE: Duration = Duration::from_secs(6 * 60);

type Connection = BufReader<StreamOwned<ClientConnection, TcpStream>>;

/// What a line from Twitch means here.
#[derive(Debug, PartialEq)]
enum Line<'a> {
    Message {
        user: &'a str,
        text: &'a str,
    },
    Joined,
    Ping(&'a str),
    /// Twitch is about to close this connection.
    Reconnect,
    Other,
}

/// Prints messages until one of the limits is reached.
pub fn run(name: &str, limit: Option<usize>, seconds: Option<u64>, as_json: bool) -> Result<()> {
    let login = Target::twitch_login(name)?;
    let end = seconds.map(|s| Instant::now() + Duration::from_secs(s));
    let mut left = limit.unwrap_or(usize::MAX);
    let mut connection = connect(&login)?;
    loop {
        let result = read(&mut connection, &login, &mut left, end, as_json);
        if left == 0 || over(end) {
            return Ok(());
        }
        match result {
            Err(e) if e.is::<Lost>() => {}
            result => return result,
        }
        connection = loop {
            match connect(&login) {
                Ok(connection) => break connection,
                Err(_) if over(end) => return Ok(()),
                Err(_) => thread::sleep(Duration::from_secs(5)),
            }
        };
    }
}

fn over(end: Option<Instant>) -> bool {
    end.is_some_and(|end| Instant::now() >= end)
}

/// The connection broke, which happens now and then.
#[derive(Debug)]
struct Lost;

impl fmt::Display for Lost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("lost the connection to the chat")
    }
}

impl std::error::Error for Lost {}

fn connect(login: &str) -> Result<Connection> {
    let roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.into(),
    };
    let crypto = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(crypto)
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let client = ClientConnection::new(Arc::new(config), HOST.try_into()?)?;
    let address = (HOST, 6697)
        .to_socket_addrs()
        .context("cannot reach Twitch's chat")?
        .next()
        .context("cannot reach Twitch's chat")?;
    let tcp = TcpStream::connect_timeout(&address, Duration::from_secs(15))
        .context("cannot reach Twitch's chat")?;
    tcp.set_read_timeout(Some(Duration::from_secs(15)))?;
    let mut connection = BufReader::new(StreamOwned::new(client, tcp));
    write!(connection.get_mut(), "NICK {NICK}\r\nJOIN #{login}\r\n")
        .context("cannot reach Twitch's chat")?;
    // Short, so the time limit is noticed while nobody writes.
    let tcp = &connection.get_ref().sock;
    tcp.set_read_timeout(Some(Duration::from_millis(250)))?;
    Ok(connection)
}

fn read(
    connection: &mut Connection,
    login: &str,
    left: &mut usize,
    end: Option<Instant>,
    as_json: bool,
) -> Result<()> {
    let mut joined = false;
    let mut heard = Instant::now();
    // Kept over a timeout, which may happen in the middle of a line.
    let mut bytes = Vec::new();
    while *left > 0 && !over(end) {
        match connection.read_until(b'\n', &mut bytes) {
            Ok(0) => return Err(Lost.into()),
            Ok(_) => heard = Instant::now(),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                // Twitch does not answer at all for a channel it does not know.
                if !joined && heard.elapsed() > Duration::from_secs(10) {
                    bail!("there is no Twitch channel '{login}'");
                }
                if heard.elapsed() > SILENCE {
                    return Err(Lost.into());
                }
                continue;
            }
            Err(_) => return Err(Lost.into()),
        }
        let text = String::from_utf8_lossy(&bytes);
        match parse(&text) {
            Line::Message { user, text } => {
                print::out(&if as_json {
                    let at = Timestamp::now();
                    let at = at.round(jiff::Unit::Second).unwrap_or(at);
                    json_line(&json!({ "at": at, "user": user, "text": text })) + "\n"
                } else {
                    format!("{user}: {}\n", plain(text))
                })?;
                *left -= 1;
            }
            Line::Joined => joined = true,
            Line::Ping(text) => {
                write!(connection.get_mut(), "PONG {text}\r\n").map_err(|_| Lost)?;
            }
            Line::Reconnect => return Err(Lost.into()),
            Line::Other => {}
        }
        bytes.clear();
    }
    Ok(())
}

fn parse(line: &str) -> Line<'_> {
    let line = line.trim_end_matches(['\r', '\n']);
    if let Some(text) = line.strip_prefix("PING ") {
        return Line::Ping(text);
    }
    // ":user!user@user.tmi.twitch.tv PRIVMSG #channel :text"
    let Some((from, rest)) = line.strip_prefix(':').and_then(|l| l.split_once(' ')) else {
        return Line::Other;
    };
    let (command, rest) = rest.split_once(' ').unwrap_or((rest, ""));
    match command {
        "PRIVMSG" => {
            let user = from.split('!').next().unwrap_or_default();
            let Some((_, text)) = rest.split_once(" :") else {
                return Line::Other;
            };
            // What "/me waves" is sent as.
            let action = text.strip_prefix("\u{1}ACTION ");
            let text = action.map_or(text, |t| t.trim_end_matches('\u{1}'));
            Line::Message { user, text }
        }
        "JOIN" => Line::Joined,
        "RECONNECT" => Line::Reconnect,
        _ => Line::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lines() {
        let message = |text| Line::Message { user: "al", text };
        for (line, expected) in [
            (
                ":al!al@al.tmi.twitch.tv PRIVMSG #xqc :hi :) : there\r\n",
                message("hi :) : there"),
            ),
            (
                ":al!al@al.tmi.twitch.tv PRIVMSG #xqc :\u{1}ACTION waves\u{1}\r\n",
                message("waves"),
            ),
            ("PING :tmi.twitch.tv\r\n", Line::Ping(":tmi.twitch.tv")),
            (
                ":justinfan1!justinfan1@justinfan1.tmi.twitch.tv JOIN #xqc\r\n",
                Line::Joined,
            ),
            (":tmi.twitch.tv RECONNECT\r\n", Line::Reconnect),
            (
                ":tmi.twitch.tv 001 justinfan1 :Welcome, GLHF!\r\n",
                Line::Other,
            ),
            ("", Line::Other),
            (":", Line::Other),
        ] {
            assert_eq!(parse(line), expected, "{line}");
        }
    }
}
