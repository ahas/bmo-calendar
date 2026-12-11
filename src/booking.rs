//! Resources and bookings as the brain keeps them (`docs/design.md`, 「What a calendar and an event are in the
//! brain」, 「Resources and bookings」): the memory read back into the API's members, the labels written, and
//! whether two bookings of one resource ever meet.

use chrono::{Datelike, NaiveDateTime};

use crate::error::ApiError;
use crate::model::{
  Labels, Memory, accounts_in, label_word, local_text, number, parse_local, read_word, skipped,
  spans_between,
};
use crate::wire::{Booking, BookingState, Realm, Repeat, Resource};

/// How far a repeating booking is checked from the later of two starts, in years: the span in which the
/// weekdays and the days of every month come round again, so a pair that would ever meet meets within it.
pub const CHECKED_YEARS: i32 = 28;

/// The most seats a resource has.
pub const MOST_SEATS: u32 = 10_000;

/// The key a resource is kept under.
pub fn resource_key(id: &str) -> String {
  format!("resource:{id}")
}

/// The key a booking is kept under.
pub fn booking_key(id: &str) -> String {
  format!("booking:{id}")
}

/// A resource read from its memory, kept in a company's brain.
pub fn resource_of(memory: &Memory, company: &str) -> Result<Resource, ApiError> {
  let seats = memory.needs("seats")?;
  Ok(Resource {
    id: memory.id_of()?.to_owned(),
    company: company.to_owned(),
    name: memory.text.clone(),
    kind: memory.label("kind").to_owned(),
    place: memory.label("place").to_owned(),
    seats: seats
      .parse()
      .map_err(|_| memory.fault(format!("the label seats holds {seats:?}, which is no number of seats")))?,
    approval: memory.label("approval") == "true",
    keepers: accounts_in(memory, "keepers"),
    creator: memory.needs("creator")?.to_owned(),
    created_at: number(memory, "createdAt")?,
    changed_at: memory.created_at,
  })
}

/// The labels of a resource.
pub fn resource_labels(resource: &Resource) -> Labels {
  let mut labels = Labels::new();
  labels.insert("kind".into(), resource.kind.clone());
  labels.insert("place".into(), resource.place.clone());
  labels.insert("seats".into(), resource.seats.to_string());
  labels.insert("approval".into(), resource.approval.to_string());
  labels.insert("keepers".into(), resource.keepers.join(","));
  labels.insert("creator".into(), resource.creator.clone());
  labels.insert("createdAt".into(), resource.created_at.to_string());
  labels
}

/// A booking read from its memory, whole, as it is read in a realm.
pub fn booking_of(memory: &Memory, realm: Realm, company: &str) -> Result<Booking, ApiError> {
  let optional = |name: &str| Some(memory.label(name)).filter(|text| !text.is_empty()).map(str::to_owned);
  Ok(Booking {
    id: memory.id_of()?.to_owned(),
    realm,
    company: company.to_owned(),
    resource_id: memory.needs("resource")?.to_owned(),
    title: memory.text.clone(),
    start: memory.needs("start")?.to_owned(),
    end: memory.needs("end")?.to_owned(),
    all_day: memory.label("allDay") == "true",
    repeat: read_word(memory, "repeat")?,
    occurrence: None,
    booker: memory.needs("booker")?.to_owned(),
    set_by: optional("setBy"),
    state: read_word(memory, "state")?,
    decided_by: optional("decidedBy"),
    decided_at: moment(memory, "decidedAt")?,
    reason: optional("reason"),
    created_at: number(memory, "createdAt")?,
    changed_at: memory.created_at,
  })
}

/// The labels of a booking: its own, its skipped occurrences, and the moment it last came to stand requested.
pub fn booking_labels(booking: &Booking, skip: &[String], requested_at: Option<i64>) -> Labels {
  let mut labels = Labels::new();
  labels.insert("resource".into(), booking.resource_id.clone());
  labels.insert("start".into(), booking.start.clone());
  labels.insert("end".into(), booking.end.clone());
  labels.insert("allDay".into(), booking.all_day.to_string());
  labels.insert("repeat".into(), label_word(&booking.repeat));
  labels.insert("skip".into(), skip.join(","));
  labels.insert("booker".into(), booking.booker.clone());
  if let Some(set_by) = &booking.set_by {
    labels.insert("setBy".into(), set_by.clone());
  }
  labels.insert("state".into(), label_word(&booking.state));
  labels.insert("decidedBy".into(), booking.decided_by.clone().unwrap_or_default());
  labels.insert("decidedAt".into(), booking.decided_at.map(|at| at.to_string()).unwrap_or_default());
  labels.insert("reason".into(), booking.reason.clone().unwrap_or_default());
  labels.insert("requestedAt".into(), requested_at.map(|at| at.to_string()).unwrap_or_default());
  labels.insert("realm".into(), Realm::Organization.word().into());
  labels.insert("createdAt".into(), booking.created_at.to_string());
  labels
}

/// A moment a booking's label holds: none where the label is empty, which is how a booking without one is
/// written, and a failure where it holds anything but a number.
fn moment(memory: &Memory, name: &str) -> Result<Option<i64>, ApiError> {
  match memory.label(name) {
    "" => Ok(None),
    text => text
      .parse()
      .map(Some)
      .map_err(|_| memory.fault(format!("the label {name} holds {text:?}, which is no moment"))),
  }
}

/// The moment a booking last came to stand requested, where it did.
pub fn requested_at(memory: &Memory) -> Result<Option<i64>, ApiError> {
  moment(memory, "requestedAt")
}

/// Whether a booking holds its span: requested or booked.
pub fn holds_span(state: BookingState) -> bool {
  matches!(state, BookingState::Requested | BookingState::Booked)
}

/// A booking's times as the overlap check reads them: its start and end, its repeat and its skips.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Times {
  pub start: NaiveDateTime,
  pub end: NaiveDateTime,
  pub repeat: Repeat,
  pub skip: Vec<String>,
}

impl Times {
  /// A booking's times, where its start and end read.
  pub fn of(booking: &Booking, skip: Vec<String>) -> Option<Self> {
    Some(Self {
      start: parse_local(&booking.start)?,
      end: parse_local(&booking.end)?,
      repeat: booking.repeat,
      skip,
    })
  }

  /// A standing booking's times, from its memory.
  pub fn of_memory(memory: &Memory) -> Result<Self, ApiError> {
    let local = |name: &str| {
      let text = memory.needs(name)?;
      parse_local(text)
        .ok_or_else(|| memory.fault(format!("the label {name} holds {text:?}, which is no local datetime")))
    };
    Ok(Self {
      start: local("start")?,
      end: local("end")?,
      repeat: read_word(memory, "repeat")?,
      skip: skipped(memory),
    })
  }

  /// The moment after which no occurrence is looked at: the end of a booking that does not repeat, else
  /// [`CHECKED_YEARS`] after the start.
  fn horizon(&self, from: NaiveDateTime) -> NaiveDateTime {
    if self.repeat == Repeat::None {
      return self.end;
    }
    from
      .with_year(from.year() + CHECKED_YEARS)
      .or_else(|| (from + chrono::Duration::days(1)).with_year(from.year() + CHECKED_YEARS))
      .unwrap_or(from)
  }

  fn spans(&self, low: NaiveDateTime, high: NaiveDateTime) -> Vec<(NaiveDateTime, NaiveDateTime)> {
    spans_between((self.start, self.end), self.repeat, &self.skip, low, high)
  }
}

/// The first occurrence of `a` that meets an occurrence of `b`, by its start, where one does: spans are
/// half-open, so one may start where another ends.
pub fn first_meeting(a: &Times, b: &Times) -> Option<String> {
  let later = a.start.max(b.start);
  let low = a.start.min(b.start);
  let high = a.horizon(later).min(b.horizon(later));
  if high <= low {
    return None;
  }
  let ours = a.spans(low, high);
  let theirs = b.spans(low, high);
  let (mut i, mut j) = (0, 0);
  // Each list is in order of start, and of end too, since a series' occurrences are of one length.
  while i < ours.len() && j < theirs.len() {
    let (our_start, our_end) = ours[i];
    let (their_start, their_end) = theirs[j];
    if our_end <= their_start {
      i += 1;
    } else if their_end <= our_start {
      j += 1;
    } else {
      return Some(local_text(our_start));
    }
  }
  None
}
