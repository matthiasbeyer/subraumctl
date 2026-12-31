//! Dry runs of the audio, pizzamat and soundboard commands. Nothing connects.
#[path = "common/binary.rs"]
mod binary;

use std::process::Output;

use serde_json::{Value, json};

fn dry_run(args: &[&str]) -> Output {
    binary::subraumctl()
        .args(["--dry-run", "--json"])
        .args(args)
        .env_remove("SUBRAUMCTL_PIZZAMAT_USER")
        .env_remove("SUBRAUMCTL_USER")
        .env_remove("SUBRAUMCTL_PIZZAMAT_DEBUG")
        .output()
        .unwrap()
}

fn preview(args: &[&str]) -> Value {
    let output = dry_run(args);
    assert!(output.status.success(), "{args:?}: {output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn audio_commands_publish_the_tui_payloads() {
    for (args, topic, wire) in [
        (vec!["mute", "hack"], "edi/cmd/mute", "hack"),
        (vec!["unmute", "make"], "edi/cmd/unmute", "make"),
        (vec!["attach", "cook"], "edi/cmd/ama", "cook"),
        (vec!["detach", "elab"], "edi/cmd/amd", "elab"),
        (vec!["volume", "cook", "55"], "edi/cmd/volume", "cook 55%"),
        (
            vec!["volume", "cook", "150", "--raise-maximum"],
            "edi/cmd/volume",
            "cook 150%",
        ),
    ] {
        let value = preview(&[&["audio"], args.as_slice()].concat());
        assert_eq!(value["dry_run"], true);
        assert_eq!(value["transport"], "mqtt");
        assert_eq!(value["target"], topic);
        let payload: Value = serde_json::from_str(value["payload"].as_str().unwrap()).unwrap();
        assert_eq!(payload, json!({"args": wire, "user": "subraumctl"}));
    }
    // Above 100 percent is opt-in, above 200 is never accepted.
    assert_eq!(
        dry_run(&["audio", "volume", "cook", "150"]).status.code(),
        Some(1)
    );
    assert_eq!(
        dry_run(&["audio", "volume", "cook", "201"]).status.code(),
        Some(2)
    );
}

/// The one audio command that is a pactl call on a room host.
#[cfg(feature = "audio-pulse")]
#[test]
fn the_soundboard_volume_previews_its_pactl_call() {
    let value = preview(&["audio", "soundboard-volume", "hack", "60"]);
    assert_eq!(value["transport"], "local");
    assert_eq!(value["target"], "pactl");
    assert_eq!(
        value["payload"],
        "-s tcp:gretel set-sink-volume notify.hack 60%"
    );
    let raised = ["audio", "soundboard-volume", "cook", "150"];
    assert_eq!(dry_run(&raised).status.code(), Some(1));
    let value = preview(&[&raised[..], &["--raise-maximum"]].concat());
    assert_eq!(
        value["payload"],
        "-s tcp:hexe set-sink-volume notify.cook 150%"
    );
    let no_host = [
        "audio",
        "--audio-host",
        "make=",
        "soundboard-volume",
        "make",
        "60",
    ];
    assert_eq!(dry_run(&no_host).status.code(), Some(1));
}

#[test]
fn pizzamat_commands_preview_the_edi_command_and_need_an_identity_for_writes() {
    for (args, command, wire) in [
        (vec!["status"], "pizza-list", ""),
        (vec!["get"], "pizza-list", ""),
        (vec!["start", "pizza-place"], "pizza-init", "pizza-place"),
        (
            vec!["add", "Pizza", "Margherita"],
            "pizza-add",
            "Pizza Margherita",
        ),
        (vec!["reset"], "pizza-reset", ""),
        (
            vec!["service-remove", "pizza-place"],
            "pizza-service-rm",
            "pizza-place",
        ),
        (
            vec!["service-add", "pizza-place", "--menu-url", "https://menu"],
            "pizza-service-add",
            r#""pizza-place" "-" "-" "-" "https://menu""#,
        ),
    ] {
        let value = preview(&[&["pizzamat", "--pizzamat-user", "alice"], args.as_slice()].concat());
        assert_eq!(value["dry_run"], true);
        assert_eq!(value["transport"], "amqp");
        assert_eq!(value["target"], format!("cmd/{command}"));
        assert_eq!(
            value["payload"],
            json!({"cmd": command, "args": wire, "user": "alice"})
        );
    }
    let debug = preview(&["pizzamat", "--pizzamat-debug", "services"]);
    assert_eq!(debug["target"], "cmd/puzza-services");
    assert_eq!(debug["payload"]["user"], "subraumctl");

    let anonymous = dry_run(&["pizzamat", "reset"]);
    assert_eq!(anonymous.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&anonymous.stderr).contains("--pizzamat-user"));
}

#[test]
fn soundboard_commands_preview_literal_arguments() {
    for (verb, command) in [("search", "sobfind"), ("play", "sob")] {
        let value = preview(&[
            "soundboard",
            "--soundboard-amqp-url",
            "invalid://PRIVATE",
            verb,
            "noot  noot",
        ]);
        assert_eq!(value["target"], format!("cmd/{command}"));
        assert_eq!(
            value["payload"],
            json!({"cmd": command, "args": "noot  noot", "user": "subraumctl"})
        );
        assert!(!value.to_string().contains("PRIVATE"));
    }
    assert_eq!(dry_run(&["soundboard", "play", " "]).status.code(), Some(1));
}

#[cfg(feature = "user")]
#[test]
fn a_configured_user_is_sent_with_every_command() {
    let audio = preview(&["--user", "joni", "audio", "mute", "hack"]);
    assert_eq!(audio["payload"], r#"{"args":"hack","user":"joni"}"#);
    let heizung = preview(&["--user", "joni", "heizung", "status", "hack"]);
    assert_eq!(heizung["payload"]["user"], "joni");
    let soundboard = preview(&["--user", "joni", "soundboard", "play", "noot"]);
    assert_eq!(soundboard["payload"]["user"], "joni");

    // Orders are placed under the personal name unless --pizzamat-user is given.
    let order = preview(&["--user", "joni", "pizzamat", "reset"]);
    assert_eq!(order["payload"]["user"], "joni");
    let other = preview(&[
        "--user",
        "joni",
        "pizzamat",
        "--pizzamat-user",
        "alice",
        "reset",
    ]);
    assert_eq!(other["payload"]["user"], "alice");
}
