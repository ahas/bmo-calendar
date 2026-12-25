//! The crate's one test harness (bmo-chat's docs/conventions.md, 「Rust builds」): each file of tests a module
//! of it, sharing the process.

mod support;

mod access;
mod alarms;
mod anchors;
mod bookings;
mod calendars;
mod companies;
mod console;
mod declared;
mod events;
mod handover;
mod keys;
mod openapi;
mod outlook;
mod overlap;
mod preview;
mod removal;
mod repeats;
mod repository;
mod road;
mod rows;
mod schedules;
mod settle;
mod source;
