//! `subraumctl presence`: login, logout, ETAs and the user list.

use eyre::{Result, bail};
use serde_json::json;

use crate::cli::{GlobalArgs, PresenceCommand, greeting_scripts_accept};
use crate::output::{self, DryRun};
use crate::presence::{
    Entry, EtaOutcome, Listing, Options, Request, Response, local_time, transport,
};

pub async fn run(global: &GlobalArgs, command: PresenceCommand) -> Result<()> {
    // Only a configured name is an identity; the default sender name is not.
    let user = global.personal_user();
    let request = match command {
        PresenceCommand::Login => Request::login(user)?,
        PresenceCommand::Logout => Request::logout(user)?,
        PresenceCommand::List => Request::list(global.user_name())?,
        PresenceCommand::Eta { time } => Request::eta(user, &time)?,
        PresenceCommand::Uneta => Request::uneta(user)?,
    };
    if request.announced() && !greeting_scripts_accept(request.user()) && !global.quiet {
        eprintln!(
            "warning: EDI's greeting scripts only run for names of ASCII letters, digits, \
             spaces, '.' and '-'; they will not run for this name"
        );
    }
    if global.dry_run {
        return DryRun::amqp("cmd", request.command(), request.preview())
            .print(global.json, global.quiet);
    }
    let response = transport::execute(&Options::from(global), &request, false).await?;
    // An ETA that EDI did not take is a failed command, not a result.
    if let Response::Eta {
        outcome: EtaOutcome::IgnoredLoggedIn | EtaOutcome::Rejected,
        message,
    } = &response
    {
        bail!(
            "EDI did not set the ETA: {}",
            output::escape_control(message)
        );
    }
    match &response {
        Response::List(listing) => print_list(global, listing),
        _ if global.json => println!(
            "{}",
            json!({
                "command": request.command(),
                "user": request.user(),
                "outcome": response.outcome_name(),
                "message": response.message(),
            })
        ),
        _ if !global.quiet => println!("{}", output::escape_control_lines(response.message())),
        _ => {}
    }
    Ok(())
}

/// A text-only reply does not say since when someone is logged in, and it
/// gives an ETA as the service's own text instead of a time.
fn list_line(entry: &Entry) -> String {
    let detail = if entry.logged_in {
        entry
            .since
            .map(|since| format!("since {}", local_time(since)))
            .unwrap_or_default()
    } else if let Some(eta) = entry.eta {
        format!("at {}", local_time(eta))
    } else {
        output::escape_control(entry.eta_text.as_deref().unwrap_or("?")).to_string()
    };
    format!("  {}  {detail}", output::escape_control(&entry.user))
}

fn print_list(global: &GlobalArgs, listing: &Listing) {
    if global.json {
        println!("{}", listing.json());
        return;
    }
    if global.quiet {
        return;
    }
    if listing.entries.is_none() {
        // Neither data nor a text that can be read: EDI's text is all there is.
        println!("{}", output::escape_control_lines(&listing.message));
        return;
    }
    for (title, entries) in [
        ("Logged in:", listing.logged_in().collect::<Vec<_>>()),
        ("ETA:", listing.etas().collect()),
    ] {
        if entries.is_empty() {
            continue;
        }
        println!("{title}");
        for entry in entries {
            println!("{}", list_line(entry).trim_end());
        }
    }
    if listing.entries.as_ref().is_some_and(Vec::is_empty) {
        println!("Nobody is logged in and no ETA is set.");
    }
}
