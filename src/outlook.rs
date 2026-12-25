//! A person's Outlook day (`docs/design.md` and `docs/api.md`, 「A person's Outlook day」): the account a tool
//! session's holder acts for, its own node, one PowerShell command run there through the slot of machines, and the
//! day read from the running Outlook, else from Microsoft Graph with a token lent for the person through the slot
//! of their tokens. Nothing read is kept.

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Json;
use axum::routing::get;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::NaiveDate;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{self, Answer, Served};
use crate::app::App;
use crate::error::ApiError;
use crate::peers;
use crate::relations;
use crate::title;
use crate::wire::{OutlookDay, OutlookDayQuery, OutlookEvent, OutlookRoad};

/// Outlook's key as a node service, which names a person's choice of the node it is read on,
/// `chat.outlook.account`.
pub const KEY: &str = "outlook";

/// Outlook as the account service knows it: a service read on a person's node, and the probe that asks a node
/// whether classic Outlook is registered there.
pub fn declaration() -> Value {
  json!({
    "key": KEY,
    "label": "Outlook",
    "nodeProbe": {
      "powershell": "if (Test-Path 'Registry::HKEY_CLASSES_ROOT\\Outlook.Application') { exit 0 } else { exit 1 }",
      "missing": "classic Outlook",
    },
  })
}

/// Declares Outlook to the account service, again after a growing wait while it is not taken; nothing where the
/// settings reach no account service.
pub async fn declare(app: &App) {
  if peers::accounts(&app.settings).is_err() {
    return;
  }
  let mut wait = std::time::Duration::from_secs(5);
  for _ in 0..8 {
    match peers::declare_node_service(&app.http, &app.settings, &declaration()).await {
      Ok(()) => return,
      Err(why) => {
        eprintln!("bmo-calendar: the account service did not take Outlook as a node service: {why}")
      }
    }
    tokio::time::sleep(wait).await;
    wait = (wait * 2).min(std::time::Duration::from_secs(300));
  }
}

/// The command run on the node.
const SCRIPT: &str = include_str!("outlook_day.ps1");
/// The variable the command takes its day from.
const DAY_VARIABLE: &str = "BMO_CALENDAR_DAY";
/// The Graph scopes a page token that reads a calendar holds one of: the one that reads, and those that also
/// write.
const SCOPES: [&str; 4] = [
  "Calendars.Read",
  "Calendars.ReadWrite",
  "Calendars.Read.Shared",
  "Calendars.ReadWrite.Shared",
];
/// The fields of a Graph event read, and none of its content.
const GRAPH_FIELDS: &str = "subject,start,end,isAllDay,organizer,attendees,location,isCancelled";
/// How many Graph events a page is asked for.
const GRAPH_PAGE: &str = "100";
/// How many pages of one day are followed: a bound on what is read, not on time.
const GRAPH_PAGES: usize = 20;
/// The length of a local ISO datetime, `YYYY-MM-DDTHH:mm:ss`.
const LOCAL_LENGTH: usize = 19;
/// How much of what a failed command wrote to its error stream a refusal carries, in characters.
const SAID_LENGTH: usize = 500;

pub fn routes() -> Router<Served> {
  Router::new().route("/outlook/day", get(outlook_day))
}

/// What the command on the node answers: the day, the PC's zone and the day's bounds in UTC, whether Outlook was
/// read, and its events where it was.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NodeDay {
  date: String,
  zone: String,
  start_utc: String,
  end_utc: String,
  outlook: OutlookState,
  #[serde(default)]
  why: String,
  #[serde(default)]
  events: Vec<Found>,
}

/// Whether the command on the node read Outlook.
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum OutlookState {
  /// Its events were read.
  Running,
  /// No Outlook process runs, so COM was not asked.
  NotRunning,
  /// One runs and could not be read.
  Unreachable,
}

/// One event as either road reads it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Found {
  title: String,
  start: String,
  end: String,
  all_day: bool,
  organizer: String,
  attendees: u32,
  room: String,
}

impl Found {
  fn event(self) -> OutlookEvent {
    OutlookEvent {
      title_parts: title::parts(&self.title),
      title: self.title,
      start: self.start,
      end: self.end,
      all_day: self.all_day,
      organizer: self.organizer,
      attendees: self.attendees,
      room: self.room,
    }
  }
}

async fn outlook_day(
  State(served): State<Served>,
  headers: HeaderMap,
  given: Result<Query<OutlookDayQuery>, QueryRejection>,
) -> Answer<Json<OutlookDay>> {
  let app = &served.app;
  let given: OutlookDayQuery = api::query(given)?;
  let caller = api::caller(app, &headers, None, given.holder_name)?;
  if !caller.service {
    return Err(
      ApiError::forbidden("A person's Outlook day is read through the tool alone.")
        .who_may(
          "the service token, or a key holding `viewer` on the Outlook days, for a supervisor's tool",
        )
        .next("Read the day through the calendar_outlook_day tool."),
    );
  }
  let date = day(given.date)?;
  let account = api::account_of(app, &caller)
    .await?
    .ok_or_else(|| ApiError::no_account("The call names no tool session's holder."))?;
  if let Some(key) = &caller.via
    && !api::key_holds(app, key, relations::VIEWER, relations::OUTLOOK, Some(&account)).await?
  {
    return Err(api::key_refused(&format!("viewer on {} for the account", relations::OUTLOOK)));
  }
  if app.slots.reach(&app.settings, peers::MACHINES).await?.is_none() {
    return Err(no_machines());
  }
  let node = place(app, &account).await?;
  let mut read = node_day(app, &node, &account, date.as_deref()).await?;
  let (road, found) = if read.outlook == OutlookState::Running {
    (OutlookRoad::Outlook, std::mem::take(&mut read.events))
  } else {
    (OutlookRoad::Graph, graph_day(app, &account, &read).await?)
  };
  Ok(Json(OutlookDay {
    date: read.date,
    zone: read.zone,
    road,
    node,
    items: found.into_iter().map(Found::event).collect(),
  }))
}

/// The refusal where nothing runs commands on a person's machine.
fn no_machines() -> ApiError {
  ApiError::no_road("Nothing here runs commands on a person's machine, so no Outlook day is read.")
}

/// The day named, `YYYY-MM-DD`, or none for the PC's today.
fn day(named: Option<String>) -> Answer<Option<String>> {
  let Some(named) = named.filter(|named| !named.trim().is_empty()) else {
    return Ok(None);
  };
  let reads = named.len() == 10 && NaiveDate::parse_from_str(&named, "%Y-%m-%d").is_ok();
  if !reads {
    return Err(ApiError::bad_request(format!("The date {named} is no day of the shape YYYY-MM-DD.")));
  }
  Ok(Some(named))
}

/// The node an account's day is read on, the deployment's own account as any other: the node it chose for
/// Outlook among its own nodes, else the one agency records as its own machine.
async fn place(app: &App, account: &str) -> Answer<String> {
  let chosen = match peers::chosen_node(&app.http, &app.settings, account, KEY).await? {
    Some(node) => Some(node),
    None => peers::own_node(&app.http, &app.settings, account).await?,
  };
  chosen.ok_or_else(|| {
    ApiError::no_node(format!("Account {account} chose no node for Outlook and has no node of its own."))
  })
}

/// The command run on the account's node, its answer read off the last line it wrote.
async fn node_day(app: &App, node: &str, account: &str, date: Option<&str>) -> Answer<NodeDay> {
  let mut body = json!({ "account": account, "command": SCRIPT, "shell": "powershell" });
  if let Some(date) = date {
    body["env"] = json!({ DAY_VARIABLE: date });
  }
  let run = peers::node_run(&app.http, &app.settings, &app.slots, node, &body)
    .await?
    .ok_or_else(no_machines)?;
  if run["exitCode"].as_i64() != Some(0) {
    let said = run["stderr"].as_str().unwrap_or("").trim();
    let tail: String = said.chars().rev().take(SAID_LENGTH).collect::<Vec<_>>().into_iter().rev().collect();
    return Err(ApiError::upstream(format!(
      "The read on node {node} ended with {}: {tail}",
      run["exitCode"]
        .as_i64()
        .map_or_else(|| "no exit code".to_owned(), |code| format!("code {code}"))
    )));
  }
  if run["stdoutCut"].as_bool() == Some(true) {
    return Err(ApiError::upstream(format!(
      "The read on node {node} answered more than its run carries."
    )));
  }
  let last = run["stdout"].as_str().unwrap_or("").lines().rev().find(|line| !line.trim().is_empty());
  let bytes = STANDARD
    .decode(last.unwrap_or("").trim())
    .map_err(|why| ApiError::upstream(format!("The read on node {node} answered no base64: {why}")))?;
  serde_json::from_slice(&bytes).map_err(|why| {
    ApiError::upstream(format!("The read on node {node} answered nothing that reads: {why}"))
  })
}

/// The day read from Microsoft Graph with the account's page token, in the PC's own zone.
async fn graph_day(app: &App, account: &str, day: &NodeDay) -> Answer<Vec<Found>> {
  let outlook = if day.outlook == OutlookState::Unreachable {
    format!("Outlook runs on the node but could not be read ({})", day.why)
  } else {
    "Outlook is not running on the node".to_owned()
  };
  let token = peers::page_token(&app.http, &app.settings, &app.slots, account, &SCOPES)
    .await
    .map_err(|fault| ApiError::no_road(format!("{outlook}, and no page token was lent: {fault}")))?
    .ok_or_else(|| {
      ApiError::no_road(format!("{outlook}, and nothing here lends a token of the person's."))
    })?;
  let refused =
    |why: String| ApiError::no_road(format!("{outlook}, and Microsoft Graph refused the read: {why}"));
  let base = app.settings.outlook.graph_address.trim_end_matches('/');
  let mut address = reqwest::Url::parse(&format!("{base}/me/calendarView"))
    .map_err(|why| ApiError::failed(format!("Graph's address does not read: {why}")))?;
  address
    .query_pairs_mut()
    .append_pair("startDateTime", &day.start_utc)
    .append_pair("endDateTime", &day.end_utc)
    .append_pair("$select", GRAPH_FIELDS)
    .append_pair("$orderby", "start/dateTime")
    .append_pair("$top", GRAPH_PAGE);
  let zone = format!("outlook.timezone=\"{}\"", day.zone);
  let mut next = Some(address.to_string());
  let mut found = Vec::new();
  for _ in 0..GRAPH_PAGES {
    let Some(page_address) = next.take() else {
      break;
    };
    // Graph stands on another machine, so the road the base gives its address is the address itself.
    let response = app
      .http
      .client(base)?
      .get(&page_address)
      .bearer_auth(&token)
      .header("Prefer", &zone)
      .send()
      .await
      .map_err(|why| refused(why.to_string()))?;
    let status = response.status();
    let page: Value = response.json().await.map_err(|why| refused(why.to_string()))?;
    if !status.is_success() {
      let message = page["error"]["message"].as_str().unwrap_or("no reason given");
      return Err(refused(format!("{status}: {message}")));
    }
    let Some(events) = page["value"].as_array() else {
      return Err(misshapen("a page without its `value` list"));
    };
    for event in events {
      let cancelled = event["isCancelled"]
        .as_bool()
        .ok_or_else(|| misshapen("an event without `isCancelled`"))?;
      if !cancelled {
        found.push(graph_event(event)?);
      }
    }
    next = page["@odata.nextLink"].as_str().map(str::to_owned);
  }
  Ok(found)
}

/// A Graph answer that is not the shape its document states: what it lacked.
fn misshapen(what: &str) -> ApiError {
  ApiError::upstream(format!("Microsoft Graph answered {what}, which its document states."))
}

/// One Graph event as the command on the node would have read it from Outlook.
fn graph_event(event: &Value) -> Result<Found, ApiError> {
  let text = |value: &Value, what: &str| {
    value
      .as_str()
      .map(str::to_owned)
      .ok_or_else(|| misshapen(&format!("an event without {what}")))
  };
  let local = |value: &Value, what: &str| {
    text(value, what).map(|text| text.chars().take(LOCAL_LENGTH).collect::<String>())
  };
  let address =
    |value: &Value| text(&value["emailAddress"]["address"], "an address").map(|text| text.to_lowercase());
  let organizer = address(&event["organizer"])?;
  let Some(listed) = event["attendees"].as_array() else {
    return Err(misshapen("an event without its `attendees` list"));
  };
  let mut attendees = 0usize;
  for attendee in listed {
    if attendee["type"] != "resource" && address(attendee)? != organizer {
      attendees += 1;
    }
  }
  Ok(Found {
    title: text(&event["subject"], "`subject`")?,
    start: local(&event["start"]["dateTime"], "`start.dateTime`")?,
    end: local(&event["end"]["dateTime"], "`end.dateTime`")?,
    all_day: event["isAllDay"].as_bool().ok_or_else(|| misshapen("an event without `isAllDay`"))?,
    organizer: text(&event["organizer"]["emailAddress"]["name"], "an organizer name")?,
    attendees: u32::try_from(attendees).unwrap_or(u32::MAX),
    room: text(&event["location"]["displayName"], "`location.displayName`")?,
  })
}
