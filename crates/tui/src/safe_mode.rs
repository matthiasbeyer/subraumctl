//! Safe-mode confirmation data.

use crate::action::Action;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ConfirmChoice {
    Cancel,
    Confirm,
}

impl ConfirmChoice {
    pub fn toggle(self) -> Self {
        match self {
            Self::Cancel => Self::Confirm,
            Self::Confirm => Self::Cancel,
        }
    }

    pub fn is_confirm(self) -> bool {
        matches!(self, Self::Confirm)
    }
}

#[derive(Clone, Debug)]
pub enum PendingCommand {
    Device {
        description: String,
        actions: Vec<Action>,
        destructive: bool,
    },
    /// Lower the audio maximum back to 100% together with every room above it.
    AudioMaximumOff {
        actions: Vec<Action>,
    },
    Heizung(subraumctl_heizung::Request),
    /// Destructive Pizzamat operations only; ordinary orders are not confirmed.
    Pizzamat(subraumctl_pizzamat::Request),
    /// Switching the station, which replaces the MPD queue.
    Music(subraumctl_music::Request),
    Soundboard(subraumctl_soundboard::Request),
    /// Login and logout, which EDI announces in the room.
    #[cfg(feature = "user")]
    Presence(subraumctl_presence::Request),
    #[cfg(feature = "strichliste")]
    Strichliste(super::strichliste::Command),
    /// Make this computer a source for a room; `command` is the pactl call.
    #[cfg(feature = "audio-pulse")]
    AudioConnect {
        target: subraumctl_audio::Target,
        command: String,
    },
    /// Set a room's soundboard volume through pactl on the room's host,
    /// together with the chosen music volume in `actions`, if there is one.
    #[cfg(feature = "audio-pulse")]
    AudioSoundboardVolume {
        room: subraumctl_audio::AudioRoom,
        percent: u8,
        raise_maximum: bool,
        command: String,
        actions: Vec<Action>,
    },
    /// Remove the tunnels an earlier run left in the local sound server.
    #[cfg(feature = "audio-pulse")]
    AudioTunnelCleanup {
        sinks: Vec<String>,
    },
}

impl PendingCommand {
    pub fn preview_lines(&self, max_actions: usize) -> Vec<String> {
        let (description, actions, destructive) = match self {
            Self::Device {
                description,
                actions,
                destructive,
            } => (description.clone(), actions, *destructive),
            Self::AudioMaximumOff { actions } => {
                ("lower maximum volume to 100%".to_string(), actions, false)
            }
            Self::Heizung(request) => {
                return vec![
                    "Set heating targets".into(),
                    format!("AMQP cmd/heizung {}", request.args()),
                ];
            }
            Self::Pizzamat(request) => {
                return vec![
                    request.operation.label().to_string(),
                    format!(
                        "AMQP {} {} (user: {})",
                        request.operation.command(),
                        request.args,
                        request.user
                    ),
                    "WARNING: destructive command".to_string(),
                ];
            }
            Self::Music(request) => {
                return vec![
                    "Replace the music queue".to_string(),
                    format!("MPD {}", request.command_preview()),
                ];
            }
            Self::Soundboard(request) => {
                return vec![
                    "Play soundboard sample".into(),
                    format!("AMQP cmd/{} {}", request.command(), request.args()),
                ];
            }
            #[cfg(feature = "user")]
            Self::Presence(request) => {
                return vec![
                    format!(
                        "{} {} (announced in the room)",
                        request.command(),
                        request.user()
                    ),
                    format!("AMQP cmd/{}", request.command()),
                ];
            }
            #[cfg(feature = "strichliste")]
            Self::Strichliste(command) => return command.preview_lines(),
            #[cfg(feature = "audio-pulse")]
            Self::AudioConnect { target, command } => {
                return vec![
                    format!("Play from this computer to {target}"),
                    format!("pactl {command}"),
                    "The default output stays; choose the new sink per application".into(),
                    "WARNING: everything played to it is audible in the room".into(),
                ];
            }
            #[cfg(feature = "audio-pulse")]
            Self::AudioSoundboardVolume {
                room,
                percent,
                command,
                actions,
                ..
            } => {
                let mut lines = vec![format!(
                    "audio soundboard volume {} {percent}%",
                    room.as_str()
                )];
                lines.extend(actions.iter().map(Action::describe));
                lines.push(format!("pactl {command}"));
                lines.push("Set on the room's sound server, not through EDI".into());
                return lines;
            }
            #[cfg(feature = "audio-pulse")]
            Self::AudioTunnelCleanup { sinks } => {
                return vec![
                    "Remove audio tunnels left by an earlier run".into(),
                    format!("pactl unload-module: {}", sinks.join(", ")),
                    "They play from this computer into the rooms".into(),
                ];
            }
        };
        let mut lines = vec![description];
        for action in actions.iter().take(max_actions) {
            lines.push(action.describe());
        }
        if actions.len() > max_actions {
            lines.push(format!("… {} more action(s)", actions.len() - max_actions));
        }
        if destructive {
            lines.push("WARNING: destructive command".to_string());
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choice_toggles() {
        assert_eq!(ConfirmChoice::Cancel.toggle(), ConfirmChoice::Confirm);
        assert_eq!(ConfirmChoice::Confirm.toggle(), ConfirmChoice::Cancel);
    }

    #[test]
    fn preview_lists_all_actions_and_a_destructive_warning() {
        let pending = PendingCommand::Device {
            description: "test".to_string(),
            actions: vec![
                Action::Publish {
                    topic: "a".to_string(),
                    payload: "1".to_string(),
                    retain: false,
                },
                Action::Publish {
                    topic: "b".to_string(),
                    payload: "2".to_string(),
                    retain: false,
                },
            ],
            destructive: true,
        };
        let lines = pending.preview_lines(1);
        assert_eq!(lines[0], "test");
        assert!(lines[1].contains("MQTT a"));
        assert!(lines.iter().any(|line| line.contains("more action")));
        assert!(lines.iter().any(|line| line.contains("WARNING")));
    }
}
