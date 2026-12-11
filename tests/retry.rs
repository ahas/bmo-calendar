//! A call to a unit that refuses the key is asked once more under that unit's old token: the shared layer every
//! call of a unit travels (the brain's routes, its event stream, the account service's picture) over a stand-in that
//! records the bearer of every request (`docs/api.md`, 「Calls the calendar makes」).

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Json};
use axum::routing::{any, get};
use bmo_calendar::peers::{self, BrainCalls, CallFault, Reach};
use reqwest::Method;
use serde_json::{Value, json};

const KEY: &str = "key-calendar";
const OLD: &str = "old-token";

/// What the stand-in saw: the bearer and the body of each request, in order.
type Seen = Arc<Mutex<Vec<(String, Value)>>>;

/// A stand-in unit taking only the bearers it is given, and answering every other with `refusal`.
async fn callee(takes: &'static [&'static str], refusal: StatusCode) -> (String, Seen) {
  let seen = Seen::default();
  let router = Router::new()
    .route(
      "/events",
      get(move |State(seen): State<Seen>, headers: HeaderMap| async move {
        let taken = record(&seen, &headers, Value::Null, takes);
        if taken {
          ([(header::CONTENT_TYPE, "text/event-stream")], "").into_response()
        } else {
          (refusal, Json(json!({ "code": "refused", "error": "Refused." }))).into_response()
        }
      }),
    )
    .route(
      "/{*rest}",
      any(
        move |State(seen): State<Seen>, headers: HeaderMap, body: axum::body::Bytes| async move {
          let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
          if record(&seen, &headers, body, takes) {
            Json(json!({ "ok": true })).into_response()
          } else {
            (refusal, Json(json!({ "code": "refused", "error": "Refused." }))).into_response()
          }
        },
      ),
    )
    .with_state(Arc::clone(&seen));
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let address = format!("http://{}", listener.local_addr().unwrap());
  tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
  (address, seen)
}

fn record(seen: &Seen, headers: &HeaderMap, body: Value, takes: &[&str]) -> bool {
  let bearer = headers
    .get(header::AUTHORIZATION)
    .and_then(|value| value.to_str().ok())
    .and_then(|value| value.strip_prefix("Bearer "))
    .unwrap_or_default()
    .to_owned();
  let taken = takes.contains(&bearer.as_str());
  seen.lock().unwrap().push((bearer, body));
  taken
}

fn reach(address: &str, old_token: Option<&str>) -> Reach {
  Reach {
    name: "brain",
    address: address.to_owned(),
    token: KEY.to_owned(),
    key: None,
    old_token: old_token.map(str::to_owned),
  }
}

fn bearers(seen: &Seen) -> Vec<String> {
  seen.lock().unwrap().iter().map(|(bearer, _)| bearer.clone()).collect()
}

#[tokio::test]
async fn a_callee_that_refuses_the_key_is_asked_again_under_the_old_token_with_the_same_body() {
  for refusal in [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN] {
    let (address, seen) = callee(&[OLD], refusal).await;
    let body = json!({ "name": "calendar" });

    let answer: Value = peers::call(
      &peers::Http::new(),
      &reach(&address, Some(OLD)),
      Method::POST,
      "/brains",
      &[],
      Some(&body),
    )
    .await
    .expect("the old token is taken");

    assert_eq!(answer["ok"], true);
    assert_eq!(bearers(&seen), [KEY, OLD]);
    assert!(seen.lock().unwrap().iter().all(|(_, sent)| *sent == body), "the same request twice");
  }
}

#[tokio::test]
async fn a_callee_that_takes_the_key_is_asked_once_and_never_under_the_old_token() {
  let (address, seen) = callee(&[KEY], StatusCode::FORBIDDEN).await;

  let _: Value =
    peers::call(&peers::Http::new(), &reach(&address, Some(OLD)), Method::GET, "/brains", &[], None)
      .await
      .expect("the key is taken");

  assert_eq!(bearers(&seen), [KEY]);
}

#[tokio::test]
async fn a_callee_that_refuses_both_is_asked_twice_and_its_refusal_is_returned() {
  let (address, seen) = callee(&[], StatusCode::FORBIDDEN).await;

  let fault = peers::call::<Value>(
    &peers::Http::new(),
    &reach(&address, Some(OLD)),
    Method::GET,
    "/brains",
    &[],
    None,
  )
  .await
  .expect_err("both are refused");

  assert_eq!(fault.status(), Some(403));
  assert_eq!(bearers(&seen), [KEY, OLD]);
  let said = fault.to_string();
  assert!(!said.contains(KEY) && !said.contains(OLD), "{said}");
}

#[tokio::test]
async fn a_callee_with_no_old_token_named_is_asked_once_and_its_refusal_is_returned() {
  let (address, seen) = callee(&[], StatusCode::UNAUTHORIZED).await;

  let fault =
    peers::call::<Value>(&peers::Http::new(), &reach(&address, None), Method::GET, "/brains", &[], None)
      .await
      .expect_err("the key is refused");

  assert!(matches!(fault, CallFault::Answered { status: 401, .. }), "{fault:?}");
  assert_eq!(bearers(&seen), [KEY]);
}

#[tokio::test]
async fn an_event_stream_refused_under_the_key_is_connected_again_under_the_old_token() {
  let (address, seen) = callee(&[OLD], StatusCode::UNAUTHORIZED).await;
  let calls = BrainCalls {
    http: &peers::Http::new(),
    reach: reach(&address, Some(OLD)),
  };

  let stream = calls.stream(7, None).await.expect("the stream opens under the old token");

  assert_eq!(stream.status(), StatusCode::OK);
  assert_eq!(bearers(&seen), [KEY, OLD]);
}
