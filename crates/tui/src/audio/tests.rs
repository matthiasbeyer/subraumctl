use crossterm::event::KeyCode;
use subraumctl_audio::{AudioRoom, PlaceState, SinkState, StreamState};

use super::*;
use crate::TuiOptions;
use crate::cli::TuiView;
use crate::testing::{self, press, screen};

const HACK: Place = Place::Room(AudioRoom::Hack);

fn known(volume: u16, muted: bool, attached: bool) -> Reading {
    Reading::Known(PlaceState {
        music: StreamState {
            sink: Some(SinkState { volume, muted }),
            receiver: attached,
        },
        soundboard: StreamState {
            sink: Some(SinkState {
                volume: 73,
                muted: false,
            }),
            receiver: true,
        },
    })
}

fn read(app: &mut App, place: Place, reading: Reading) {
    app.handle_audio_event(Event::Reading { place, reading });
}

fn tunnel(target: Target) -> Tunnel {
    Tunnel {
        module: 40,
        sink_name: target.local_sink(),
        server: Some("tcp:gretel".into()),
    }
}

/// An app on the Audio tab with the worker's end of the channel. elab has
/// no host here.
fn app(connect: bool) -> (App, UnboundedReceiver<Request>) {
    let mut options = testing::options(TuiView::Audio);
    options.audio.hosts = subraumctl_audio::Hosts::with_overrides(&["elab=".parse().unwrap()]);
    let mut app = testing::app(TuiOptions { connect, ..options });
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    app.audio_pulse.tx = Some(tx);
    (app, rx)
}

#[test]
fn hosts_are_followed_only_while_the_tab_is_open() {
    let (mut app, mut rx) = app(true);
    app.maybe_watch_audio();
    assert_eq!(rx.try_recv(), Ok(Request::Watch(true)));
    app.maybe_watch_audio();
    assert!(rx.try_recv().is_err(), "already following");

    press(&mut app, KeyCode::Esc);
    assert_eq!(app.section, Section::Overview);
    assert_eq!(rx.try_recv(), Ok(Request::Watch(false)));

    // --no-connect: nothing is read until the user asks.
    let (mut app, mut rx) = app_without_connect();
    app.maybe_watch_audio();
    app.check_audio_leftovers();
    assert!(rx.try_recv().is_err());
    press(&mut app, KeyCode::Char('r'));
    assert_eq!(rx.try_recv(), Ok(Request::Refresh));
}

fn app_without_connect() -> (App, UnboundedReceiver<Request>) {
    app(false)
}

#[test]
fn what_the_room_reports_replaces_unknown_and_sent_values() {
    let (mut app, _rx) = app(true);
    assert_eq!(app.audio.volumes[0], None);
    read(&mut app, HACK, known(65, true, false));
    assert_eq!(app.audio.volumes[0], Some(65));
    assert_eq!(app.audio.muted[0], Some(true));
    assert_eq!(app.audio.detached[0], Some(true));

    // A volume chosen and not sent survives every read, also one of the
    // same value: a room's volume dips while a soundboard sample plays.
    app.audio.chosen[0] = Some(50);
    read(&mut app, HACK, known(66, true, false));
    read(&mut app, HACK, known(50, true, false));
    assert_eq!(
        (app.audio.volumes[0], app.audio.chosen[0]),
        (Some(50), Some(50))
    );
    app.audio.chosen[0] = None;

    // A value assumed after sending lasts until the next read.
    app.audio.volumes[0] = Some(30);
    app.audio.muted[0] = Some(false);
    read(&mut app, HACK, known(31, false, true));
    assert_eq!(app.audio.volumes[0], Some(31));
    assert_eq!(app.audio.detached[0], Some(false));

    // An unreachable host keeps the last value set in this session.
    let make = Place::Room(AudioRoom::Make);
    app.audio.volumes[make.index()] = Some(40);
    read(&mut app, make, Reading::Unreachable("refused".into()));
    assert_eq!(app.audio.volumes[make.index()], Some(40));
}

/// Rooms in every state the tab can show, and a tunnel to hack.
fn filled() -> App {
    let (mut app, _rx) = app(true);
    read(&mut app, HACK, known(65, false, true));
    read(
        &mut app,
        Place::Room(AudioRoom::Make),
        Reading::Unreachable("Connection refused".into()),
    );
    read(
        &mut app,
        Place::Room(AudioRoom::Cook),
        known(40, true, false),
    );
    read(&mut app, Place::Room(AudioRoom::Elab), Reading::NoHost);
    read(&mut app, Place::Master, known(100, false, false));
    app.handle_audio_event(Event::Tunnels(vec![tunnel(Target::music(HACK))]));
    // The tunnel was not created by this run, so its removal is offered.
    assert!(app.popup.take().is_some());
    app.audio.chosen[0] = Some(55);
    app
}

#[test]
fn the_selected_room_and_a_line_per_room_fit_80x24() {
    let mut app = filled();
    let screen = screen(&mut app, 80, 24);
    for expected in [
        "[M] Raise maximum volume to 200%: off",
        "▶ hack",
        "music 65%→55%",
        "◄ 55%",
        "[m] unmuted",
        "[a/d] attached",
        "soundboard",
        "[,.] 73%",
        "[p] play to: ON",
        " room   music    muted attach play",
        "▶hack   65→55%   no    yes    yes",
        " make   host unreachable",
        " cook   40%      yes   no     no",
        " elab   no host",
        " all    100%     no    —      no",
    ] {
        assert!(screen.contains(expected), "{expected:?} is not on screen");
    }

    // The card follows the selection.
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    let screen = screen_text(&mut app);
    for expected in [
        "▶ cook",
        "music 40%",
        "[m] MUTED",
        "[a/d] DETACHED",
        "▶cook",
    ] {
        assert!(screen.contains(expected), "{expected:?} is not on screen");
    }

    app.handle_audio_event(Event::Unavailable("pactl was not found".into()));
    assert!(screen_text(&mut app).contains("No read-back: pactl cannot be run"));
}

#[test]
fn every_place_has_a_card_at_120x40() {
    let mut app = filled();
    let screen = screen(&mut app, 120, 40);
    for expected in [
        "▶ hack",
        " make ",
        " cook ",
        " elab ",
        " all rooms ",
        "music 65%→55%",
        "◄ 55%",
        "music 40%",
        "music 100%",
        "[m] MUTED",
        "[a/d] DETACHED",
        "host unreachable",
        "[p] no host",
        "[p] play to: ON",
        "[A/D] all rooms",
    ] {
        assert!(screen.contains(expected), "{expected:?} is not on screen");
    }
    assert_eq!(screen.matches("│soundboard").count(), 5);
    assert_eq!(screen.matches("[p]").count(), 5);
    // make and elab were never read.
    assert_eq!(screen.matches("[m] mute ?").count(), 2);
}

fn screen_text(app: &mut App) -> String {
    screen(app, 80, 24)
}

#[test]
fn the_card_for_all_rooms_plays_to_them_and_has_no_room_commands() {
    let (mut app, mut rx) = app(true);
    app.safe_mode = false;
    app.handle_audio_event(Event::Tunnels(Vec::new()));
    press(&mut app, KeyCode::Left);
    assert_eq!(app.audio.room(), None);

    for key in [
        KeyCode::Up,
        KeyCode::Enter,
        KeyCode::Char('m'),
        KeyCode::Char('5'),
    ] {
        app.status = None;
        press(&mut app, key);
        let status = app.status.as_ref().map(|status| status.text.as_str());
        assert!(
            status.is_some_and(|text| text.contains("select a room")),
            "{key:?}"
        );
    }
    assert!(app.text_input.is_none() && app.traffic.len() == 0);
    assert_eq!(app.audio.chosen, [None; 4]);

    press(&mut app, KeyCode::Char('p'));
    assert_eq!(
        rx.try_recv(),
        Ok(Request::Connect(Target::music(Place::Master)))
    );
}

#[test]
fn connecting_is_confirmed_in_safe_mode_and_disconnecting_is_not() {
    let (mut app, mut rx) = app(true);
    app.handle_audio_event(Event::Tunnels(Vec::new()));
    press(&mut app, KeyCode::Char('p'));
    let Some(Popup::ConfirmCommand { pending, .. }) = &app.popup else {
        panic!("connecting was not confirmed");
    };
    let preview = pending.preview_lines(4).join("\n");
    assert!(preview.contains("server=tcp:gretel sink=audio.hack sink_name=subraumctl.audio.hack"));
    assert!(preview.contains("audible in the room"));
    assert!(rx.try_recv().is_err());
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(rx.try_recv(), Ok(Request::Connect(Target::music(HACK))));

    app.handle_audio_event(Event::Tunnels(vec![tunnel(Target::music(HACK))]));
    assert!(
        app.popup.is_none(),
        "leftovers are offered once, at the start"
    );
    press(&mut app, KeyCode::Char('p'));
    assert_eq!(
        rx.try_recv(),
        Ok(Request::Disconnect(Some(Target::music(HACK))))
    );

    // Without a host there is nothing to connect to.
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    assert_eq!(app.audio.room(), Some(AudioRoom::Elab));
    press(&mut app, KeyCode::Char('p'));
    assert!(app.popup.is_none() && rx.try_recv().is_err());
}

#[test]
fn tunnels_left_by_an_earlier_run_are_offered_for_removal() {
    let (mut app, mut rx) = app(true);
    app.check_audio_leftovers();
    assert_eq!(rx.try_recv(), Ok(Request::Tunnels));
    app.handle_audio_event(Event::Tunnels(vec![tunnel(Target::music(Place::Master))]));
    let Some(Popup::ConfirmCommand { pending, .. }) = &app.popup else {
        panic!("the leftover tunnel was not offered for removal");
    };
    assert!(pending.preview_lines(4)[1].contains("subraumctl.audio.subraum"));
    press(&mut app, KeyCode::Char('y'));
    assert_eq!(rx.try_recv(), Ok(Request::Disconnect(None)));
}

#[test]
fn the_soundboard_volume_is_chosen_confirmed_and_set_through_pactl() {
    let (mut app, mut rx) = app(true);
    read(&mut app, HACK, known(65, false, true));
    press(&mut app, KeyCode::Char(','));
    press(&mut app, KeyCode::Char(','));
    press(&mut app, KeyCode::Char('.'));
    assert_eq!(app.audio_pulse.soundboard_chosen[0], Some(72));
    assert_eq!(app.audio.chosen[0], None);
    assert!(screen_text(&mut app).contains("[,.] 73%→72%"));
    // A reading does not take the choice away.
    read(&mut app, HACK, known(65, false, true));
    assert_eq!(app.audio_pulse.soundboard_chosen[0], Some(72));

    press(&mut app, KeyCode::Enter);
    let Some(Popup::ConfirmCommand { pending, .. }) = &app.popup else {
        panic!("the soundboard volume was not confirmed");
    };
    let preview = pending.preview_lines(4).join("\n");
    assert!(preview.contains("pactl -s tcp:gretel set-sink-volume notify.hack 72%"));
    assert!(preview.contains("not through EDI"));
    assert!(rx.try_recv().is_err());
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(app.audio_pulse.soundboard_chosen[0], Some(72));

    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('y'));
    let sent = Request::SoundboardVolume {
        room: AudioRoom::Hack,
        percent: 72,
        raise_maximum: false,
    };
    assert_eq!(rx.try_recv(), Ok(sent));
    assert_eq!(app.traffic.len(), 1);
    app.handle_audio_event(Event::SoundboardVolume {
        room: AudioRoom::Hack,
        percent: 72,
        result: Ok(()),
    });
    assert_eq!(app.audio_pulse.soundboard_chosen[0], None);

    // Esc discards an unsent choice; a room without a host takes none.
    press(&mut app, KeyCode::Char('>'));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.audio_pulse.soundboard_chosen[0], None);
    assert_eq!(app.section, Section::Audio);
    app.audio.selected = AudioRoom::Elab.index();
    press(&mut app, KeyCode::Char('.'));
    assert_eq!(app.audio_pulse.soundboard_chosen, [None; 4]);
}

#[test]
fn enter_sends_a_chosen_music_and_soundboard_volume_together() {
    let (mut app, _rx) = app(true);
    app.safe_mode = false;
    app.options.dry_run = true;
    app.connection = crate::app::ConnectionState::Connected {
        since: std::time::Instant::now(),
    };
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char(','));
    press(&mut app, KeyCode::Enter);

    let sent: Vec<_> = (app.traffic.filtered(Section::Audio).iter())
        .map(|entry| (entry.transport, entry.target.clone(), entry.payload.clone()))
        .collect();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].1, crate::action::TOPIC_AUDIO_VOLUME);
    assert!(sent[0].2.contains("hack 99%"));
    assert_eq!(
        sent[1],
        (
            "pactl",
            "tcp:gretel".to_string(),
            "-s tcp:gretel set-sink-volume notify.hack 99%".to_string()
        )
    );
    assert_eq!(app.audio.chosen[0], None);
    assert_eq!(app.audio_pulse.soundboard_chosen[0], None);

    // In safe mode the two share one confirmation.
    app.safe_mode = true;
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char(','));
    press(&mut app, KeyCode::Enter);
    let Some(Popup::ConfirmCommand { pending, .. }) = &app.popup else {
        panic!("not confirmed");
    };
    let preview = pending.preview_lines(4).join("\n");
    assert!(preview.contains(crate::action::TOPIC_AUDIO_VOLUME));
    assert!(preview.contains("set-sink-volume notify.hack 99%"));
}
