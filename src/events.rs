//! The events the calendar publishes (`docs/api.md`, 「Events the calendar publishes」): kept since the start, at
//! most the last 1000, numbered upward from the start's moment in milliseconds times 1000, and handed to every
//! open stream as they are published.

use std::ops::Deref;

use bmo_app_events as shared;
use serde::Serialize;

/// The kinds the calendar publishes.
pub const KINDS: [&str; 8] = [
  "calendar.changed",
  "event.changed",
  "alarm.told",
  "source.changed",
  "schedule.changed",
  "resource.changed",
  "booking.changed",
  "booking.decided",
];

/// Who an event is given to (`docs/api.md`, 「Events the calendar publishes」).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
  /// Every reader.
  Everyone,
  /// One account alone: its `mine` realm's events, and the decisions of its bookings.
  Account(String),
  /// The readers of one company's organization realm, by its id or `platform`, as the relation store answers
  /// `viewer` on it.
  Company(String),
}

/// One event, and who it is given to, kept beside it.
pub type Record = shared::Record<Scope>;

/// The kept events and the live readers, published to by scope.
#[derive(Default)]
pub struct Events(shared::Events<Scope>);

impl Deref for Events {
  type Target = shared::Events<Scope>;

  fn deref(&self) -> &Self::Target {
    &self.0
  }
}

impl Events {
  pub fn new() -> Self {
    Self::default()
  }

  /// One event published; one whose data does not render is logged and not published.
  pub fn publish(&self, kind: &str, data: impl Serialize, scope: Scope) {
    match serde_json::to_value(data) {
      Ok(data) => self.0.publish(kind, data, scope),
      Err(why) => {
        eprintln!("bmo-calendar: an event {kind} is not published, its data does not render: {why}")
      }
    }
  }
}
