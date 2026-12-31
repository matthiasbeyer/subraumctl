//! Whole-frame rendering checks that need no terminal and no network.
//!
//! * Smoke tests draw every section in every state at several sizes and only
//!   require that nothing panics.
//! * `render_stays_within_budget` fails when a frame becomes an order of
//!   magnitude slower than it should be. The ceiling is deliberately generous
//!   so it holds in debug builds on shared CI machines; override it with
//!   `SUBRAUMCTL_RENDER_BUDGET_MS`.
//! * The ignored benchmarks print real numbers. Run them in release mode:
//!   `cargo test --release --all-features benchmark_ -- --ignored --nocapture`

use std::time::{Duration, Instant};

use crossterm::event::KeyCode;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};

use crate::TuiOptions;
use crate::app::{App, ConnectionState, FocusZone, Popup, Section};
use crate::cli::{GraphLayout, TuiView};
use crate::history::Domain;
use crate::mqtt::MqttEvent;
use crate::safe_mode::ConfirmChoice;
use crate::testing::{self, press};

const SIZES: [(u16, u16); 6] = [(80, 24), (100, 40), (200, 60), (79, 23), (20, 5), (1, 1)];

/// What a section is showing.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Fill {
    /// Fresh start, nothing received.
    Empty,
    /// Every pane holds as much data as it can.
    Loaded,
    /// Loaded, and the last refresh of every backend failed.
    Failed,
}

/// A named screen: a section plus the layout variant worth timing separately.
#[derive(Copy, Clone, Debug)]
struct Screen {
    name: &'static str,
    section: Section,
    graphs: Option<GraphLayout>,
    transactions: bool,
}

fn screens() -> Vec<Screen> {
    let mut screens: Vec<Screen> = Section::ALL
        .into_iter()
        .map(|section| Screen {
            name: section.title(),
            section,
            graphs: None,
            transactions: false,
        })
        .collect();
    for (name, section, layout) in [
        ("Climate overlay", Section::Climate, GraphLayout::Overlay),
        ("Climate separate", Section::Climate, GraphLayout::Separate),
        ("Power overlay", Section::Power, GraphLayout::Overlay),
        ("Power separate", Section::Power, GraphLayout::Separate),
    ] {
        screens.push(Screen {
            name,
            section,
            graphs: Some(layout),
            transactions: false,
        });
    }
    #[cfg(feature = "strichliste")]
    screens.push(Screen {
        name: "Strichliste transactions",
        section: Section::Strichliste,
        graphs: None,
        transactions: true,
    });
    screens
}

fn build(screen: Screen, fill: Fill) -> App {
    let mut app = testing::app(TuiOptions {
        safe_mode: true,
        ..testing::options(TuiView::Overview)
    });
    app.section = screen.section;
    app.zone = FocusZone::Content;
    if fill != Fill::Empty {
        load(&mut app);
    }
    if let Some(layout) = screen.graphs {
        app.graphs.climate.layout = layout;
        app.graphs.power.layout = layout;
    }
    #[cfg(feature = "strichliste")]
    {
        app.strichliste.show_transactions = screen.transactions;
    }
    #[cfg(not(feature = "strichliste"))]
    let _ = screen.transactions;
    if fill == Fill::Failed {
        fail(&mut app);
    }
    app
}

fn mqtt(app: &mut App, topic: &str, payload: &str) {
    app.handle_mqtt_event(MqttEvent::Message {
        generation: app.mqtt_generation,
        topic: topic.to_string(),
        payload: payload.to_string(),
    });
}

/// 600 buckets per series, the most a history read returns.
fn history_response(domain: Domain, now: u64, minutes: u64) -> Value {
    let step = minutes * 100;
    let start = now - minutes * 60_000;
    let times: Vec<u64> = (0..600).map(|bucket| start + bucket * step).collect();
    let wave = |bucket: u64, offset: f64| offset + (bucket as f64 / 20.0).sin();
    match domain {
        Domain::Power => json!({"results": [{"statement_id": 0, "series": [{
            "name": "modbus",
            "columns": ["time", "l1", "l2", "l3", "total"],
            "values": times.iter().enumerate().map(|(bucket, time)| {
                let bucket = bucket as u64;
                json!([time, 1000.0 * wave(bucket, 2.0), 1000.0 * wave(bucket, 3.0),
                       1000.0 * wave(bucket, 4.0), 1000.0 * wave(bucket, 9.0)])
            }).collect::<Vec<_>>(),
        }]}]}),
        Domain::Climate => {
            let series = |name: &str, offset: f64| -> Vec<Value> {
                (0..8)
                    .map(|room| {
                        json!({
                            "name": name,
                            "tags": {"location": format!("room-{room}")},
                            "columns": ["time", "value"],
                            "values": times.iter().enumerate().map(|(bucket, time)| {
                                // Every third bucket is a gap, as with slow sensors.
                                if bucket % 3 == 2 {
                                    json!([time, null])
                                } else {
                                    json!([time, wave(bucket as u64, offset + room as f64)])
                                }
                            }).collect::<Vec<_>>(),
                        })
                    })
                    .collect()
            };
            json!({"results": [
                {"statement_id": 0, "series": series("temp", 18.0)},
                {"statement_id": 1, "series": series("hum", 40.0)},
            ]})
        }
    }
}

fn load(app: &mut App) {
    app.connection = ConnectionState::Connected {
        since: Instant::now(),
    };

    // MQTT: alert, white light, smoothiesaur and a full traffic ring.
    mqtt(app, crate::action::TOPIC_ALERT_CONDITION, "green");
    for cell in crate::white_light::CELLS {
        mqtt(app, &format!("light/esp/status/{}", cell.id), "1");
        let mac = cell.id.rsplit('_').next().unwrap_or(cell.id);
        mqtt(app, "light/esp/state", &format!("S:{mac},40,31,0200\r\n"));
    }
    for (topic, _) in crate::smoothiesaur::TEMP_TOPICS {
        mqtt(app, topic, "21.5");
    }
    mqtt(app, crate::smoothiesaur::SAFETY_TOPIC, "0x1f");
    mqtt(app, crate::smoothiesaur::LASER_TOPIC, "128");
    for index in 0..1100 {
        mqtt(app, crate::smoothiesaur::FLOW_TOPIC, &index.to_string());
    }

    // InfluxDB tables and graphs.
    app.handle_climate_event(super::climate::Event {
        mode: app.climate.mode,
        result: Ok(Some(subraumctl_climate::Snapshot {
            mode: app.climate.mode,
            queried_at_ms: 5_000_000,
            rooms: (0..12)
                .map(|room| subraumctl_climate::Reading {
                    location: format!("room-{room}"),
                    temperature_celsius: Some(18.0 + room as f64),
                    humidity_percent: Some(40.0 + room as f64),
                    temperature_time_ms: Some(4_000_000),
                    humidity_time_ms: Some(4_000_000),
                })
                .collect(),
        })),
    });
    app.handle_power_event(super::power::Event {
        mode: app.power.mode,
        result: Ok(Some(subraumctl_power::Snapshot {
            mode: app.power.mode,
            queried_at_ms: 5_000_000,
            sample_time_ms: None,
            l1_watts: Some(1234.56),
            l2_watts: Some(-1.0),
            l3_watts: Some(600.0),
            total_watts: Some(3500.0),
        })),
    });
    let now = 4_000_000_000;
    let minutes = app.graphs.climate.minutes;
    app.graphs.climate.load(
        &history_response(Domain::Climate, now, minutes),
        Domain::Climate,
        now,
    );
    let minutes = app.graphs.power.minutes;
    app.graphs.power.load(
        &history_response(Domain::Power, now, minutes),
        Domain::Power,
        now,
    );

    // AMQP and MPD backed tabs.
    app.heizung.readings = [Some(super::heizung::Reading {
        target: 21.5,
        remaining_seconds: 3600,
    }); 6];
    app.heizung.updated = Some(Instant::now());
    app.pizzamat.response = (0..200)
        .map(|line| format!("participant-{line}: Pizza Margherita mit extra Käse\n"))
        .collect();
    app.handle_music_event(super::music::Event {
        request: subraumctl_music::Request::Status,
        result: Ok(subraumctl_music::Outcome::Status(
            subraumctl_music::PlaybackStatus {
                state: "play".into(),
                artist: Some("Artist".into()),
                title: Some("A fairly long track title that needs truncating somewhere".into()),
                name: Some("Station".into()),
                file: Some("http://example.invalid/stream".into()),
                elapsed: Some(61.0),
                duration: Some(240.0),
                volume: Some(80),
            },
        )),
    });
    app.soundboard.editing = false;
    app.handle_soundboard_event(super::soundboard::Event {
        request: subraumctl_soundboard::Request::search("sample").unwrap(),
        result: Ok(subraumctl_soundboard::Response::Search {
            matches: (0..100).map(|index| format!("sample-{index}")).collect(),
            truncated: true,
        }),
    });

    #[cfg(feature = "user")]
    app.handle_presence_event(super::presence::Event {
        request: subraumctl_presence::Request::list("someone").unwrap(),
        result: Ok(subraumctl_presence::Response::List(
            subraumctl_presence::Listing {
                entries: Some(
                    (0..40i64)
                        .map(|index| {
                            let time = chrono::DateTime::from_timestamp(1_798_646_400 + index, 0);
                            subraumctl_presence::Entry {
                                user: format!("someone with a fairly long name {index}"),
                                logged_in: index % 2 == 0,
                                since: time.filter(|_| index % 2 == 0),
                                eta: time.filter(|_| index % 2 == 1),
                                eta_text: None,
                            }
                        })
                        .collect(),
                ),
                message: "Logged in: someone".into(),
            },
        )),
    });

    #[cfg(feature = "strichliste")]
    app.handle_strichliste_event(super::strichliste::Event {
        command: super::strichliste::Command::Refresh,
        result: Ok(super::strichliste::Response::Account {
            balance: Ok(-2.418_194_508_854_607_5),
            rank: Ok((3, 120.5)),
            transactions: Ok(subraumctl_strichliste::TransactionPage {
                entries: (0..50)
                    .map(|index| subraumctl_strichliste::Transaction {
                        id: 1000 - index,
                        created_at: "2026-12-30 12:00:00".into(),
                        value_eur: if index % 2 == 0 { -1.5 } else { 20.0 },
                        comment: Some(format!("to someone-{index}: Mate und ein Snack")),
                    })
                    .collect(),
                offset: 0,
                total: Some(500),
                next_offset: Some(50),
            }),
        }),
    });

    #[cfg(feature = "audio-pulse")]
    {
        use subraumctl_audio::{Place, PlaceState, Reading, SinkState, StreamState, Target};

        let stream = StreamState {
            sink: Some(SinkState {
                volume: 200,
                muted: true,
            }),
            receiver: true,
        };
        for place in Place::ALL {
            app.handle_audio_event(super::audio::Event::Reading {
                place,
                reading: Reading::Known(PlaceState {
                    music: stream,
                    soundboard: stream,
                }),
            });
        }
        // Listed without a popup: this fills the tab, not the confirmation.
        app.audio_pulse.tunnels = Some(
            Place::ALL
                .into_iter()
                .map(|place| subraumctl_audio::Tunnel {
                    module: 40,
                    sink_name: Target::music(place).local_sink(),
                    server: None,
                })
                .collect(),
        );
    }
}

fn fail(app: &mut App) {
    let error = "connection refused";
    app.connection = ConnectionState::Disconnected;
    app.set_status(
        format!("connection lost: {error}"),
        super::app::StatusKind::Error,
    );
    app.climate.error = Some(error.into());
    app.power.error = Some(error.into());
    app.graphs.climate.error = Some(error.into());
    app.graphs.power.error = Some(error.into());
    app.heizung.error = true;
    app.heizung.message = error.into();
    app.music.error = Some(error.into());
    app.soundboard.error = Some(error.into());
    #[cfg(feature = "user")]
    {
        app.presence.error = Some(error.into());
    }
    app.smoothie.http_error = Some(error.into());
    #[cfg(feature = "audio-pulse")]
    for place in subraumctl_audio::Place::ALL {
        app.handle_audio_event(super::audio::Event::Reading {
            place,
            reading: subraumctl_audio::Reading::Unreachable(error.into()),
        });
    }
    #[cfg(feature = "strichliste")]
    {
        app.strichliste.error = Some(error.into());
        app.strichliste.balance_stale = true;
        app.strichliste.transactions_stale = true;
    }
}

#[test]
fn every_section_renders_in_every_state_at_every_size() {
    for screen in screens() {
        for fill in [Fill::Empty, Fill::Loaded, Fill::Failed] {
            let mut app = build(screen, fill);
            for zone in [FocusZone::Content, FocusZone::Sidebar, FocusZone::Traffic] {
                app.zone = zone;
                for (width, height) in SIZES {
                    testing::render(&mut app, width, height);
                }
            }
            // The log pane changes every other pane's height.
            app.show_log = true;
            app.zone = FocusZone::AppLog;
            for (width, height) in SIZES {
                testing::render(&mut app, width, height);
            }
        }
    }
}

/// The footer is two lines of whole hints: nothing is cut off at the right
/// edge of the smallest supported terminal, on any tab or pane.
#[test]
fn footer_hints_fit_two_lines_at_80_columns_for_every_section() {
    use crate::keymap;

    for section in Section::ALL {
        for zone in [
            FocusZone::Content,
            FocusZone::Sidebar,
            FocusZone::Traffic,
            FocusZone::AppLog,
        ] {
            let mut app = testing::app(testing::options(TuiView::Overview));
            app.section = section;
            app.zone = zone;
            app.show_log = zone == FocusZone::AppLog;
            let buffer = testing::render(&mut app, 80, 24);
            let context = if zone == FocusZone::Content {
                keymap::section_bindings(section)
            } else {
                keymap::zone_bindings(zone)
            };
            for (y, bindings) in [(22, keymap::global_bindings()), (23, context)] {
                let row: String = (0..80).map(|x| buffer[(x, y)].symbol()).collect();
                let hints = keymap::footer_hints(bindings, 80);
                let expected: Vec<String> = hints
                    .iter()
                    .map(|binding| format!("{} {}", binding.keys, binding.hint))
                    .collect();
                assert!(hints.len() >= 2, "{section:?} {zone:?} line {y}: {row:?}");
                assert_eq!(row.trim_end(), expected.join("  "), "{section:?} {zone:?}");
            }
            let first: String = (0..6).map(|x| buffer[(x, 22)].symbol()).collect();
            assert_eq!(first, "? help", "{section:?} {zone:?}");
        }
    }

    // Narrower than a table: the least important hints go, help stays.
    let global = keymap::global_bindings();
    let narrow = keymap::footer_hints(global, 30);
    assert!(narrow.len() < keymap::footer_hints(global, 80).len());
    assert_eq!(narrow[0].keys, "?");
    assert_eq!(
        narrow[..],
        keymap::footer_hints(global, 200)[..narrow.len()]
    );
}

#[test]
fn every_popup_renders_at_every_size() {
    let popups: [fn(&mut App); 7] = [
        |app| {
            press(app, KeyCode::Char('C'));
            assert!(matches!(app.popup, Some(Popup::Connection { .. })));
        },
        |app| app.popup = Some(Popup::Help { scroll: 0 }),
        |app| app.popup = Some(Popup::Help { scroll: u16::MAX }),
        |app| {
            app.popup = Some(Popup::Quit {
                selected: ConfirmChoice::Cancel,
            })
        },
        |app| {
            app.popup = Some(Popup::SafeModeOff {
                selected: ConfirmChoice::Confirm,
            })
        },
        |app| {
            app.popup = Some(Popup::ThemeReset {
                selected: ConfirmChoice::Cancel,
            })
        },
        |app| {
            // The colour picker, opened the way a user opens it.
            app.section = Section::Theme;
            press(app, KeyCode::Enter);
            assert!(matches!(app.popup, Some(Popup::ColorPicker { .. })));
        },
    ];
    for open in popups {
        let mut app = build(screens()[0], Fill::Loaded);
        open(&mut app);
        for (width, height) in SIZES {
            testing::render(&mut app, width, height);
        }
    }

    // A safe-mode confirmation and a traffic detail, reached through real keys.
    let mut app = build(screens()[0], Fill::Loaded);
    app.section = Section::Lighting;
    press(&mut app, KeyCode::Enter);
    assert!(matches!(app.popup, Some(Popup::ConfirmCommand { .. })));
    for (width, height) in SIZES {
        testing::render(&mut app, width, height);
    }
    app.popup = None;
    testing::render(&mut app, 80, 24);
    // Overview shows every traffic entry; Lighting has none yet.
    app.section = Section::Overview;
    app.zone = FocusZone::Traffic;
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Enter);
    assert!(matches!(app.popup, Some(Popup::TrafficDetail { .. })));
    for (width, height) in SIZES {
        testing::render(&mut app, width, height);
    }
}

#[test]
fn text_inputs_render_at_every_size() {
    // White-light exact value, lighting filter and the Pizzamat identity form.
    let cases: [(Section, &[KeyCode]); 3] = [
        (
            Section::WhiteLight,
            &[KeyCode::Char('1'), KeyCode::Char('2')],
        ),
        (Section::Lighting, &[KeyCode::Char('/'), KeyCode::Char('h')]),
        (Section::Pizzamat, &[KeyCode::Enter, KeyCode::Char('x')]),
    ];
    for (section, keys) in cases {
        let mut app = build(screens()[0], Fill::Loaded);
        app.section = section;
        for key in keys {
            press(&mut app, *key);
        }
        assert!(app.text_input.is_some(), "{section:?} should be editing");
        for (width, height) in SIZES {
            testing::render(&mut app, width, height);
        }
    }
}

/// Per-frame times for `frames` redraws of an unchanged screen, after one
/// warm-up frame. One terminal is reused, as in the real event loop.
fn frame_times(app: &mut App, width: u16, height: u16, frames: usize) -> Vec<Duration> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let mut draw = |app: &mut App| {
        let start = Instant::now();
        terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
        start.elapsed()
    };
    draw(app);
    let mut times: Vec<Duration> = (0..frames).map(|_| draw(app)).collect();
    times.sort();
    times
}

fn median(times: &[Duration]) -> Duration {
    times[times.len() / 2]
}

fn percentile_95(times: &[Duration]) -> Duration {
    times[(times.len() * 95 / 100).min(times.len() - 1)]
}

#[test]
fn render_stays_within_budget() {
    let budget = std::env::var("SUBRAUMCTL_RENDER_BUDGET_MS")
        .ok()
        .and_then(|value| value.parse().ok())
        .map_or(Duration::from_millis(250), Duration::from_millis);
    for screen in screens() {
        let mut app = build(screen, Fill::Loaded);
        let times = frame_times(&mut app, 200, 60, 15);
        assert!(
            median(&times) <= budget,
            "{}: median frame took {:?}, budget is {budget:?}",
            screen.name,
            median(&times),
        );
    }
}

#[test]
#[ignore = "benchmark: cargo test --release --all-features benchmark_ -- --ignored --nocapture"]
fn benchmark_render_frames() {
    println!(
        "{:<26} {:>9} {:>12} {:>12}",
        "screen", "size", "median", "p95"
    );
    for screen in screens() {
        for (width, height) in [(80, 24), (200, 60)] {
            let mut app = build(screen, Fill::Loaded);
            let times = frame_times(&mut app, width, height, 300);
            println!(
                "{:<26} {:>9} {:>12.1?} {:>12.1?}",
                screen.name,
                format!("{width}x{height}"),
                median(&times),
                percentile_95(&times),
            );
        }
    }
}

#[test]
#[ignore = "benchmark: cargo test --release --all-features benchmark_ -- --ignored --nocapture"]
fn benchmark_mqtt_burst() {
    // "handle + draw" is one full draw after every message, which the event
    // loop used to do. "drained + draw" is the event loop itself: it drains
    // the queue and draws once per batch.
    println!(
        "{:<26} {:>9} {:>14} {:>14} {:>14}",
        "screen", "messages", "handle only", "handle + draw", "drained + draw"
    );
    let messages = 2000;
    for section in [Section::Overview, Section::Smoothie, Section::WhiteLight] {
        let screen = Screen {
            name: section.title(),
            section,
            graphs: None,
            transactions: false,
        };

        let mut app = build(screen, Fill::Loaded);
        let start = Instant::now();
        for index in 0..messages {
            mqtt(
                &mut app,
                crate::smoothiesaur::FLOW_TOPIC,
                &index.to_string(),
            );
        }
        let handle_only = start.elapsed();

        let mut app = build(screen, Fill::Loaded);
        let mut terminal = Terminal::new(TestBackend::new(200, 60)).unwrap();
        let start = Instant::now();
        for index in 0..messages {
            mqtt(
                &mut app,
                crate::smoothiesaur::FLOW_TOPIC,
                &index.to_string(),
            );
            terminal
                .draw(|frame| crate::ui::draw(frame, &mut app))
                .unwrap();
        }
        let handle_and_draw = start.elapsed();

        let mut app = build(screen, Fill::Loaded);
        let mut terminal = Terminal::new(TestBackend::new(200, 60)).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let drained = runtime.block_on(async {
            let (tx, mut events) = crate::EventLoop::mqtt_only();
            let start = Instant::now();
            for index in 0..messages {
                tx.send(MqttEvent::Message {
                    generation: app.mqtt_generation,
                    topic: crate::smoothiesaur::FLOW_TOPIC.to_string(),
                    payload: index.to_string(),
                })
                .unwrap();
            }
            while !events.inbox.mqtt.is_empty() {
                events.pump(&mut app).await;
                events.render(&mut terminal, &mut app).unwrap();
            }
            start.elapsed()
        });
        println!(
            "{:<26} {:>9} {:>14.1?} {:>14.1?} {:>14.1?}",
            screen.name, messages, handle_only, handle_and_draw, drained,
        );
    }
}

/// The network state sits before the broker, which is what 80 columns cut off.
#[cfg(feature = "netdetect")]
#[test]
fn header_shows_the_network_state_at_80_columns() {
    use subraumctl_netdetect::NetworkState;

    use crate::network::tests::{detecting, report};

    let mut app = testing::app(detecting());
    let header =
        |app: &mut App| -> String { testing::screen(app, 80, 24).chars().take(80).collect() };
    assert!(header(&mut app).contains("SAFE  net: checking"));

    app.handle_network_event(report(NetworkState::Outside));
    let line = header(&mut app);
    assert!(
        line.contains("disconnected  alert: ● unknown  SAFE  net: outside  tcp://"),
        "{line}"
    );

    // With less room the state is shortened, then left out, never cut.
    app.connection = ConnectionState::Connecting { attempt: 12 };
    app.safe_mode = false;
    app.alert.condition = crate::decode::AlertCondition::SelfDestruct;
    let line = header(&mut app);
    assert!(
        line.contains("UNSAFE  outside  ") && !line.contains("net:"),
        "{line}"
    );
    app.connection = ConnectionState::Reconnecting {
        attempt: 12,
        retry_at: Instant::now() + Duration::from_secs(30),
    };
    let line = header(&mut app);
    assert!(line.contains("UNSAFE") && !line.contains("out"), "{line}");

    let screen = testing::screen(&mut app, 80, 24);
    assert!(
        screen.contains("outside — no target answered in 12 ms"),
        "{screen}"
    );
    assert!(screen.contains("telinit 0 (destructive)"));
}
