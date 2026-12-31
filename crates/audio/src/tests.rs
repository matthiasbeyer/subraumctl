//! The pactl calls, against a shell script that stands in for pactl.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

/// Only shell builtins, so it runs wherever `/bin/sh` exists. Its state is the
/// directory it is called from: `<host>.sinks` and `<host>.modules` are what
/// a server prints (a host without `.sinks` refuses the connection),
/// `local.modules` is the module list of this computer.
const SCRIPT: &str = r#"#!/bin/sh
dir=${0%/*}
echo "$*" >> "$dir/calls"
emit() {
    [ -e "$1" ] || return 0
    while IFS= read -r line || [ -n "$line" ]; do printf '%s\n' "$line"; done < "$1"
}
server=local
json=
while :; do
    case "$1" in
        -s) server=${2#tcp:}; shift 2 ;;
        --format=json) json=1; shift ;;
        *) break ;;
    esac
done
if [ -n "$json" ] && [ -e "$dir/no-json" ]; then
    echo "pactl: unrecognized option '--format=json'" >&2
    exit 1
fi
if [ "$server" != local ] && [ ! -e "$dir/$server.sinks" ]; then
    echo "Connection failure: Connection refused" >&2
    exit 1
fi
case "$*" in
    "list sinks") emit "$dir/$server.sinks" ;;
    "list short modules") emit "$dir/$server.modules" ;;
    "list short sinks") emit "$dir/$server.outputs" ;;
    subscribe) emit "$dir/$server.events" ;;
    load-module*)
        number=40
        [ -e "$dir/next" ] && read -r number < "$dir/next"
        shift
        name=$1
        shift
        printf '%s\t%s\t%s\t\n' "$number" "$name" "$*" >> "$dir/local.modules"
        echo $((number + 1)) > "$dir/next"
        echo "$number"
        ;;
    unload-module*)
        kept=
        while IFS= read -r line || [ -n "$line" ]; do
            case "$line" in
                "$2	"*) ;;
                *) kept="$kept$line
" ;;
            esac
        done < "$dir/local.modules"
        printf '%s' "$kept" > "$dir/local.modules"
        ;;
esac
"#;

/// The script is written once, before any test starts a process: a file that
/// is still open for writing in a forked child cannot be executed.
fn script() -> &'static PathBuf {
    static SCRIPT_PATH: OnceLock<PathBuf> = OnceLock::new();
    SCRIPT_PATH.get_or_init(|| {
        let path = std::env::temp_dir().join(format!(
            "subraumctl-audio-fake-pactl-{}.sh",
            std::process::id()
        ));
        std::fs::write(&path, SCRIPT).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    })
}

/// One test's fake pactl with its own state directory.
struct Fake {
    dir: PathBuf,
}

impl Fake {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "subraumctl-audio-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink(script(), dir.join("pactl")).unwrap();
        Self { dir }
    }

    /// The default hosts, except that elab has none.
    fn options(&self) -> Options {
        Options {
            pactl: self.dir.join("pactl"),
            hosts: Hosts::with_overrides(&["elab=".parse().unwrap()]),
            ..Options::default()
        }
    }

    fn write(&self, name: &str, content: &str) {
        std::fs::write(self.dir.join(name), content).unwrap();
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    fn calls(&self) -> Vec<String> {
        self.read("calls").lines().map(str::to_string).collect()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

// Synthetic sink lists in the shape of pactl 17.0's JSON.
const HACK_SINKS: &str = r#"[{"index":1,"name":"audio.hack","mute":false,"volume":{"front-left":{"value":42290,"value_percent":"65%"},"front-right":{"value":42290,"value_percent":"65%"}}},{"index":2,"name":"notify.hack","mute":true,"volume":{"mono":{"value":48000,"value_percent":"73%"}}}]"#;
const MASTER_SINKS: &str = r#"[{"index":0,"name":"audio.subraum","mute":false,"volume":{"front-left":{"value":65536}}},{"index":1,"name":"notify.subraum","mute":false,"volume":{"mono":{"value":32768}}}]"#;
const HACK_MODULES: &str = "6\tmodule-remap-sink\tsink_name=audio.hack master=card channels=6\t\n\
    7\tmodule-rtp-recv\tsink=audio.hack sap_address=239.1.0.56 latency_msec=500\t\n";

const HACK: Place = Place::Room(AudioRoom::Hack);

#[tokio::test]
async fn reads_rooms_and_master_and_reports_unreachable_hosts_per_place() {
    let fake = Fake::new();
    fake.write("gretel.sinks", HACK_SINKS);
    fake.write("gretel.modules", HACK_MODULES);
    fake.write("audiomaster.sinks", MASTER_SINKS);
    let options = fake.options();

    let Reading::Known(hack) = read(&options, HACK).await.unwrap() else {
        panic!("hack was not read");
    };
    assert_eq!(
        hack.music,
        StreamState {
            sink: Some(SinkState {
                volume: 65,
                muted: false
            }),
            receiver: true,
        }
    );
    assert!(hack.attached());
    // No receiver for the soundboard in this fixture.
    assert_eq!(
        hack.soundboard,
        StreamState {
            sink: Some(SinkState {
                volume: 73,
                muted: true
            }),
            receiver: false,
        }
    );

    // hensel has no fixture: the script refuses the connection.
    assert_eq!(
        read(&options, Place::Room(AudioRoom::Make)).await.unwrap(),
        Reading::Unreachable("Connection failure: Connection refused".into())
    );
    assert_eq!(
        read(&options, Place::Room(AudioRoom::Elab)).await.unwrap(),
        Reading::NoHost
    );
    let Reading::Known(master) = read(&options, Place::Master).await.unwrap() else {
        panic!("the master was not read");
    };
    assert_eq!(master.music.sink.map(|sink| sink.volume), Some(100));
    assert_eq!(master.soundboard.sink.map(|sink| sink.volume), Some(50));

    assert_eq!(
        fake.calls(),
        [
            "-s tcp:gretel --format=json list sinks",
            "-s tcp:gretel list short modules",
            "-s tcp:hensel --format=json list sinks",
            "-s tcp:audiomaster --format=json list sinks",
        ]
    );
    let previewed: Vec<String> = [HACK, Place::Room(AudioRoom::Elab), Place::Master]
        .into_iter()
        .flat_map(|place| read_invocations(&options, place))
        .map(|invocation| invocation.arguments())
        .collect();
    assert_eq!(
        previewed,
        [
            "-s tcp:gretel --format=json list sinks",
            "-s tcp:gretel list short modules",
            "-s tcp:audiomaster --format=json list sinks",
        ]
    );
}

#[tokio::test]
async fn a_pactl_without_json_is_read_as_text() {
    let fake = Fake::new();
    fake.write("no-json", "");
    fake.write(
        "gretel.sinks",
        "Sink #1\n\tName: audio.hack\n\tMute: yes\n\tVolume: mono: 26214 /  40% / -23.88 dB\n",
    );
    let Reading::Known(hack) = read(&fake.options(), HACK).await.unwrap() else {
        panic!("hack was not read");
    };
    assert_eq!(
        hack.music.sink,
        Some(SinkState {
            volume: 40,
            muted: true
        })
    );
    assert!(!hack.attached());
}

#[tokio::test]
async fn a_missing_pactl_is_an_error_not_an_unreachable_host() {
    // Start no process before the shared script is closed.
    script();
    let options = Options {
        pactl: "/nonexistent/subraumctl-test/pactl".into(),
        ..Options::default()
    };
    let error = read(&options, HACK).await.unwrap_err();
    assert!(error.is_fatal());
    assert!(error.to_string().contains("was not found"), "{error}");
    assert!(tunnels(&options).await.unwrap_err().is_fatal());
}

#[tokio::test]
async fn connect_is_idempotent_and_disconnect_finds_tunnels_by_prefix() {
    let fake = Fake::new();
    // Modules of other programs, including a tunnel that is not ours.
    let foreign = "3\tmodule-null-sink\tsink_name=subraumctl-lookalike\t\n\
        4\tmodule-tunnel-sink\tserver=tcp:elsewhere sink_name=other.tunnel\t\n";
    fake.write("local.modules", foreign);
    let options = fake.options();
    let hack: Target = "hack".parse().unwrap();
    let notify: Target = "cook:notify".parse().unwrap();

    let created = connect(&options, hack).await.unwrap();
    assert_eq!(
        created,
        Connected::Created(Tunnel {
            module: 40,
            sink_name: "subraumctl.audio.hack".into(),
            server: Some("tcp:gretel".into()),
        })
    );
    assert_eq!(
        fake.calls()[1],
        "load-module module-tunnel-sink server=tcp:gretel sink=audio.hack \
         sink_name=subraumctl.audio.hack sink_properties=device.description=subraum-hack"
    );
    // The default sink is never touched.
    assert!(!fake.read("calls").contains("set-default-sink"));

    let again = connect(&options, hack).await.unwrap();
    assert_eq!(again, Connected::Existing(created.tunnel().clone()));
    connect(&options, notify).await.unwrap();
    let loaded = tunnels(&options).await.unwrap();
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].target(), Some(hack));
    assert_eq!(loaded[1].target(), Some(notify));
    assert_eq!(loaded[1].server.as_deref(), Some("tcp:hexe"));

    let removed = disconnect(&options, Some(hack)).await.unwrap();
    assert_eq!(removed.len(), 1);
    assert_eq!(tunnels(&options).await.unwrap().len(), 1);

    connect(&options, Target::music(Place::Master))
        .await
        .unwrap();
    let removed = disconnect(&options, None).await.unwrap();
    assert_eq!(removed.len(), 2);
    assert_eq!(fake.read("local.modules"), foreign);

    assert_eq!(
        connect(&options, Target::music(Place::Room(AudioRoom::Elab))).await,
        Err(Error::NoHost(Place::Room(AudioRoom::Elab)))
    );
}

#[tokio::test]
async fn a_tunnel_output_is_there_only_once_the_server_lists_it() {
    let fake = Fake::new();
    let options = fake.options();
    let name = "subraumctl.audio.hack";
    fake.write(
        "local.outputs",
        "57\talsa_output.analog\tPipeWire\ts32le\tSUSPENDED\n",
    );
    assert!(!wait_for_output(&options, name, Duration::ZERO).await);
    fake.write(
        "local.outputs",
        "57\talsa_output.analog\tPipeWire\ts32le\tSUSPENDED\n\
         1676\tsubraumctl.audio.hack\tPipeWire\ts16le\tSUSPENDED\n",
    );
    assert!(wait_for_output(&options, name, Duration::ZERO).await);
    assert!(!output_exists(&options, "subraumctl.audio").await.unwrap());
}

#[tokio::test]
async fn exit_cleanup_unloads_only_the_named_tunnels() {
    let fake = Fake::new();
    let options = fake.options();
    connect(&options, "hack".parse().unwrap()).await.unwrap();
    connect(&options, "cook".parse().unwrap()).await.unwrap();
    let removed = disconnect_blocking(&options, &["subraumctl.audio.cook".to_string()]).unwrap();
    assert_eq!(removed.len(), 1);
    let left = tunnels(&options).await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].sink_name, "subraumctl.audio.hack");
}

#[tokio::test]
async fn a_burst_of_events_is_one_change() {
    let fake = Fake::new();
    fake.write("gretel.sinks", HACK_SINKS);
    fake.write(
        "gretel.events",
        "Event 'new' on client #9\nEvent 'change' on sink #1\nEvent 'change' on sink #1\n\
         Event 'remove' on module #7\nEvent 'remove' on client #9\n",
    );
    let mut subscription = subscribe(&fake.options(), HACK).unwrap();
    let quiet = Duration::from_millis(50);
    assert!(subscription.changed(quiet).await);
    // The script has ended: the subscription is over.
    assert!(!subscription.changed(quiet).await);
}

#[tokio::test]
async fn the_soundboard_volume_is_set_on_the_room_host_within_the_maximum() {
    let fake = Fake::new();
    fake.write("gretel.sinks", HACK_SINKS);
    let options = fake.options();

    set_soundboard_volume(&options, AudioRoom::Hack, 60, false)
        .await
        .unwrap();
    set_soundboard_volume(&options, AudioRoom::Hack, 150, true)
        .await
        .unwrap();
    assert_eq!(
        fake.calls(),
        [
            "-s tcp:gretel set-sink-volume notify.hack 60%",
            "-s tcp:gretel set-sink-volume notify.hack 150%",
        ]
    );

    // Refused before pactl runs: too loud, or nowhere to send it.
    assert_eq!(
        set_soundboard_volume(&options, AudioRoom::Hack, 101, false).await,
        Err(Error::TooLoud {
            percent: 101,
            maximum: 100
        })
    );
    assert_eq!(
        soundboard_volume_invocation(&options, AudioRoom::Hack, 201, true),
        Err(Error::TooLoud {
            percent: 201,
            maximum: 200
        })
    );
    assert_eq!(
        set_soundboard_volume(&options, AudioRoom::Elab, 60, false).await,
        Err(Error::NoHost(Place::Room(AudioRoom::Elab)))
    );
    assert_eq!(fake.calls().len(), 2);
    // hensel does not answer.
    assert_eq!(
        set_soundboard_volume(&options, AudioRoom::Make, 60, false).await,
        Err(Error::Failed {
            message: "Connection failure: Connection refused".into()
        })
    );
}
