#![windows_subsystem = "windows"]

#[path = "../../../../../scripts/setup/runtime.rs"]
mod runtime;

fn main() -> std::process::ExitCode {
    if let Some(code) = runtime::startup() {
        return std::process::ExitCode::from(code);
    }
    match mori_windows::run_desktop() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}
