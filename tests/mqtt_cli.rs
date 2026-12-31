//! Run the real CLI against the in-process MQTT broker fixture.
use std::process::{Command, Output};

#[path = "common/mqtt.rs"]
mod mqtt;
use mqtt::{Broker, Config, Published};

fn cli(broker: &Broker, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_subraumctl"))
        .args(["--broker", &broker.url, "--connect-timeout", "3"])
        .args(args)
        .env_remove("SUBRAUMCTL_BROKER")
        .output()
        .unwrap()
}

#[test]
fn publish_reaches_the_broker() {
    let broker = Broker::start(Config::default());
    let output = cli(&broker, &["publish", "test/topic", "hello"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        broker.published_at_least(1),
        [Published {
            topic: "test/topic".into(),
            payload: "hello".into(),
            retain: false,
        }]
    );
}

#[test]
fn retained_messages_sent_with_the_suback_are_not_lost() {
    let broker = Broker::start(Config {
        retained: vec![("heimdallr/alert/condition".into(), "green".into())],
        ..Config::default()
    });
    let output = cli(&broker, &["--wait", "2", "status"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{output:?}");
    assert!(stdout.contains("Green"), "{stdout}");
}

#[test]
fn json_status_output_has_typed_fields() {
    let broker = Broker::start(Config {
        retained: vec![
            ("heimdallr/alert/condition".into(), "green dim".into()),
            ("light/esp/status/LM3_TEST".into(), "1".into()),
            ("smoothie/relays/pumpPrimary".into(), "1".into()),
            ("smoothie/coolant/reservoir".into(), "293.15".into()),
        ],
        ..Config::default()
    });
    let output = cli(&broker, &["--json", "--wait", "1", "status"]);
    let status: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(status["broker"], broker.url.as_str());
    assert_eq!(status["connected"], true);
    assert_eq!(status["alert"], "green");
    assert!(status["client_id"].is_string());

    let output = cli(&broker, &["--json", "--wait", "1", "white-light", "status"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout
            .lines()
            .any(|line| line == r#"{"cell":"LM3_TEST","on":true}"#),
        "{stdout}"
    );
    assert!(stdout.contains(r#""on":null"#), "{stdout}");

    let output = cli(&broker, &["--json", "--wait", "1", "smoothie", "status"]);
    let smoothie: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(smoothie["relays"]["pump-primary"], true);
    assert!(smoothie["relays"]["sterilizer"].is_null());
    let reservoir = &smoothie["temperatures_celsius"]["smoothie/coolant/reservoir"];
    assert!((reservoir.as_f64().unwrap() - 20.0).abs() < 1e-6);
}

#[test]
fn refused_subscriptions_and_websocket_brokers_fail_clearly() {
    let broker = Broker::start(Config {
        refuse_subscribe: true,
        ..Config::default()
    });
    let output = cli(&broker, &["--wait", "1", "subscribe", "x"]);
    assert!(!output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("failed to subscribe"));

    let output = Command::new(env!("CARGO_BIN_EXE_subraumctl"))
        .args(["--broker", "ws://127.0.0.1:1", "status"])
        .output()
        .unwrap();
    // Errors are one plain line and exit 1; the full report needs -v.
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("WebSocket brokers are not supported"));
    assert!(stderr.starts_with("subraumctl: ") && stderr.trim_end().lines().count() == 1);
    assert!(!stderr.contains('\x1b'), "{stderr}");
}

#[test]
fn lost_connections_and_empty_reads_exit_non_zero() {
    // A watch must not exit 0 when the broker goes away.
    let broker = Broker::start(Config {
        drop_after_subscribe: true,
        ..Config::default()
    });
    let output = cli(&broker, &["alert", "led", "--watch"]);
    assert!(!output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("broker was lost"));

    let broker = Broker::start(Config::default());
    let output = cli(&broker, &["--wait", "1", "subscribe", "nothing/here"]);
    assert!(!output.status.success(), "{output:?}");

    // Out-of-range waits are usage errors, not panics or hangs.
    for wait in ["0", "18446744073709551615"] {
        let output = cli(&broker, &["--wait", wait, "--dry-run", "subscribe", "x"]);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
    }
}

#[test]
fn one_shot_reads_do_not_wait_out_the_deadline() {
    let mut retained = vec![("light/esp/status/LM3_TEST".to_string(), "1".to_string())];
    retained.extend(
        subraumctl::smoothiesaur::status_topics()
            .into_iter()
            .map(|topic| (topic, "1".to_string())),
    );
    let broker = Broker::start(Config {
        retained,
        ..Config::default()
    });
    let start = std::time::Instant::now();
    // Every expected topic is retained: done with the last one.
    let output = cli(&broker, &["--json", "--wait", "60", "smoothie", "status"]);
    let smoothie: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(smoothie["relays"]["sterilizer"], true);
    // One of fifteen cells is retained: done once the broker goes quiet.
    let output = cli(&broker, &["--wait", "60", "white-light", "status"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{output:?}");
    assert!(stdout.contains("LM3_TEST = on"), "{stdout}");
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
}
