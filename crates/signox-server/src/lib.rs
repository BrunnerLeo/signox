//! Signox CMS: one process serving the management API, the device API, the
//! media files and the dashboard.

mod activity;
mod admins;
pub mod alerts;
pub mod app;
pub mod auth;
pub mod backup;
pub mod config;
mod convert;
pub mod db;
mod device_api;
mod devices;
mod error;
mod groups;
mod media;
mod player_app;
mod playlists;
mod probe;
mod ratelimit;
mod schedules;
mod settings;
pub mod util;
mod webhook;
