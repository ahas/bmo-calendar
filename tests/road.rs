//! The road the calendar's calls to another unit travel: the unit's socket beside its port where one
//! answers on this machine, its address everywhere else (`docs/api.md`, 「Calls the calendar makes」).

use axum::Router;
use axum::routing::get;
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
    old_token: None,
  };
  let answer: Value = peers::call(&http, &reach, Method::GET, "/road", &[], None)
    .await
    .expect("the peer answered");
  answer["by"].as_str().expect("the answer named its road").to_owned()
}

#[tokio::test]
async fn a_call_to_a_unit_with_a_socket_beside_its_port_is_answered_on_that_socket() {
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let base = format!("http://{}", listener.local_addr().unwrap());
  let sockets = bmo_app_transport::beside(&listener);
  let held = sockets.into_iter().next().expect("the socket beside the port");
  // The road is answered by the listener and the path kept by its standing: the test serves on the
  // one and clears the other once its own assertion has run.
  let (on_socket, standing) = held.into_parts();
  let over_address = tokio::spawn(async move { axum::serve(listener, peer_answered_on("address")).await });
  let over_socket = tokio::spawn(async move { axum::serve(on_socket, peer_answered_on("socket")).await });

  let said = answered_on(&base).await;

  assert_eq!(said, "socket", "the call reached the peer by its socket");
  over_address.abort();
  over_socket.abort();
  drop(standing);
}

#[tokio::test]
async fn a_call_to_a_unit_with_no_socket_beside_its_port_is_answered_on_its_address() {
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let base = format!("http://{}", listener.local_addr().unwrap());
  if let Some(standing) = bmo_app_transport::path_for(&base) {
    let _ = std::fs::remove_file(standing);
  }
  let over_address = tokio::spawn(async move { axum::serve(listener, peer_answered_on("address")).await });

  let said = answered_on(&base).await;

  assert_eq!(said, "address", "with no socket the address carries the call");
  over_address.abort();
}
