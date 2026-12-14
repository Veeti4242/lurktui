//! Draws the list. Apart from the covers, only the terminal's own 16 colours
//! are used, so it follows the terminal theme.

use jiff::Timestamp;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span, Text},
    widgets::{
        Block, Borders, Cell, Clear, HighlightSpacing, Paragraph, Row as TableRow, Table,
        TableState, Wrap,
    },
};

use crate::{
    app::{App, Query, Row, View},
    extras::Check,
    launch::{Status, log_tail},
    panel::Panel,
};

/// Columns the list keeps when a cover is shown next to it.
const LIST_WIDTH: u16 = 70;
/// Columns of a cover. It is 3:4, and a cell is about twice as high as wide.
const COVER_WIDTH: std::ops::RangeInclusive<u16> = 15..=36;

const HELP: &[(&str, &str)] = &[
    ("enter", "watch, or open the category"),
    ("c", "chat"),
    ("x", "close the stream"),
    ("Q", "quality, low latency and segments"),
    ("b", "bell: notify when the channel goes live"),
    ("f", "favourite: keep at the top; a link: add to extras"),
    ("d, delete", "remove from the extras"),
    ("y", "copy the link"),
    ("ctrl+enter, ctrl+o", "open in the browser"),
    ("l", "show or hide streamlink's output"),
    ("i", "show or hide the cover"),
    ("/", "find, or type a name or link to open"),
    (
        "1 2 3 4 5, tab",
        "following, top, categories, search, extras",
    ),
    ("esc", "clear the text, leave the category"),
    ("j k g G, arrows", "move"),
    ("o", "hide or show offline channels"),
    ("r", "refresh"),
    ("q", "quit; streams keep playing"),
    ("", ""),
    ("while typing", "tab: chat, ctrl+ b f l x y: as above"),
];

pub fn draw(frame: &mut Frame, app: &App, table: &mut TableState) {
    let area = frame.area();
    let log_height = if app.show_log {
        (area.height / 3).clamp(4, 14)
    } else {
        0
    };
    let [header, prompt, list, log, rule, detail, help] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(log_height),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);

    draw_header(frame, app, header);
    draw_prompt(frame, app, prompt);

    let rows = app.rows();
    let selected = app.selected_index(&rows);
    let row = selected.map(|i| &rows[i]);
    let list = if app.config.covers {
        draw_cover(frame, app, row, list)
    } else {
        list
    };
    if rows.is_empty() {
        frame.render_widget(Paragraph::new(empty_text(app)), list);
    } else {
        let now = Timestamp::now();
        let cells = rows.iter().map(|row| table_row(app, row, now));
        let widths = [
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(2),
            Constraint::Length(22),
            Constraint::Fill(1),
            Constraint::Length(7),
            Constraint::Length(7),
        ];
        let widget = Table::new(cells, widths)
            .highlight_symbol(" > ".magenta().bold())
            .highlight_spacing(HighlightSpacing::Always)
            .row_highlight_style(Style::new().bold());
        table.select(selected);
        frame.render_stateful_widget(widget, list, table);
    }

    if app.show_log {
        draw_log(frame, app, row, log);
    }
    frame.render_widget(line(), rule);
    frame.render_widget(detail_line(app, row), detail);
    frame.render_widget(Line::from(main_keys(app)).dark_gray(), help);

    if let Some(panel) = &app.panel {
        draw_panel(frame, app, panel);
    }
    if let Some(extra) = &app.removing {
        let question = format!("  Remove {} from the extras?  ", extra.name);
        let keys = Line::from(vec![
            "  y".cyan(),
            " yes   ".into(),
            "n".cyan(),
            " no".into(),
        ]);
        let lines = vec![Line::default(), question.into(), Line::default(), keys];
        popup(frame, " remove ".into(), lines);
    }
    if app.show_help {
        draw_help(frame);
    }
}

/// The most used keys of what is shown, in at most 80 columns.
fn main_keys(app: &App) -> &'static str {
    match (&app.view, app.filtering) {
        (View::Categories, true) => " enter done   ctrl+f favourite   esc clear",
        (View::Search, true) => " enter done   tab chat   esc clear",
        (View::Extras, true) => {
            " enter watch   tab chat   ctrl+f favourite, or add a link   esc clear"
        }
        (_, true) => " enter watch   tab chat   ctrl+f favourite   ctrl+b bell   esc clear",
        (View::Categories, _) => " enter open  f favourite  / find  r refresh  ? keys  q quit",
        (View::Extras, _) if app.extras.is_empty() => " / add a link  ? keys  q quit",
        (View::Extras, _) => {
            " enter watch  c chat  x close  f star  b bell  d remove  / find  ? keys  q quit"
        }
        _ => " enter watch  c chat  x close  f star  b bell  Q quality  / find  ? keys  q quit",
    }
}

fn line() -> Block<'static> {
    Block::new()
        .borders(Borders::TOP)
        .border_style(Style::new().dark_gray())
}

fn draw_header(frame: &mut Frame, app: &App, area: Rect) {
    let mut title = vec![" lurktui ".magenta().bold()];
    let following = match app.live.len() {
        0 => "Following".to_owned(),
        live => format!("Following ({live} live)"),
    };
    let category = matches!(app.view, View::Category(_));
    for (key, name, current) in [
        ("1", following.as_str(), app.view == View::Following),
        ("2", "Top", app.view == View::Top),
        ("3", "Categories", app.view == View::Categories || category),
        ("4", "Search", app.view == View::Search),
        ("5", "Extras", app.view == View::Extras),
    ] {
        title.push(format!(" {key} ").dark_gray());
        let name = format!("{name} ");
        title.push(if current {
            // Otherwise it would take the grey of the line.
            name.fg(Color::Reset).bold()
        } else {
            name.dark_gray()
        });
    }
    let page = app.query().and_then(|q| app.pages.get(&q));
    let (loading, at) = match app.view {
        View::Following => (app.loading, app.updated),
        View::Extras => (!app.pending_checks.is_empty(), None),
        _ => {
            let query = app.query();
            (query.is_some() && app.pending == query, page.map(|p| p.at))
        }
    };
    let updated = match at {
        _ if loading => " loading... ".to_owned(),
        Some(at) => format!(" {} ago ", ago(at.elapsed().as_secs())),
        None => String::new(),
    };
    let updated = Line::from(updated).dark_gray().right_aligned();
    frame.render_widget(line().title(Line::from(title)).title(updated), area);
}

fn draw_prompt(frame: &mut Frame, app: &App, area: Rect) {
    if app.filtering || !app.filter.is_empty() {
        let text = Line::from(vec![" / ".cyan().bold(), app.filter.as_str().into()]);
        if app.filtering && app.panel.is_none() && !app.show_help {
            let x = area.x + (text.width() as u16).min(area.width.saturating_sub(1));
            frame.set_cursor_position((x, area.y));
        }
        frame.render_widget(text, area);
    } else if let View::Category(game) = &app.view {
        let name = format!(" {} ", game.name);
        let text = Line::from(vec![name.cyan().bold(), " esc back".dark_gray()]);
        frame.render_widget(text, area);
    }
}

pub fn has_room_for_cover(width: u16) -> bool {
    width >= LIST_WIDTH + 2 + COVER_WIDTH.start()
}

/// Draws the cover on the right and returns what is left for the list. The
/// place is kept if there is no cover, so the list does not jump.
fn draw_cover(frame: &mut Frame, app: &App, row: Option<&Row>, area: Rect) -> Rect {
    let width = area.width.saturating_sub(LIST_WIDTH + 2);
    // Below it is the name of the category.
    let height = (width.min(*COVER_WIDTH.end()) * 2 / 3).min(area.height.saturating_sub(2));
    let width = height * 3 / 2;
    if !COVER_WIDTH.contains(&width) {
        return area;
    }
    let [list, _, place, _] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(width),
        Constraint::Length(1),
    ])
    .areas(area);
    let cover = row.and_then(|row| app.cover(row));
    // A thumbnail is wider than high.
    let height = cover.map_or(height, |cover| cover.rows(width).min(height));
    if let Some(cover) = cover {
        cover.draw(Rect { height, ..place }, frame.buffer_mut());
    }
    if let Some((_, name)) = row.and_then(Row::category) {
        let y = place.y + height + 1;
        let below = Rect {
            y,
            height: place.bottom() - y,
            ..place
        };
        let name = Paragraph::new(name.bold()).wrap(Wrap { trim: true });
        frame.render_widget(name.centered(), below);
    }
    list
}

fn draw_log(frame: &mut Frame, app: &App, row: Option<&Row>, area: Rect) {
    let (title, lines) = match app.log(row) {
        Some((label, path)) => {
            let lines = log_tail(path, area.height.saturating_sub(1).into());
            (format!(" streamlink: {label} "), lines)
        }
        None => {
            let text = "   nothing opened from this list yet".to_owned();
            (" streamlink ".to_owned(), vec![text])
        }
    };
    let width = usize::from(area.width).saturating_sub(2).max(1);
    let mut text: Vec<Line> = Vec::new();
    for line in lines {
        let style = if line.starts_with("error: ") {
            Style::new().red()
        } else if line.starts_with("$ ") {
            Style::new().cyan()
        } else {
            Style::new()
        };
        let chars: Vec<char> = line.chars().collect();
        for part in chars.chunks(width) {
            let part: String = part.iter().collect();
            text.push(Line::styled(format!(" {part}"), style));
        }
    }
    // The end is what matters if it does not all fit.
    let room = usize::from(area.height).saturating_sub(1);
    text.drain(..text.len().saturating_sub(room));
    let block = line().title(title.yellow());
    frame.render_widget(Paragraph::new(text).block(block), area);
}

fn popup(frame: &mut Frame, title: String, lines: Vec<Line>) {
    let width = lines.iter().map(Line::width).max().unwrap_or(0);
    let width = (width.max(title.chars().count()) + 4) as u16;
    let height = lines.len() as u16 + 2;
    let area = frame
        .area()
        .centered(Constraint::Length(width), Constraint::Length(height));
    let block = Block::bordered()
        .border_style(Style::new().magenta())
        .title(title.bold());
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_panel(frame: &mut Frame, app: &App, panel: &Panel) {
    let mut lines = vec![Line::default()];
    for (i, (name, value, note)) in panel.fields().into_iter().enumerate() {
        let current = i == panel.field;
        let mark = if current { " > " } else { "   " };
        let value = if current {
            format!("< {value} >").cyan().bold()
        } else {
            format!("  {value}  ").into()
        };
        let gap = " ".repeat(20_usize.saturating_sub(value.width()));
        lines.push(Line::from(vec![
            mark.magenta().bold(),
            format!("{name:<13}").into(),
            value,
            gap.into(),
            format!("{note:<34}").dark_gray(),
        ]));
    }
    lines.push(Line::default());
    let open = app.launch_status(&panel.target.label).is_some();
    let save = if open { "save and reopen" } else { "save" };
    let keys = format!("   left/right change   enter {save}   esc cancel");
    lines.push(Line::from(keys).dark_gray());
    popup(frame, format!(" {} ", panel.target.label), lines);
}

fn draw_help(frame: &mut Frame) {
    let lines = HELP
        .iter()
        .map(|(key, what)| Line::from(vec![format!("  {key:<20}").cyan(), (*what).into()]))
        .collect();
    popup(frame, " keys ".into(), lines);
}

fn table_row<'a>(app: &App, row: &Row, now: Timestamp) -> TableRow<'a> {
    let mut mark = "○".dark_gray();
    let mut star = Span::raw(" ");
    let mut ring = Span::raw(" ");
    let mut middle = String::new();
    let (mut viewers, mut up) = (String::new(), String::new());
    let mut dim = false;
    // Of the column that holds the viewers, or the site of an extra.
    let mut viewers_style = Style::new();
    let name = match row {
        Row::Typed(target) => {
            mark = "+".cyan();
            middle = format!("open {}", target.url);
            target.label.clone()
        }
        Row::Category(game) => {
            // The name may be longer than the column for channel names.
            let star = match app.is_favourite(game) {
                true => Cell::from("★".yellow()),
                false => Cell::from(""),
            };
            return TableRow::new(
                [Cell::from(""), star, Cell::from("")]
                    .into_iter()
                    .chain([Cell::from(game.name.clone()).column_span(4)]),
            );
        }
        Row::Extra {
            extra,
            favourite,
            bell,
            check,
            ..
        } => {
            if *favourite {
                star = "★".yellow();
            }
            if *bell {
                ring = "🔔".yellow();
            }
            viewers = extra.target.site().to_owned();
            dim = !matches!(check, Some(Check::Live(_)));
            viewers_style = site_style(&viewers);
            if dim {
                // Half as bright in most terminals.
                viewers_style = viewers_style.dim();
            }
            middle = match check {
                Some(Check::Live(info)) => {
                    mark = "●".red();
                    info.title.clone().unwrap_or_default()
                }
                Some(Check::Offline) => "offline".into(),
                Some(Check::Failed(_)) => "unknown".into(),
                None => "checking...".into(),
            };
            extra.name.clone()
        }
        Row::Channel {
            name,
            favourite,
            bell,
            live,
            ..
        } => {
            if *favourite {
                star = "★".yellow();
            }
            if *bell {
                ring = "🔔".yellow();
            }
            if let Some(stream) = live {
                mark = "●".red();
                middle = stream.game.clone();
                viewers = count(stream.viewers);
                up = uptime((now.as_second() - stream.started_at.as_second()).max(0));
            } else {
                dim = true;
                // Without a successful update, "offline" would be a guess.
                if app.updated.is_some() || app.view == View::Search {
                    middle = "offline".into();
                }
            }
            name.clone()
        }
    };
    match app.launch_status(row.key()) {
        Some(Status::Playing) => mark = "▶".green(),
        Some(_) => mark = "…".yellow(),
        None => {}
    }
    let middle_style = if dim {
        Style::new()
    } else {
        Style::new().cyan()
    };
    let cells = TableRow::new([
        Cell::from(mark),
        Cell::from(star),
        Cell::from(ring),
        Cell::from(name),
        Cell::from(middle).style(middle_style),
        Cell::from(Text::from(viewers).right_aligned()).style(viewers_style),
        Cell::from(Text::from(up).right_aligned()).dark_gray(),
    ]);
    if dim { cells.dark_gray() } else { cells }
}

fn site_style(site: &str) -> Style {
    Style::new().fg(match site {
        "youtube" => Color::LightRed,
        "kick" => Color::LightGreen,
        "twitch" => Color::LightMagenta,
        _ => Color::White,
    })
}

fn detail_line<'a>(app: &'a App, row: Option<&Row>) -> Line<'a> {
    if let Some(message) = &app.message {
        return Line::from(format!(" {message}")).yellow();
    }
    // What is being opened matters more than the title of the selected row.
    for (launch, status) in app.launches.iter().rev() {
        if let Status::Opening(step) = status {
            return Line::from(format!(" opening {}: {step}", launch.target.label)).yellow();
        }
    }
    if let Some(Row::Extra { check, .. }) = row {
        return match check {
            Some(Check::Live(info)) => {
                let texts = [&info.title, &info.category].into_iter().flatten();
                let texts: Vec<&str> = texts.map(String::as_str).collect();
                Line::from(format!(" {}", texts.join("  ·  ")))
            }
            Some(Check::Failed(reason)) => Line::from(format!(" {reason}")).yellow(),
            _ => Line::default(),
        };
    }
    if app.need_login && app.view != View::Extras {
        return Line::from(" no live status: not logged in to Twitch (run: stream login)").yellow();
    }
    match row {
        Some(Row::Channel { live: Some(s), .. }) => Line::from(format!(" {}", s.title)),
        _ => Line::default(),
    }
}

fn empty_text(app: &App) -> Text<'static> {
    let query = app.query();
    let loading = match &query {
        None => app.view == View::Following && app.loading,
        Some(query) => !app.pages.contains_key(query),
    };
    let lines: &[&str] = if loading {
        &["loading..."]
    } else if app.view == View::Search && query.is_none() {
        &["Type to search all Twitch channels, or paste a link."]
    } else if app.view == View::Extras && app.filter.is_empty() {
        &[
            "Your own streams from YouTube, TikTok and Kick. To add one:",
            "",
            "/                 type or paste its link here, then press ctrl+f",
            "in the browser    right-click its page, Add to my list",
            "in a terminal     stream extra add LINK NAME",
        ]
    } else if app.need_login && app.view != View::Extras {
        &[
            "Your Twitch follows will be listed here.",
            "",
            "stream login    connect your Twitch account",
            "/               type a channel name or paste a link to open it now",
            "ctrl+f          while typing: keep that channel in this list",
        ]
    } else if matches!(query, Some(Query::Streams(_))) && app.filter.is_empty() {
        &["no live streams"]
    } else if !app.filter.is_empty() {
        &["nothing found"]
    } else {
        &["no channels to show"]
    };
    let mut text = vec![Line::default()];
    text.extend(
        lines
            .iter()
            .map(|l| Line::from(format!("   {l}")).dark_gray()),
    );
    Text::from(text)
}

pub fn count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_949 => format!("{:.1}k", n as f64 / 1_000.0),
        _ => format!("{:.1}M", n as f64 / 1_000_000.0),
    }
}

pub fn uptime(secs: i64) -> String {
    let (h, m) = (secs / 3600, secs / 60 % 60);
    if h > 0 {
        format!("{h}h{m:02}m")
    } else {
        format!("{m}m")
    }
}

fn ago(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m", secs / 60)
    }
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend, style::Modifier};

    use super::*;
    use crate::{
        app::{Page, tests as sample},
        store::{Config, Playback, State},
        target::Target,
    };

    fn screen(app: &App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|f| draw(f, app, &mut TableState::default()))
            .unwrap();
        terminal.backend().to_string()
    }

    fn check(app: &App, parts: &[&str]) {
        let text = screen(app, 84, 24);
        println!("{text}");
        for part in parts {
            assert!(text.contains(part), "no {part:?} in:\n{text}");
        }
    }

    fn sample_panel() -> Panel {
        let target = Target::parse("bravo").unwrap();
        Panel::new(target, Playback::default(), &Config::default())
    }

    #[test]
    fn shows_channels_and_title() {
        let mut app = sample::sample();
        app.updated = Some(std::time::Instant::now());
        check(
            &app,
            &[
                "(3 live)",
                "41.7k",
                "2h05m",
                "offline",
                "★",
                "🔔",
                "Bravo plays Chess",
            ],
        );
    }

    #[test]
    fn shows_categories_and_search() {
        let mut app = sample::sample();
        app.view = View::Categories;
        let name = "A Game With Quite A Long Name: Remastered Edition";
        let page = Page {
            games: vec![sample::game(name)],
            ..Page::default()
        };
        app.add_page(Query::Games(String::new()), false, Ok(page));
        check(&app, &[name]);
        app.view = View::Search;
        check(&app, &["Type to search"]);
    }

    #[test]
    fn shows_extras() {
        let mut app = sample::sample_extras();
        app.view = View::Extras;
        check(&app, &["Space", "youtube", "checking...", "🔔", "5 Extras"]);
        let extra = app.extras[0].clone();
        let info = crate::extras::Info {
            title: Some("Moon".into()),
            category: Some("Science".into()),
            ..Default::default()
        };
        app.set_check(&extra, Check::Live(info));
        check(&app, &["Moon  ·  Science"]);
        app.set_check(&extra, Check::Failed("no network".into()));
        check(&app, &["unknown", "no network"]);
        app.removing = Some(extra);
        check(&app, &["Remove Space from the extras?", "y yes   n no"]);
        app.removing = None;
        app.extras.clear();
        check(&app, &["stream extra add"]);
    }

    #[test]
    fn shows_the_keys_of_the_view() {
        let mut app = sample::sample_extras();
        for (view, key) in [
            (View::Following, "Q quality"),
            (View::Categories, "enter open"),
            (View::Extras, "d remove"),
        ] {
            app.view = view;
            app.filtering = false;
            assert!(main_keys(&app).contains(key) && main_keys(&app).len() <= 80);
            app.filtering = true;
            assert!(main_keys(&app).contains("esc clear") && main_keys(&app).len() <= 80);
        }
    }

    #[test]
    fn colours_the_site() {
        let mut app = sample::sample_extras();
        app.view = View::Extras;
        app.set_check(&app.extras[0].clone(), Check::Offline);
        app.set_check(&app.extras[1].clone(), Check::Live(Default::default()));
        let mut terminal = Terminal::new(TestBackend::new(84, 24)).unwrap();
        let draw = |f: &mut Frame| draw(f, &app, &mut TableState::default());
        terminal.draw(draw).unwrap();
        let buffer = terminal.backend().buffer();
        let site = |y, letter| {
            let mut cells = (60..84).map(|x| &buffer[(x, y)]);
            let cell = cells.find(|c| c.symbol() == letter).unwrap();
            (cell.fg, cell.modifier.contains(Modifier::DIM))
        };
        assert_eq!(site(2, "k"), (Color::LightGreen, false));
        assert_eq!(site(3, "y"), (Color::LightRed, true));
    }

    #[test]
    fn shows_popups_and_log() {
        let mut app = sample::sample();
        app.show_log = true;
        check(&app, &[" streamlink ", "nothing opened"]);
        app.panel = Some(sample_panel());
        check(&app, &["Low latency", "Segments"]);
        app.panel = None;
        app.show_help = true;
        check(&app, &["copy the link", "while typing"]);
    }

    #[test]
    fn shows_the_cover_if_there_is_room() {
        let mut app = sample::sample();
        app.add_cover("id-Chess".into(), Some(crate::cover::tests::sample()));
        let colours = |app: &App, width| {
            let mut terminal = Terminal::new(TestBackend::new(width, 30)).unwrap();
            let draw = |f: &mut Frame| draw(f, app, &mut TableState::default());
            terminal.draw(draw).unwrap();
            let cells = terminal.backend().buffer().content();
            let rgb = |c: &&ratatui::buffer::Cell| matches!(c.bg, ratatui::style::Color::Rgb(..));
            cells.iter().filter(rgb).count()
        };
        // The sample is twice as wide as high.
        assert_eq!(colours(&app, 120), 34 * 8);
        assert_eq!(colours(&app, 88), 15 * 3);
        assert_eq!(colours(&app, 80), 0);
        app.config.covers = false;
        assert_eq!(colours(&app, 120), 0);
    }

    #[test]
    fn survives_any_size() {
        let mut app = sample::sample();
        app.add_cover("id-Chess".into(), Some(crate::cover::tests::sample()));
        app.filter = "a".into();
        app.filtering = true;
        app.show_log = true;
        for (w, h) in [(1, 1), (10, 3), (30, 6), (300, 80)] {
            screen(&app, w, h);
            app.panel = Some(sample_panel());
            app.show_help = true;
            screen(&app, w, h);
        }
        let mut app = App::new(Config::default(), State::default());
        app.need_login = true;
        check(&app, &["stream login"]);
    }

    #[test]
    fn numbers() {
        let counts = [999, 1_000, 999_949, 999_950].map(count);
        assert_eq!(counts, ["999", "1.0k", "999.9k", "1.0M"]);
        let times = [59, 3_599, 3_600, 93_660].map(uptime);
        assert_eq!(times, ["0m", "59m", "1h00m", "26h01m"]);
    }
}
