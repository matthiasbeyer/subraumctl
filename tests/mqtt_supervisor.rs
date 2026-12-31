//! Drive the TUI's MQTT supervisor against the in-process broker fixture.
use std::time::Duration;

use subraumctl::mqtt::{MqttCommand, MqttEvent, MqttOptions, spawn_supervisor};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

#[path = "common/mqtt.rs"]
mod mqtt;
use mqtt::{Broker, Config};

const ALERT: &str = "heimdallr/alert/condition";

fn supervisor(broker: &Broker) -> (UnboundedSender<MqttCommand>, UnboundedReceiver<MqttEvent>) {
    let (command_tx, command_rx) = unbounded_channel();
    let (event_tx, event_rx) = unbounded_channel();
    spawn_supervisor(MqttOptions::new(broker.url.clone()), command_rx, event_tx);
    (command_tx, event_rx)
}

async fn next(events: &mut UnboundedReceiver<MqttEvent>) -> MqttEvent {
    tokio::time::timeout(Duration::from_secs(10), events.recv())
        .await
        .expect("the supervisor sends an event in time")
        .expect("the supervisor is running")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_connection_is_noticed_and_the_next_generation_announced_first() {
    let broker = Broker::start(Config {
        retained: vec![(ALERT.into(), "green".into())],
        drop_after_subscribe: true,
        ..Config::default()
    });
    let (commands, mut events) = supervisor(&broker);
    commands.send(MqttCommand::Connect).unwrap();

    for expected in 1..=2 {
        assert!(matches!(
            next(&mut events).await,
            MqttEvent::Connecting { attempt: 1 }
        ));
        // `Connected` comes before the retained message of its generation.
        match next(&mut events).await {
            MqttEvent::Connected { generation } => assert_eq!(generation, expected),
            other => panic!("{other:?}"),
        }
        match next(&mut events).await {
            MqttEvent::Message {
                generation,
                topic,
                payload,
            } => assert_eq!((generation, &*topic, &*payload), (expected, ALERT, "green")),
            other => panic!("{other:?}"),
        }
        // The broker closed the connection; no polling is needed to see it.
        match next(&mut events).await {
            MqttEvent::ConnectionLost { generation, .. } => assert_eq!(generation, expected),
            other => panic!("{other:?}"),
        }
        match next(&mut events).await {
            MqttEvent::Reconnecting { delay, .. } => assert_eq!(delay, Duration::from_secs(1)),
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn publishes_and_reports_refused_subscriptions() {
    let broker = Broker::start(Config::default());
    let (commands, mut events) = supervisor(&broker);
    commands.send(MqttCommand::Connect).unwrap();
    while !matches!(next(&mut events).await, MqttEvent::Connected { .. }) {}

    commands
        .send(MqttCommand::Publish {
            topic: "test/topic".into(),
            payload: "hello".into(),
            retain: false,
        })
        .unwrap();
    assert!(matches!(
        next(&mut events).await,
        MqttEvent::Published { .. }
    ));

    commands.send(MqttCommand::Disconnect).unwrap();
    assert!(matches!(
        next(&mut events).await,
        MqttEvent::Disconnected { .. }
    ));
    // The publish is QoS 0: it is reported once written to the socket, which
    // can be before the broker thread has read it.
    assert_eq!(broker.published_at_least(1).len(), 1);

    // All status topics go out in one SUBSCRIBE, for which paho reports
    // refusals as return codes instead of an error.
    let broker = Broker::start(Config {
        refuse_subscribe: true,
        ..Config::default()
    });
    let (commands, mut events) = supervisor(&broker);
    commands.send(MqttCommand::Connect).unwrap();
    assert!(matches!(
        next(&mut events).await,
        MqttEvent::Connecting { .. }
    ));
    match next(&mut events).await {
        MqttEvent::ConnectFailed { reason, .. } => {
            assert!(reason.contains("failed to subscribe"), "{reason}")
        }
        other => panic!("{other:?}"),
    }
}
