//! Companies: each company's organization realm reached as the account service's relations grant, the
//! platform's own written by nobody, a caller in no company reading nothing, the companies a caller reads, the account a tool session's holder acts
//! for, and the one move of the organization's calendars and events into their companies.

use bmo_calendar::store::Store;
use reqwest::Method;
use serde_json::{Value, json};

use crate::support::{
  MEMBER_SUPERVISOR, NO_ACCOUNT_SUPERVISOR, OWNER_SUPERVISOR, Service, UNIT_SUPERVISOR, labels, local_in,
  scratch, stand,
};

const SPAN: &str = "start=2026-03-01T00:00:00&end=2026-03-31T00:00:00";

fn event(title: &str) -> Value {
  json!({ "calendarId": "organization", "title": title, "start": "2026-03-03T09:00:00", "end": "2026-03-03T10:00:00" })
}

#[tokio::test]
async fn another_company_reads_no_organization_calendar_or_event_of_the_first() {
  let service = Service::fresh().await;
  service.console(Method::GET, "/organization/calendars", "2", "member", None).await;
  let (status, made) = service
    .console(Method::POST, "/organization/events", "2", "member", Some(event("Ours")))
    .await;
  assert_eq!(status, 201, "{made}");
  assert_eq!(made["company"], "10");
  let path = format!("/organization/events/{}", made["id"].as_str().unwrap());

  let (_, calendars) = service.console(Method::GET, "/organization/calendars", "4", "member", None).await;
  assert_eq!(calendars["items"].as_array().unwrap().len(), 1, "its own company's calendar alone");
  assert_eq!(calendars["items"][0]["company"], "20");
  let (_, events) = service
    .console(Method::GET, &format!("/organization/events?{SPAN}"), "4", "member", None)
    .await;
  assert!(events["items"].as_array().unwrap().is_empty(), "{events}");
  assert_eq!(service.console(Method::GET, &path, "4", "member", None).await.0, 404);
  let named = format!("{path}?company=10");
  assert_eq!(
    service.console(Method::GET, &named, "4", "member", None).await.0,
    404,
    "naming it reads nothing"
  );
  let (status, _) = service
    .console(Method::PATCH, &named, "4", "member", Some(json!({ "title": "Theirs" })))
    .await;
  assert_eq!(status, 404);

  let (_, same) = service
    .console(Method::GET, &format!("/organization/events?{SPAN}"), "3", "member", None)
    .await;
  assert_eq!(same["items"].as_array().unwrap().len(), 1, "a unit under the company reads it");
  let (status, read) = service.console(Method::GET, &named, "1", "member", None).await;
  assert_eq!(
    (status, read["title"].as_str()),
    (200, Some("Ours")),
    "a platform administrator holds admin on every company"
  );

  let stream = |key: &'static str| {
    let service = &service;
    async move {
      let headers = [("Owner-Key", key), ("Owner-Role", "member"), ("accept", "application/json")];
      let (_, page) = service
        .ask(
          Method::GET,
          "/events?kinds=event.changed",
          Some(crate::support::CONSOLE),
          &headers,
          None,
        )
        .await;
      page["items"].as_array().unwrap().len()
    }
  };
  assert_eq!(stream("2").await, 1);
  assert_eq!(stream("4").await, 0, "another company is given none of its events");
}

#[tokio::test]
async fn another_companys_realm_is_reached_as_the_relations_grant_and_the_platforms_by_none() {
  let service = Service::fresh().await;
  service.console(Method::GET, "/organization/calendars", "4", "member", None).await;
  let (_, theirs) = service
    .console(Method::POST, "/organization/events", "4", "member", Some(event("Theirs")))
    .await;
  let path = format!("/organization/events/{}?company=20", theirs["id"].as_str().unwrap());

  // A viewer relation on company 20 lets member 3 read it and write nothing in it.
  service.stand.peers.lock().unwrap().relations.insert((
    "user:3".to_owned(),
    "viewer".to_owned(),
    "calendar/company:20".to_owned(),
  ));
  let (status, read) = service.console(Method::GET, &path, "3", "member", None).await;
  assert_eq!((status, read["title"].as_str()), (200, Some("Theirs")));
  let calendar = json!({ "name": "Board", "color": "error" });
  let room = json!({ "name": "Room Z", "kind": "meeting room", "seats": 4 });
  let booking = json!({ "resourceId": "room-z", "title": "Ours", "start": "2026-03-04T10:00:00",
    "end": "2026-03-04T11:00:00" });
  let writes = [
    (Method::PATCH, path.clone(), Some(json!({ "title": "Ours" }))),
    (Method::DELETE, path.clone(), None),
    (Method::POST, "/organization/events?company=20".to_owned(), Some(event("Ours"))),
    (Method::POST, "/organization/calendars?company=20".to_owned(), Some(calendar.clone())),
    (
      Method::PATCH,
      "/organization/calendars/organization?company=20".to_owned(),
      Some(json!({ "hidden": true })),
    ),
    (Method::POST, "/organization/resources?company=20".to_owned(), Some(room)),
    (Method::POST, "/organization/bookings?company=20".to_owned(), Some(booking)),
  ];
  for (method, path, body) in writes {
    let (status, refusal) = service.console(method.clone(), &path, "3", "member", body).await;
    assert_eq!((status, refusal["code"].as_str()), (403, Some("forbidden")), "{method} {path}");
  }
  let key = format!("event:{}", theirs["id"].as_str().unwrap());
  assert_eq!(service.stand.lineage(&key).len(), 1, "the event stands as it was written");

  // The platform's administrators hold admin on every company, as the account service answers it.
  let (status, changed) = service
    .console(Method::PATCH, &path, "1", "member", Some(json!({ "title": "Settled" })))
    .await;
  assert_eq!((status, changed["title"].as_str()), (200, Some("Settled")), "{changed}");

  // The platform's own realm has no owner, so nobody writes in it.
  let (status, refusal) = service
    .console(Method::POST, "/organization/calendars?company=platform", "1", "member", Some(calendar))
    .await;
  assert_eq!((status, refusal["code"].as_str()), (403, Some("forbidden")), "{refusal}");
}

#[tokio::test]
async fn a_caller_in_no_company_reads_nothing_and_writes_nothing() {
  let service = Service::fresh().await;
  let (status, calendars) =
    service.console(Method::GET, "/organization/calendars", "5", "member", None).await;
  assert_eq!((status, calendars["items"].as_array().unwrap().len()), (200, 0));
  let (status, refusal) = service
    .console(Method::POST, "/organization/events", "5", "member", Some(event("None")))
    .await;
  assert_eq!((status, refusal["code"].as_str()), (422, Some("no-company")));
  let (status, _) = service.console(Method::GET, "/mine/calendars", "5", "member", None).await;
  assert_eq!(status, 200, "its own realm stands as it did");
}

#[tokio::test]
async fn the_companies_a_caller_reads() {
  let service = Service::fresh().await;
  let read = async |key: &str, role: &str| {
    let (status, page) = service.console(Method::GET, "/organization/companies", key, role, None).await;
    assert_eq!(status, 200, "{page}");
    page["items"]
      .as_array()
      .unwrap()
      .iter()
      .map(|one| {
        let id = one["id"].as_str().unwrap();
        format!("{id} own:{} writes:{} manages:{}", one["own"], one["writes"], one["manages"])
      })
      .collect::<Vec<_>>()
  };
  assert_eq!(
    read("2", "member").await,
    ["10 own:true writes:true manages:true"],
    "a head of the company manages it"
  );
  assert_eq!(read("3", "member").await, ["10 own:true writes:true manages:false"]);
  assert_eq!(read("5", "member").await, Vec::<String>::new());
  service.console(Method::GET, "/organization/calendars", "4", "member", None).await;
  assert_eq!(
    read("1", "member").await,
    [
      "10 own:true writes:true manages:true",
      "20 own:false writes:true manages:true",
      "platform own:false writes:false manages:false"
    ],
    "the platform's administrators govern every company as the relations grant; the platform's realm is no one's"
  );
  let (status, page) = service.get("/organization/companies").await;
  assert_eq!(status, 200, "{page}");
  assert!(
    page["items"].as_array().unwrap().is_empty(),
    "the service token naming no account reads none: {page}"
  );
  let (status, _) = service.console(Method::GET, "/mine/companies", "2", "member", None).await;
  assert_eq!(status, 404, "the companies stand in the organization realm");
}

/// One read of a company's picture through the console, as its bytes and type came.
async fn picture_of(
  service: &Service,
  unit: &str,
  key: &str,
  role: &str,
) -> (u16, Vec<u8>, Option<String>) {
  let response = reqwest::Client::new()
    .get(format!("{}/units/{}/picture?v=12345", service.address, unit))
    .bearer_auth(crate::support::CONSOLE)
    .header("Owner-Key", key)
    .header("Owner-Role", role)
    .send()
    .await
    .unwrap();
  let status = response.status().as_u16();
  let kind = response
    .headers()
    .get("content-type")
    .and_then(|value| value.to_str().ok())
    .map(str::to_owned);
  let bytes = response.bytes().await.unwrap().to_vec();
  (status, bytes, kind)
}

#[tokio::test]
async fn a_company_carries_its_pictures_address_and_its_bytes_are_served_to_its_readers() {
  let service = Service::fresh().await;

  // A member's one company carries the picture's address the account service named it by.
  let (_, page) = service.console(Method::GET, "/organization/companies", "2", "member", None).await;
  assert_eq!(page["items"][0]["picture"].as_str(), Some("/units/10/picture?v=12345"), "{page}");

  // A platform administrator reads every company that keeps a realm: its own with its address, the
  // picture-less one and the platform's own with none.
  service.console(Method::GET, "/organization/calendars", "4", "member", None).await;
  let (_, page) = service.console(Method::GET, "/organization/companies", "1", "member", None).await;
  let items = page["items"].as_array().unwrap();
  assert_eq!(items[0]["picture"].as_str(), Some("/units/10/picture?v=12345"), "{page}");
  assert!(items[1].get("picture").is_none(), "Company B keeps none: {page}");
  assert!(items[2].get("picture").is_none(), "the platform's own keeps none: {page}");

  // The bytes of a company the reader reads, under the moment the address names.
  let (status, bytes, kind) = picture_of(&service, "10", "2", "member").await;
  assert_eq!((status, kind.as_deref()), (200, Some("image/png")));
  assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']), "the bytes as they came");

  // A unit under the company reads its company's picture; the unit itself keeps none.
  assert_eq!(picture_of(&service, "10", "3", "member").await.0, 200);
  assert_eq!(picture_of(&service, "11", "3", "member").await.0, 404);

  // Another company's picture is answered as if nothing stood there, and so is a picture-less company's.
  assert_eq!(picture_of(&service, "10", "4", "member").await.0, 404);
  assert_eq!(picture_of(&service, "20", "4", "member").await.0, 404);

  // A platform administrator reads every company's; the service token naming no account reads none.
  assert_eq!(picture_of(&service, "10", "1", "member").await.0, 200);
  let response = reqwest::Client::new()
    .get(format!("{}/units/10/picture", service.address))
    .bearer_auth(crate::support::TOKEN)
    .send()
    .await
    .unwrap();
  assert_eq!(response.status().as_u16(), 404, "a call with no account reads no company");

  // A unit that does not stand is answered as nothing standing.
  assert_eq!(picture_of(&service, "99", "1", "member").await.0, 404);
}

#[tokio::test]
async fn a_tool_sessions_holder_acts_for_its_own_account_alone() {
  let service = Service::fresh().await;
  let key_of = async |holder: &str| {
    let (status, page) = service.get(&format!("/mine/calendars?holderName={holder}")).await;
    assert_eq!(status, 200, "{page}");
    let brains = service.stand.peers.lock().unwrap().brains.clone();
    brains.last().unwrap()["accountKey"].as_str().unwrap().to_owned()
  };
  assert_eq!(key_of(MEMBER_SUPERVISOR).await, "account:2", "the supervisor's own account");
  assert_eq!(key_of(OWNER_SUPERVISOR).await, "account:1", "the owner's supervisor acts as the owner");

  let opened = || -> Vec<String> {
    service
      .stand
      .peers
      .lock()
      .unwrap()
      .brains
      .iter()
      .map(|brain| brain["accountKey"].as_str().unwrap_or_default().to_owned())
      .collect()
  };
  let realms = opened();
  for holder in [NO_ACCOUNT_SUPERVISOR, UNIT_SUPERVISOR, "role-agent", "someone-of-the-owner"] {
    let (status, page) = service.get(&format!("/mine/calendars?holderName={holder}")).await;
    assert_eq!(
      (status, page["code"].as_str()),
      (422, Some("no-account")),
      "{holder} has no account of its own"
    );
  }
  assert_eq!(opened(), realms, "a refused holder opens no realm of another's");

  service.get(&format!("/organization/calendars?holderName={MEMBER_SUPERVISOR}")).await;
  let (status, made) = service
    .post(&format!("/organization/events?holderName={MEMBER_SUPERVISOR}"), event("Asked"))
    .await;
  assert_eq!(
    (status, made["creator"].as_str(), made["company"].as_str()),
    (201, Some("2"), Some("10"))
  );
}

/// A memory written straight into the platform's brain, as the organization's realm held it before companies.
fn seed(stand: &crate::support::Stand, brain: i64, kind: &str, id: &str, text: &str, labels: Value) {
  stand.write(
    brain,
    json!({ "key": format!("{kind}:{id}"), "type": kind, "text": text, "actorName": "calendar", "labels": labels }),
  );
}

fn calendar_labels(creator: &str) -> Value {
  json!({ "color": "info", "realm": "organization", "writers": "creator", "tell": "creator", "hidden": "",
    "creator": creator, "createdAt": "1" })
}

fn event_labels(calendar: &str, creator: &str, start: &str, end: &str) -> Value {
  json!({ "calendar": calendar, "start": start, "end": end, "allDay": "false", "alarm": "5", "repeat": "none",
    "creator": creator, "realm": "organization", "createdAt": "1", "skip": "" })
}

#[tokio::test]
async fn the_organizations_calendars_and_events_move_once_into_their_creators_companies() {
  let stand = stand().await;
  let folder = scratch();
  let platform = stand.brain("organization");
  seed(
    &stand,
    platform,
    "calendar",
    "organization",
    "Organization calendar",
    calendar_labels("1"),
  );
  seed(&stand, platform, "calendar", "shared", "Shared", calendar_labels("1"));
  // Each event's alarm came due two minutes ago: a moved event written after its moment is told unless it was.
  let (start, end) = (local_in(3), local_in(30));
  seed(
    &stand,
    platform,
    "event",
    "ours",
    "Ours",
    event_labels("organization", "2", &start, &end),
  );
  seed(
    &stand,
    platform,
    "event",
    "theirs",
    "Theirs",
    event_labels("organization", "4", &start, &end),
  );
  seed(&stand, platform, "event", "loose", "Loose", event_labels("shared", "5", &start, &end));
  let store_path = folder.join("data/calendar/calendar.db");
  Store::open(&store_path).unwrap().mark_told(platform, "ours", &start, 1, 1).unwrap();
  {
    // The creator of "Theirs" keeps a private room of their own, where its alarm is told.
    let mut peers = stand.peers.lock().unwrap();
    peers.account_rooms.insert("4".to_owned(), vec![400]);
    peers.private_rooms.insert(400, 4);
  }

  let service = Service::start(&stand, folder.clone()).await;
  let brain_of = |key: &str| {
    stand
      .peers
      .lock()
      .unwrap()
      .brains
      .iter()
      .find(|brain| brain["accountKey"] == key)
      .unwrap()["id"]
      .clone()
  };
  let (first, second) = (brain_of("company:10"), brain_of("company:20"));
  let live_in =
    |key: &str| stand.live(key).iter().map(|memory| memory["brainId"].clone()).collect::<Vec<_>>();
  assert_eq!(live_in("event:ours"), std::slice::from_ref(&first));
  assert_eq!(live_in("event:theirs"), std::slice::from_ref(&second));
  assert_eq!(
    live_in("event:loose"),
    [json!(platform)],
    "a creator in no company leaves it with the platform"
  );
  let mut calendars = live_in("calendar:organization");
  calendars.sort_by_key(Value::to_string);
  assert_eq!(
    calendars,
    [first.clone(), second.clone()],
    "the calendar stands under each of its events"
  );
  let mut shared = live_in("calendar:shared");
  shared.sort_by_key(Value::to_string);
  assert_eq!(
    shared,
    [json!(platform), first.clone()],
    "a calendar goes to its creator's company, and stays while one of its events stays"
  );
  assert_eq!(labels(&stand.live("event:ours")[0])["creator"], "2", "every label goes with it");

  let store = Store::open(&store_path).unwrap();
  assert!(
    store.is_told(first.as_i64().unwrap(), "ours", &start).unwrap(),
    "its told marks go with it"
  );

  let record = stand.live("migration:company-realms");
  assert_eq!(record.len(), 1);
  let kept = labels(&record[0]);
  assert_eq!((kept["movedEvents"].as_str(), kept["stayedEvents"].as_str()), ("2", "1"));
  assert_eq!((kept["movedCalendars"].as_str(), kept["stayedCalendars"].as_str()), ("1", "1"));

  service.post("/beats", json!({})).await;
  let kinds: Vec<String> = stand
    .instructions()
    .iter()
    .map(|one| one["kind"].as_str().unwrap_or("").to_owned())
    .collect();
  assert!(kinds.iter().any(|kind| kind.starts_with("calendar:theirs:")), "{kinds:?}");
  assert!(
    !kinds.iter().any(|kind| kind.starts_with("calendar:ours:")),
    "nothing is told twice: {kinds:?}"
  );

  let (stand, folder) = service.stop().await;
  let written = stand.peers.lock().unwrap().memories.len();
  let again = Service::start(&stand, folder).await;
  assert_eq!(stand.peers.lock().unwrap().memories.len(), written, "the move runs once");
  again.stop().await;
}

#[tokio::test]
async fn what_the_calendar_held_has_its_relations_written_once_at_start() {
  let stand = stand().await;
  let folder = scratch();
  let company = stand.brain("company:10");
  stand.brain("account:2");
  let mut team = calendar_labels("2");
  team["writers"] = json!("everyone");
  seed(&stand, company, "calendar", "team", "Team", team);
  let mut board = calendar_labels("2");
  board["writers"] = json!("administrator");
  seed(&stand, company, "calendar", "board", "Board", board);
  let (start, end) = (local_in(600), local_in(660));
  seed(&stand, company, "event", "plan", "Plan", event_labels("team", "3", &start, &end));
  seed(&stand, company, "event", "orphan", "Orphan", event_labels("team", "", &start, &end));
  seed(&stand, company, "event", "gone", "Gone", event_labels("team", "9", &start, &end));
  seed(
    &stand,
    company,
    "resource",
    "room",
    "Room",
    json!({ "kind": "meeting room", "place": "", "seats": "6", "approval": "true", "keepers": "3", "creator": "2",
      "createdAt": "1" }),
  );
  seed(
    &stand,
    company,
    "booking",
    "standup",
    "Stand-up",
    json!({ "resource": "room", "start": start, "end": end, "allDay": "false", "repeat": "none", "skip": "",
      "booker": "2", "state": "booked", "realm": "organization", "createdAt": "1" }),
  );

  let service = Service::start(&stand, folder).await;
  for (subject, relation, object) in [
    ("user:2", "owner", "calendar/account:2"),
    ("unit:10", "owner", "calendar/company:10"),
    ("user:2", "owner", "calendar/calendar:10/team"),
    ("unit:10", "editor", "calendar/calendar:10/team"),
    ("user:2", "owner", "calendar/calendar:10/board"),
    ("user:3", "owner", "calendar/event:10/plan"),
    ("user:3", "editor", "calendar/resource:10/room"),
    ("user:2", "owner", "calendar/booking:10/standup"),
  ] {
    assert!(stand.related(subject, relation, object), "{subject} {relation} {object}");
  }
  let record = stand.live("migration:relations");
  assert_eq!(record.len(), 1);
  let kept = labels(&record[0]);
  assert_eq!(
    (kept["written"].as_str(), kept["subjectsGone"].as_str(), kept["ownerless"].as_str()),
    ("8", "1", "1"),
    "an event with no creator stands ownerless, one whose creator no longer stands is written for nobody"
  );

  for relation in ["editor", "member"] {
    assert!(
      !stand.related("unit:10", relation, "calendar/calendar:10/board"),
      "{relation} on the board"
    );
  }
  let (_, calendars) = service
    .console(Method::GET, "/organization/calendars?company=10", "2", "member", None)
    .await;
  let board = calendars["items"]
    .as_array()
    .unwrap()
    .iter()
    .find(|calendar| calendar["id"] == "board")
    .cloned();
  assert_eq!(
    board.map(|calendar| calendar["writers"].clone()),
    Some(json!("owner")),
    "a calendar kept with the old word is written by its owner alone: {calendars}"
  );

  let (stand, folder) = service.stop().await;
  let again = Service::start(&stand, folder).await;
  assert_eq!(stand.live("migration:relations").len(), 1, "the relations are written once");
  again.stop().await;
}
