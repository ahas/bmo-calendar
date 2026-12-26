//! What the tests share: stand-ins of the brain, the receiver, the account service, agency, the fillers of the slots
//! and Microsoft Graph on one loopback port, the service started over them in this process, and calls of its routes.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event as Sent, KeepAlive, Sse};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use base64::Engine as _;
use bmo_calendar::settings::Settings;
use chrono::{Duration as Span, Local, NaiveDateTime};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use tokio::sync::{broadcast, oneshot};

/// The stand-ins' one token.
pub const PEER_TOKEN: &str = "peer-token";
/// The service token.
pub const TOKEN: &str = "service-token";
/// The console's credential.
pub const CONSOLE: &str = "console-token";

/// A platform administrator, as the relation store answers `admin` on the platform's root, standing in
/// company 10; the private room the receiver keeps for them.
pub const OWNER_ACCOUNT: &str = "1";
pub const OWNER_ROOM: i64 = 500;
/// A member of company 10 who heads it, with a private room of their own.
pub const MEMBER_WITH_ROOM: &str = "2";
pub const MEMBER_ROOM: i64 = 200;
/// A member of company 10, in its unit 11, with no room the receiver holds.
pub const MEMBER_WITHOUT_ROOM: &str = "3";
/// A member of another company.
pub const OTHER_MEMBER: &str = "4";
/// An account standing in no company.
pub const NO_COMPANY: &str = "5";
/// The company of the owner and the first members.
pub const COMPANY: &str = "10";
/// The supervisor of member 2's account, the owner's own supervisor, one filed under a unit and no account, and
/// one registered with neither.
pub const MEMBER_SUPERVISOR: &str = "supervisor-b";
pub const OWNER_SUPERVISOR: &str = "supervisor-owner";
pub const UNIT_SUPERVISOR: &str = "supervisor-unit";
pub const NO_ACCOUNT_SUPERVISOR: &str = "supervisor-none";
/// The unit's own key, under which the fillers of the slots are called.
pub const OWN_KEY: &str = "key-calendar";
/// The page token the stand-in hands out.
pub const PAGE_TOKEN: &str = "page-token";

/// The keys of the units calling the service under a key of their own, each the namespace the account service
/// answers it belongs to; `KEY_OTHER` belongs to a unit whose design names it in no line.
pub const KEY_WEB: &str = "key-web";
pub const KEY_AGENCY: &str = "key-agency";
pub const KEY_WRITER: &str = "key-writer";
pub const KEY_PUSHER: &str = "key-pusher";
pub const KEY_FEEDER: &str = "key-feeder";
pub const KEY_TESTBED: &str = "key-testbed";
pub const KEY_OTHER: &str = "key-other";
/// A key the account service does not know.
pub const KEY_UNKNOWN: &str = "key-unknown";

/// What the stand-ins hold and were asked.
#[derive(Default)]
pub struct Peers {
  pub brains: Vec<Value>,
  pub memories: Vec<Value>,
  pub events: Vec<Value>,
  pub instructions: Vec<Value>,
  /// The rooms the receiver lists for an account, and the account each private room among them is kept for.
  pub account_rooms: BTreeMap<String, Vec<i64>>,
  pub private_rooms: BTreeMap<i64, i64>,
  pub next: i64,
  /// The anchors kept, by key.
  pub anchors: BTreeMap<String, Value>,
  /// Whether the anchor routes fail.
  pub anchors_down: bool,
  /// The status a write of a memory with a schedule is answered with, in place of being taken.
  pub refuses_schedules: Option<u16>,
  /// A `createdAt` the next memory written takes in place of now.
  pub written_at: Option<i64>,
  /// Agency's records of people's nodes.
  pub person_nodes: Vec<Value>,
  /// What the command a run carries answers, before its base64; the stdout of a run as it stands where none.
  pub node_day: Option<Value>,
  /// The runs asked: the node, the body and the bearer.
  pub runs: Vec<(String, Value, String)>,
  /// The slots filled, each by a service of the stand-ins.
  pub fills: Vec<&'static str>,
  /// Whether a token of a person's account is lent.
  pub page_token: bool,
  /// The page tokens asked: the body and the bearer.
  pub page_token_asks: Vec<(Value, String)>,
  /// The events Graph holds for the day, its first one on a page of its own.
  pub graph_events: Vec<Value>,
  /// Graph's pages asked: the query, the `Prefer` header and the bearer.
  pub graph_asks: Vec<(BTreeMap<String, String>, String, String)>,
  /// The relation store's tuples: subject, relation and object.
  pub relations: BTreeSet<(String, String, String)>,
  /// Whether the relation store answers no check.
  pub relations_down: bool,
  /// Whether the account service answers no unit.
  pub units_down: bool,
  /// The node each account chose for Outlook in its settings, as the receiver's chat account route answers it.
  pub outlook_nodes: BTreeMap<String, String>,
  /// The chat accounts the receiver was asked: the account and the service.
  pub chosen_asks: Vec<(String, String)>,
  /// The node services declared to the account service: the key, the body and the bearer.
  pub node_services: Vec<(String, Value, String)>,
  /// The keys the account service knows, each the namespace of the unit it belongs to.
  pub keys: BTreeMap<String, String>,
  /// What units declared (`PUT /relations/designed`): each the namespace of the key it was made under, and its lines.
  pub declared: Vec<(String, Vec<Value>)>,
  /// The statuses the next declarations are answered with, in order, before one is taken.
  pub declare_answers: VecDeque<u16>,
  /// How many declarations came, taken or not.
  pub declare_calls: usize,
  /// Whether the caller check fails.
  pub callers_fail: bool,
  /// The `Caller-Key` each call to the account service carried.
  pub caller_keys_seen: Vec<String>,
}

/// Whether a declared relation given hands on `asked`: the same one, or one that implies it.
fn implies(given: &str, asked: &str) -> bool {
  let rank = |relation: &str| match relation {
    "owner" | "admin" => Some(3),
    "editor" => Some(2),
    "viewer" => Some(1),
    _ => None,
  };
  given == asked || matches!((rank(given), rank(asked)), (Some(given), Some(asked)) if given >= asked)
}

impl Peers {
  /// Whether the declared lines give `subject` the relation on the object, or on every object of its kind.
  fn declared_gives(&self, subject: &str, relation: &str, object: &str) -> bool {
    if self.opened_gives(subject, relation, object) {
      return true;
    }
    let kind = object.rsplit_once(':').map(|(kind, _)| format!("{kind}:*"));
    let every = (subject.starts_with("service:") && relation != "act_for").then_some("service:*");
    self.declared.iter().flat_map(|(_, lines)| lines).any(|line| {
      (line["subject"] == subject || every.is_some_and(|every| line["subject"] == every))
        && implies(line["relation"].as_str().unwrap_or_default(), relation)
        && (line["object"] == object
          || Some(line["object"].as_str().unwrap_or_default().to_owned()) == kind)
    })
  }

  /// Whether a slot's facet a unit asks for is opened by a declared line that gives the relation on the object, a
  /// `?` ending the object taking the asking unit's name.
  fn opened_gives(&self, subject: &str, relation: &str, object: &str) -> bool {
    let Some(unit) = subject.strip_prefix("service:") else {
      return false;
    };
    let lines: Vec<&Value> = self.declared.iter().flat_map(|(_, lines)| lines).collect();
    lines.iter().filter(|ask| ask["subject"] == subject).any(|ask| {
      lines.iter().any(|open| {
        let opened = open["object"].as_str().unwrap_or_default().replace('?', unit);
        let every = opened.strip_suffix('*').is_some_and(|kind| object.starts_with(kind));
        open["subject"] == ask["object"]
          && open["relation"] == ask["relation"]
          && implies(ask["relation"].as_str().unwrap_or_default(), relation)
          && (opened == object || every)
      })
    })
  }

  /// What `POST /callers/check` answers: the namespace of the key and whether it holds the relation, for the person
  /// where one is named also whether it acts for them and they hold it.
  fn caller_holds(
    &self,
    key: &str,
    relation: &str,
    object: &str,
    person: Option<&str>,
  ) -> (Option<String>, bool) {
    let Some(namespace) = self.keys.get(key) else {
      return (None, false);
    };
    let service = format!("service:{namespace}");
    let holds = match person {
      None => self.declared_gives(&service, relation, object),
      Some(_) => {
        let own = object.split_once('/').map_or("", |(own, _)| own);
        self.declared_gives(&service, "act_for", &format!("{own}/user:*"))
          && self.declared_gives("user:*", relation, object)
      }
    };
    (Some(namespace.clone()), holds)
  }

  /// Lays the unit's own declaration down as the account service holds it, as a start would have declared it.
  pub fn take_design(&mut self) {
    let lines = bmo_calendar::declared::lines().unwrap();
    let lines = lines
      .into_iter()
      .map(|line| {
        json!({ "subject": line.subject, "relation": line.relation, "object": line.object, "why": line.why })
      })
      .collect();
    self.declared.push(("calendar".to_owned(), lines));
    let asks = |unit: &str, facets: &[(&str, &str)]| {
      let lines = facets
        .iter()
        .map(|(relation, facet)| {
          json!({ "subject": format!("service:{unit}"), "relation": relation, "object": format!("common/agenda:{facet}") })
        })
        .collect();
      (unit.to_owned(), lines)
    };
    self.declared.push(asks("writer", &[("act_for", "person"), ("editor", "screen")]));
    for pusher in ["pusher", "feeder"] {
      self.declared.push(asks(pusher, &[("editor", "source")]));
    }
  }
}

/// The stand-ins and the address they answer at.
#[derive(Clone)]
pub struct Stand {
  pub peers: Arc<Mutex<Peers>>,
  pub live: broadcast::Sender<Value>,
  pub address: String,
}

fn now() -> i64 {
  bmo_calendar::model::now_ms()
}

fn page(items: Vec<Value>) -> Json<Value> {
  Json(json!({ "items": items, "more": false }))
}

fn refused(status: StatusCode, code: &str) -> Response {
  (status, Json(json!({ "code": code, "error": code }))).into_response()
}

impl Stand {
  fn publish(&self, peers: &mut Peers, kind: &str, brain: i64, data: Value) {
    peers.next += 1;
    let event = json!({ "id": peers.next, "kind": kind, "at": now(), "data": data, "scope": format!("brain:{brain}") });
    peers.events.push(event.clone());
    let _ = self.live.send(event);
  }

  /// A memory written straight into a brain, as another writer would.
  pub fn write(&self, brain: i64, mut body: Value) -> Value {
    let mut peers = self.peers.lock().unwrap();
    peers.next += 1;
    let id = peers.next;
    let created_at = peers.written_at.take().unwrap_or_else(now);
    let memory = json!({
      "id": id,
      "brainId": brain,
      "key": body["key"].take(),
      "type": body["type"].take(),
      "text": body["text"].take(),
      "status": "active",
      "lineageId": id,
      "validFrom": body["validFrom"].as_i64().unwrap_or(created_at),
      "labels": body["labels"].take(),
      "schedule": body["schedule"].take(),
      "actorName": body["actorName"].take(),
      "createdAt": created_at,
    });
    peers.memories.push(memory.clone());
    self.publish(&mut peers, "memory.written", brain, memory.clone());
    memory
  }

  /// The brain kept under an account key, made where none stands.
  pub fn brain(&self, account_key: &str) -> i64 {
    let mut peers = self.peers.lock().unwrap();
    if let Some(brain) = peers.brains.iter().find(|brain| brain["accountKey"] == account_key) {
      return brain["id"].as_i64().unwrap();
    }
    peers.next += 1;
    let id = peers.next;
    peers
      .brains
      .push(json!({ "id": id, "accountKey": account_key, "agentKey": "calendar", "name": "calendar" }));
    id
  }

  /// The brain of an agent, made where none stands.
  pub fn agent_brain(&self, agent: &str) -> i64 {
    let id = self.brain(&format!("account:of-{agent}"));
    let mut peers = self.peers.lock().unwrap();
    let brain = peers.brains.iter_mut().find(|brain| brain["id"] == id).unwrap();
    brain["agentKey"] = json!(agent);
    id
  }

  /// Every memory of a brain, of every status.
  pub fn of_brain(&self, brain: i64) -> Vec<Value> {
    let peers = self.peers.lock().unwrap();
    peers.memories.iter().filter(|memory| memory["brainId"] == brain).cloned().collect()
  }

  /// The anchor under a key.
  pub fn anchor(&self, key: &str) -> Option<Value> {
    self.peers.lock().unwrap().anchors.get(key).cloned()
  }

  /// The live memories of a brain whose key is this.
  pub fn live(&self, key: &str) -> Vec<Value> {
    let peers = self.peers.lock().unwrap();
    peers
      .memories
      .iter()
      .filter(|memory| memory["key"] == key && memory["status"] == "active")
      .cloned()
      .collect()
  }

  /// Every memory, of every status, whose key is this.
  pub fn lineage(&self, key: &str) -> Vec<Value> {
    let peers = self.peers.lock().unwrap();
    peers.memories.iter().filter(|memory| memory["key"] == key).cloned().collect()
  }

  pub fn instructions(&self) -> Vec<Value> {
    self.peers.lock().unwrap().instructions.clone()
  }
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct BrainsQuery {
  account_key: Option<String>,
  agent_key: Option<String>,
}

async fn list_brains(State(stand): State<Stand>, Query(query): Query<BrainsQuery>) -> Json<Value> {
  let peers = stand.peers.lock().unwrap();
  page(
    peers
      .brains
      .iter()
      .filter(|brain| query.account_key.as_ref().is_none_or(|key| brain["accountKey"] == key.as_str()))
      .filter(|brain| query.agent_key.as_ref().is_none_or(|key| brain["agentKey"] == key.as_str()))
      .cloned()
      .collect(),
  )
}

async fn make_brain(State(stand): State<Stand>, Json(body): Json<Value>) -> Response {
  let key = body["accountKey"].as_str().unwrap_or_default().to_owned();
  if stand.peers.lock().unwrap().brains.iter().any(|brain| brain["accountKey"] == key) {
    return refused(StatusCode::CONFLICT, "conflict");
  }
  let id = stand.brain(&key);
  let brain = stand
    .peers
    .lock()
    .unwrap()
    .brains
    .iter()
    .find(|brain| brain["id"] == id)
    .cloned()
    .unwrap();
  (StatusCode::CREATED, Json(brain)).into_response()
}

// A brain let go of whole, with every memory it held.
async fn let_go_brain(State(stand): State<Stand>, Path(brain): Path<i64>) -> Response {
  let mut peers = stand.peers.lock().unwrap();
  let Some(at) = peers.brains.iter().position(|one| one["id"] == brain) else {
    return refused(StatusCode::NOT_FOUND, "not-found");
  };
  let gone = peers.brains.remove(at);
  peers.memories.retain(|memory| memory["brainId"] != brain);
  (StatusCode::OK, Json(gone)).into_response()
}

#[derive(serde::Deserialize, Default)]
struct MemoriesQuery {
  #[serde(rename = "type")]
  kind: Option<String>,
  status: Option<String>,
  key: Option<String>,
  label: Option<String>,
}

async fn read_memory(State(stand): State<Stand>, Path((_, id)): Path<(i64, i64)>) -> Response {
  let peers = stand.peers.lock().unwrap();
  match peers.memories.iter().find(|memory| memory["id"] == id) {
    Some(memory) => Json(memory.clone()).into_response(),
    None => refused(StatusCode::NOT_FOUND, "not-found"),
  }
}

async fn put_anchor(
  State(stand): State<Stand>,
  Path((unit, key)): Path<(String, String)>,
  Json(body): Json<Value>,
) -> Response {
  let mut peers = stand.peers.lock().unwrap();
  if peers.anchors_down {
    return refused(StatusCode::INTERNAL_SERVER_ERROR, "failed");
  }
  assert_eq!(unit, "calendar");
  peers.anchors.insert(key, body.clone());
  Json(body).into_response()
}

async fn delete_anchor(State(stand): State<Stand>, Path((_, key)): Path<(String, String)>) -> Response {
  let mut peers = stand.peers.lock().unwrap();
  if peers.anchors_down {
    return refused(StatusCode::INTERNAL_SERVER_ERROR, "failed");
  }
  let removed = peers.anchors.remove(&key).is_some();
  Json(json!({ "removed": removed })).into_response()
}

async fn list_memories(
  State(stand): State<Stand>,
  Path(brain): Path<i64>,
  Query(query): Query<MemoriesQuery>,
) -> Json<Value> {
  let peers = stand.peers.lock().unwrap();
  page(
    peers
      .memories
      .iter()
      .filter(|memory| memory["brainId"] == brain)
      .filter(|memory| query.kind.as_ref().is_none_or(|kind| memory["type"] == kind.as_str()))
      .filter(|memory| {
        let held = memory["status"].as_str().unwrap_or_default();
        query.status.as_ref().is_none_or(|status| status.split(',').any(|one| one == held))
      })
      .filter(|memory| query.key.as_ref().is_none_or(|key| memory["key"] == key.as_str()))
      .filter(|memory| {
        let label = query.label.as_ref().and_then(|label| label.split_once('='));
        label.is_none_or(|(name, value)| memory["labels"][name] == value)
      })
      .cloned()
      .collect(),
  )
}

async fn write_memory(
  State(stand): State<Stand>,
  Path(brain): Path<i64>,
  Json(body): Json<Value>,
) -> Response {
  if let Some(status) = stand.peers.lock().unwrap().refuses_schedules
    && !body["schedule"].is_null()
  {
    return refused(StatusCode::from_u16(status).unwrap(), "refused");
  }
  let key = body["key"].as_str().unwrap_or_default().to_owned();
  let taken = {
    let peers = stand.peers.lock().unwrap();
    peers
      .memories
      .iter()
      .any(|memory| memory["brainId"] == brain && memory["key"] == key && memory["status"] == "active")
  };
  if taken {
    return refused(StatusCode::CONFLICT, "conflict");
  }
  (StatusCode::CREATED, Json(stand.write(brain, body))).into_response()
}

async fn write_version(
  State(stand): State<Stand>,
  Path((brain, id)): Path<(i64, i64)>,
  Json(body): Json<Value>,
) -> Response {
  let mut peers = stand.peers.lock().unwrap();
  if let Some(status) = peers.refuses_schedules
    && !body["schedule"].is_null()
  {
    return refused(StatusCode::from_u16(status).unwrap(), "refused");
  }
  let Some(at) = peers
    .memories
    .iter()
    .position(|memory| memory["id"] == id && memory["status"] == "active")
  else {
    return refused(StatusCode::CONFLICT, "conflict");
  };
  peers.next += 1;
  let new_id = peers.next;
  let mut old = peers.memories[at].clone();
  let mut new = old.clone();
  old["status"] = json!("superseded");
  old["supersededBy"] = json!(new_id);
  peers.memories[at] = old.clone();
  new["id"] = json!(new_id);
  new["createdAt"] = json!(now());
  new["validFrom"] = json!(now());
  for field in ["text", "validFrom", "labels", "schedule", "actorName"] {
    if !body[field].is_null() {
      new[field] = body[field].clone();
    }
  }
  peers.memories.push(new.clone());
  stand.publish(&mut peers, "memory.moved", brain, old);
  stand.publish(&mut peers, "memory.written", brain, new.clone());
  (StatusCode::CREATED, Json(new)).into_response()
}

async fn move_memory(
  State(stand): State<Stand>,
  Path((brain, id)): Path<(i64, i64)>,
  Json(body): Json<Value>,
) -> Response {
  let mut peers = stand.peers.lock().unwrap();
  let Some(at) = peers
    .memories
    .iter()
    .position(|memory| memory["id"] == id && memory["status"] == "active")
  else {
    return refused(StatusCode::CONFLICT, "conflict");
  };
  peers.memories[at]["status"] = body["status"].clone();
  peers.memories[at]["reason"] = body["reason"].clone();
  let moved = peers.memories[at].clone();
  stand.publish(&mut peers, "memory.moved", brain, moved.clone());
  Json(moved).into_response()
}

#[derive(serde::Deserialize, Default)]
struct EventsQuery {
  scope: Option<String>,
  after: Option<i64>,
}

async fn brain_events(State(stand): State<Stand>, Query(query): Query<EventsQuery>) -> Response {
  let live = stand.live.subscribe();
  let scope = query.scope.clone();
  let backlog: Vec<Value> = match query.after {
    Some(after) => stand
      .peers
      .lock()
      .unwrap()
      .events
      .iter()
      .filter(|event| event["id"].as_i64().unwrap_or(0) > after)
      .cloned()
      .collect(),
    None => Vec::new(),
  };
  let live = stream::unfold(live, |mut live| async move {
    loop {
      match live.recv().await {
        Ok(event) => return Some((event, live)),
        Err(broadcast::error::RecvError::Lagged(_)) => continue,
        Err(_) => return None,
      }
    }
  });
  let events = stream::iter(backlog)
    .chain(live)
    .filter(move |event| {
      std::future::ready(scope.as_ref().is_none_or(|scope| event["scope"] == scope.as_str()))
    })
    .map(|event| {
      Ok::<_, Infallible>(
        Sent::default()
          .event(event["kind"].as_str().unwrap_or(""))
          .id(event["id"].to_string())
          .data(event.to_string()),
      )
    });
  Sse::new(events).keep_alive(KeepAlive::default()).into_response()
}

async fn room(State(stand): State<Stand>, Path(room): Path<i64>) -> Json<Value> {
  let private_of = stand.peers.lock().unwrap().private_rooms.get(&room).copied();
  Json(json!({ "id": room, "registered": true, "privateOf": private_of }))
}

async fn account_rooms(State(stand): State<Stand>, Path(account): Path<String>) -> Json<Value> {
  let rooms = stand.peers.lock().unwrap().account_rooms.get(&account).cloned().unwrap_or_default();
  Json(json!({ "rooms": rooms }))
}

async fn instruct(State(stand): State<Stand>, Json(body): Json<Value>) -> Response {
  let mut peers = stand.peers.lock().unwrap();
  peers.instructions.push(body);
  let id = peers.instructions.len();
  (StatusCode::CREATED, Json(json!({ "id": id }))).into_response()
}

async fn user(Path(user): Path<String>) -> Response {
  let name = match user.as_str() {
    OWNER_ACCOUNT => "admin-a",
    MEMBER_WITH_ROOM => "member-a",
    MEMBER_WITHOUT_ROOM => "member-b",
    OTHER_MEMBER => "member-c",
    NO_COMPANY => "member-d",
    _ => return refused(StatusCode::NOT_FOUND, "not-found"),
  };
  Json(json!({ "user": user, "name": name })).into_response()
}

/// The moment Company A's picture was set at, as its address carries it; Company B keeps none.
pub const COMPANY_A_PICTURE: &str = "/units/10/picture?v=12345";

/// The unit and company an account stands in: the owner and the first members in one company, member 4 in
/// another, member 5 in none.
async fn user_unit(Path(user): Path<String>) -> Response {
  let (unit, company) = match user.as_str() {
    OWNER_ACCOUNT | MEMBER_WITH_ROOM => (
      json!({ "id": 10, "name": "Company A" }),
      json!({ "id": 10, "name": "Company A", "picture": COMPANY_A_PICTURE }),
    ),
    MEMBER_WITHOUT_ROOM => (
      json!({ "id": 11, "name": "Team A" }),
      json!({ "id": 10, "name": "Company A", "picture": COMPANY_A_PICTURE }),
    ),
    OTHER_MEMBER => (json!({ "id": 20, "name": "Company B" }), json!({ "id": 20, "name": "Company B" })),
    _ => return refused(StatusCode::NOT_FOUND, "not-found"),
  };
  Json(json!({ "user": user, "unit": unit, "company": company, "path": [company, unit] })).into_response()
}

/// One unit, as the account service answers it: where it stands and the company it stands in.
async fn unit(State(stand): State<Stand>, Path(unit): Path<String>) -> Response {
  if stand.peers.lock().unwrap().units_down {
    return refused(StatusCode::SERVICE_UNAVAILABLE, "unavailable");
  }
  let (name, parent, company) = match unit.as_str() {
    "10" => ("Company A", Value::Null, json!({ "id": 10, "name": "Company A" })),
    "20" => ("Company B", Value::Null, json!({ "id": 20, "name": "Company B" })),
    "11" => ("Team A", json!(10), json!({ "id": 10, "name": "Company A" })),
    _ => return refused(StatusCode::NOT_FOUND, "not-found"),
  };
  let picture = if unit == "10" { json!(COMPANY_A_PICTURE) } else { Value::Null };
  Json(json!({ "id": unit.parse::<i64>().unwrap_or_default(), "name": name, "picture": picture, "parent": parent, "company": company, "children": [], "heads": [], "members": [] }))
    .into_response()
}

/// A grey square PNG, wide enough that the smallest place a picture is drawn in still reads it.
const PICTURE_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAAAAACPAi4CAAAAKUlEQVR42u3MQREAAAwCIKMb3RD77SAA6VEEAoFAIBAIBAKBQCAQfA8G320AeXC6efoAAAAASUVORK5CYII=";

/// A unit's picture: the bytes for the company that keeps one, none for any other, as the account service
/// answers it.
async fn unit_picture(Path(unit): Path<String>) -> Response {
  if unit != "10" {
    return refused(StatusCode::NOT_FOUND, "not-found");
  }
  let mut headers = header::HeaderMap::new();
  headers.insert(header::CONTENT_TYPE, header::HeaderValue::from_static("image/png"));
  headers.insert(
    header::CACHE_CONTROL,
    header::HeaderValue::from_static("private, max-age=604800, immutable"),
  );
  (
    StatusCode::OK,
    headers,
    base64::engine::general_purpose::STANDARD.decode(PICTURE_BASE64).unwrap(),
  )
    .into_response()
}

/// The unit an account stands in, as the relation store places it.
fn unit_of(account: &str) -> Option<&'static str> {
  match account {
    OWNER_ACCOUNT | MEMBER_WITH_ROOM => Some("10"),
    MEMBER_WITHOUT_ROOM => Some("11"),
    OTHER_MEMBER => Some("20"),
    _ => None,
  }
}

/// The units from one up to its company, itself first; empty where the unit does not stand.
fn units_up(unit: &str) -> Vec<&'static str> {
  match unit {
    "10" => vec!["10"],
    "11" => vec!["11", "10"],
    "20" => vec!["20"],
    _ => Vec::new(),
  }
}

/// Who heads which unit: member 2 heads company 10, and so every unit below it.
fn heads(account: &str, unit: &str) -> bool {
  account == MEMBER_WITH_ROOM && units_up(unit).contains(&"10")
}

/// What a subject is checked as, as the account service checks it: a person as themselves and every unit from
/// their own up; a unit as itself and every unit above it. Nobody where the subject does not stand.
fn subject_set(subject: &str) -> Vec<String> {
  if let Some(account) = subject.strip_prefix("user:") {
    if unit_of(account).is_none() && account != NO_COMPANY {
      return Vec::new();
    }
    let mut set = vec![subject.to_owned(), "user:*".to_owned()];
    set.extend(
      unit_of(account)
        .map(units_up)
        .unwrap_or_default()
        .into_iter()
        .map(|unit| format!("unit:{unit}")),
    );
    return set;
  }
  if subject == "system:root" {
    return vec![subject.to_owned()];
  }
  if let Some(unit) = subject.strip_prefix("unit:") {
    return units_up(unit).into_iter().map(|unit| format!("unit:{unit}")).collect();
  }
  Vec::new()
}

/// The relations whose holder holds `relation`, as the account service's rules read.
fn implying(relation: &str) -> &'static [&'static str] {
  match relation {
    "viewer" => &["viewer", "editor", "owner", "admin"],
    "editor" => &["editor", "owner", "admin"],
    "owner" => &["owner"],
    "member" => &["member"],
    _ => &["admin"],
  }
}

/// Whether one relation holds, as the account service answers it: a tuple of the subject's set implying it; on
/// `admin`, `editor` and `viewer` also the platform administrator and every head of a unit an owner stands in.
fn holds(tuples: &BTreeSet<(String, String, String)>, subject: &str, relation: &str, object: &str) -> bool {
  let set = subject_set(subject);
  if set.is_empty() {
    return false;
  }
  let administrator = subject == format!("user:{OWNER_ACCOUNT}");
  if object == "platform:root" {
    return administrator;
  }
  let tupled = tuples.iter().any(|(holder, held, on)| {
    on == object && set.contains(holder) && implying(relation).contains(&held.as_str())
  });
  if tupled {
    return true;
  }
  let Some(account) = subject.strip_prefix("user:") else {
    return false;
  };
  if !matches!(relation, "admin" | "editor" | "viewer") {
    return false;
  }
  administrator
    || tuples
      .iter()
      .filter(|(_, held, on)| on == object && held == "owner")
      .any(|(owner, _, _)| {
        let unit = owner.strip_prefix("user:").and_then(unit_of).or_else(|| owner.strip_prefix("unit:"));
        unit.is_some_and(|unit| heads(account, unit))
      })
}

fn tuple_of(body: &Value) -> (String, String, String) {
  let text = |field: &str| body[field].as_str().unwrap_or_default().to_owned();
  (text("subject"), text("relation"), text("object"))
}

/// One relation checked.
async fn relation_check(State(stand): State<Stand>, Json(body): Json<Value>) -> Response {
  let peers = stand.peers.lock().unwrap();
  if peers.relations_down {
    return refused(StatusCode::SERVICE_UNAVAILABLE, "unavailable");
  }
  let (subject, relation, object) = tuple_of(&body);
  Json(json!({ "allowed": holds(&peers.relations, &subject, &relation, &object) })).into_response()
}

/// Relations checked together, answered in the order asked.
async fn relation_checks(State(stand): State<Stand>, Json(body): Json<Value>) -> Response {
  let peers = stand.peers.lock().unwrap();
  if peers.relations_down {
    return refused(StatusCode::SERVICE_UNAVAILABLE, "unavailable");
  }
  let allowed: Vec<bool> = body["checks"]
    .as_array()
    .cloned()
    .unwrap_or_default()
    .iter()
    .map(|check| {
      let (subject, relation, object) = tuple_of(check);
      holds(&peers.relations, &subject, &relation, &object)
    })
    .collect();
  Json(json!({ "allowed": allowed })).into_response()
}

/// `POST /callers/check`.
async fn callers_check(State(stand): State<Stand>, Json(body): Json<Value>) -> Response {
  let peers = stand.peers.lock().unwrap();
  if peers.callers_fail {
    return refused(StatusCode::INTERNAL_SERVER_ERROR, "failed");
  }
  let text = |name: &str| body[name].as_str().unwrap_or_default().to_owned();
  let (caller, holds) =
    peers.caller_holds(&text("key"), &text("relation"), &text("object"), body["for"].as_str());
  Json(json!({ "caller": caller, "holds": holds })).into_response()
}

/// `PUT /relations/designed`: taken under a key the account service knows, after the answers a test queued.
async fn relations_designed(
  State(stand): State<Stand>,
  headers: axum::http::HeaderMap,
  Json(body): Json<Value>,
) -> Response {
  let key = headers
    .get("caller-key")
    .and_then(|value| value.to_str().ok())
    .unwrap_or_default()
    .to_owned();
  let mut peers = stand.peers.lock().unwrap();
  peers.declare_calls += 1;
  if let Some(status) = peers.declare_answers.pop_front() {
    return refused(StatusCode::from_u16(status).unwrap(), "refused");
  }
  let Some(namespace) = peers.keys.get(&key).cloned() else {
    return refused(StatusCode::UNAUTHORIZED, "unauthorized");
  };
  let lines = body["relations"].as_array().cloned().unwrap_or_default();
  peers.declared.retain(|(held, _)| *held != namespace);
  peers.declared.push((namespace, lines));
  Json(json!({})).into_response()
}

/// Notes the `Caller-Key` a call to the stand-ins carries.
async fn note_caller_key(
  State(stand): State<Stand>,
  request: axum::extract::Request,
  next: Next,
) -> Response {
  let key = request
    .headers()
    .get("caller-key")
    .and_then(|value| value.to_str().ok())
    .unwrap_or_default()
    .to_owned();
  if !key.is_empty() {
    stand.peers.lock().unwrap().caller_keys_seen.push(key);
  }
  next.run(request).await
}

/// A relation written: 204, or 404 where its user or unit does not stand.
async fn relation_write(State(stand): State<Stand>, Json(body): Json<Value>) -> Response {
  let mut peers = stand.peers.lock().unwrap();
  if peers.relations_down {
    return refused(StatusCode::SERVICE_UNAVAILABLE, "unavailable");
  }
  let tuple = tuple_of(&body);
  if subject_set(&tuple.0).is_empty() {
    return refused(StatusCode::NOT_FOUND, "not-found");
  }
  peers.relations.insert(tuple);
  StatusCode::NO_CONTENT.into_response()
}

/// A relation removed: 204 whether or not it stood.
async fn relation_remove(State(stand): State<Stand>, Json(body): Json<Value>) -> Response {
  let mut peers = stand.peers.lock().unwrap();
  if peers.relations_down {
    return refused(StatusCode::SERVICE_UNAVAILABLE, "unavailable");
  }
  peers.relations.remove(&tuple_of(&body));
  StatusCode::NO_CONTENT.into_response()
}

impl Stand {
  /// Whether the relation store holds this tuple as written.
  pub fn related(&self, subject: &str, relation: &str, object: &str) -> bool {
    let peers = self.peers.lock().unwrap();
    peers.relations.contains(&(subject.to_owned(), relation.to_owned(), object.to_owned()))
  }
}

/// The account a supervisor's verbs act as: its own registered owner account and never another's, refused
/// where the agency files it under a unit or registers it with no owner at all.
async fn acting_account(Query(asked): Query<BTreeMap<String, String>>) -> Response {
  let named = |account: i64, supervisor: &str| {
    Json(json!({ "supervisor": supervisor, "account": account })).into_response()
  };
  match asked.get("supervisor").map(String::as_str) {
    Some(MEMBER_SUPERVISOR) => named(2, MEMBER_SUPERVISOR),
    Some(OWNER_SUPERVISOR) => named(1, OWNER_SUPERVISOR),
    Some(UNIT_SUPERVISOR) => refused(StatusCode::CONFLICT, "units-supervisor"),
    Some(NO_ACCOUNT_SUPERVISOR) => refused(StatusCode::CONFLICT, "no-owner-account"),
    Some(_) => refused(StatusCode::NOT_FOUND, "unknown-supervisor"),
    None => refused(StatusCode::BAD_REQUEST, "bad-request"),
  }
}

fn bearer_of(headers: &axum::http::HeaderMap) -> String {
  headers
    .get("authorization")
    .and_then(|value| value.to_str().ok())
    .and_then(|value| value.strip_prefix("Bearer "))
    .unwrap_or("")
    .to_owned()
}

/// The receiver's chat account route: the node an account chose for Outlook, 404 where it chose none.
async fn chat_account(
  State(stand): State<Stand>,
  Path(account): Path<String>,
  Query(asked): Query<BTreeMap<String, String>>,
) -> Response {
  let via = asked.get("via").cloned().unwrap_or_default();
  let mut peers = stand.peers.lock().unwrap();
  peers.chosen_asks.push((account.clone(), via.clone()));
  match peers.outlook_nodes.get(&account).filter(|_| via == "outlook") {
    Some(node) => {
      Json(json!({ "accountId": account, "mode": "node", "handle": "", "node": node, "rooms": [] }))
        .into_response()
    }
    None => refused(StatusCode::NOT_FOUND, "not-found"),
  }
}

/// The account service's node-service declaration, kept as it came.
async fn declare_node_service(
  State(stand): State<Stand>,
  Path(key): Path<String>,
  headers: axum::http::HeaderMap,
  Json(body): Json<Value>,
) -> Json<Value> {
  stand.peers.lock().unwrap().node_services.push((key, body.clone(), bearer_of(&headers)));
  Json(body)
}

async fn person_nodes(State(stand): State<Stand>) -> Json<Value> {
  page(stand.peers.lock().unwrap().person_nodes.clone())
}

/// A run, answered by the command's answer in base64 on its last line, as the PowerShell command writes it.
async fn node_run(
  State(stand): State<Stand>,
  Path(node): Path<String>,
  headers: axum::http::HeaderMap,
  Json(body): Json<Value>,
) -> Response {
  let mut peers = stand.peers.lock().unwrap();
  peers.runs.push((node, body, bearer_of(&headers)));
  let Some(day) = peers.node_day.clone() else {
    return Json(json!({ "exitCode": 1, "stdout": "", "stderr": "The term is not recognized." }))
      .into_response();
  };
  let encoded = base64::engine::general_purpose::STANDARD.encode(day.to_string());
  Json(json!({ "node": "n", "shell": "powershell", "exitCode": 0, "signal": null, "stdout": format!("{encoded}\r\n"),
    "stderr": "", "stdoutCut": false, "stderrCut": false }))
  .into_response()
}

async fn attachments(State(stand): State<Stand>) -> Json<Value> {
  let filled: Vec<Value> = stand
    .peers
    .lock()
    .unwrap()
    .fills
    .iter()
    .enumerate()
    .map(|(number, slot)| {
      json!({ "service": format!("filler-{number}"), "address": stand.address, "name": { "en": "Filler" },
        "icon": "i", "fills": [{ "slot": slot }] })
    })
    .collect();
  Json(json!({ "attachments": filled }))
}

async fn page_tokens(
  State(stand): State<Stand>,
  headers: axum::http::HeaderMap,
  Json(body): Json<Value>,
) -> Response {
  let mut peers = stand.peers.lock().unwrap();
  peers.page_token_asks.push((body, bearer_of(&headers)));
  if !peers.page_token {
    return (
      StatusCode::SERVICE_UNAVAILABLE,
      Json(json!({ "code": "not-ready", "error": "The page asks for a sign-in." })),
    )
      .into_response();
  }
  Json(json!({ "token": PAGE_TOKEN, "scopes": "Calendars.ReadWrite", "expiresAt": now() + 3_600_000, "node": "n" }))
    .into_response()
}

/// Graph's calendar view: the first event on a page of its own, the rest on the page its next link names.
async fn calendar_view(
  State(stand): State<Stand>,
  Query(query): Query<BTreeMap<String, String>>,
  headers: axum::http::HeaderMap,
) -> Response {
  let mut peers = stand.peers.lock().unwrap();
  let prefer = headers.get("prefer").and_then(|value| value.to_str().ok()).unwrap_or("").to_owned();
  peers.graph_asks.push((query.clone(), prefer, bearer_of(&headers)));
  if bearer_of(&headers) != PAGE_TOKEN {
    return (
      StatusCode::UNAUTHORIZED,
      Json(json!({ "error": { "code": "InvalidAuthenticationToken", "message": "Bad token." } })),
    )
      .into_response();
  }
  let events = peers.graph_events.clone();
  if query.contains_key("second") {
    return Json(json!({ "value": events.get(1..).unwrap_or_default() })).into_response();
  }
  let next = format!("{}/me/calendarView?second=1", stand.address);
  Json(json!({ "value": events.get(..1).unwrap_or_default(), "@odata.nextLink": next })).into_response()
}

/// The stand-ins, answering on a fresh loopback port.
pub async fn stand() -> Stand {
  let (live, _) = broadcast::channel(1000);
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  // The platform administrator and member 2 each have a private room the receiver keeps for them.
  let peers = Peers {
    account_rooms: BTreeMap::from([
      (OWNER_ACCOUNT.to_owned(), vec![OWNER_ROOM]),
      (MEMBER_WITH_ROOM.to_owned(), vec![MEMBER_ROOM]),
    ]),
    private_rooms: BTreeMap::from([(OWNER_ROOM, 1), (MEMBER_ROOM, 2)]),
    // The declared line a person's read of the sources stands on.
    fills: vec!["agency/machines", "common/person-tokens"],
    relations: BTreeSet::from([("user:*".to_owned(), "viewer".to_owned(), "calendar/source:*".to_owned())]),
    keys: [
      (KEY_WEB, "web"),
      (KEY_AGENCY, "agency"),
      (KEY_WRITER, "writer"),
      (KEY_PUSHER, "pusher"),
      (KEY_FEEDER, "feeder"),
      (OWN_KEY, "calendar"),
      (KEY_TESTBED, "testbed"),
      (KEY_OTHER, "agent-b"),
    ]
    .iter()
    .map(|(key, namespace)| ((*key).to_owned(), (*namespace).to_owned()))
    .collect(),
    ..Peers::default()
  };
  let stand = Stand {
    peers: Arc::new(Mutex::new(peers)),
    live,
    address: format!("http://{}", listener.local_addr().unwrap()),
  };
  let router = Router::new()
    .route("/brains", get(list_brains).post(make_brain))
    .route("/brains/{brain}", axum::routing::delete(let_go_brain))
    .route("/brains/{brain}/memories", get(list_memories).post(write_memory))
    .route("/brains/{brain}/memories/{id}", get(read_memory).patch(move_memory))
    .route("/anchors/{unit}/{key}", axum::routing::put(put_anchor).delete(delete_anchor))
    .route("/brains/{brain}/memories/{id}/versions", post(write_version))
    .route("/events", get(brain_events))
    .route("/rooms/{room}", get(room))
    .route("/accounts/{account}/rooms", get(account_rooms))
    .route("/instructions", post(instruct))
    .route("/users/{user}", get(user))
    .route("/users/{user}/unit", get(user_unit))
    .route("/units/{unit}", get(unit))
    .route("/units/{unit}/picture", get(unit_picture))
    .route("/relations", axum::routing::put(relation_write).delete(relation_remove))
    .route("/relations/check", post(relation_check))
    .route("/relations/checks", post(relation_checks))
    .route("/callers/check", post(callers_check))
    .route("/relations/designed", axum::routing::put(relations_designed))
    .route("/acting-account", get(acting_account))
    .route("/person-nodes", get(person_nodes))
    .route("/chat/accounts/{account}", get(chat_account))
    .route("/node-services/{key}", axum::routing::put(declare_node_service))
    .route("/nodes/{node}/runs", post(node_run))
    .route("/page-tokens", post(page_tokens))
    .route("/attachments", get(attachments))
    .route("/me/calendarView", get(calendar_view))
    .layer(middleware::from_fn_with_state(stand.clone(), note_caller_key))
    .with_state(stand.clone());
  tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
  stand
}

/// A fresh folder of its own under the system's scratch folder.
pub fn scratch() -> PathBuf {
  static COUNT: AtomicU64 = AtomicU64::new(0);
  let folder = std::env::temp_dir().join(format!(
    "bmo-calendar-test-{}-{}-{}",
    std::process::id(),
    now(),
    COUNT.fetch_add(1, Ordering::Relaxed)
  ));
  std::fs::create_dir_all(&folder).unwrap();
  folder
}

/// The service running over the stand-ins.
pub struct Service {
  pub address: String,
  pub folder: PathBuf,
  pub stand: Stand,
  stop: Option<oneshot::Sender<()>>,
  ended: Option<tokio::task::JoinHandle<Result<(), String>>>,
}

/// Keeps the unit's own key in the data root of `folder`.
pub fn keep_own_key(folder: &std::path::Path) {
  let identity = folder.join("data/env/identity");
  std::fs::create_dir_all(&identity).unwrap();
  std::fs::write(identity.join("calendar.token"), OWN_KEY).unwrap();
}

/// Settings over the stand-ins, the store and the console bundle in `folder`.
pub fn settings(stand: &Stand, folder: &std::path::Path) -> Settings {
  let local = format!(
    "[server]\nlisten = \"127.0.0.1:0\"\ntoken = \"{TOKEN}\"\ndata_root = \"{root}\"\n\
     [console]\ntoken = \"{CONSOLE}\"\nfolder = \"{bundle}\"\n\
     [store]\npath = \"{store}\"\n\
     [brain]\naddress = \"{peer}\"\ntoken = \"{PEER_TOKEN}\"\n\
     [receiver]\naddress = \"{peer}\"\ntoken = \"{PEER_TOKEN}\"\n\
     [accounts]\naddress = \"{peer}\"\ntoken = \"{PEER_TOKEN}\"\n\
     [agency]\naddress = \"{peer}\"\ntoken = \"{PEER_TOKEN}\"\n\
     [outlook]\ngraph_address = \"{peer}\"\n",
    root = folder.join("data").display(),
    bundle = folder.join("bundle").display(),
    store = folder.join("data/calendar/calendar.db").display(),
    peer = stand.address,
  );
  std::fs::write(folder.join("settings.local.toml"), local).unwrap();
  Settings::read(folder, Some(Default::default())).unwrap()
}

impl Service {
  /// The service started over the stand-ins in `folder`, once it answers ready.
  pub async fn start(stand: &Stand, folder: PathBuf) -> Self {
    let service = Self::spawn(stand, folder, |_| {}).await;
    for _ in 0..500 {
      let health = service.get("/health").await;
      if health.1["ready"] == true {
        return service;
      }
      tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the service never answered ready");
  }

  /// The service started over the stand-ins with its settings changed by `change`, not waited for to be ready:
  /// one that lacks a peer it needs never is.
  pub async fn spawn(stand: &Stand, folder: PathBuf, change: impl FnOnce(&mut Settings)) -> Self {
    let mut settings = settings(stand, &folder);
    change(&mut settings);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (stop, stopped) = oneshot::channel();
    let ended = tokio::spawn(bmo_calendar::serve_on(settings, listener, async move {
      let _ = stopped.await;
    }));
    Self {
      address,
      folder,
      stand: stand.clone(),
      stop: Some(stop),
      ended: Some(ended),
    }
  }

  /// The service over fresh stand-ins in a fresh folder.
  pub async fn fresh() -> Self {
    Self::start(&stand().await, scratch()).await
  }

  /// Stops the service and waits for it to end.
  pub async fn stop(mut self) -> (Stand, PathBuf) {
    if let Some(stop) = self.stop.take() {
      let _ = stop.send(());
    }
    if let Some(ended) = self.ended.take() {
      ended.await.unwrap().unwrap();
    }
    (self.stand.clone(), self.folder.clone())
  }

  /// One call with the given bearer and headers.
  pub async fn ask(
    &self,
    method: reqwest::Method,
    path: &str,
    bearer: Option<&str>,
    headers: &[(&str, &str)],
    body: Option<Value>,
  ) -> (u16, Value) {
    let mut request = reqwest::Client::new().request(method, format!("{}{path}", self.address));
    if let Some(bearer) = bearer {
      request = request.bearer_auth(bearer);
    }
    for (name, value) in headers {
      request = request.header(*name, *value);
    }
    if let Some(body) = body {
      request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
  }

  /// A call with the service token.
  pub async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
    self.ask(method, path, Some(TOKEN), &[], body).await
  }

  pub async fn get(&self, path: &str) -> (u16, Value) {
    self.call(reqwest::Method::GET, path, None).await
  }

  pub async fn post(&self, path: &str, body: Value) -> (u16, Value) {
    self.call(reqwest::Method::POST, path, Some(body)).await
  }

  pub async fn patch(&self, path: &str, body: Value) -> (u16, Value) {
    self.call(reqwest::Method::PATCH, path, Some(body)).await
  }

  pub async fn delete(&self, path: &str) -> (u16, Value) {
    self.call(reqwest::Method::DELETE, path, None).await
  }

  /// A call through the console naming its reader's account key.
  pub async fn console(
    &self,
    method: reqwest::Method,
    path: &str,
    key: &str,
    body: Option<Value>,
  ) -> (u16, Value) {
    self.ask(method, path, Some(CONSOLE), &[("Owner-Key", key)], body).await
  }

  /// Waits until a condition on the service's answers holds.
  pub async fn until(&self, mut holds: impl AsyncFnMut(&Self) -> bool) {
    for _ in 0..500 {
      if holds(self).await {
        return;
      }
      tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the condition never held");
  }
}

/// A local datetime this far from now, to the second.
pub fn local_in(minutes: i64) -> String {
  let at: NaiveDateTime = Local::now().naive_local() + Span::minutes(minutes);
  at.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// The set of a page's ids.
pub fn ids(page: &Value) -> BTreeSet<String> {
  page["items"]
    .as_array()
    .unwrap()
    .iter()
    .map(|item| item["id"].as_str().unwrap().to_owned())
    .collect()
}

/// The labels of a memory, as a map.
pub fn labels(memory: &Value) -> BTreeMap<String, String> {
  serde_json::from_value(memory["labels"].clone()).unwrap()
}
