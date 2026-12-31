//! Which sound server serves which room, and what a tunnel can point at.

use std::fmt;
use std::str::FromStr;

use subraumctl_mqtt::action::AudioRoom;

/// The sound server that mixes the streams for every room.
pub const DEFAULT_MASTER_HOST: &str = "audiomaster";

/// A sound server: one per room, plus the master all rooms listen to.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Room(AudioRoom),
    Master,
}

impl Place {
    pub const ALL: [Self; 5] = [
        Self::Room(AudioRoom::Hack),
        Self::Room(AudioRoom::Make),
        Self::Room(AudioRoom::Cook),
        Self::Room(AudioRoom::Elab),
        Self::Master,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Room(room) => room.as_str(),
            Self::Master => "master",
        }
    }

    /// The part after `audio.` and `notify.` in the place's sink names.
    pub fn sink_suffix(self) -> &'static str {
        match self {
            Self::Room(room) => room.as_str(),
            Self::Master => "subraum",
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::Room(room) => room.index(),
            Self::Master => AudioRoom::ALL.len(),
        }
    }

    /// The host that serves this place at the time of writing. That knusper
    /// names its sinks like the other room hosts is assumed, not verified.
    fn default_host(self) -> Option<&'static str> {
        match self {
            Self::Room(AudioRoom::Hack) => Some("gretel"),
            Self::Room(AudioRoom::Make) => Some("hensel"),
            Self::Room(AudioRoom::Cook) => Some("hexe"),
            Self::Room(AudioRoom::Elab) => Some("knusper"),
            Self::Master => Some(DEFAULT_MASTER_HOST),
        }
    }
}

impl FromStr for Place {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if matches!(text, "master" | "all") {
            return Ok(Self::Master);
        }
        AudioRoom::ALL
            .into_iter()
            .find(|room| room.as_str() == text)
            .map(Self::Room)
            .ok_or_else(|| format!("unknown room {text:?}: use hack, make, cook, elab or master"))
    }
}

impl fmt::Display for Place {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The two streams every place plays.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Stream {
    /// `audio.<place>`: the music.
    Music,
    /// `notify.<place>`: the soundboard and announcements.
    Soundboard,
}

impl Stream {
    pub fn sink_prefix(self) -> &'static str {
        match self {
            Self::Music => "audio",
            Self::Soundboard => "notify",
        }
    }

    pub fn sink(self, place: Place) -> String {
        format!("{}.{}", self.sink_prefix(), place.sink_suffix())
    }
}

/// One `--audio-host <ROOM>=<HOST>`. An empty host removes the default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostOverride {
    pub place: Place,
    pub host: Option<String>,
}

impl FromStr for HostOverride {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (place, host) = text
            .split_once('=')
            .ok_or_else(|| format!("expected <ROOM>=<HOST>, got {text:?}"))?;
        let host = host.trim();
        if host.chars().any(char::is_whitespace) {
            return Err(format!("host {host:?} must not contain spaces"));
        }
        Ok(Self {
            place: place.trim().parse()?,
            host: (!host.is_empty()).then(|| host.to_string()),
        })
    }
}

/// The host of every place: the built-in defaults plus the overrides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hosts([Option<String>; 5]);

impl Default for Hosts {
    fn default() -> Self {
        Self(Place::ALL.map(|place| place.default_host().map(str::to_string)))
    }
}

impl Hosts {
    pub fn with_overrides(overrides: &[HostOverride]) -> Self {
        let mut hosts = Self::default();
        for entry in overrides {
            hosts.0[entry.place.index()] = entry.host.clone();
        }
        hosts
    }

    pub fn get(&self, place: Place) -> Option<&str> {
        self.0[place.index()].as_deref()
    }
}

/// A remote sink this computer can play to: `hack`, `hack:notify`, `master`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub place: Place,
    pub stream: Stream,
}

impl Target {
    pub fn music(place: Place) -> Self {
        Self {
            place,
            stream: Stream::Music,
        }
    }

    /// The sink on the place's host.
    pub fn remote_sink(self) -> String {
        self.stream.sink(self.place)
    }

    /// The tunnel's sink on this computer.
    pub fn local_sink(self) -> String {
        format!("{}{}", crate::TUNNEL_PREFIX, self.remote_sink())
    }

    /// A readable name for volume controls. PulseAudio's tunnel replaces it
    /// with the remote sink's description, so it is a hint, not an identifier.
    /// Without spaces: quoting inside module arguments differs between
    /// PulseAudio and PipeWire.
    pub fn description(self) -> String {
        let place = match self.place {
            Place::Room(room) => room.as_str(),
            Place::Master => "all-rooms",
        };
        match self.stream {
            Stream::Music => format!("subraum-{place}"),
            Stream::Soundboard => format!("subraum-{place}-soundboard"),
        }
    }
}

impl FromStr for Target {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (place, stream) = match text.split_once(':') {
            Some((place, "music")) => (place, Stream::Music),
            Some((place, "notify" | "soundboard")) => (place, Stream::Soundboard),
            Some((_, stream)) => {
                return Err(format!(
                    "unknown stream {stream:?}: use music or notify, as in hack:notify"
                ));
            }
            None => (text, Stream::Music),
        };
        Ok(Self {
            place: place.parse()?,
            stream,
        })
    }
}

impl fmt::Display for Target {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.stream {
            Stream::Music => write!(formatter, "{}", self.place),
            Stream::Soundboard => write!(formatter, "{}:notify", self.place),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_replace_and_remove_default_hosts() {
        let hosts = Hosts::default();
        assert_eq!(hosts.get(Place::Room(AudioRoom::Hack)), Some("gretel"));
        assert_eq!(hosts.get(Place::Room(AudioRoom::Elab)), Some("knusper"));
        assert_eq!(hosts.get(Place::Master), Some("audiomaster"));

        let overrides: Vec<HostOverride> = ["elab=knusper:4713", "make=", "master=10.0.0.1"]
            .iter()
            .map(|text| text.parse().unwrap())
            .collect();
        let hosts = Hosts::with_overrides(&overrides);
        assert_eq!(
            hosts.get(Place::Room(AudioRoom::Elab)),
            Some("knusper:4713")
        );
        assert_eq!(hosts.get(Place::Room(AudioRoom::Make)), None);
        assert_eq!(hosts.get(Place::Master), Some("10.0.0.1"));
        assert_eq!(hosts.get(Place::Room(AudioRoom::Cook)), Some("hexe"));

        assert!("gretel".parse::<HostOverride>().is_err());
        assert!("kitchen=hexe".parse::<HostOverride>().is_err());
    }

    #[test]
    fn targets_name_a_place_and_a_stream() {
        let music: Target = "hack".parse().unwrap();
        assert_eq!(music.remote_sink(), "audio.hack");
        assert_eq!(music.local_sink(), "subraumctl.audio.hack");
        let notify: Target = "cook:notify".parse().unwrap();
        assert_eq!(notify.remote_sink(), "notify.cook");
        assert_eq!(notify.to_string(), "cook:notify");
        for master in ["master", "all"] {
            let target: Target = master.parse().unwrap();
            assert_eq!(target.remote_sink(), "audio.subraum");
            assert_eq!(target.to_string(), "master");
        }
        assert!("hack:loud".parse::<Target>().is_err());
        assert!("garden".parse::<Target>().is_err());
    }
}
