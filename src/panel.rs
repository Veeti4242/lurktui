//! The playback settings of one channel: quality, low latency and segments.

use ratatui::crossterm::event::KeyCode;

use crate::{
    launch::streamlink_defaults,
    store::{Config, Playback},
    target::Target,
};

/// "720p" means at most 720p; see `launch::playback_args`.
const QUALITIES: &[&str] = &[
    "best",
    "1440p",
    "1080p",
    "720p",
    "480p",
    "360p",
    "160p",
    "audio_only",
];
const MAX_LIVE_EDGE: u8 = 10;
/// streamlink never loads more with low latency.
const MAX_LOW_LATENCY_EDGE: u8 = 2;

pub struct Panel {
    pub target: Target,
    /// The values being edited; unset ones use the defaults below.
    pub playback: Playback,
    pub field: usize,
    quality: String,
    low_latency: bool,
    live_edge: u8,
}

pub enum PanelKey {
    Stay,
    Cancel,
    Save,
}

impl Panel {
    pub fn new(target: Target, playback: Playback, config: &Config) -> Self {
        let (low_latency, live_edge) = streamlink_defaults();
        Self {
            target,
            playback,
            field: 0,
            quality: config.quality.clone(),
            low_latency: config.low_latency.unwrap_or(low_latency),
            live_edge: config.live_edge.unwrap_or(live_edge),
        }
    }

    pub fn on_key(&mut self, key: KeyCode) -> PanelKey {
        match key {
            KeyCode::Esc | KeyCode::Char('q' | 'Q') => return PanelKey::Cancel,
            KeyCode::Enter => return PanelKey::Save,
            KeyCode::Up | KeyCode::Char('k') => self.field = self.field.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.field = (self.field + 1).min(2),
            KeyCode::Left | KeyCode::Char('h') => self.change(false),
            KeyCode::Right | KeyCode::Char('l') => self.change(true),
            _ => {}
        }
        PanelKey::Stay
    }

    fn change(&mut self, forward: bool) {
        match self.field {
            0 => {
                let qualities: Vec<String> = QUALITIES.iter().map(|q| (*q).into()).collect();
                turn(&mut self.playback.quality, qualities, forward);
            }
            1 => turn(&mut self.playback.low_latency, vec![true, false], forward),
            _ => {
                let edges = (1..=MAX_LIVE_EDGE).collect();
                turn(&mut self.playback.live_edge, edges, forward);
            }
        }
    }

    /// Name, value and a note for each setting.
    pub fn fields(&self) -> [(&'static str, String, &'static str); 3] {
        let quality = match &self.playback.quality {
            Some(quality) => quality_name(quality),
            None => format!("default ({})", quality_name(&self.quality)),
        };
        let on_off = |on: bool| if on { "on" } else { "off" };
        let low_latency = match self.playback.low_latency {
            Some(on) => on_off(on).to_owned(),
            None => format!("default ({})", on_off(self.low_latency)),
        };
        let live_edge = match self.playback.live_edge {
            Some(edge) => edge.to_string(),
            None => format!("default ({})", self.live_edge),
        };
        let low = self.playback.low_latency.unwrap_or(self.low_latency);
        let edge = self.playback.live_edge.unwrap_or(self.live_edge);
        let note = if low && edge > MAX_LOW_LATENCY_EDGE {
            "low latency uses at most 2"
        } else {
            "fewer: less delay, more buffering"
        };
        [
            ("Quality", quality, ""),
            ("Low latency", low_latency, "Twitch only"),
            ("Segments", live_edge, note),
        ]
    }
}

fn quality_name(quality: &str) -> String {
    match quality.strip_suffix('p') {
        Some(height) if height.parse::<u16>().is_ok() => format!("up to {quality}"),
        _ => quality.replace('_', " "),
    }
}

/// Moves to the next or previous option, with "default" before the first one.
fn turn<T: Clone + PartialEq>(value: &mut Option<T>, options: Vec<T>, forward: bool) {
    let options: Vec<Option<T>> = std::iter::once(None)
        .chain(options.into_iter().map(Some))
        .collect();
    // A value from the state file that is not offered here counts as default.
    let at = options.iter().position(|o| o == value).unwrap_or(0);
    let by = if forward { 1 } else { options.len() - 1 };
    *value = options[(at + by) % options.len()].clone();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_each_setting() {
        let target = Target::parse("xqc").unwrap();
        let config = Config {
            low_latency: Some(true),
            live_edge: Some(3),
            ..Config::default()
        };
        let mut panel = Panel::new(target, Playback::default(), &config);
        assert_eq!(panel.fields()[0].1, "default (best)");
        assert_eq!(panel.fields()[2].2, "low latency uses at most 2");

        for key in [
            KeyCode::Left, // before "default": the last one
            KeyCode::Down,
            KeyCode::Right,
            KeyCode::Right,
            KeyCode::Down,
            KeyCode::Down,
            KeyCode::Right,
        ] {
            panel.on_key(key);
        }
        let expected = Playback {
            quality: Some("audio_only".into()),
            low_latency: Some(false),
            live_edge: Some(1),
        };
        assert_eq!(panel.playback, expected);
        panel.on_key(KeyCode::Left);
        assert_eq!(panel.playback.live_edge, None);
    }
}
