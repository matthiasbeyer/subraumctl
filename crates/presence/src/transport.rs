//! Presence commands over the shared EDI transport.

use chrono::{DateTime, NaiveDate, Utc};
use eyre::Result;
use serde_json::Value;

use super::{
    Entry, EtaOutcome, Listing, LoginOutcome, LogoutOutcome, MAX_REPLY_BYTES, Operation, Options,
    Request, Response, UnetaOutcome,
};
use subraumctl_edi::{Call, Client, Reply, Service};

const SERVICE: Service = Service {
    label: "presence",
    max_reply_bytes: MAX_REPLY_BYTES,
    unrouted_hint: "check that EDI's presence service is running",
    recheck: "check with presence list before retrying",
};

/// A lazily connecting client that keeps its connection between requests.
pub fn client(options: &Options) -> Client {
    Client::new(SERVICE, options.amqp_url.clone(), options.timeout)
}

/// One request on its own connection, for one-shot callers.
pub async fn execute(options: &Options, request: &Request, dry_run: bool) -> Result<Response> {
    let client = client(options);
    let result = execute_with(&client, request, dry_run).await;
    client.close().await;
    result
}

/// Execute once, without retries. Dry runs perform no I/O, even with invalid
/// options. Every command waits for EDI's reply; errors never include backend
/// text or URLs.
pub async fn execute_with(client: &Client, request: &Request, dry_run: bool) -> Result<Response> {
    if dry_run {
        return Ok(Response::DryRun {
            command: request.command(),
            args: request.args().map(str::to_owned),
            user: request.user().to_owned(),
        });
    }
    let reply = client
        .request(Call {
            routing_key: request.command(),
            payload: &|source| request.payload(source),
            expect_reply: true,
        })
        .await?
        .ok_or_else(|| eyre::eyre!("presence reply is missing"))?;
    Ok(decode(request.operation(), reply))
}

/// Read the outcome from EDI's text. Only the texts of the known service
/// are recognised; everything else stays `Unknown` with its text.
fn decode(operation: Operation, reply: Reply) -> Response {
    let message = clean(&reply.message);
    let text = message.trim();
    match operation {
        Operation::Login => Response::Login {
            outcome: match text {
                "Hi!" => LoginOutcome::LoggedIn,
                "Already logged in!" => LoginOutcome::AlreadyLoggedIn,
                _ => LoginOutcome::Unknown,
            },
            message,
        },
        Operation::Logout => Response::Logout {
            outcome: if let Some(rest) = text.strip_prefix("Cya. You subraumed for") {
                LogoutOutcome::LoggedOut {
                    minutes: rest
                        .trim()
                        .strip_suffix("mins")
                        .and_then(|minutes| minutes.trim().parse().ok()),
                }
            } else if text.starts_with("Hmm, you are not logged in") {
                LogoutOutcome::NotLoggedIn
            } else {
                LogoutOutcome::Unknown
            },
            message,
        },
        Operation::Eta => Response::Eta {
            outcome: if text.starts_with("Cya") {
                EtaOutcome::Set
            } else if text.starts_with("Logged in.") {
                EtaOutcome::IgnoredLoggedIn
            } else if text.starts_with("Hmpf.") {
                EtaOutcome::Rejected
            } else {
                EtaOutcome::Unknown
            },
            message,
        },
        Operation::Uneta => Response::Uneta {
            outcome: if text.starts_with("Schade") {
                UnetaOutcome::Removed
            } else if text.starts_with("No ETA set") {
                UnetaOutcome::NoEta
            } else {
                UnetaOutcome::Unknown
            },
            message,
        },
        Operation::List => Response::List(Listing {
            entries: reply
                .data
                .as_ref()
                .and_then(decode_entries)
                .or_else(|| parse_entries(&message)),
            message,
        }),
    }
}

/// Service text is shown on terminals: keep line breaks, drop other controls.
fn clean(text: &str) -> String {
    text.chars()
        .filter(|character| *character == '\n' || !character.is_control())
        .collect()
}

/// `data` maps each known name to `{"ts": <login time>, "eta": <time>}`, or
/// to `null` once the user logged out. Anything else is not this format: the
/// caller then reads the text instead of showing half a list.
fn decode_entries(data: &Value) -> Option<Vec<Entry>> {
    let mut entries = Vec::new();
    for (user, state) in data.as_object()? {
        let (since, eta) = match state {
            Value::Null => continue,
            Value::Object(state) => (
                decode_time(state.get("ts"))?,
                decode_time(state.get("eta"))?,
            ),
            _ => return None,
        };
        if since.is_some() || eta.is_some() {
            entries.push(Entry {
                user: user.clone(),
                logged_in: since.is_some(),
                since,
                eta,
                eta_text: None,
            });
        }
    }
    // The order of EDI's own text: who is there by name, then ETAs by time.
    entries.sort_by(|a, b| {
        (a.since.is_none(), a.since.map_or(a.eta, |_| None), &a.user).cmp(&(
            b.since.is_none(),
            b.since.map_or(b.eta, |_| None),
            &b.user,
        ))
    });
    Some(entries)
}

/// A missing or `null` time is `Some(None)`; an unreadable one is `None`.
/// EDI's JSON library writes dates as ISO 8601 in UTC (`2026-12-30T17:05:00Z`).
/// Epoch milliseconds, the other common encoding of a Java date, are read too.
fn decode_time(value: Option<&Value>) -> Option<Option<DateTime<Utc>>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(text)) => DateTime::parse_from_rfc3339(text)
            .ok()
            .map(|time| Some(time.with_timezone(&Utc))),
        Some(Value::Number(number)) => number
            .as_i64()
            .and_then(DateTime::from_timestamp_millis)
            .map(Some),
        Some(_) => None,
    }
}

/// The text of the service that sends no `data`: one line per user,
/// `<user>: <flags>`, or [`NOBODY`]. Every line has to be read in exactly one
/// way; otherwise this is `None` and the caller shows the text as it is.
/// Logged-in users come first; apart from that the service's order is kept.
fn parse_entries(message: &str) -> Option<Vec<Entry>> {
    let message = message.trim_end_matches('\n');
    if message.eq_ignore_ascii_case(NOBODY) {
        return Some(Vec::new());
    }
    let mut entries = message
        .split('\n')
        .map(parse_line)
        .collect::<Option<Vec<_>>>()?;
    entries.sort_by_key(|entry| !entry.logged_in);
    Some(entries)
}

const NOBODY: &str = "No ETAs or logins :(";

/// A name may contain `: ` and so may a quoted ETA, so every `: ` is tried.
/// Two readings of one line are not resolved by guessing.
fn parse_line(line: &str) -> Option<Entry> {
    let mut readings = line.match_indices(": ").filter_map(|(index, separator)| {
        let user = &line[..index];
        let (logged_in, eta_text) = parse_flags(&line[index + separator.len()..])?;
        (!user.is_empty()).then(|| Entry {
            user: user.to_owned(),
            logged_in,
            since: None,
            eta: None,
            eta_text,
        })
    });
    let entry = readings.next()?;
    readings.next().is_none().then_some(entry)
}

/// `logged in`, an ETA, or both in this order, joined by `, `.
fn parse_flags(flags: &str) -> Option<(bool, Option<String>)> {
    if flags == "logged in" {
        return Some((true, None));
    }
    let (logged_in, eta) = match flags.strip_prefix("logged in, ") {
        Some(eta) => (true, eta),
        None => (false, flags),
    };
    Some((logged_in, Some(parse_eta_flag(eta)?.to_owned())))
}

/// The service writes an ETA it could read as a bare time and one the user
/// set as a quoted text as `ETA "<text>"`. `ETA <time>` is accepted as well.
fn parse_eta_flag(flag: &str) -> Option<&str> {
    match flag.strip_prefix("ETA ") {
        Some(text) => (text.starts_with(['"', '„']) || is_eta_time(text)).then_some(text),
        None => is_eta_time(flag).then_some(flag),
    }
}

/// `18:30`, `tomorrow 09:00`, `yesterday 23:10`, `Mon, 2026-01-05 18:00` and
/// the last form followed by ` (in the past)`.
fn is_eta_time(text: &str) -> bool {
    if let Some(time) = text
        .strip_prefix("tomorrow ")
        .or_else(|| text.strip_prefix("yesterday "))
    {
        return is_time_of_day(time);
    }
    let Some((weekday, rest)) = text.split_once(", ") else {
        return is_time_of_day(text);
    };
    let rest = rest.strip_suffix(" (in the past)").unwrap_or(rest);
    let Some((date, time)) = rest.split_once(' ') else {
        return false;
    };
    (2..=3).contains(&weekday.chars().count())
        && weekday.chars().all(char::is_alphabetic)
        && date.len() == 10
        && NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok()
        && is_time_of_day(time)
}

fn is_time_of_day(text: &str) -> bool {
    let bytes = text.as_bytes();
    let number = |range: std::ops::Range<usize>| {
        bytes[range.clone()]
            .iter()
            .all(u8::is_ascii_digit)
            .then(|| text[range].parse::<u8>().ok())
            .flatten()
    };
    bytes.len() == 5
        && bytes[2] == b':'
        && number(0..2).is_some_and(|hour| hour < 24)
        && number(3..5).is_some_and(|minute| minute < 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn reply(operation: Operation, body: Value) -> Response {
        let known = ["subraumctl.send.test".to_string()];
        let reply = subraumctl_edi::decode_reply(
            &SERVICE,
            body.to_string().as_bytes(),
            "msg",
            &known[0],
            &known,
        )
        .unwrap();
        decode(operation, reply)
    }

    fn text(operation: Operation, message: &str) -> Response {
        reply(operation, json!({"user": "alice", "msg": message}))
    }

    #[test]
    fn known_texts_become_typed_outcomes_and_others_stay_unknown() {
        use Operation::*;
        for (operation, message, outcome) in [
            (Login, "Hi!", "logged_in"),
            (Login, "Already logged in!", "already_logged_in"),
            (Login, "Hi! Already logged in!", "unknown"),
            (Logout, "Cya. You subraumed for 42 mins", "logged_out"),
            (
                Logout,
                "Hmm, you are not logged in. So, no logout ;)",
                "not_logged_in",
            ),
            (Logout, "Hi!", "unknown"),
            (Eta, "Cya in 90 minutes", "eta_set"),
            (
                Eta,
                "Logged in. I'll ignore that ETA :P",
                "ignored_logged_in",
            ),
            (Eta, "Hmpf. \"1830\" isn't a valid ETA", "rejected"),
            (Eta, "", "unknown"),
            (Uneta, "Schade :(", "eta_removed"),
            (Uneta, "No ETA set :P", "no_eta"),
            (Uneta, "?", "unknown"),
        ] {
            let response = text(operation, message);
            assert_eq!(response.outcome_name(), outcome, "{message}");
            assert_eq!(response.message(), message);
        }
        assert_eq!(
            text(Logout, "Cya. You subraumed for 42 mins"),
            Response::Logout {
                outcome: LogoutOutcome::LoggedOut { minutes: Some(42) },
                message: "Cya. You subraumed for 42 mins".into(),
            }
        );
        // EDI leaves the number out when it cannot compute the span.
        assert!(matches!(
            text(Logout, "Cya. You subraumed for  mins"),
            Response::Logout {
                outcome: LogoutOutcome::LoggedOut { minutes: None },
                ..
            }
        ));
        assert_eq!(text(Login, "Hi!\u{1b}[31m\n").message(), "Hi![31m\n");
    }

    #[test]
    fn the_list_prefers_data_and_keeps_names_literal() {
        let Response::List(listing) = reply(
            Operation::List,
            json!({"user": "x", "msg": "Logged in: Bob, alice\nETAs: carol (18:30 [in 5 min])",
            "data": {
                "carol": {"eta": "2026-12-30T17:30:00Z"},
                "dave": {"ts": null, "eta": 1798646400000i64},
                "alice": {"ts": "2026-12-30T12:00:00Z", "eta": null},
                " Bob ": {"ts": "2026-12-30T13:00:00+01:00", "eta": null},
                "gone": null,
                "idle": {"ts": null, "eta": null},
            }}),
        ) else {
            panic!("expected a list");
        };
        let entries = listing.entries.as_ref().unwrap();
        let names: Vec<&str> = entries.iter().map(|entry| entry.user.as_str()).collect();
        assert_eq!(names, [" Bob ", "alice", "dave", "carol"]);
        assert_eq!(listing.logged_in().count(), 2);
        assert_eq!(listing.etas().count(), 2);
        assert_eq!(entries[0].since, entries[1].since);
        assert_eq!(
            listing.json()["users"][3],
            json!({"user": "carol", "logged_in": false, "logged_in_since": null,
                "eta": "2026-12-30T17:30:00+00:00", "eta_text": null})
        );
        assert!(entries[0].logged_in && !entries[0].has_eta());
        assert!(!entries[3].logged_in && entries[3].has_eta());
        assert!(listing.message.starts_with("Logged in: Bob"));

        let empty = reply(
            Operation::List,
            json!({"msg": "No ETAs or Logins :(", "data": {}}),
        );
        assert!(
            matches!(empty, Response::List(Listing { entries: Some(entries), .. }) if entries.is_empty())
        );
    }

    fn listed(message: &str) -> Option<Vec<Entry>> {
        match text(Operation::List, message) {
            Response::List(listing) => {
                assert_eq!(listing.message, message);
                listing.entries
            }
            other => panic!("expected a list, got {other:?}"),
        }
    }

    fn entry(user: &str, logged_in: bool, eta_text: Option<&str>) -> Entry {
        Entry {
            user: user.into(),
            logged_in,
            since: None,
            eta: None,
            eta_text: eta_text.map(str::to_owned),
        }
    }

    #[test]
    fn a_text_only_list_is_read_without_inventing_times() {
        // The reply of the deployed service, as seen on the real system.
        let Response::List(listing) =
            text(Operation::List, "musicmatze: logged in\njoni: logged in")
        else {
            panic!("expected a list");
        };
        assert_eq!(
            listing.entries,
            Some(vec![
                entry("musicmatze", true, None),
                entry("joni", true, None)
            ])
        );
        assert_eq!(
            listing.json()["users"][1],
            json!({"user": "joni", "logged_in": true, "logged_in_since": null,
                "eta": null, "eta_text": null})
        );
        assert_eq!(
            (listing.logged_in().count(), listing.etas().count()),
            (2, 0)
        );

        // ETAs in every form the service writes; logged-in users move up.
        assert_eq!(
            listed(
                "carol: 18:30\n\
                 Bob B. Meier-Schmidt: logged in\n\
                 dave: tomorrow 09:00\n\
                 erin: yesterday 23:10\n\
                 frank: Mon, 2026-01-05 18:00\n\
                 grace: Sun, 2026-12-27 18:00 (in the past)\n\
                 heidi: ETA \"gleich, so 18:30\"\n\
                 ivan: ETA „bald“\n\
                 judy: ETA 18:30\n\
                 a: b: logged in, 19:00\n\
                 mallory: logged in, ETA \"x\"\n"
            ),
            Some(vec![
                entry("Bob B. Meier-Schmidt", true, None),
                entry("a: b", true, Some("19:00")),
                entry("mallory", true, Some("\"x\"")),
                entry("carol", false, Some("18:30")),
                entry("dave", false, Some("tomorrow 09:00")),
                entry("erin", false, Some("yesterday 23:10")),
                entry("frank", false, Some("Mon, 2026-01-05 18:00")),
                entry("grace", false, Some("Sun, 2026-12-27 18:00 (in the past)")),
                entry("heidi", false, Some("\"gleich, so 18:30\"")),
                entry("ivan", false, Some("„bald“")),
                entry("judy", false, Some("18:30")),
            ])
        );
        assert_eq!(listed("No ETAs or logins :("), Some(vec![]));
    }

    #[test]
    fn a_text_that_is_not_exactly_a_list_is_not_guessed_at() {
        for message in [
            "",
            "Logged in: Bob, alice\nETAs: carol (18:30 [in 5 min])",
            "alice",
            "alice:logged in",
            ": logged in",
            "alice: logged in ",
            "alice: Logged in",
            "alice: logged in, logged in",
            "alice: 18:30, logged in",
            "alice: ETA soon",
            "alice: ETA ",
            "alice: 24:00",
            "alice: 8:30",
            "alice: +1:30",
            "alice: tomorrow",
            "alice: Mon, 2026-02-30 18:00",
            "alice: Monday, 2026-01-05 18:00",
            "alice: 18:30 (in the past)",
            "alice: logged in\n\nbob: logged in",
            "alice: logged in\nsomething else",
            // Two readings: a name with a colon, or a quoted text with one.
            "alice: ETA \"back: 18:30",
        ] {
            assert_eq!(listed(message), None, "{message:?}");
        }
    }

    #[test]
    fn a_missing_or_malformed_list_falls_back_to_the_text() {
        for data in [
            None,
            Some(json!(null)),
            Some(json!("PRIVATE")),
            Some(json!([{"ts": null}])),
            Some(json!({"alice": "here"})),
            Some(json!({"alice": {"ts": "yesterday"}})),
            Some(json!({"alice": {"ts": "2026-12-30 12:00:00"}})),
            Some(json!({"alice": {"ts": true}})),
            Some(json!({"bob": {"ts": "2026-12-30T12:00:00Z"}, "alice": {"eta": 1.5}})),
        ] {
            let mut body = json!({"msg": "alice is here"});
            if let Some(data) = &data {
                body["data"] = data.clone();
            }
            let Response::List(listing) = reply(Operation::List, body) else {
                panic!("expected a list");
            };
            assert_eq!(listing.entries, None, "{data:?}");
            assert_eq!(listing.message, "alice is here");
            assert_eq!(listing.json()["users"], Value::Null);
        }
    }

    #[tokio::test]
    async fn dry_runs_do_not_connect_or_validate_connection_options() {
        let options = Options {
            amqp_url: "invalid://PRIVATE:SECRET@invalid".into(),
            timeout: std::time::Duration::ZERO,
        };
        let request = Request::eta(Some("alice"), "1830").unwrap();
        let response = execute(&options, &request, true).await.unwrap();
        assert_eq!(
            response,
            Response::DryRun {
                command: "eta",
                args: Some("1830".into()),
                user: "alice".into(),
            }
        );
        // A live run fails without naming the endpoint.
        let error = execute(&options, &request, false).await.unwrap_err();
        assert!(!format!("{error:?}").contains("SECRET"));
    }
}
