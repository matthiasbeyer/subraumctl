use std::sync::Arc;

use eyre::Result;
use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;

use super::super::backend::Backend;
use super::{Group, McpServer, add_write, choice::Choice};
use crate::action::{ControlCommand, RadiationTarget, SobSound};
use crate::cli::OnOff;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Radiation {
    target: Choice<RadiationTarget>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Sound {
    sound: Choice<SobSound>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Telinit {
    state: Choice<OnOff>,
}

pub(super) fn register<B: Backend>(server: &mut McpServer, backend: Arc<B>) -> Result<()> {
    add_write(
        server,
        "alert_radiation",
        "Trigger the rotating beacon in make or hack.",
        Group::Alert,
        backend.clone(),
        |args: Radiation| {
            Ok(ControlCommand::Radiation {
                target: args.target.0,
            })
        },
    )?;
    add_write(
        server,
        "alert_sob",
        "Play a predefined sound.",
        Group::Alert,
        backend.clone(),
        |args: Sound| {
            Ok(ControlCommand::Sob {
                sound: args.sound.0,
            })
        },
    )?;
    add_write(
        server,
        "system_telinit",
        "Send system on/off (telinit 4/0). Off shuts down room systems.",
        Group::System,
        backend,
        |args: Telinit| {
            Ok(ControlCommand::Telinit {
                on: args.state.0.is_on(),
            })
        },
    )
}
