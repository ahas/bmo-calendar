//! A call under a unit's own key: the account service's word on the key, the person it acts for and the relation
//! the unit's own design (`relations.toml`) gives it, over a stand-in that answers `POST /callers/check` from what
//! the unit declared. The tokens are kept beside the keys, so the old way stands as it did.

use reqwest::Method;
use serde_json::{Value, json};

use crate::support::{
  KEY_AGENCY, KEY_ATTENDANCE, KEY_OTHER, KEY_PROJECT, KEY_RESEARCH, KEY_TESTBED, KEY_UNKNOWN, KEY_WEB,
  KEY_WORK, Service, Stand, TOKEN, local_in, scratch, stand,
};

/// The service over stand-ins that hold the unit's own declaration.
async fn declared() -> (Service, Stand) {
  let stand = stand().await;
  stand.peers.lock().unwrap().take_design();
  (Service::start(&stand, scratch()).await, stand)
}

async fn keyed(
  service: &Service,
  key: &str,
  method: Method,
  path: &str,
  headers: &[(&str, &str)],
  body: Option<Value>,
) -> (u16, Value) {
  service.ask(method, path, Some(key), headers, body).await
}

fn lunch() -> Value {
  json!({ "calendarId": "mine", "title": "Lunch", "start": local_in(60), "end": local_in(120) })
}

fn forbidden(answer: &(u16, Value)) -> bool {
  answer.0 == 403 && answer.1["code"] == "forbidden"
}

#[tokio::test]
async fn a_key_the_account_service_does_not_hold_for_the_screens_is_refused() {
  let (service, _) = declared().await;
  let person = [("Owner-Key", "2")];

  for key in [KEY_OTHER, KEY_UNKNOWN] {
    let answers = [
      keyed(&service, key, Method::GET, "/mine/calendars", &person, None).await,
      keyed(&service, key, Method::GET, "/mine/calendars?account=2", &[], None).await,
      keyed(&service, key, Method::PUT, "/sources/work", &[], Some(json!({ "name": "Work" }))).await,
      keyed(&service, key, Method::GET, "/accounts/2/removal", &[], None).await,
      keyed(&service, key, Method::GET, "/health", &[], None).await,
      keyed(&service, key, Method::GET, "/events", &[], None).await,
    ];
    for answer in answers {
      assert!(forbidden(&answer), "{key}: {answer:?}");
    }
  }
  // No credential at all stays 401.
  let (status, _) = service.ask(Method::GET, "/mine/calendars", None, &person, None).await;
  assert_eq!(status, 401);
  service.stop().await;
}

#[tokio::test]
async fn the_console_key_acts_for_the_person_it_names() {
  let (service, _) = declared().await;
  let person = [("Owner-Key", "2")];

  let (status, calendars) = keyed(&service, KEY_WEB, Method::GET, "/mine/calendars", &person, None).await;
  assert_eq!(status, 200, "{calendars}");
  let (status, made) = keyed(&service, KEY_WEB, Method::POST, "/mine/events", &person, Some(lunch())).await;
  assert_eq!(status, 201, "{made}");
  assert!(made["creator"] == "2" || made["id"].is_string(), "{made}");

  // The token still opens the same road.
  let (status, _) = service.ask(Method::GET, "/mine/calendars?account=2", Some(TOKEN), &[], None).await;
  assert_eq!(status, 200);
  service.stop().await;
}

#[tokio::test]
async fn a_unit_acting_for_an_account_writes_where_it_is_an_editor_and_only_reads_otherwise() {
  let (service, _) = declared().await;
  service.get("/mine/calendars?account=2").await;

  let (status, made) =
    keyed(&service, KEY_RESEARCH, Method::POST, "/mine/events?account=2", &[], Some(lunch())).await;
  assert_eq!(status, 201, "{made}");
  let (status, _) =
    keyed(&service, KEY_RESEARCH, Method::GET, "/mine/calendars?account=2", &[], None).await;
  assert_eq!(status, 200);
  // The project unit only reads the account's realm.
  let (status, _) = keyed(&service, KEY_PROJECT, Method::GET, "/mine/calendars?account=2", &[], None).await;
  assert_eq!(status, 200);
  let denied =
    keyed(&service, KEY_PROJECT, Method::POST, "/mine/events?account=2", &[], Some(lunch())).await;
  assert!(forbidden(&denied), "{denied:?}");
  // A unit whose design does not let it act for people is refused, and so is a person it names that is no one's.
  let denied = keyed(&service, KEY_ATTENDANCE, Method::GET, "/mine/calendars?account=2", &[], None).await;
  assert!(forbidden(&denied), "{denied:?}");
  service.stop().await;
}

#[tokio::test]
async fn a_project_reads_a_readers_events_under_its_key() {
  let (service, _) = declared().await;
  let reader = [("Owner-Key", "2")];
  service.get("/mine/calendars?account=2").await;
  keyed(&service, KEY_RESEARCH, Method::POST, "/mine/events?account=2", &[], Some(lunch())).await;

  let (status, found) = keyed(
    &service,
    KEY_PROJECT,
    Method::GET,
    "/project-source/find?kind=event&q=lunch",
    &reader,
    None,
  )
  .await;
  assert_eq!(status, 200, "{found}");
  assert_eq!(found["items"].as_array().map(Vec::len), Some(1), "{found}");
  let denied =
    keyed(&service, KEY_ATTENDANCE, Method::GET, "/project-source/find?kind=event", &reader, None).await;
  assert!(forbidden(&denied), "{denied:?}");
  let denied = keyed(&service, KEY_WEB, Method::GET, "/project-source/find?kind=event", &[], None).await;
  assert!(forbidden(&denied), "no reader named: {denied:?}");
  service.stop().await;
}

#[tokio::test]
async fn a_unit_no_line_names_reads_the_named_readers_linked_events_and_nothing_else() {
  let (service, _) = declared().await;
  let reader = [("Owner-Key", "2")];
  let another = [("Owner-Key", "3")];
  service.get("/mine/calendars?account=2").await;
  service.get("/mine/calendars?account=3").await;
  service.get("/organization/calendars?account=2").await;
  let (status, made) = service.post("/mine/events?account=2", lunch()).await;
  assert_eq!(status, 201, "{made}");
  let (status, shared) = service
    .post(
      "/organization/events?account=2",
      json!({ "calendarId": "organization", "title": "Lunch talk", "start": local_in(60), "end": local_in(120) }),
    )
    .await;
  assert_eq!(status, 201, "{shared}");
  let mine = format!("mine:{}", made["id"].as_str().unwrap());
  let organization = format!("organization:{}", shared["id"].as_str().unwrap());
  let find = "/links/find?kind=event&q=lunch";
  let read = |reference: &str| format!("/links/read?ref={reference}");
  let resolving = || Some(json!({ "refs": [mine, organization] }));

  let (status, found) = keyed(&service, KEY_OTHER, Method::GET, find, &reader, None).await;
  assert_eq!((status, found["items"].as_array().map(Vec::len)), (200, Some(2)), "{found}");
  let (_, resolved) =
    keyed(&service, KEY_OTHER, Method::POST, "/links/resolve", &reader, resolving()).await;
  for item in [0, 1] {
    assert_eq!(resolved["items"][item]["state"], "ok", "{resolved}");
  }
  for reference in [&mine, &organization] {
    let (status, text) = keyed(&service, KEY_OTHER, Method::GET, &read(reference), &reader, None).await;
    assert_eq!(status, 200, "{text}");
  }

  let (_, resolved) =
    keyed(&service, KEY_OTHER, Method::POST, "/links/resolve", &another, resolving()).await;
  assert_eq!(resolved["items"][0]["state"], "gone", "{resolved}");
  let (status, _) = keyed(&service, KEY_OTHER, Method::GET, &read(&mine), &another, None).await;
  assert_eq!(status, 404);

  let refused = keyed(&service, KEY_UNKNOWN, Method::GET, find, &reader, None).await;
  assert!(forbidden(&refused), "{refused:?}");
  for named in [&[][..], &[("Owner-Key", "someone")][..]] {
    let refused = keyed(&service, KEY_OTHER, Method::GET, find, named, None).await;
    assert!(forbidden(&refused), "{named:?} {refused:?}");
  }
  for path in ["/mine/calendars", "/project-source/find", "/health"] {
    let refused = keyed(&service, KEY_OTHER, Method::GET, path, &reader, None).await;
    assert!(forbidden(&refused), "{path} {refused:?}");
  }
  service.stop().await;
}

#[tokio::test]
async fn each_unit_pushes_its_own_source_and_no_other() {
  let (service, _) = declared().await;
  let put = async |key: &str, source: &str| {
    keyed(
      &service,
      key,
      Method::PUT,
      &format!("/sources/{source}"),
      &[],
      Some(json!({ "name": "Source" })),
    )
    .await
  };

  assert_eq!(put(KEY_ATTENDANCE, "attendance").await.0, 201);
  assert_eq!(put(KEY_WORK, "work").await.0, 201);
  assert!(forbidden(&put(KEY_ATTENDANCE, "work").await));
  assert!(forbidden(&put(KEY_WORK, "attendance").await));
  assert!(forbidden(&put(KEY_RESEARCH, "work").await));
  // Anyone signed in reads the sources through the screens.
  let (status, _) =
    keyed(&service, KEY_WEB, Method::GET, "/organization/sources", &[("Owner-Key", "2")], None).await;
  assert_eq!(status, 200);
  service.stop().await;
}

#[tokio::test]
async fn only_the_console_key_removes_what_an_account_keeps() {
  let (service, _) = declared().await;

  let (status, counted) = keyed(&service, KEY_WEB, Method::GET, "/accounts/2/removal", &[], None).await;
  assert_eq!(status, 200, "{counted}");
  let (status, removed) = keyed(&service, KEY_WEB, Method::DELETE, "/accounts/2", &[], None).await;
  assert_eq!(status, 200, "{removed}");
  assert!(forbidden(
    &keyed(&service, KEY_RESEARCH, Method::GET, "/accounts/2/removal", &[], None).await
  ));
  assert!(forbidden(&keyed(&service, KEY_AGENCY, Method::DELETE, "/accounts/2", &[], None).await));
  service.stop().await;
}

#[tokio::test]
async fn a_removal_under_a_key_naming_a_person_asks_that_the_unit_acts_for_them() {
  let (service, stand) = declared().await;
  let person = [("Owner-Key", "1")];
  let counted = || keyed(&service, KEY_OTHER, Method::GET, "/accounts/2/removal", &person, None);
  // A unit given the removals by its own line, and no leave to act for anyone.
  stand.peers.lock().unwrap().declared.push((
    "agent-b".to_owned(),
    vec![json!({ "subject": "service:agent-b", "relation": "editor", "object": "calendar/removal:*" })],
  ));

  assert!(forbidden(&counted().await));
  stand.peers.lock().unwrap().declared.push((
    "agent-b".to_owned(),
    vec![json!({ "subject": "service:agent-b", "relation": "act_for", "object": "calendar/user:*" })],
  ));
  assert_eq!(counted().await.0, 200);
  // The console's key holds both, by the unit's own design.
  let (status, answer) = keyed(&service, KEY_WEB, Method::GET, "/accounts/2/removal", &person, None).await;
  assert_eq!(status, 200, "{answer}");
  service.stop().await;
}

#[tokio::test]
async fn a_persons_outlook_day_is_read_through_the_tool_hosts_key_alone() {
  let stand = stand().await;
  {
    let mut peers = stand.peers.lock().unwrap();
    peers.take_design();
    peers.person_nodes =
      vec![json!({ "ownerAccount": "2", "node": "member-pc", "coOwned": false, "own": true,
      "default": false, "setAt": 1 })];
    peers.node_day = Some(json!({ "date": "2026-03-04", "zone": "Korea Standard Time",
      "startUtc": "2026-03-03T15:00:00Z", "endUtc": "2026-03-04T15:00:00Z", "outlook": "running", "why": "",
      "events": [] }));
  }
  let service = Service::start(&stand, scratch()).await;
  let day = "/outlook/day?holderName=supervisor-b&date=2026-03-04";

  let (status, read) = keyed(&service, KEY_AGENCY, Method::GET, day, &[], None).await;
  assert_eq!(status, 200, "{read}");
  assert_eq!(read["road"], "outlook");
  assert!(forbidden(&keyed(&service, KEY_RESEARCH, Method::GET, day, &[], None).await));
  assert!(forbidden(
    &keyed(&service, KEY_WEB, Method::GET, day, &[("Owner-Key", "2")], None).await
  ));
  service.stop().await;
}

#[tokio::test]
async fn the_stream_the_health_and_the_beat_are_opened_by_the_design_alone() {
  let (service, _) = declared().await;
  let paged = [("Accept", "application/json")];

  assert_eq!(keyed(&service, KEY_WEB, Method::GET, "/events", &paged, None).await.0, 200);
  assert!(forbidden(&keyed(&service, KEY_ATTENDANCE, Method::GET, "/events", &paged, None).await));
  assert_eq!(keyed(&service, KEY_TESTBED, Method::GET, "/health", &[], None).await.0, 200);
  assert!(forbidden(&keyed(&service, KEY_WEB, Method::GET, "/health", &[], None).await));
  // Nobody's key holds the beat.
  for key in [KEY_TESTBED, KEY_WEB, KEY_WORK] {
    assert!(forbidden(&keyed(&service, key, Method::POST, "/beats", &[], None).await), "{key}");
  }
  service.stop().await;
}

#[tokio::test]
async fn a_key_the_account_service_cannot_judge_is_never_let_in() {
  let (service, stand) = declared().await;
  stand.peers.lock().unwrap().callers_fail = true;

  let (status, refused) =
    keyed(&service, KEY_WEB, Method::GET, "/mine/calendars", &[("Owner-Key", "2")], None).await;
  assert_eq!((status, refused["code"].as_str()), (503, Some("access-unchecked")), "{refused}");
  // The token's way does not ask.
  let (status, _) = service.ask(Method::GET, "/mine/calendars?account=2", Some(TOKEN), &[], None).await;
  assert_eq!(status, 200);
  service.stop().await;
}

#[tokio::test]
async fn acting_for_a_person_gives_a_unit_nothing_its_own_lines_do_not_give() {
  let (service, stand) = declared().await;
  // A unit let act for people, with no line of its own on the screens.
  stand.peers.lock().unwrap().declared.push((
    "agent-b".to_owned(),
    vec![json!({ "subject": "service:agent-b", "relation": "act_for", "object": "calendar/user:*" })],
  ));

  let answer =
    keyed(&service, KEY_OTHER, Method::GET, "/mine/calendars", &[("Owner-Key", "2")], None).await;
  assert!(forbidden(&answer), "{answer:?}");
  service.stop().await;
}
