#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(windows)]
mod native;
#[cfg(windows)]
mod profile;
#[cfg(windows)]
mod paint;
#[cfg(windows)]
mod dialogs;
#[cfg(windows)]
mod i18n;
#[cfg(windows)]
mod instance;
#[cfg(windows)]
mod menu;
#[cfg(windows)]
mod scrim;
#[cfg(windows)]
mod preview;

#[cfg(windows)]
fn main() {
    std::process::exit(native::run());
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The Cine native experiment runs on Windows.");
}
