use std::sync::Arc;

use eyre::Result;

use super::super::{backend::Backend, snapshot::Snapshot};
use super::{Access, Empty, Group, McpServer, add};

pub(super) fn register<B: Backend>(server: &mut McpServer, backend: Arc<B>) -> Result<()> {
    for (name, description, group, snapshot) in [
        (
            "alert_led",
            "Read the decoded alert condition once.",
            Group::Alert,
            Snapshot::Alert,
        ),
        (
            "white_light_status",
            "Read known white-light cell states once; missing or invalid values are null.",
            Group::WhiteLight,
            Snapshot::WhiteLight,
        ),
        (
            "smoothiesaur_status",
            "Read selected Smoothiesaur telemetry once; missing or invalid values are null.",
            Group::Smoothiesaur,
            Snapshot::Smoothiesaur,
        ),
        (
            "status",
            "Check MQTT connectivity and read the alert condition. No broker URI or credentials are returned.",
            Group::Status,
            Snapshot::Status,
        ),
    ] {
        let backend = backend.clone();
        add(
            server,
            name,
            description,
            group,
            Access::Read,
            move |_: Empty, context| {
                let backend = backend.clone();
                async move { backend.snapshot(snapshot, context).await }
            },
        )?;
    }
    Ok(())
}
