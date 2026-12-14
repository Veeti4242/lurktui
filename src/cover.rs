//! Category covers and YouTube thumbnails, drawn with coloured block characters.

use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use ratatui::{buffer::Buffer, layout::Rect, style::Color};
use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace::RGB, options::DecoderOptions},
};

/// Asked from Twitch, which scales to any size: about 2 pixels per drawn dot.
const SIZE: &str = "144x192";

/// Starts the ID of a YouTube video, to tell it from a Twitch category.
pub const YOUTUBE: &str = "youtube/";

/// Covers that are loaded at the same time.
pub const PARALLEL: usize = 8;

type Rgb = [u8; 3];

#[derive(Debug, Clone)]
pub struct Cover {
    width: usize,
    height: usize,
    pixels: Vec<Rgb>,
}

/// Loads covers by category or video ID. `None` if there is no cover.
pub fn start_loader() -> (
    mpsc::Sender<String>,
    mpsc::Receiver<(String, Option<Cover>)>,
) {
    let (wanted, inbox) = mpsc::channel::<String>();
    let inbox = Arc::new(Mutex::new(inbox));
    let (outbox, covers) = mpsc::channel();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .max_idle_connections_per_host(PARALLEL)
        // A missing cover redirects to a placeholder.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .build()
        .into();
    for _ in 0..PARALLEL {
        let (inbox, outbox, agent) = (inbox.clone(), outbox.clone(), agent.clone());
        thread::spawn(move || {
            loop {
                let next = inbox.lock().map(|inbox| inbox.recv());
                let Ok(Ok(id)) = next else { return };
                // Decoration only, so a failure is not worth a message.
                let cover = load(&agent, &id)
                    .or_else(|_| load(&agent, &format!("{id}_IGDB")))
                    .ok();
                if outbox.send((id, cover)).is_err() {
                    return;
                }
            }
        });
    }
    (wanted, covers)
}

fn load(agent: &ureq::Agent, name: &str) -> Result<Cover> {
    let url = match name.strip_prefix(YOUTUBE) {
        Some(video) => format!("https://i.ytimg.com/vi/{video}/mqdefault.jpg"),
        None => format!("https://static-cdn.jtvnw.net/ttv-boxart/{name}-{SIZE}.jpg"),
    };
    let mut reply = agent.get(&url).call()?;
    if reply.status() != 200 {
        bail!("no cover");
    }
    let jpeg = reply
        .body_mut()
        .with_config()
        .limit(500_000)
        .read_to_vec()?;
    Cover::decode(&jpeg)
}

impl Cover {
    fn decode(jpeg: &[u8]) -> Result<Self> {
        let options = DecoderOptions::default()
            .jpeg_set_out_colorspace(RGB)
            .set_max_width(1000)
            .set_max_height(1000);
        let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
        let bytes = decoder.decode()?;
        let (width, height) = decoder.dimensions().context("no size")?;
        let (pixels, _) = bytes.as_chunks::<3>();
        if width == 0 || height == 0 || pixels.len() != width * height {
            bail!("unexpected image data");
        }
        Ok(Self {
            width,
            height,
            pixels: pixels.to_vec(),
        })
    }

    /// The rows it takes at this width, as a cell is twice as high as wide.
    pub fn rows(&self, columns: u16) -> u16 {
        let rows = usize::from(columns) * self.height / (2 * self.width);
        rows.max(1) as u16
    }

    /// Fills the area. Every cell shows 2x2 dots in the two colours that fit
    /// them best.
    pub fn draw(&self, area: Rect, buffer: &mut Buffer) {
        let (columns, rows) = (2 * usize::from(area.width), 2 * usize::from(area.height));
        for position in area.intersection(buffer.area).positions() {
            let x = 2 * usize::from(position.x - area.x);
            let y = 2 * usize::from(position.y - area.y);
            let dots = [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)]
                .map(|(x, y)| self.average(x, columns, y, rows));
            let (symbol, front, back) = block(dots);
            buffer[position]
                .set_char(symbol)
                .set_fg(Color::Rgb(front[0], front[1], front[2]))
                .set_bg(Color::Rgb(back[0], back[1], back[2]));
        }
    }

    /// The colour of one dot when the cover is `columns` by `rows` dots.
    fn average(&self, x: usize, columns: usize, y: usize, rows: usize) -> Rgb {
        let span = |at: usize, of: usize, size: usize| {
            let start = at * size / of;
            start..((at + 1) * size / of).max(start + 1)
        };
        let across = span(x, columns, self.width);
        mean(span(y, rows, self.height).flat_map(|row| {
            let start = row * self.width;
            &self.pixels[start + across.start..start + across.end]
        }))
    }
}

fn mean<'a>(colours: impl Iterator<Item = &'a Rgb>) -> Rgb {
    let (mut sum, mut n) = ([0_u32; 3], 0);
    for colour in colours {
        for (total, part) in sum.iter_mut().zip(colour) {
            *total += u32::from(*part);
        }
        n += 1;
    }
    sum.map(|total| (total / n.max(1)) as u8)
}

/// The character for four dots (top left, top right, bottom left, bottom
/// right) with its front and back colour.
fn block(dots: [Rgb; 4]) -> (char, Rgb, Rgb) {
    // Bit n is set if dot n has the front colour. The other eight patterns
    // are these with the colours swapped.
    const SYMBOLS: [char; 8] = [' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛'];
    let candidates = SYMBOLS.into_iter().enumerate().map(|(pattern, symbol)| {
        let side = |front: bool| {
            let dots = dots.iter().enumerate();
            dots.filter(move |(n, _)| (pattern >> n & 1 == 1) == front)
                .map(|(_, dot)| dot)
        };
        let (front, back) = (mean(side(true)), mean(side(false)));
        let error = side(true).map(|d| distance(d, &front)).sum::<u32>()
            + side(false).map(|d| distance(d, &back)).sum::<u32>();
        (error, symbol, front, back)
    });
    let best = candidates.min_by_key(|c| c.0).expect("eight candidates");
    (best.1, best.2, best.3)
}

fn distance(a: &Rgb, b: &Rgb) -> u32 {
    let parts = a.iter().zip(b);
    parts.map(|(a, b)| u32::from(a.abs_diff(*b)).pow(2)).sum()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const RED: Rgb = [200, 0, 0];
    const BLUE: Rgb = [0, 0, 200];

    /// Red on the left, blue on the right.
    pub fn sample() -> Cover {
        Cover {
            width: 4,
            height: 2,
            pixels: [RED, RED, BLUE, BLUE].repeat(2),
        }
    }

    #[test]
    fn picks_the_fitting_block() {
        assert_eq!(block([RED, RED, BLUE, BLUE]), ('▀', RED, BLUE));
        assert_eq!(block([BLUE, RED, RED, BLUE]), ('▞', RED, BLUE));
        assert_eq!(block([RED, RED, RED, BLUE]), ('▛', RED, BLUE));
        let (symbol, _, back) = block([RED; 4]);
        assert_eq!((symbol, back), (' ', RED));
    }

    #[test]
    fn draws_at_any_size() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 10, 5));
        sample().draw(Rect::new(1, 1, 1, 1), &mut buffer);
        assert_eq!(buffer[(1, 1)].symbol(), "▌");
        assert_eq!(buffer[(1, 1)].fg, Color::Rgb(200, 0, 0));
        assert_eq!(buffer[(2, 1)].symbol(), " ");
        // Larger than the picture, and partly outside.
        sample().draw(Rect::new(0, 0, 40, 30), &mut buffer);
    }

    #[test]
    fn keeps_its_shape() {
        let rows = |width, height| {
            let pixels = Vec::new();
            let cover = Cover {
                width,
                height,
                pixels,
            };
            cover.rows(36)
        };
        assert_eq!(rows(144, 192), 24);
        assert_eq!(rows(320, 180), 10);
        assert_eq!(rows(1000, 1), 1);
    }

    #[test]
    fn refuses_broken_files() {
        assert!(Cover::decode(b"").is_err());
        assert!(Cover::decode(b"<html>").is_err());
    }
}
