//! A person's Outlook day (`docs/api.md`, 「A person's Outlook day」): read on the holder's own node, from the
//! running Outlook or else from Graph with a lent page token; refused for a node not the account's own; and a
//! title read as the work-code form.

use bmo_calendar::title::parts;
use bmo_calendar::wire::TitleParts;
use serde_json::{Value, json};

use crate::support::{
  CONSOLE, NO_ACCOUNT_SUPERVISOR, OWN_KEY, OWNER_ACCOUNT, OWNER_SUPERVISOR, PAGE_TOKEN, Service,
  keep_own_key, stand,
};

const DAY: &str = "/outlook/day?holderName=supervisor-b&date=2026-03-04";

/// The day as the command on the node answers it, Outlook running with the events given or not running.
fn node_day(events: Option<Value>) -> Value {
  json!({
    "date": "2026-03-04", "zone": "Korea Standard Time",
    "startUtc": "2026-03-03T15:00:00Z", "endUtc": "2026-03-04T15:00:00Z",
    "outlook": if events.is_some() { "running" } else { "not-running" },
    "why": "", "events": events.unwrap_or_else(|| json!([])),
  })
}

/// The node the deployment's own account chose, one member 2 co-owns with it.
const OWNER_NODE: &str = "owner-pc";

/// A record of agency's of `account` on `node`, with its marks.
fn record(account: &str, node: &str, own: bool, default: bool) -> Value {
  json!({ "ownerAccount": account, "node": node, "coOwned": !own, "own": own, "default": default, "setAt": 1 })
}

/// A service whose stand-in agency names member 2's own machine, `member-pc`, the command answering `day`.
async fn service_for_member(day: Value) -> Service {
  let stand = stand().await;
  {
    let mut peers = stand.peers.lock().unwrap();
    peers.person_nodes = vec![record("2", "member-pc", true, false)];
    peers.node_day = Some(day);
  }
  let folder = crate::support::scratch();
  keep_own_key(&folder);
  Service::start(&stand, folder).await
}

#[tokio::test]
async fn the_running_outlook_is_read_on_the_holders_own_node() {
  let events = json!([{ "title": "1010211I [Platform] Weekly review", "start": "2026-03-04T09:00:00",
    "end": "2026-03-04T10:00:00", "allDay": false, "organizer": "Kim", "attendees": 3, "room": "Room 7" }]);
  let service = service_for_member(node_day(Some(events))).await;
  let (status, day) = service.get(DAY).await;
  assert_eq!(status, 200, "{day}");
  assert_eq!((day["road"].as_str(), day["node"].as_str()), (Some("outlook"), Some("member-pc")));
  assert_eq!(day["zone"], "Korea Standard Time");
  assert_eq!(
    day["items"],
    json!([{ "title": "1010211I [Platform] Weekly review", "start": "2026-03-04T09:00:00",
      "end": "2026-03-04T10:00:00", "allDay": false, "organizer": "Kim", "attendees": 3, "room": "Room 7",
      "titleParts": { "levels": ["1", "01", "02", "11", "I"], "group": "Platform", "task": "Weekly review" } }])
  );

  let peers = service.stand.peers.lock().unwrap();
  let (node, body, bearer) = &peers.runs[0];
  assert_eq!((node.as_str(), bearer.as_str()), ("member-pc", OWN_KEY));
  assert_eq!((body["account"].as_str(), body["shell"].as_str()), (Some("2"), Some("powershell")));
  assert_eq!(body["env"], json!({ "BMO_CALENDAR_DAY": "2026-03-04" }));
  assert!(peers.page_token_asks.is_empty(), "no token is asked where Outlook was read");
}

#[tokio::test]
async fn a_graph_event_without_a_field_the_day_needs_fails_the_read_naming_it() {
  let service = service_for_member(node_day(None)).await;
  {
    let mut peers = service.stand.peers.lock().unwrap();
    peers.page_token = true;
    peers.graph_events = vec![json!({ "isAllDay": false, "isCancelled": false,
      "start": { "dateTime": "2026-03-04T13:00:00.0000000" }, "end": { "dateTime": "2026-03-04T14:00:00.0000000" },
      "organizer": { "emailAddress": { "name": "Kim", "address": "kim-address" } },
      "location": { "displayName": "" }, "attendees": [] })];
  }
  let (status, refusal) = service.get(DAY).await;
  assert_eq!((status, refusal["code"].as_str()), (502, Some("upstream-failed")), "{refusal}");
  assert!(refusal["error"].as_str().unwrap().contains("subject"), "{refusal}");
}

#[tokio::test]
async fn graph_reads_the_day_where_outlook_is_not_running() {
  let service = service_for_member(node_day(None)).await;
  {
    let mut peers = service.stand.peers.lock().unwrap();
    peers.page_token = true;
    let organizer = json!({ "emailAddress": { "name": "Kim", "address": "kim-address" } });
    peers.graph_events = vec![
      json!({ "subject": "Plan", "isAllDay": false, "isCancelled": false, "organizer": organizer,
        "start": { "dateTime": "2026-03-04T09:00:00.0000000" }, "end": { "dateTime": "2026-03-04T09:30:00.0000000" },
        "location": { "displayName": "Room 7" },
        "attendees": [
          { "type": "required", "emailAddress": { "address": "KIM-ADDRESS" } },
          { "type": "required", "emailAddress": { "address": "lee-address" } },
          { "type": "optional", "emailAddress": { "address": "park-address" } },
          { "type": "resource", "emailAddress": { "address": "room7-address" } },
        ] }),
      json!({ "subject": "Dropped", "isCancelled": true, "start": { "dateTime": "2026-03-04T11:00:00" },
        "end": { "dateTime": "2026-03-04T12:00:00" } }),
      json!({ "subject": "Focus", "isAllDay": false, "isCancelled": false, "organizer": organizer,
        "start": { "dateTime": "2026-03-04T13:00:00.0000000" }, "end": { "dateTime": "2026-03-04T14:00:00.0000000" },
        "location": { "displayName": "" }, "attendees": [] }),
    ];
  }
  let (status, day) = service.get(DAY).await;
  assert_eq!(status, 200, "{day}");
  assert_eq!(day["road"], "graph");
  let items = day["items"].as_array().unwrap();
  let seen: Vec<(&str, &str, u64, &str, &str)> = items
    .iter()
    .map(|item| {
      (
        item["title"].as_str().unwrap(),
        item["start"].as_str().unwrap(),
        item["attendees"].as_u64().unwrap(),
        item["organizer"].as_str().unwrap(),
        item["room"].as_str().unwrap(),
      )
    })
    .collect();
  assert_eq!(
    seen,
    vec![
      ("Plan", "2026-03-04T09:00:00", 2, "Kim", "Room 7"),
      ("Focus", "2026-03-04T13:00:00", 0, "Kim", "")
    ],
    "the cancelled meeting dropped, the organizer and the room not counted, both pages read"
  );

  let peers = service.stand.peers.lock().unwrap();
  let (asked, bearer) = &peers.page_token_asks[0];
  assert_eq!((asked["account"].as_u64(), bearer.as_str()), (Some(2), OWN_KEY));
  assert!(asked["scopes"].as_array().unwrap().contains(&json!("Calendars.Read")));
  let (query, prefer, bearer) = &peers.graph_asks[0];
  assert_eq!(
    (query["startDateTime"].as_str(), query["endDateTime"].as_str()),
    ("2026-03-03T15:00:00Z", "2026-03-04T15:00:00Z")
  );
  assert!(!query["$select"].contains("body"), "no body is read");
  assert_eq!(
    (prefer.as_str(), bearer.as_str()),
    ("outlook.timezone=\"Korea Standard Time\"", PAGE_TOKEN)
  );
  assert_eq!(peers.graph_asks.len(), 2);
}

#[tokio::test]
async fn a_day_with_no_road_or_no_node_of_its_own_is_refused() {
  let service = service_for_member(node_day(None)).await;
  let (status, refused) = service.get(DAY).await;
  assert_eq!((status, refused["code"].as_str()), (422, Some("no-road")), "{refused}");
  assert!(refused["error"].as_str().unwrap().contains("Outlook is not running"), "{refused}");

  service.stand.peers.lock().unwrap().person_nodes = vec![record("2", "office", false, false)];
  let (status, refused) = service.get(DAY).await;
  assert_eq!((status, refused["code"].as_str()), (422, Some("no-node")), "{refused}");
  let (status, refused) = service.get(&format!("/outlook/day?holderName={OWNER_SUPERVISOR}")).await;
  assert_eq!((status, refused["code"].as_str()), (422, Some("no-node")), "{refused}");
  assert_eq!(service.stand.peers.lock().unwrap().runs.len(), 1, "no other node is tried");
  let (status, refused) = service.get(&format!("/outlook/day?holderName={NO_ACCOUNT_SUPERVISOR}")).await;
  assert_eq!((status, refused["code"].as_str()), (422, Some("no-account")), "{refused}");
  assert_eq!(
    service.stand.peers.lock().unwrap().runs.len(),
    1,
    "a holder of no account reaches no node"
  );

  let (status, refused) = service.get("/outlook/day").await;
  assert_eq!((status, refused["code"].as_str()), (422, Some("no-account")));
  let (status, _) = service.get("/outlook/day?holderName=supervisor-b&date=2026-3-4").await;
  assert_eq!(status, 400);
  let (status, _) =
    service.ask(reqwest::Method::GET, DAY, Some(CONSOLE), &[("Owner-Key", "2")], None).await;
  assert_eq!(status, 403, "the console reads no one's Outlook day");
}

#[tokio::test]
async fn an_empty_slot_takes_only_its_own_road_and_calls_nothing() {
  let service = service_for_member(node_day(None)).await;
  service.stand.peers.lock().unwrap().fills = vec!["agency/machines"];
  let (status, refused) = service.get(DAY).await;
  assert_eq!((status, refused["code"].as_str()), (422, Some("no-road")), "{refused}");
  assert!(service.stand.peers.lock().unwrap().page_token_asks.is_empty());

  let stand = stand().await;
  stand.peers.lock().unwrap().fills = vec!["common/person-tokens"];
  let folder = crate::support::scratch();
  keep_own_key(&folder);
  let service = Service::start(&stand, folder).await;
  let (status, refused) = service.get(DAY).await;
  assert_eq!((status, refused["code"].as_str()), (422, Some("no-road")), "{refused}");
  let peers = service.stand.peers.lock().unwrap();
  assert!(peers.runs.is_empty() && peers.chosen_asks.is_empty() && peers.page_token_asks.is_empty());
}

#[tokio::test]
async fn the_owners_day_is_read_on_the_node_he_chose_for_outlook_not_his_run_default() {
  let service = service_for_member(node_day(None)).await;
  {
    let mut peers = service.stand.peers.lock().unwrap();
    peers.person_nodes = vec![
      record(OWNER_ACCOUNT, "host", true, false),
      record(OWNER_ACCOUNT, "runner", false, true),
      record("2", OWNER_NODE, false, false),
    ];
    peers.outlook_nodes.insert(OWNER_ACCOUNT.to_owned(), OWNER_NODE.to_owned());
    peers.page_token = true;
  }
  let (status, day) = service.get(&format!("/outlook/day?holderName={OWNER_SUPERVISOR}")).await;
  assert_eq!(status, 200, "{day}");
  assert_eq!((day["node"].as_str(), day["road"].as_str()), (Some(OWNER_NODE), Some("graph")));
  {
    let peers = service.stand.peers.lock().unwrap();
    assert_eq!(peers.chosen_asks, [(OWNER_ACCOUNT.to_owned(), "outlook".to_owned())]);
    assert_eq!(peers.runs[0].0, OWNER_NODE, "the node he chose for Outlook, not his run default");
    assert_eq!(peers.runs[0].1["account"], OWNER_ACCOUNT, "his own account");
    assert_eq!(peers.page_token_asks[0].0["account"].to_string(), OWNER_ACCOUNT, "a number");
    assert!(peers.runs[0].1.get("env").is_none(), "no day named is the PC's today");
  }

  let (status, refused) = service.get(DAY).await;
  assert_eq!(
    (status, refused["code"].as_str()),
    (422, Some("no-node")),
    "another account co-owning the node he chose, which it did not choose"
  );
  assert_eq!(service.stand.peers.lock().unwrap().runs.len(), 1);
}

#[tokio::test]
async fn with_no_outlook_choice_the_day_is_read_on_the_persons_own_node_not_the_run_default() {
  let service = service_for_member(node_day(None)).await;
  {
    let mut peers = service.stand.peers.lock().unwrap();
    peers.person_nodes = vec![record("2", "runner", false, true), record("2", "member-pc", true, false)];
    peers.page_token = true;
  }
  let (status, day) = service.get(DAY).await;
  assert_eq!(status, 200, "{day}");
  assert_eq!(day["node"], "member-pc");
  assert_eq!(service.stand.peers.lock().unwrap().runs[0].0, "member-pc");
}

#[tokio::test]
async fn outlook_is_declared_to_the_account_service_as_a_service_read_on_a_node() {
  let service = service_for_member(node_day(None)).await;
  let mut declared = Vec::new();
  for _ in 0..500 {
    declared = service.stand.peers.lock().unwrap().node_services.clone();
    if !declared.is_empty() {
      break;
    }
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
  }
  let (key, body, bearer) = declared.first().expect("Outlook is declared as the service starts");
  assert_eq!((key.as_str(), bearer.as_str()), ("outlook", crate::support::PEER_TOKEN));
  assert_eq!((&body["key"], &body["label"]), (&json!("outlook"), &json!("Outlook")));
  assert!(
    body["nodeProbe"]["powershell"]
      .as_str()
      .is_some_and(|probe| probe.contains("Outlook.Application"))
      && body["nodeProbe"]["missing"] == "classic Outlook",
    "{body}"
  );
}

#[test]
fn a_title_is_read_as_the_work_code_form() {
  let read = |levels: &[&str], group: Option<&str>, task: &str| TitleParts {
    levels: levels.iter().map(|level| (*level).to_owned()).collect(),
    group: group.map(str::to_owned),
    task: task.to_owned(),
  };
  assert_eq!(parts("6010000N Leave"), read(&["6", "01", "00", "00", "N"], None, "Leave"));
  assert_eq!(
    parts("1010211I_A_B [Robots] Field test"),
    read(&["1", "01", "02", "11", "I", "A", "B"], Some("Robots"), "Field test")
  );
  assert_eq!(parts("101021I Short code"), read(&[], None, "101021I Short code"));
  assert_eq!(parts("Lunch"), read(&[], None, "Lunch"));
}
