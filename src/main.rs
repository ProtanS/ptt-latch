#![windows_subsystem = "windows"]
#![cfg_attr(not(windows), allow(dead_code))]

mod bind;
mod config;
mod json;
mod keys;
mod league;
mod log;
mod logic;
mod icon;
mod sound;

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod autostart;
#[cfg(windows)]
mod input;
#[cfg(windows)]
mod lcu;
#[cfg(windows)]
mod proc;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod util;

#[cfg(windows)]
fn main() {
    app::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("ptt-latch is a Windows app");
}
