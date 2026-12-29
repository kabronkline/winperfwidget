#![windows_subsystem = "windows"]

#[allow(dead_code)]
mod config;
#[allow(dead_code)]
mod format;
#[allow(dead_code)]
mod ipc;
#[allow(dead_code)]
mod model;
#[allow(dead_code)]
mod telemetry;
mod widget;

fn main() {
    widget::run();
}
