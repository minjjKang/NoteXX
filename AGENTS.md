# Repository Guidelines

## Project Structure & Module Organization

NoteXX is a Korean-language text and Markdown editor for Windows 11 x64. The Rust binary starts in `src/main.rs` and calls `app::run()`. Document encoding and line endings live in `src/document.rs`, Rich Edit integration in `src/edit.rs` and `src/edit/`, and session recovery in `src/window/session.rs`.

Keep icons and the application manifest in `assets/`, user documentation in `docs/`, and installer and toolchain scripts in `scripts/`. Keep generated files in `target/`, `dist/`, and `.tools/` out of commits.

## Build, Test, and Development Commands

Run commands from the repository root in PowerShell. Use Rust 1.85 or newer with a Windows linker. If needed, add `-LocalRust` to a build script invocation to install and use a repository-local toolchain.

Before building, check whether NoteXX is running, including in the notification area. If it is, use **완전히 종료** (or send `WM_CLOSE` to the resident window defined in `src/shell.rs`) and wait for the process to exit so the build updates `dist\NoteXX.exe`. Respect save prompts and never force termination or discard unsaved changes.

- `cargo run --locked` builds and launches the debug editor.
- `cargo test --locked` runs the default unit tests.
- `.\build.ps1 -Check` checks formatting, runs Clippy with warnings treated as errors, runs tests, and builds the release executable in `dist/`.
- `.\build.ps1 -Check -Package` also creates the MSI, portable and source ZIPs, and `latest.json`. Install WiX 3.14.1 in `.tools\wix` first.

## Coding Style & Naming Conventions

Follow Rust 2021 conventions and use four-space indentation. Use `snake_case` for modules and functions, `UpperCamelCase` for types, and `SCREAMING_SNAKE_CASE` for constants. Run `cargo fmt --all` before submitting. Keep user-facing text consistent with the Korean interface.

## Testing Guidelines

Place `#[test]` functions in a `#[cfg(test)] mod tests` block alongside the implementation. Name tests after the behavior they verify, such as `round_trip_formats_and_mixed_endings`. Add regression tests for bug fixes. No numeric coverage threshold is configured.

Run `cargo test --locked -- --include-ignored` after packaging. The extra tests require GitHub access, packaged files in `dist/`, and permission to create and remove a temporary Windows App Paths alias.

## Commit & Pull Request Guidelines

Use short, imperative English subjects following recent history, such as `Use WinHTTP and latest.json for updates`. For releases, follow `Release NoteXX <version> with <highlights>`.

In pull requests, describe the user-visible change, link related issues, and list checks and manual Windows tests performed. Include before-and-after screenshots for visible UI changes.
