//! The road the calendar's calls to another unit travel where one answers on this machine: the unit's socket
//! beside its port (`docs/api.md`, 「Calls the calendar makes」).

use axum::Router;
use axum::routing::get;
use bmo_app_testing::call_takes_the_socket;
use bmo_calendar::peers::{self, Reach};
use reqwest::Method;
use serde_json::{Value, json};

/// A stand-in unit, answering the route with the road it was reached by.
fn peer_answered_on(road: &'static str) -> Router {
  Router::new().route("/road", get(move || async move { axum::Json(json!({ "by": road })) }))
}

/// The road the stand-in named in its answer.
async fn answered_on(base: &str) -> String {
  let http = peers::Http::new();
  let reach = Reach {
    name: "brain",
    address: base.to_owned(),
    token: "peer-token".to_owned(),
    key: None,
  };
  let answer: Value = peers::call(&http, &reach, Method::GET, "/road", &[], None)
    .await
    .expect("the peer answered");
  answer["by"].as_str().expect("the answer named its road").to_owned()
}

#[tokio::test]
async fn a_call_to_a_unit_with_a_socket_beside_its_port_is_answered_on_that_socket() {
  call_takes_the_socket(peer_answered_on, |base| async move { vec![answered_on(&base).await] }).await;
}
