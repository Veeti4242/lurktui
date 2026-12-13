//! Draws the list. Only the terminal's own 16 colours are used, so it follows
//! the terminal theme.

use jiff::Timestamp;
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Style, Stylize},
    text::{Line, Span, Text},
    widgets::{
        Block, Borders, Cell, HighlightSpacing, Paragraph, Row as TableRow, Table, TableState,
    },
};

use crate::{
    app::{App, Row},
    launch::Status,
};

pub fn draw(frame: &mut Frame, app: &App, table: &mut TableState) {
    let [header, prompt, list, rule, detail, help] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    let line = || {
        Block::new()
            .borders(Borders::TOP)
            .border_style(Style::new().dark_gray())
    };
    let title = Line::from(vec![
        " stream ".magenta().bold(),
        format!("{} live ", app.live.len()).into(),
    ]);
    let updated = match app.updated {
        _ if app.loading => " updating... ".to_owned(),
        Some(at) => format!(" updated {} ago ", ago(at.elapsed().as_secs())),
        None => String::new(),
    };
    let updated = Line::from(updated).dark_gray().right_aligned();
    frame.render_widget(line().title(title).title(updated), header);

    if app.filtering || !app.filter.is_empty() {
        let text = Line::from(vec![" / ".cyan().bold(), app.filter.as_str().into()]);
        if app.filtering {
            let x = prompt.x + (text.width() as u16).min(prompt.width.saturating_sub(1));
            frame.set_cursor_position((x, prompt.y));
        }
        frame.render_widget(text, prompt);
    }

    let rows = app.rows();
    let selected = app.selected_index(&rows);
    if rows.is_empty() {
        frame.render_widget(Paragraph::new(empty_text(app)), list);
    } else {
        let now = Timestamp::now();
        let cells = rows.iter().map(|row| table_row(app, row, now));
        let widths = [
            Constraint::Length(1),
            Constraint::Length(1),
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

    frame.render_widget(line(), rule);
    frame.render_widget(detail_line(app, selected.map(|i| &rows[i])), detail);
    let keys = if app.filtering {
        " enter watch   tab chat   ctrl+f favourite   esc clear"
    } else {
        " enter watch  c chat  / find or open  f favourite  o offline  r refresh  q quit"
    };
    frame.render_widget(Line::from(keys).dark_gray(), help);
}

fn table_row<'a>(app: &App, row: &Row, now: Timestamp) -> TableRow<'a> {
    let mut mark = "○".dark_gray();
    let mut star = Span::raw(" ");
    let mut middle = String::new();
    let (mut viewers, mut up) = (String::new(), String::new());
    let mut dim = false;
    let name = match row {
        Row::Typed(target) => {
            mark = "+".cyan();
            middle = format!("open {}", target.url);
            target.label.clone()
        }
        Row::Channel {
            name,
            favourite,
            live,
            ..
        } => {
            if *favourite {
                star = "★".yellow();
            }
            if let Some(i) = live {
                let stream = &app.live[*i];
                mark = "●".red();
                middle = stream.game.clone();
                viewers = count(stream.viewers);
                up = uptime((now.as_second() - stream.started_at.as_second()).max(0));
            } else {
                dim = true;
                // Without a successful update, "offline" would be a guess.
                if app.updated.is_some() {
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
        Cell::from(name),
        Cell::from(middle).style(middle_style),
        Cell::from(Text::from(viewers).right_aligned()),
        Cell::from(Text::from(up).right_aligned()).dark_gray(),
    ]);
    if dim { cells.dark_gray() } else { cells }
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
    if app.need_login {
        return Line::from(" no live status: not logged in to Twitch (run: stream login)").yellow();
    }
    match row {
        Some(Row::Channel { live: Some(i), .. }) => Line::from(format!(" {}", app.live[*i].title)),
        _ => Line::default(),
    }
}

fn empty_text(app: &App) -> Text<'static> {
    let lines: &[&str] = if app.loading {
        &["loading..."]
    } else if !app.filter.is_empty() {
        &["nothing found"]
    } else if app.need_login {
        &[
            "Your Twitch follows will be listed here.",
            "",
            "stream login    connect your Twitch account",
            "/               type a channel name or paste a link to open it now",
            "ctrl+f          while typing: keep that channel in this list",
        ]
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

fn count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_949 => format!("{:.1}k", n as f64 / 1_000.0),
        _ => format!("{:.1}M", n as f64 / 1_000_000.0),
    }
}

fn uptime(secs: i64) -> String {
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
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;

    fn screen(app: &App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|f| draw(f, app, &mut TableState::default()))
            .unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn shows_channels_and_title() {
        let mut app = crate::app::tests::sample();
        app.updated = Some(std::time::Instant::now());
        let text = screen(&app, 80, 12);
        println!("{text}");
        for part in [
            "3 live",
            "41.7k",
            "2h05m",
            "offline",
            "★",
            "Bravo plays Chess",
        ] {
            assert!(text.contains(part), "no {part:?} in:\n{text}");
        }
    }

    #[test]
    fn survives_any_size() {
        let mut app = crate::app::tests::sample();
        app.filter = "a".into();
        app.filtering = true;
        for (w, h) in [(1, 1), (10, 3), (30, 6), (300, 80)] {
            screen(&app, w, h);
        }
        let mut app = App::default();
        app.need_login = true;
        println!("{}", screen(&app, 80, 12));
    }

    #[test]
    fn numbers() {
        let counts = [999, 1_000, 999_949, 999_950].map(count);
        assert_eq!(counts, ["999", "1.0k", "999.9k", "1.0M"]);
        let times = [59, 3_599, 3_600, 93_660].map(uptime);
        assert_eq!(times, ["0m", "59m", "1h00m", "26h01m"]);
    }
}
