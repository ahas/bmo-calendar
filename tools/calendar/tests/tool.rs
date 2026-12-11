//! The tool's manifest and its entries, each called against a stand-in calendar service that records what it
//! was asked.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path as Route, RawQuery, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use calendar_tool::{Answer, ENTRIES, Handed, Service, Session, answer, default_end, service};
use serde_json::{Value, json};

const DIR: &str = env!("CARGO_MANIFEST_DIR");

/// One request the stand-in was asked: method, path, query and body.
type Asked = (String, String, String, Value);

#[derive(Clone, Default)]
struct Stand {
  asked: Arc<Mutex<Vec<Asked>>>,
  /// The bearer each request carried.
  bearers: Arc<Mutex<Vec<String>>>,
}

fn event(id: &str, start: &str) -> Value {
  json!({ "id": id, "title": format!("Event {id}"), "start": start, "end": start, "calendarId": "mine",
    "occurrence": null, "repeat": "none", "alarm": "none", "description": "" })
}

async fn answer_for(
  State(stand): State<Stand>,
  method: Method,
  headers: HeaderMap,
  Route(rest): Route<String>,
  RawQuery(query): RawQuery,
  body: Bytes,
) -> Response {
  let query = query.unwrap_or_default();
  let bearer = headers
    .get("authorization")
    .and_then(|value| value.to_str().ok())
    .and_then(|value| value.strip_prefix("Bearer "))
    .unwrap_or_default()
    .to_owned();
  stand.bearers.lock().unwrap().push(bearer);
  let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
  stand
    .asked
    .lock()
    .unwrap()
    .push((method.to_string(), format!("/{rest}"), query.clone(), body.clone()));
  if rest.starts_with("mine") && !query.contains("holderName=") {
    return (
      StatusCode::UNPROCESSABLE_ENTITY,
      Json(json!({ "code": "no-account", "error": "No account." })),
    )
      .into_response();
  }
  let parts: Vec<&str> = rest.split('/').collect();
  match (method.as_str(), parts.as_slice()) {
    ("GET", [_, "calendars"]) => {
      Json(json!({ "items": [{ "id": "first", "name": "Own", "color": "primary" }, { "id": "second", "name": "Side", "color": "info" }], "more": false }))
        .into_response()
    }
    ("GET", [_, "events"]) => Json(json!({
      "items": [event("a", "2026-03-01T09:00:00"), event("b", "2026-03-02T09:00:00"), event("c", "2026-03-03T09:00:00")],
      "more": false,
    }))
    .into_response(),
    ("GET", [_, "events", id]) => Json(event(id, "2026-03-01T09:00:00")).into_response(),
    ("POST", [_, "events"]) => {
      let mut made = event("made", body["start"].as_str().unwrap_or_default());
      for (name, value) in body.as_object().into_iter().flatten() {
        made[name] = value.clone();
      }
      (StatusCode::CREATED, Json(made)).into_response()
    }
    ("PATCH", [_, "events", id]) => {
      let mut changed = event(id, "2026-03-01T09:00:00");
      if let Some(title) = body["title"].as_str() {
        changed["title"] = json!(title);
      }
      Json(changed).into_response()
    }
    ("DELETE", [_, "events", _]) => StatusCode::NO_CONTENT.into_response(),
    ("GET", ["organization", "resources"]) | ("GET", ["organization", "resources", "free"]) => Json(json!({
      "items": [{ "id": "room-a", "name": "Room A", "kind": "meeting room", "place": "Floor 2", "seats": 8, "approval": true }],
      "more": false,
    }))
    .into_response(),
    ("POST", ["organization", "bookings"]) => {
      let mut made = body.clone();
      made["id"] = json!("booked");
      made["state"] = json!("requested");
      made["repeat"] = json!("none");
      (StatusCode::CREATED, Json(made)).into_response()
    }
    ("DELETE", ["organization", "bookings", "others"]) => (
      StatusCode::FORBIDDEN,
      Json(json!({
        "code": "not-a-writer",
        "error": "Only its booker changes this booking.",
        "whoMay": "the booking's booker",
        "next": "Ask the booker to change it.",
      })),
    )
      .into_response(),
    ("DELETE", ["organization", "bookings", _]) => StatusCode::NO_CONTENT.into_response(),
    ("GET", ["outlook", "day"]) => Json(json!({
      "date": "2026-03-04", "zone": "Korea Standard Time", "road": "graph", "node": "u9",
      "items": [
        { "title": "1010211I_A [Platform] Weekly review", "start": "2026-03-04T09:00:00", "end": "2026-03-04T10:00:00",
          "allDay": false, "organizer": "Kim", "attendees": 3, "room": "Room 7",
          "titleParts": { "levels": ["1", "01", "02", "11", "I", "A"], "group": "Platform", "task": "Weekly review" } },
        { "title": "Holiday", "start": "2026-03-04T00:00:00", "end": "2026-03-05T00:00:00", "allDay": true,
          "organizer": "", "attendees": 0, "room": "",
          "titleParts": { "levels": [], "group": null, "task": "Holiday" } }
      ],
    }))
    .into_response(),
    _ => (StatusCode::NOT_FOUND, Json(json!({ "code": "no-route", "error": "No route." }))).into_response(),
  }
}

async fn stand() -> (Stand, Service) {
  let stand = Stand::default();
  let router = Router::new()
    .route("/{*rest}", get(answer_for).post(answer_for).patch(answer_for).delete(answer_for))
    .with_state(stand.clone());
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let url = format!("http://{}", listener.local_addr().unwrap());
  tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
  (
    stand,
    Service {
      url,
      bearer: "tool-token".into(),
      old_token: None,
    },
  )
}

fn handed(entry: &str, arguments: Value) -> Handed {
  serde_json::from_value(json!({
    "protocol": 1,
    "kind": "call",
    "entry": format!("bmo/{entry}"),
    "arguments": arguments,
    "session": { "holderName": "agent-a" },
  }))
  .unwrap()
}

fn query_of(text: &str) -> BTreeMap<String, String> {
  text
    .split('&')
    .filter_map(|pair| pair.split_once('='))
    .map(|(key, value)| (key.to_owned(), value.replace("%3A", ":")))
    .collect()
}

fn manifest() -> toml::Table {
  std::fs::read_to_string(Path::new(DIR).join("tool.toml")).unwrap().parse().unwrap()
}

#[test]
fn the_manifest_declares_every_entry_the_executable_answers() {
  let manifest = manifest();
  let entries = manifest["entry"].as_array().unwrap();
  let names: Vec<&str> = entries.iter().map(|entry| entry["name"].as_str().unwrap()).collect();
  assert_eq!(names, ENTRIES);
  for entry in entries {
    assert_eq!(entry["namespace"].as_str(), Some("bmo"));
    assert_eq!(entry["capabilities"].as_array().unwrap(), &vec![toml::Value::from("room.tools")]);
    let file = entry["input"].as_str().unwrap();
    let schema: Value =
      serde_json::from_str(&std::fs::read_to_string(Path::new(DIR).join(file)).unwrap()).unwrap();
    assert_eq!(schema["type"], "object", "{file}");
    let name = entry["name"].as_str().unwrap();
    let realmed = !name.contains("resource") && !name.contains("book") && !name.contains("outlook");
    assert_eq!(
      schema["required"].as_array().is_some_and(|required| required.contains(&json!("realm"))),
      realmed,
      "{file}: an event entry names a realm, a booking entry stands in the company, an Outlook day is the person's"
    );
    assert!(Path::new(DIR).join(entry["manual"].as_str().unwrap()).is_file());
  }
}

#[tokio::test]
async fn the_calendars_are_listed_for_the_holder() {
  let (stand, service) = stand().await;
  let answer = answer(&handed("calendar_list", json!({ "realm": "mine" })), &service).await;
  assert!(!answer.is_error, "{}", answer.text());
  assert_eq!(answer.text(), "first · Own · primary\nsecond · Side · info");
  let asked = stand.asked.lock().unwrap().clone();
  assert_eq!(asked[0].1, "/mine/calendars");
  assert_eq!(query_of(&asked[0].2)["holderName"], "agent-a");
}

#[tokio::test]
async fn an_added_event_takes_the_first_calendar_and_an_hour() {
  let (stand, service) = stand().await;
  let arguments =
    json!({ "realm": "mine", "title": "Dentist", "start": "2026-03-04T15:00:00", "alarm": "60" });
  let answer = answer(&handed("calendar_add", arguments), &service).await;
  assert!(!answer.is_error, "{}", answer.text());
  assert!(
    answer
      .text()
      .starts_with("Added.\n2026-03-04T15:00:00 to 2026-03-04T16:00:00 · Dentist")
  );
  let asked = stand.asked.lock().unwrap().clone();
  assert_eq!((asked[0].0.as_str(), asked[0].1.as_str()), ("GET", "/mine/calendars"));
  assert_eq!((asked[1].0.as_str(), asked[1].1.as_str()), ("POST", "/mine/events"));
  assert_eq!(
    asked[1].3,
    json!({ "calendarId": "first", "title": "Dentist", "start": "2026-03-04T15:00:00", "end": "2026-03-04T16:00:00", "alarm": "60" })
  );
  assert_eq!(default_end("2026-03-04T15:00:00", true).as_deref(), Some("2026-03-05T00:00:00"));
}

#[tokio::test]
async fn the_next_events_are_read_from_now_and_cut_to_n() {
  let (stand, service) = stand().await;
  let answer =
    answer(&handed("calendar_events", json!({ "realm": "organization", "n": 2 })), &service).await;
  assert_eq!(answer.text().lines().count(), 2);
  assert_eq!(answer.structured.as_ref().unwrap()["more"], true);
  let asked = stand.asked.lock().unwrap().clone();
  let query = query_of(&asked[0].2);
  assert!(query.contains_key("start") && query.contains_key("end"));

  let answer = calendar_tool::answer(
    &handed("calendar_events", json!({ "realm": "mine", "start": "2026-03-01T00:00:00" })),
    &service,
  )
  .await;
  assert!(answer.is_error, "a span names both ends");
}

#[tokio::test]
async fn a_change_and_a_cancellation_name_the_occurrence() {
  let (stand, service) = stand().await;
  let change = json!({ "realm": "mine", "id": "a", "occurrence": "2026-03-01T09:00:00", "title": "Moved", "end": null });
  let changed = answer(&handed("calendar_change", change), &service).await;
  assert!(changed.text().starts_with("Changed.\n"), "{}", changed.text());
  let cancelled = answer(
    &handed(
      "calendar_cancel",
      json!({ "realm": "mine", "id": "a", "occurrence": "2026-03-01T09:00:00" }),
    ),
    &service,
  )
  .await;
  assert_eq!(cancelled.text(), "Cancelled.");

  let asked = stand.asked.lock().unwrap().clone();
  assert_eq!((asked[0].0.as_str(), asked[0].1.as_str()), ("PATCH", "/mine/events/a"));
  assert_eq!(asked[0].3, json!({ "title": "Moved", "occurrence": "2026-03-01T09:00:00" }));
  assert_eq!((asked[1].0.as_str(), asked[1].1.as_str()), ("DELETE", "/mine/events/a"));
  assert_eq!(query_of(&asked[1].2)["occurrence"], "2026-03-01T09:00:00");
}

#[tokio::test]
async fn a_refusal_comes_back_with_its_code_who_may_and_next() {
  let (_, service) = stand().await;
  let mut call = handed("calendar_show", json!({ "realm": "mine", "id": "a" }));
  call.session.holder_name = String::new();
  let refused: Answer = answer(&call, &service).await;
  assert!(refused.is_error);
  assert_eq!(refused.text(), "No account. (no-account)");

  let others = answer(&handed("calendar_cancel_booking", json!({ "bookingId": "others" })), &service).await;
  assert!(others.is_error);
  assert_eq!(
    others.text(),
    "Only its booker changes this booking. Who may: the booking's booker. Next: Ask the booker to change it. (not-a-writer)"
  );

  let wrong = answer(&handed("calendar_show", json!({ "realm": "elsewhere", "id": "a" })), &service).await;
  assert!(wrong.is_error);
}

#[test]
fn the_service_is_found_in_the_data_roots_env_file() {
  let root = std::env::temp_dir().join(format!("calendar-tool-test-{}", std::process::id()));
  std::fs::create_dir_all(root.join("env")).unwrap();
  std::fs::write(
    root.join("env/calendar.env"),
    "CALENDAR_ADDRESS=http://[::1]:1/\nCALENDAR_TOKEN=tool-token\n",
  )
  .unwrap();
  let session = Session {
    holder_name: "agent-a".into(),
    variables: [("BMO_DATA_DIR".to_owned(), root.display().to_string())].into(),
  };
  assert_eq!(
    service(&session),
    Ok(Service {
      url: "http://[::1]:1".into(),
      bearer: "tool-token".into(),
      old_token: None,
    })
  );
  std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_record_that_hands_no_data_root_leaves_the_service_unfound_and_names_it() {
  let session = Session {
    holder_name: "agent-a".into(),
    variables: BTreeMap::new(),
  };
  let why = service(&session).unwrap_err();
  assert!(why.contains("no data root") && why.contains("BMO_DATA_DIR"), "{why}");
}

#[test]
fn an_env_file_that_cannot_be_read_is_named_and_one_that_does_not_stand_sets_nothing() {
  let root = std::env::temp_dir().join(format!("calendar-tool-unread-{}", std::process::id()));
  std::fs::create_dir_all(root.join("env/calendar.env")).unwrap();
  let session = Session {
    holder_name: "agent-a".into(),
    variables: [("BMO_DATA_DIR".to_owned(), root.display().to_string())].into(),
  };
  let why = service(&session).unwrap_err();
  assert!(why.contains("calendar.env") && why.contains("cannot be read"), "{why}");
  std::fs::remove_dir_all(root.join("env/calendar.env")).unwrap();
  let why = service(&session).unwrap_err();
  assert!(why.contains("set nowhere"), "{why}");
  std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn an_answer_without_a_field_its_line_needs_is_a_failure_naming_it() {
  let why =
    calendar_tool::event_line(&json!({ "id": "a", "title": "T", "end": "e", "calendarId": "mine" }))
      .unwrap_err();
  assert!(why.contains("an event") && why.contains("`start`"), "{why}");
  let why =
    calendar_tool::resource_line(&json!({ "id": "r", "name": "Room", "kind": "room", "place": "" }))
      .unwrap_err();
  assert!(why.contains("`seats`"), "{why}");
}

#[tokio::test]
async fn a_refusal_that_is_not_the_calendars_shape_is_a_failure_and_not_an_invented_code() {
  let router = Router::new().fallback(|| async { (StatusCode::BAD_GATEWAY, "<html>bad gateway</html>") });
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let url = format!("http://{}", listener.local_addr().unwrap());
  tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
  let service = Service {
    url,
    bearer: "tool-token".into(),
    old_token: None,
  };
  let answered = answer(&handed("calendar_list", json!({ "realm": "mine" })), &service).await;
  assert!(answered.is_error);
  assert!(
    answered.text().contains("502") && answered.text().contains("not JSON"),
    "{}",
    answered.text()
  );
}

#[tokio::test]
async fn a_free_room_is_found_and_booked_for_the_holder() {
  let (stand, service) = stand().await;
  let free = answer(
    &handed("calendar_free_resources", json!({ "start": "2026-03-04T10:00:00", "seats": 8 })),
    &service,
  )
  .await;
  assert!(!free.is_error, "{}", free.text());
  assert_eq!(
    free.text(),
    "Room A · meeting room · 8 seats · id room-a · at Floor 2 · a booking waits for a keeper's approval"
  );
  let booked = answer(
    &handed(
      "calendar_book",
      json!({ "resourceId": "room-a", "title": "Planning", "start": "2026-03-04T10:00:00" }),
    ),
    &service,
  )
  .await;
  assert!(
    booked.text().starts_with("Requested: it waits for a keeper's approval"),
    "{}",
    booked.text()
  );
  let cancelled = answer(
    &handed(
      "calendar_cancel_booking",
      json!({ "bookingId": "booked", "occurrence": "2026-03-11T10:00:00" }),
    ),
    &service,
  )
  .await;
  assert_eq!(cancelled.text(), "Cancelled.");

  let asked = stand.asked.lock().unwrap().clone();
  assert_eq!((asked[0].0.as_str(), asked[0].1.as_str()), ("GET", "/organization/resources/free"));
  let query = query_of(&asked[0].2);
  assert_eq!(query["end"], "2026-03-04T11:00:00", "an hour where no end is given");
  assert_eq!((query["seats"].as_str(), query["holderName"].as_str()), ("8", "agent-a"));
  assert_eq!((asked[1].0.as_str(), asked[1].1.as_str()), ("POST", "/organization/bookings"));
  assert_eq!(
    asked[1].3,
    json!({ "resourceId": "room-a", "title": "Planning", "start": "2026-03-04T10:00:00", "end": "2026-03-04T11:00:00" })
  );
  assert_eq!(query_of(&asked[1].2)["holderName"], "agent-a");
  assert_eq!((asked[2].0.as_str(), asked[2].1.as_str()), ("DELETE", "/organization/bookings/booked"));
  assert_eq!(query_of(&asked[2].2)["occurrence"], "2026-03-11T10:00:00");
}

#[tokio::test]
async fn an_outlook_day_is_read_for_the_holder_one_line_an_event() {
  let (stand, service) = stand().await;
  let day = answer(&handed("calendar_outlook_day", json!({ "date": "2026-03-04" })), &service).await;
  assert!(!day.is_error, "{}", day.text());
  assert_eq!(
    day.text(),
    "2026-03-04 on u9 (Korea Standard Time), read from Microsoft Graph:\n\
     09:00 to 10:00 · 1010211I_A [Platform] Weekly review · work code levels 1 01 02 11 I A · group Platform · task \
     Weekly review · organized by Kim · 3 attendees · at Room 7\n\
     all day · Holiday · 0 attendees"
  );
  let asked = stand.asked.lock().unwrap().clone();
  assert_eq!((asked[0].0.as_str(), asked[0].1.as_str()), ("GET", "/outlook/day"));
  let query = query_of(&asked[0].2);
  assert_eq!((query["date"].as_str(), query["holderName"].as_str()), ("2026-03-04", "agent-a"));
}

/// A data root holding the env file naming the calendar service's address (and its token where one is given), and the
/// agency key where one is given.
fn root_with(name: &str, url: &str, token: Option<&str>, key: Option<&str>) -> (PathBuf, Session) {
  let root = std::env::temp_dir().join(format!("calendar-tool-{name}-{}", std::process::id()));
  std::fs::create_dir_all(root.join("env/identity")).unwrap();
  let mut env = format!("CALENDAR_ADDRESS={url}/\n");
  if let Some(token) = token {
    env.push_str(&format!("CALENDAR_TOKEN={token}\n"));
  }
  std::fs::write(root.join("env/calendar.env"), env).unwrap();
  if let Some(key) = key {
    std::fs::write(root.join("env/identity/agency.token"), format!("{key}\n")).unwrap();
  }
  let session = Session {
    holder_name: "agent-a".into(),
    variables: [("BMO_DATA_DIR".to_owned(), root.display().to_string())].into(),
  };
  (root, session)
}

#[tokio::test]
async fn a_call_presents_the_agency_key_where_it_stands_and_names_the_holder() {
  let (stand, found) = stand().await;
  let (root, session) = root_with("keyed", &found.url, Some("old-token"), Some("agency-key"));
  let service = service(&session).unwrap();
  assert_eq!(service.bearer, "agency-key");
  let answered = answer(&handed("calendar_list", json!({ "realm": "mine" })), &service).await;
  assert!(!answered.is_error, "{}", answered.text());
  assert_eq!(stand.bearers.lock().unwrap().as_slice(), ["agency-key"]);
  let last = stand.asked.lock().unwrap().last().cloned().unwrap();
  assert!(last.2.contains("holderName=agent-a"), "{}", last.2);
  std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn a_call_presents_the_service_token_where_no_key_stands() {
  let (stand, found) = stand().await;
  let (root, session) = root_with("token", &found.url, Some("old-token"), None);
  let service = service(&session).unwrap();
  assert_eq!(service.bearer, "old-token");
  let answered = answer(&handed("calendar_list", json!({ "realm": "mine" })), &service).await;
  assert!(!answered.is_error, "{}", answered.text());
  assert_eq!(stand.bearers.lock().unwrap().as_slice(), ["old-token"]);
  std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_key_needs_no_token_and_neither_is_a_failure_naming_where_they_were_looked_for() {
  let (root, session) = root_with("keyonly", "http://[::1]:1", None, Some("agency-key"));
  assert_eq!(service(&session).unwrap().bearer, "agency-key");
  std::fs::remove_dir_all(&root).unwrap();
  let (root, session) = root_with("neither", "http://[::1]:1", None, None);
  let why = service(&session).unwrap_err();
  assert!(
    why.contains("set nowhere") && why.contains("agency.token") && why.contains("CALENDAR_TOKEN"),
    "{why}"
  );
  std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_key_that_is_empty_or_cannot_be_read_is_a_failure_and_the_token_does_not_take_its_place() {
  let (root, session) = root_with("empty", "http://[::1]:1", Some("old-token"), Some("  "));
  let why = service(&session).unwrap_err();
  assert!(why.contains("agency.token") && why.contains("empty"), "{why}");
  std::fs::remove_file(root.join("env/identity/agency.token")).unwrap();
  std::fs::create_dir(root.join("env/identity/agency.token")).unwrap();
  let why = service(&session).unwrap_err();
  assert!(why.contains("agency.token") && why.contains("cannot be read"), "{why}");
  std::fs::remove_dir_all(root).unwrap();
}

/// A stand-in calendar that takes only the bearers it is given, answers every other with `refusal`, and records
/// every bearer it saw.
async fn picky(takes: &'static [&'static str], refusal: StatusCode) -> (String, Arc<Mutex<Vec<String>>>) {
  let seen = Arc::new(Mutex::new(Vec::<String>::new()));
  let router = Router::new()
    .route(
      "/{*rest}",
      get(move |State(seen): State<Arc<Mutex<Vec<String>>>>, headers: HeaderMap| async move {
        let bearer = headers
          .get("authorization")
          .and_then(|value| value.to_str().ok())
          .and_then(|value| value.strip_prefix("Bearer "))
          .unwrap_or_default()
          .to_owned();
        let taken = takes.contains(&bearer.as_str());
        seen.lock().unwrap().push(bearer);
        if taken {
          (StatusCode::OK, Json(json!({ "items": [] }))).into_response()
        } else {
          (refusal, Json(json!({ "code": "unauthorized", "error": "Refused." }))).into_response()
        }
      }),
    )
    .with_state(Arc::clone(&seen));
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let url = format!("http://{}", listener.local_addr().unwrap());
  tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
  (url, seen)
}

fn keyed(url: &str, old: Option<&str>) -> Service {
  Service {
    url: url.to_owned(),
    bearer: "agency-key".into(),
    old_token: old.map(str::to_owned),
  }
}

#[tokio::test]
async fn a_service_that_refuses_the_key_is_asked_once_more_under_the_old_token() {
  for refusal in [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN] {
    let (url, seen) = picky(&["old-token"], refusal).await;
    let answered =
      answer(&handed("calendar_list", json!({ "realm": "mine" })), &keyed(&url, Some("old-token"))).await;
    assert!(!answered.is_error, "{}", answered.text());
    assert_eq!(seen.lock().unwrap().as_slice(), ["agency-key", "old-token"]);
  }
}

#[tokio::test]
async fn a_service_that_takes_the_key_is_asked_once_and_never_under_the_old_token() {
  let (url, seen) = picky(&["agency-key"], StatusCode::FORBIDDEN).await;
  let answered =
    answer(&handed("calendar_list", json!({ "realm": "mine" })), &keyed(&url, Some("old-token"))).await;
  assert!(!answered.is_error, "{}", answered.text());
  assert_eq!(seen.lock().unwrap().as_slice(), ["agency-key"]);
}

#[tokio::test]
async fn a_service_that_refuses_both_is_asked_twice_and_its_refusal_stands_and_with_no_old_token_once() {
  let (url, seen) = picky(&[], StatusCode::FORBIDDEN).await;
  let answered =
    answer(&handed("calendar_list", json!({ "realm": "mine" })), &keyed(&url, Some("old-token"))).await;
  assert!(answered.is_error);
  assert!(answered.text().contains("unauthorized"), "{}", answered.text());
  assert_eq!(seen.lock().unwrap().as_slice(), ["agency-key", "old-token"]);
  for credential in ["agency-key", "old-token"] {
    assert!(!answered.text().contains(credential), "{}", answered.text());
  }

  let (url, seen) = picky(&[], StatusCode::UNAUTHORIZED).await;
  let answered = answer(&handed("calendar_list", json!({ "realm": "mine" })), &keyed(&url, None)).await;
  assert!(answered.is_error);
  assert_eq!(seen.lock().unwrap().as_slice(), ["agency-key"]);
}

#[test]
fn the_old_token_is_kept_beside_the_key_only_where_both_stand_and_differ() {
  let (root, session) = root_with("both", "http://[::1]:1", Some("old-token"), Some("agency-key"));
  assert_eq!(service(&session).unwrap().old_token.as_deref(), Some("old-token"));
  std::fs::remove_dir_all(&root).unwrap();
  let (root, session) = root_with("same", "http://[::1]:1", Some("agency-key"), Some("agency-key"));
  assert_eq!(service(&session).unwrap().old_token, None);
  std::fs::remove_dir_all(&root).unwrap();
  let (root, session) = root_with("tokenonly", "http://[::1]:1", Some("old-token"), None);
  assert_eq!(service(&session).unwrap().old_token, None);
  std::fs::remove_dir_all(root).unwrap();
}
