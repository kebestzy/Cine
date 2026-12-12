#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(windows)]
mod native;

#[cfg(windows)]
fn main() {
    std::process::exit(native::run());
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The Cine native experiment runs on Windows.");
}
