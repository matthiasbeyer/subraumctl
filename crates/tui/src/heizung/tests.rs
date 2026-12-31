use super::*;
use crate::{
    TuiOptions,
    app::FocusZone,
    cli::TuiView,
    mqtt::MqttCommand,
    testing::{self, Harness, press, screen},
};
use serde_json::json;
use std::time::Duration;
use tokio::sync::mpsc;

fn app() -> (
    App,
    UnboundedReceiver<Request>,
    UnboundedReceiver<MqttCommand>,
) {
    let Harness {
        app, heizung, mqtt, ..
    } = testing::harness(TuiOptions {
        heizung: Options {
            amqp_url: "invalid://PRIVATE".into(),
            user: "subraumctl".into(),
            timeout: Duration::from_secs(1),
        },
        ..testing::options(TuiView::Heizung)
    });
    (app, heizung, mqtt)
}

fn snapshot(target: f64) -> Value {
    json!({"rooms": Room::ALL.iter().map(|room| json!({
        "room": room.name(), "target_celsius": target, "remaining_seconds": 3600
    })).collect::<Vec<_>>()})
}

#[test]
fn room_selection_exact_editing_and_safe_mode_use_existing_controls() {
    let (mut app, mut rx, _) = app();
    assert_eq!(app.section, Section::Heizung);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char(' ')); // hack
    for _ in 0..5 {
        press(&mut app, KeyCode::Down);
    }
    assert_eq!(app.heizung.focus, TARGET);
    for ch in "21.5".chars() {
        press(&mut app, KeyCode::Char(ch));
    }
    assert!(screen(&mut app, 100, 30).contains("Target temperature"));
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Down);
    for ch in "30".chars() {
        press(&mut app, KeyCode::Char(ch));
    }
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.heizung.focus, APPLY);
    press(&mut app, KeyCode::Enter);
    assert!(rx.try_recv().is_err());
    assert!(screen(&mut app, 100, 30).contains("AMQP cmd/heizung set hack 21.5 -d 30"));
    press(&mut app, KeyCode::Enter); // Default button is Cancel, as for device commands.
    assert!(app.popup.is_none());
    assert!(rx.try_recv().is_err());
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('y'));
    let request = rx.try_recv().unwrap();
    assert_eq!(request.args(), "set hack 21.5 -d 30");
    assert!(app.heizung.busy);
    assert!(!app.connection.is_connected());
    assert!(app.heizung.readings.iter().all(Option::is_none));
    press(&mut app, KeyCode::Enter);
    assert!(rx.try_recv().is_err());
    app.handle_heizung_event(Event {
        request,
        result: Ok(Reply {
            value: json!({"acknowledged": true}),
            refresh: Some(Ok(snapshot(20.0))),
        }),
    });
    assert!(!app.heizung.busy);
    assert_eq!(app.heizung.readings[1].unwrap().target, 20.0); // Actual reply, not the edited target.
    assert_eq!(app.heizung.temperature(), 21.5);
    assert!(app.heizung.message.contains("status refreshed"));
    assert_eq!(app.traffic.filtered(Section::Heizung).len(), 4);
    assert!(app.traffic.filtered(Section::Pizzamat).is_empty());
}

#[test]
fn selection_validation_limits_and_cancelled_editing_never_send() {
    let (mut app, mut rx, _) = app();
    app.heizung.focus = APPLY;
    press(&mut app, KeyCode::Enter);
    assert!(app.popup.is_none());
    assert!(app.status.as_ref().unwrap().text.contains("Select one"));
    app.heizung.focus = TARGET;
    for value in ["NaN", "26", "21.55", "-1"] {
        app.text_input = Some(TextInputState {
            mode: TextInputMode::Heizung {
                field: Field::Temperature,
                input: Input::new(value.into()),
            },
        });
        press(&mut app, KeyCode::Enter);
        assert!(app.text_input.is_some());
        assert_eq!(app.heizung.temperature(), 20.0);
        press(&mut app, KeyCode::Esc);
    }
    for value in ["-1", "1.5", "35792", "4294967296"] {
        assert!(app.heizung.set_field(Field::Duration, value).is_err());
        assert_eq!(app.heizung.duration, 180);
    }
    press(&mut app, KeyCode::Char('2'));
    press(&mut app, KeyCode::Char('4'));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.heizung.temperature(), 20.0);
    app.heizung.temperature_tenths = 250;
    press(&mut app, KeyCode::Right);
    assert_eq!(app.heizung.temperature_tenths, 250);
    app.heizung.temperature_tenths = 150;
    press(&mut app, KeyCode::Left);
    assert_eq!(app.heizung.temperature_tenths, 150);
    app.heizung.focus = DURATION;
    app.heizung.duration = 0;
    press(&mut app, KeyCode::Left);
    assert_eq!(app.heizung.duration, 0);
    app.heizung.duration = MAX_DURATION;
    press(&mut app, KeyCode::Right);
    assert_eq!(app.heizung.duration, MAX_DURATION);
    assert!(rx.try_recv().is_err());
    app.safe_mode = false;
    app.heizung.focus = APPLY;
    press(&mut app, KeyCode::Char('a'));
    press(&mut app, KeyCode::Char('n'));
    assert!(app.heizung.selected_rooms().is_empty());
    press(&mut app, KeyCode::Char('a'));
    press(&mut app, KeyCode::Enter);
    assert!(app.popup.is_none());
    assert_eq!(
        rx.try_recv().unwrap().args(),
        "set make hack cook elab shit storage 15.0 -d 35791"
    );
}

#[test]
fn shared_confirmation_still_dispatches_existing_device_commands() {
    let (mut app, mut heating, mut mqtt) = app();
    app.section = Section::Lighting;
    app.connection = crate::app::ConnectionState::Connected {
        since: Instant::now(),
    };
    press(&mut app, KeyCode::Enter);
    assert!(matches!(
        app.popup,
        Some(Popup::ConfirmCommand {
            pending: PendingCommand::Device { .. },
            ..
        })
    ));
    assert!(mqtt.try_recv().is_err());
    press(&mut app, KeyCode::Enter); // Cancel is selected by default.
    assert!(app.popup.is_none());
    assert!(mqtt.try_recv().is_err());
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Char('y'));
    match mqtt.try_recv().unwrap() {
        MqttCommand::Publish { topic, .. } => assert_eq!(topic, crate::action::TOPIC_DMX),
        other => panic!("unexpected device command: {other:?}"),
    }
    assert!(heating.try_recv().is_err());
}

#[test]
fn reads_are_independent_of_mqtt_and_preserve_last_snapshot_on_failure() {
    let (mut app, mut rx, _) = app();
    app.heizung.focus = REFRESH;
    press(&mut app, KeyCode::Enter);
    assert!(app.popup.is_none());
    let request = rx.try_recv().unwrap();
    assert_eq!(request.args(), "get make hack cook elab shit storage");
    app.handle_heizung_event(Event {
        request: request.clone(),
        result: Ok(Reply {
            value: snapshot(21.5),
            refresh: None,
        }),
    });
    let updated = app.heizung.updated;
    for result in [
        Err("heizung reply timed out".into()),
        Ok(Reply {
            value: json!({"rooms": []}),
            refresh: None,
        }),
    ] {
        press(&mut app, KeyCode::Enter);
        rx.try_recv().unwrap();
        app.handle_heizung_event(Event {
            request: request.clone(),
            result,
        });
        assert!(app.heizung.error);
        assert_eq!(app.heizung.updated, updated);
        assert_eq!(app.heizung.readings[0].unwrap().target, 21.5);
        assert!(rx.try_recv().is_err());
    }
    let write = Request::set(vec![Room::Hack], 23.0, 180).unwrap();
    app.handle_heizung_event(Event {
        request: write,
        result: Ok(Reply {
            value: json!({"acknowledged": true}),
            refresh: Some(Err("read timed out".into())),
        }),
    });
    assert!(
        app.heizung
            .message
            .contains("Setting acknowledged; status refresh failed")
    );
    assert_eq!(app.heizung.updated, updated);
    assert_eq!(app.heizung.readings[1].unwrap().target, 21.5);
}

#[test]
fn initial_read_respects_no_connect_and_does_not_retry_in_background() {
    let (mut app, mut rx, _) = app();
    app.maybe_refresh_heizung();
    assert!(rx.try_recv().is_err());
    app.options.connect = true;
    app.maybe_refresh_heizung();
    let request = rx.try_recv().unwrap();
    app.maybe_refresh_heizung();
    assert!(rx.try_recv().is_err());
    app.handle_heizung_event(Event {
        request,
        result: Err("offline".into()),
    });
    app.maybe_refresh_heizung();
    app.on_tick();
    assert!(rx.try_recv().is_err());
}

#[test]
fn global_shortcuts_sidebar_and_status_rendering_remain_consistent() {
    let (mut app, mut rx, mut mqtt) = app();
    assert!(screen(&mut app, 80, 24).contains("Refresh status"));
    assert!(screen(&mut app, 80, 24).contains("? °C"));
    app.heizung.update_readings(&snapshot(21.5)).unwrap();
    let text = screen(&mut app, 80, 24);
    assert!(text.contains("21.5 °C"));
    assert!(text.contains("01:00:00"));
    assert!(text.contains("targets, not measured"));
    assert!(text.contains("Pizzamat"));
    // `r` reads the heating status; it no longer reconnects MQTT.
    press(&mut app, KeyCode::Char('r'));
    assert!(mqtt.try_recv().is_err());
    assert_eq!(rx.try_recv().unwrap(), Request::get(vec![]).unwrap());
    app.heizung.busy = false;
    press(&mut app, KeyCode::Char('C'));
    assert!(screen(&mut app, 80, 24).contains("MQTT connection"));
    press(&mut app, KeyCode::Enter);
    assert!(matches!(mqtt.try_recv().unwrap(), MqttCommand::Connect));
    press(&mut app, KeyCode::Char('?'));
    assert!(matches!(app.popup, Some(Popup::Help { .. })));
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('['));
    assert_eq!(app.section, Section::Pizzamat);
    press(&mut app, KeyCode::Char(']'));
    assert_eq!(app.section, Section::Heizung);
    press(&mut app, KeyCode::Char('q'));
    assert_eq!(app.section, Section::Overview);
    app.zone = FocusZone::Sidebar;
    press(&mut app, KeyCode::End);
    #[cfg(feature = "config")]
    {
        assert_eq!(app.section, Section::Settings);
        press(&mut app, KeyCode::Up);
    }
    #[cfg(feature = "user")]
    {
        assert_eq!(app.section, Section::Presence);
        press(&mut app, KeyCode::Up);
    }
    #[cfg(feature = "strichliste")]
    {
        assert_eq!(app.section, Section::Strichliste);
        press(&mut app, KeyCode::Up);
    }
    assert_eq!(app.section, Section::Soundboard);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.section, Section::Music);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.section, Section::Power);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.section, Section::Climate);
    press(&mut app, KeyCode::Up);
    assert_eq!(app.section, Section::Heizung);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.zone, FocusZone::Content);
    app.show_log = true;
    app.heizung.focus = REFRESH;
    assert!(screen(&mut app, 80, 24).contains("Refresh status"));
}

#[test]
fn remaining_time_counts_down_from_the_last_reading() {
    let (mut app, _, _) = app();
    app.heizung.update_readings(&snapshot(21.5)).unwrap();
    app.heizung.updated = Some(std::time::Instant::now() - std::time::Duration::from_secs(90));
    let text = screen(&mut app, 80, 24);
    assert!(text.contains("00:58:30"), "{text}");
    assert!(text.contains("refreshed 1m 30s ago"));
}

#[tokio::test]
async fn writes_refresh_once_and_failures_never_replay_settings() {
    let request = Request::set(vec![Room::Hack], 21.5, 120).unwrap();
    let mut sent = Vec::new();
    let reply = execute_request(&request, false, |request| {
        sent.push(request.args());
        std::future::ready(if request.read_only() {
            Err(eyre!("read failed"))
        } else {
            Ok(json!({"acknowledged": true}))
        })
    })
    .await
    .unwrap();
    assert_eq!(
        sent,
        [
            "set hack 21.5 -d 120",
            "get make hack cook elab shit storage"
        ]
    );
    assert!(reply.refresh.unwrap().is_err());
    sent.clear();
    assert!(
        execute_request(&request, false, |request| {
            sent.push(request.args());
            std::future::ready(Err(eyre!("reply lost")))
        })
        .await
        .is_err()
    );
    assert_eq!(sent, ["set hack 21.5 -d 120"]);
}

#[tokio::test]
async fn dry_run_worker_previews_without_connecting_or_faking_status() {
    let (mut app, _, _) = app();
    app.options.dry_run = true;
    let (tx, rx) = mpsc::unbounded_channel();
    let (event_tx, mut events) = mpsc::unbounded_channel();
    spawn_worker(
        app.options.heizung.clone(),
        app.user_name.subscribe(),
        true,
        rx,
        event_tx,
    );
    for request in [
        Request::get(vec![]).unwrap(),
        Request::set(vec![Room::Hack], 21.0, 180).unwrap(),
    ] {
        tx.send(request.clone()).unwrap();
        let event = tokio::time::timeout(Duration::from_secs(2), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(event.result.as_ref().unwrap().refresh.is_none());
        app.handle_heizung_event(event);
        assert!(!app.heizung.error);
        assert!(app.heizung.message.contains(&request.args()));
        assert!(app.heizung.updated.is_none());
        assert!(app.heizung.readings.iter().all(Option::is_none));
    }
    drop(tx);
    assert!(
        tokio::time::timeout(Duration::from_secs(2), events.recv())
            .await
            .unwrap()
            .is_none()
    );
}
