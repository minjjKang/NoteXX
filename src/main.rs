#![windows_subsystem = "windows"]
mod accent;
mod alias;
mod app;
mod command;
mod dialog;
mod document;
mod edit;
mod event;
mod font;
mod frame;
mod images;
mod layout;
mod markdown;
mod notebook;
mod paint;
mod popup;
mod settings;
mod shell;
mod update;
mod window;

fn main() {
    if let Err(error) = app::run() {
        dialog::error(std::ptr::null_mut(), error);
    }
}
