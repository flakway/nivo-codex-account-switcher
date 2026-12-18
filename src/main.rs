#![windows_subsystem = "windows"]

mod account;
mod core;
mod credits;
mod device_reset;
mod device_sqlite;
mod ipc;
mod meter;
mod platform;
mod store;
mod switch;
mod ui;

#[cfg(test)]
pub(crate) use ui::sample;
pub(crate) use ui::view;

include!("logo.rs");

fn main() {
    let demo = std::env::args().any(|a| a == "--demo");
    let smoke = std::env::args().any(|a| a == "--smoke");
    if demo || smoke {
        ui::run_standalone();
        return;
    }

    if std::env::args().any(|a| a == "--ui") {
        ui::run_connected();
        return;
    }

    let bg = std::env::args().any(|a| a == "--background");
    let settings = std::env::args().any(|a| a == "--settings");
    let dir = store::root();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        platform::windows::fail(&e.to_string());
        return;
    }

    match platform::instance::InstanceGuard::acquire(&dir, settings) {
        Ok(platform::instance::AcquireOutcome::SignaledExisting) => {}
        Ok(platform::instance::AcquireOutcome::Acquired(guard)) => {
            if let Err(e) = core::run(dir, guard, bg, settings) {
                platform::windows::fail(&e);
            }
        }
        Err(e) => platform::windows::fail(&e),
    }
}

#[cfg(test)]
mod checks;
