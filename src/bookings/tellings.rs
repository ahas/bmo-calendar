//! The tellings of requests and decisions the beat makes, and the refused bookings that leave once told.

use std::sync::Arc;

use crate::alarms;
use crate::api::Answer;
use crate::app::App;
use crate::booking::{booking_of, requested_at, resource_of};
use crate::cache::RealmKey;
use crate::error::ApiError;
use crate::model::{Memory, now_ms};
use crate::peers;
use crate::wire::{Booking, BookingState, Realm, Repeat, Resource, ToldBooking};

/// One telling due: whom, what and where it is marked.
struct Telling {
  realm: RealmKey,
  brain: i64,
  memory: Memory,
  booking: Booking,
  resource: Option<Resource>,
  /// `requested:<at>` or `decided:<at>`.
  mark: String,
  accounts: Vec<String>,
  /// The supervisor that tells it: the booker's, for a decision; none, the room's default, for a request.
  voice: Option<String>,
}

/// A refused booking already told, which leaves: its realm, its brain and its memory.
type Leaving = (RealmKey, i64, Memory);

/// The tellings of every company's bookings not yet made, and the refused bookings already told, which leave.
fn due(app: &App) -> Answer<(Vec<Telling>, Vec<Leaving>)> {
  let cache = app.cache();
  let mut tellings = Vec::new();
  let mut leaving = Vec::new();
  for (realm, held) in &cache.realms {
    let RealmKey::Company(company) = realm else {
      continue;
    };
    for memory in held.bookings.values() {
      let read = booking_of(memory, Realm::Organization, company).and_then(|booking| {
        let resource = held
          .resources
          .get(&booking.resource_id)
          .map(|memory| resource_of(memory, company))
          .transpose()?;
        Ok((booking, resource, requested_at(memory)?))
      });
      let (booking, resource, requested) = match read {
        Ok(read) => read,
        Err(why) => {
          eprintln!("bmo-calendar: a booking is not told: {}", why.error);
          continue;
        }
      };
      let (mark, accounts, voice) = match (booking.state, requested, booking.decided_at) {
        (BookingState::Requested, Some(at), _) => (
          format!("requested:{at}"),
          resource.as_ref().map(|resource| resource.keepers.clone()).unwrap_or_default(),
          None,
        ),
        (BookingState::Booked | BookingState::Refused, _, Some(at)) => {
          (format!("decided:{at}"), vec![booking.booker.clone()], booking.set_by.clone())
        }
        _ => continue,
      };
      let told = app.store.is_told(held.brain, &booking.id, &mark).map_err(ApiError::failed)?;
      if told {
        if booking.state == BookingState::Refused {
          leaving.push((realm.clone(), held.brain, memory.clone()));
        }
        continue;
      }
      tellings.push(Telling {
        realm: realm.clone(),
        brain: held.brain,
        memory: memory.clone(),
        booking,
        resource,
        mark,
        accounts,
        voice,
      });
    }
  }
  Ok((tellings, leaving))
}

/// Every booking telling not yet made, made once: the keepers of a booking that came to stand requested, the
/// booker of one decided. A refused booking leaves once its booker is told. A telling the receiver does not
/// take is made again at the next beat.
pub async fn tell_due(app: &Arc<App>) -> Result<Vec<ToldBooking>, ApiError> {
  let (tellings, mut leaving) = due(app)?;
  let mut told = Vec::new();
  for one in tellings {
    let kind = format!("booking:{}:{}", one.booking.id, one.mark);
    let booker = booker_name(app, &one.booking.booker).await;
    let order = |listeners: &[alarms::Listener]| order(&one, &booker, listeners);
    match alarms::tell(app, &one.accounts, one.voice.as_deref(), &one.booking.title, &kind, order).await {
      Ok(rooms) => {
        let now = now_ms();
        app
          .store
          .mark_told(one.brain, &one.booking.id, &one.mark, now, now)
          .map_err(ApiError::failed)?;
        if one.booking.state == BookingState::Refused {
          leaving.push((one.realm.clone(), one.brain, one.memory.clone()));
        }
        told.push(ToldBooking {
          company: one.booking.company.clone(),
          booking_id: one.booking.id.clone(),
          kind,
          rooms,
        });
      }
      Err(why) => eprintln!("bmo-calendar: the booking {} could not be told: {why}", one.booking.id),
    }
  }
  for (realm, brain, memory) in leaving {
    let reason = match memory.label("reason") {
      "" => "refused".to_owned(),
      reason => format!("refused: {reason}"),
    };
    let moved = app.brain()?.done(brain, memory.id, "calendar", &reason).await?;
    app.take_in(&realm, &moved);
  }
  Ok(told)
}

/// How a booker is named in an order: their name and account, else their account.
async fn booker_name(app: &App, booker: &str) -> String {
  match peers::user(&app.http, &app.settings, booker).await {
    Ok(Some(user)) => match user.name {
      Some(name) => format!("{name} (account {booker})"),
      None => format!("the member with account {booker}"),
    },
    _ => format!("the member with account {booker}"),
  }
}

/// The order a room's supervisor is handed for a booking, in English: a marker naming the telling, then the
/// booking's data alone.
fn order(one: &Telling, booker: &str, listeners: &[alarms::Listener]) -> String {
  let booking = &one.booking;
  let resource = match &one.resource {
    Some(resource) if resource.place.is_empty() => format!("\"{}\"", resource.name),
    Some(resource) => format!("\"{}\" ({})", resource.name, resource.place),
    None => format!("the resource {}", booking.resource_id),
  };
  let start = booking.start.replace('T', " ");
  let end = booking.end.replace('T', " ");
  let when = if booking.all_day {
    format!("from {} to {}", &start[..10.min(start.len())], &end[..10.min(end.len())])
  } else {
    format!("from {start} to {end} (local time)")
  };
  let repeat = match booking.repeat {
    Repeat::None => String::new(),
    repeat => format!(", repeating {}", crate::model::label_word(&repeat)),
  };
  let mut text = if one.mark.starts_with("requested:") {
    format!(
      "CALENDAR BOOKING REQUEST. The booking \"{}\" of {resource} {when}{repeat} by {booker} waits for a keeper's approval.",
      booking.title
    )
  } else {
    let decided = match (booking.state, &booking.reason) {
      (BookingState::Refused, Some(reason)) => format!("was refused: \"{reason}\""),
      (BookingState::Refused, None) => "was refused".to_owned(),
      _ => "was approved".to_owned(),
    };
    format!(
      "CALENDAR BOOKING DECISION. The booking \"{}\" of {resource} {when}{repeat} {decided}.",
      booking.title
    )
  };
  for listener in listeners {
    text.push_str(&listener.named());
  }
  text
}
