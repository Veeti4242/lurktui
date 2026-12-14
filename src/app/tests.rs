use super::*;

pub fn stream(name: &str, game: &str, viewers: u64, hours: i64) -> LiveStream {
    LiveStream {
        login: name.to_lowercase(),
        name: name.into(),
        game_id: format!("id-{game}"),
        game: game.into(),
        title: format!("{name} plays {game}"),
        viewers,
        started_at: Timestamp::now() - jiff::SignedDuration::from_mins(hours * 60 + 5),
    }
}

fn follow(name: &str) -> Follow {
    Follow {
        login: name.to_lowercase(),
        name: name.into(),
    }
}

pub fn game(name: &str) -> Game {
    Game {
        id: format!("id-{name}"),
        name: name.into(),
    }
}

pub fn sample() -> App {
    App {
        follows: ["Alpha", "Bravo", "Charlie", "Delta"].map(follow).into(),
        live: vec![
            stream("Bravo", "Chess", 900, 2),
            stream("Charlie", "Just Chatting", 41_700, 11),
            stream("Delta", "Counter-Strike", 1_250, 0),
        ],
        saved: State {
            favourites: vec!["bravo".into()],
            bells: vec!["alpha".into()],
            ..State::default()
        },
        ..App::default()
    }
}

fn keys(app: &App) -> Vec<String> {
    app.rows().iter().map(|r| r.key().to_owned()).collect()
}

fn press(app: &mut App, code: KeyCode) -> Option<Action> {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn letter(app: &mut App, c: char) -> Option<Action> {
    press(app, KeyCode::Char(c))
}

fn ctrl(app: &mut App, code: KeyCode) -> Option<Action> {
    app.on_key(KeyEvent::new(code, KeyModifiers::CONTROL))
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        assert_eq!(letter(app, c), None);
    }
}

#[test]
fn order_and_offline_toggle() {
    let mut app = sample();
    assert_eq!(keys(&app), ["bravo", "charlie", "delta", "alpha"]);
    letter(&mut app, 'o');
    assert_eq!(keys(&app), ["bravo", "charlie", "delta"]);
}

#[test]
fn selection_survives_updates() {
    let mut app = sample();
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Down);
    app.live.retain(|s| s.login != "charlie");
    let rows = app.rows();
    assert_eq!(rows[app.selected_index(&rows).unwrap()].key(), "delta");
    // Even when the selected channel and most others disappear.
    app.follows.clear();
    app.live.clear();
    app.saved.bells.clear();
    assert_eq!(app.selected_index(&app.rows()), Some(0));
}

#[test]
fn filter_and_open() {
    let mut app = sample();
    type_text(&mut app, "/COUNTER");
    assert_eq!(app.rows()[0].key(), "delta");
    let action = press(&mut app, KeyCode::Enter);
    let delta = Target::twitch("delta").unwrap();
    assert_eq!(action, Some(Action::Open(delta)));
    assert!(app.filter.is_empty() && !app.filtering);
}

#[test]
fn typed_channel_or_link() {
    let mut app = sample();
    type_text(&mut app, "/quin69");
    assert_eq!(keys(&app), ["quin69"]);
    let action = ctrl(&mut app, KeyCode::Char('f'));
    assert_eq!(action, Some(Action::ToggleFavourite("quin69".into())));

    press(&mut app, KeyCode::Esc);
    type_text(&mut app, "/https://youtu.be/W7pvTphFYrA");
    assert_eq!(ctrl(&mut app, KeyCode::Char('b')), None); // after adding it
    let video = Target::parse("youtu.be/W7pvTphFYrA").unwrap();
    assert_eq!(
        ctrl(&mut app, KeyCode::Char('f')),
        Some(Action::AddExtra(video))
    );
    match press(&mut app, KeyCode::Enter) {
        Some(Action::Open(t)) => assert!(t.url.ends_with("watch?v=W7pvTphFYrA")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn letters_act_only_outside_typing() {
    let mut app = sample();
    press(&mut app, KeyCode::End);
    let alpha = Target::parse("alpha").unwrap();
    let url = alpha.url.clone();
    // Offline channels have a chat too.
    assert_eq!(letter(&mut app, 'c'), Some(Action::Chat(alpha)));
    let bell = Some(Action::ToggleBell("alpha".into()));
    assert_eq!(letter(&mut app, 'b'), bell);
    assert_eq!(letter(&mut app, 'y'), Some(Action::Copy(url.clone())));
    let browse = ctrl(&mut app, KeyCode::Enter);
    assert_eq!(browse, Some(Action::Browse(url)));
    assert_eq!(letter(&mut app, 'x'), None);
    assert_eq!(app.message.as_deref(), Some("alpha is not open"));

    // While typing they are text, and Tab opens the chat.
    type_text(&mut app, "/cbyxlq");
    let typed = Target::parse("cbyxlq").unwrap();
    assert_eq!(press(&mut app, KeyCode::Tab), Some(Action::Chat(typed)));
    assert!(!app.show_log);
}

#[test]
fn notifies_once_about_new_streams_with_a_bell() {
    let alpha = stream("Alpha", "Chess", 10, 0);
    let bravo = stream("Bravo", "Chess", 10, 0);
    let zulu = stream("Zulu", "Chess", 10, 0);
    let bells = State {
        bells: vec!["alpha".into(), "zulu".into()],
        ..State::default()
    };

    let mut app = App {
        follows: sample().follows,
        saved: bells.clone(),
        ..App::default()
    };
    let mut update = |live: &[&LiveStream]| {
        let live = live.iter().map(|s| (*s).clone()).collect();
        let started = app.set_live(live, vec!["zulu".into()]);
        started.into_iter().map(|s| s.login).collect::<Vec<_>>()
    };
    assert!(update(&[]).is_empty());
    assert_eq!(update(&[&alpha, &bravo]), ["alpha"]);
    assert!(update(&[&bravo]).is_empty());
    assert!(update(&[&alpha]).is_empty(), "the same stream came back");
    assert_eq!(update(&[&alpha, &zulu]), ["zulu"]);

    // Streams that are live when the list opens are not news, and neither is
    // one whose bell was set while it was already live.
    let mut app = App {
        saved: bells,
        ..App::default()
    };
    assert!(app.set_live(vec![alpha], vec![]).is_empty());
    assert!(app.set_live(vec![zulu], vec!["zulu".into()]).is_empty());
}

#[test]
fn browses_categories() {
    let mut app = sample();
    letter(&mut app, '3');
    let (query, cursor) = app.needed().unwrap();
    assert_eq!(query, Query::Games(String::new()));
    assert_eq!(cursor, None);
    app.pending = Some(query.clone());
    assert!(app.needed().is_none(), "asked twice");
    let page = Page {
        games: vec![game("Chess"), game("Art")],
        ..Page::default()
    };
    app.add_page(query, false, Ok(page));
    assert!(app.needed().is_none());

    press(&mut app, KeyCode::Down);
    assert_eq!(press(&mut app, KeyCode::Enter), None);
    assert_eq!(app.view, View::Category(game("Art")));
    let (query, _) = app.needed().unwrap();
    let mut page = Page {
        live: vec![stream("Xray", "Art", 5, 1)],
        cursor: Some("next".into()),
        ..Page::default()
    };
    app.add_page(query.clone(), false, Ok(page.clone()));
    assert_eq!(keys(&app), ["xray"]);

    // The next page is appended without doubles.
    let (_, cursor) = app.needed().unwrap();
    assert_eq!(cursor.as_deref(), Some("next"));
    page.live.push(stream("Yankee", "Art", 3, 1));
    page.cursor = None;
    app.add_page(query, true, Ok(page));
    assert_eq!(keys(&app), ["xray", "yankee"]);

    press(&mut app, KeyCode::Esc);
    assert_eq!(app.view, View::Categories);
    assert_eq!(app.selected_index(&app.rows()), Some(1));
}

#[test]
fn loads_each_cover_once() {
    let mut app = sample();
    app.config.covers = true;
    let [chess, chatting, strike] =
        ["id-Chess", "id-Just Chatting", "id-Counter-Strike"].map(str::to_owned);
    let all = [chess.clone(), chatting.clone(), strike.clone()];
    assert_eq!(app.needed_covers(), all, "from the selected one on");
    letter(&mut app, 'j');
    letter(&mut app, 'j');
    let near = [strike.clone(), chatting.clone(), chess.clone()];
    assert_eq!(app.needed_covers(), near);

    app.pending_covers.extend(all);
    assert!(app.needed_covers().is_empty(), "being loaded");
    app.add_cover(chess.clone(), None);
    assert!(app.needed_covers().is_empty(), "known to have no cover");
    letter(&mut app, 'r');
    assert_eq!(app.needed_covers(), [chess], "tried again");
    letter(&mut app, 'i');
    assert!(app.needed_covers().is_empty(), "hidden");
}

#[test]
fn loading_covers_ahead_ends() {
    let mut app = sample();
    let games = (0..1000).map(|n| game(&n.to_string())).collect();
    let page = Page {
        games,
        ..Page::default()
    };
    letter(&mut app, '3');
    app.add_page(Query::Games(String::new()), false, Ok(page));
    let load_all = |app: &mut App| {
        for _ in 0..1000 {
            let needed = app.needed_covers();
            if needed.is_empty() {
                return;
            }
            app.pending_covers.extend(needed.iter().cloned());
            needed.into_iter().for_each(|id| app.add_cover(id, None));
        }
        panic!("never ends");
    };
    load_all(&mut app);
    assert_eq!(app.covers.len(), MAX_COVERS);
    letter(&mut app, 'G');
    load_all(&mut app);
    assert!(app.covers.contains_key("id-999"));
}

#[test]
fn loads_the_other_views_ahead() {
    let mut app = sample();
    assert_eq!(app.needed(), None, "Following comes first");
    app.set_live(Vec::new(), Vec::new());
    let games = Query::Games(String::new());
    assert_eq!(app.needed(), Some((games.clone(), None)));
    app.add_page(games, false, Ok(Page::default()));
    let top = Query::Streams(None);
    assert_eq!(app.needed(), Some((top.clone(), None)));
    app.add_page(top, false, Ok(Page::default()));
    assert_eq!(app.needed(), None);
}

#[test]
fn favourite_categories_are_first() {
    let mut app = sample();
    letter(&mut app, '3');
    let page = Page {
        games: ["Chess", "Art", "Music"].map(game).into(),
        ..Page::default()
    };
    app.add_page(Query::Games(String::new()), false, Ok(page));
    letter(&mut app, 'j');
    let toggle = Some(Action::ToggleCategory(game("Art")));
    assert_eq!(letter(&mut app, 'f'), toggle);
    // One that is not in the list is shown too.
    app.saved.categories = vec![game("Art"), game("Go")];
    assert_eq!(keys(&app), ["id-Art", "id-Go", "id-Chess", "id-Music"]);
    assert_eq!(letter(&mut app, 'f'), toggle, "the cursor stays on it");
    type_text(&mut app, "/go");
    assert_eq!(keys(&app), ["id-Go"]);
}

#[test]
fn best_category_match_is_first() {
    let mut app = sample();
    letter(&mut app, '3');
    type_text(&mut app, "/art");
    let page = Page {
        games: ["Smart", "Arthur", "Art"].map(game).into(),
        ..Page::default()
    };
    app.add_page(Query::Games("art".into()), false, Ok(page));
    assert_eq!(keys(&app), ["id-Art", "id-Arthur", "id-Smart"]);
}

#[test]
fn searches_after_a_pause() {
    let mut app = sample();
    letter(&mut app, '4');
    assert!(app.filtering && app.needed().is_none());
    type_text(&mut app, "Bob");
    assert!(app.needed().is_none(), "did not wait");
    app.typed_at = Instant::now().checked_sub(TYPING_PAUSE);
    let (query, _) = app.needed().unwrap();
    assert_eq!(query, Query::Channels("bob".into()));
    let page = Page {
        live: vec![stream("Bobby", "Art", 5, 1), stream("Bobo", "Art", 9, 1)],
        offline: vec![follow("Bob")],
        ..Page::default()
    };
    app.add_page(query, false, Ok(page));
    assert_eq!(keys(&app), ["bob", "bobo", "bobby"]);
    // Enter ends the typing, the next one opens.
    assert_eq!(press(&mut app, KeyCode::Enter), None);
    let bob = Target::parse("bob").unwrap();
    assert_eq!(press(&mut app, KeyCode::Enter), Some(Action::Open(bob)));
    assert_eq!(app.filter, "Bob");
}

#[test]
fn failed_page_is_not_retried_at_once() {
    let mut app = sample();
    letter(&mut app, '2');
    let (query, _) = app.needed().unwrap();
    app.add_page(query, false, Err(NeedLogin.into()));
    assert!(app.need_login && app.needed().is_none());
    letter(&mut app, 'r');
    assert!(app.needed().is_some());
}

#[test]
fn altgr_types_characters() {
    let mut app = sample();
    letter(&mut app, '/');
    let altgr = KeyModifiers::CONTROL | KeyModifiers::ALT;
    app.on_key(KeyEvent::new(KeyCode::Char('@'), altgr));
    assert_eq!(app.filter, "@");
}

#[test]
fn empty_list_is_safe() {
    let mut app = App::default();
    for view in "12345".chars() {
        letter(&mut app, view);
        press(&mut app, KeyCode::Esc);
        type_text(&mut app, "cfbxyQjkgG");
        for code in [KeyCode::Enter, KeyCode::Down, KeyCode::End, KeyCode::Esc] {
            assert_eq!(press(&mut app, code), None);
            assert_eq!(ctrl(&mut app, code), None);
        }
    }
    assert_eq!(letter(&mut app, 'q'), Some(Action::Quit));
}

fn live_check(id: &str) -> Check {
    Check::Live(extras::Info {
        id: Some(id.into()),
        title: Some(format!("title {id}")),
        category: None,
    })
}

/// Two extras, of which the second has a bell.
pub fn sample_extras() -> App {
    let extras = [("youtube.com/@NASA", "Space"), ("kick.com/train", "")];
    let mut app = App {
        extras: extras.map(|(l, n)| extras::tests::extra(l, n)).into(),
        ..sample()
    };
    let bell = app.extras[1].target.url.clone();
    app.saved.extra_bells.push(bell);
    app
}

#[test]
fn checks_extras_when_needed() {
    let mut app = sample_extras();
    let [nasa, train] = [app.extras[0].clone(), app.extras[1].clone()];
    assert_eq!(app.needed_checks(), std::slice::from_ref(&train));
    letter(&mut app, '5');
    assert_eq!(app.needed_checks(), [nasa.clone(), train.clone()]);
    app.pending_checks.insert(nasa.target.url.clone());
    assert_eq!(app.needed_checks(), std::slice::from_ref(&train));

    app.set_check(&nasa, Check::Offline);
    app.set_check(&train, live_check("1"));
    assert!(app.needed_checks().is_empty());
    assert_eq!(keys(&app), ["kick train", "youtube @NASA"], "live first");
    letter(&mut app, 'o');
    assert_eq!(keys(&app), ["kick train"]);
    type_text(&mut app, "/space");
    assert_eq!(keys(&app), ["youtube @NASA"]);
    press(&mut app, KeyCode::Esc);
    letter(&mut app, 'r');
    assert_eq!(app.needed_checks(), [nasa, train]);
}

#[test]
fn notifies_about_extras_with_a_bell() {
    let mut app = sample_extras();
    let [nasa, train] = [app.extras[0].clone(), app.extras[1].clone()];
    let mut live = |extra, check| app.set_check(extra, check).map(|news| news.title);
    assert_eq!(live(&train, live_check("1")), None, "live from the start");
    assert_eq!(live(&train, Check::Offline), None);
    assert_eq!(live(&train, live_check("1")), None, "the same stream");
    assert_eq!(live(&train, live_check("2")), Some("title 2".into()));
    assert_eq!(live(&nasa, Check::Offline), None);
    assert_eq!(live(&nasa, live_check("3")), None, "no bell");
}

#[test]
fn favourite_extras_are_first() {
    let mut app = sample_extras();
    letter(&mut app, '5');
    assert_eq!(keys(&app), ["youtube @NASA", "kick train"]);
    let [nasa, train] = [app.extras[0].clone(), app.extras[1].clone()];
    app.saved.extra_favourites.push(train.target.url.clone());
    assert_eq!(keys(&app), ["kick train", "youtube @NASA"]);
    app.set_check(&train, Check::Offline);
    app.set_check(&nasa, live_check("1"));
    assert_eq!(keys(&app), ["youtube @NASA", "kick train"], "live first");
}

#[test]
fn finds_pictures_for_extras() {
    let mut app = sample_extras();
    let [nasa, train] = [app.extras[0].clone(), app.extras[1].clone()];
    app.set_live(Vec::new(), Vec::new());
    let live = |id: &str, category: &str| {
        Check::Live(extras::Info {
            id: Some(id.into()),
            title: None,
            category: Some(category.into()),
        })
    };
    app.set_check(&nasa, live("W7pvTphFYrA", "Music"));
    app.set_check(&train, live("1", "Chess (Board)"));
    let chess = Query::Games("chess".into());
    assert_ne!(app.needed(), Some((chess.clone(), None)), "not shown");
    letter(&mut app, '5');
    assert_eq!(app.needed(), Some((chess.clone(), None)));
    let page = Page {
        games: ["Chess 2", "Chess"].map(game).into(),
        ..Page::default()
    };
    app.add_page(chess.clone(), false, Ok(page));
    assert_ne!(app.needed(), Some((chess, None)), "asked twice");
    let rows = app.rows();
    let video = Some(("youtube/W7pvTphFYrA", "Music"));
    assert_eq!(rows[0].category(), video);
    assert_eq!(rows[1].category(), Some(("id-Chess", "Chess (Board)")));
}

#[test]
fn keys_for_extras() {
    let mut app = sample_extras();
    letter(&mut app, '5');
    let nasa = app.extras[0].clone();
    let bell = Some(Action::ToggleExtraBell(nasa.clone()));
    assert_eq!(letter(&mut app, 'b'), bell);
    let star = Some(Action::ToggleExtraFavourite(nasa.clone()));
    assert_eq!(letter(&mut app, 'f'), star);
    for no in [KeyCode::Char('n'), KeyCode::Esc, KeyCode::Enter] {
        assert_eq!(press(&mut app, KeyCode::Delete), None);
        assert_eq!(press(&mut app, no), None);
        assert_eq!(app.removing, None);
    }
    assert_eq!(letter(&mut app, 'd'), None);
    let remove = Some(Action::RemoveExtra(nasa.clone()));
    assert_eq!(letter(&mut app, 'y'), remove);
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        Some(Action::Open(nasa.target))
    );
}
