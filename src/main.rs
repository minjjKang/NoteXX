#![cfg_attr(windows, windows_subsystem = "windows")]
mod accent;
#[cfg(windows)]
mod alias;
#[cfg(windows)]
mod app;
#[cfg(windows)]
mod associations;
#[cfg(windows)]
mod command;
mod date_time;
#[cfg(windows)]
mod dialog;
mod document;
#[cfg(windows)]
mod edit;
#[cfg(windows)]
mod event;
mod font;
#[cfg(windows)]
mod frame;
mod image_link;
#[cfg(windows)]
mod images;
#[cfg(windows)]
mod layout;
mod markdown;
mod navigation;
mod notebook;
#[cfg(windows)]
mod paint;
#[cfg(windows)]
mod popup;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod shell;
#[cfg(windows)]
mod sticky;
#[cfg(windows)]
mod update;
#[cfg(windows)]
mod window;

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
fn main() {
    macos::run();
}

#[cfg(windows)]
fn main() {
    if let Err(error) = app::run() {
        dialog::error(std::ptr::null_mut(), error);
    }
}
