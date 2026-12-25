//! Shizuku for Windows, macOS and Linux.
mod app;
mod canvas;
mod chrome;
mod engine;
mod field;
#[cfg(any(target_os = "macos", test))]
mod ink;
mod keys;
mod link;
#[cfg(target_os = "macos")]
mod mac;
mod moving;
#[cfg(target_os = "macos")]
mod native_glass;
mod standard;
mod ui;
mod vault;

use cef::*;
use std::process::ExitCode;

/// Runs either the browser or, when Chromium started us as a child, that child's work.
pub fn run(args: &MainArgs, sandbox: *mut u8) -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--mcp") {
        return match link::bridge(&app::data_dir()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => { eprintln!("{e}"); ExitCode::FAILURE }
        };
    }
    // Chromium would only crash here.
    #[cfg(target_os = "linux")]
    if std::fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns").is_ok_and(|v| v.trim() == "1")
        && std::fs::read_to_string("/proc/self/attr/current").is_ok_and(|p| p.starts_with("unconfined"))
        && std::env::args().all(|a| !a.starts_with("--type=") && a != "--no-sandbox") {
        eprintln!("このUbuntuでは、許可のないプログラムは安全機構（サンドボックス）を使えません。shizuku-linux.debで入れてください。");
        return ExitCode::FAILURE;
    }
    // Children of Chromium are told their kind of work; only the browser itself needs the pipe.
    let pipe = if std::env::args().any(|a| a.starts_with("--type=")) { None } else {
        match chrome::Pipe::open() {
            Ok((pipe, switches)) => {
                engine::SWITCHES.set(switches);
                Some(pipe)
            }
            Err(e) => {
                eprintln!("Chrome extensions are unavailable: {e}");
                None
            }
        }
    };
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let mut cef_app = engine::ShizukuApp::new();
    let child = execute_process(Some(args), Some(&mut cef_app), sandbox);
    if child >= 0 {
        return ExitCode::from(child.clamp(0, 255) as u8);
    }
    let data = app::data_dir();
    if let Err(e) = std::fs::create_dir_all(&data) {
        eprintln!("cannot create {}: {e}", data.display());
        return ExitCode::FAILURE;
    }
    #[cfg(target_os = "linux")]
    standard::watch_dark();
    // History and the like are nobody else's business on a shared computer.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700));
    }
    let profile = data.join("chromium");
    let profile: CefString = profile.to_string_lossy().as_ref().into();
    let settings = Settings {
        windowless_rendering_enabled: 1,
        external_message_pump: 1,
        root_cache_path: profile.clone(),
        cache_path: profile,
        persist_session_cookies: 1,
        locale: "ja".into(),
        accept_language_list: "ja,en-US,en".into(),
        log_severity: if std::env::args().any(|a| a == "--verbose") { LogSeverity::VERBOSE } else { LogSeverity::ERROR },
        ..Default::default()
    };
    // The window system must exist first: on macOS, Chromium needs our NSApplication.
    let event_loop = match app::event_loop() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("cannot open a display: {e}");
            return ExitCode::FAILURE;
        }
    };
    #[cfg(target_os = "macos")]
    {
        mac::prepare_application();
        mac::listen_for_urls();
    }
    if initialize(Some(args), Some(&settings), Some(&mut cef_app), sandbox) != 1 {
        let code = get_exit_code();
        if code == sys::cef_resultcode_t::CEF_RESULT_CODE_NORMAL_EXIT_PROCESS_NOTIFIED as i32 {
            return ExitCode::SUCCESS; // The Shizuku that is already running takes over.
        }
        eprintln!("Chromium did not start (code {code})");
        return ExitCode::FAILURE;
    }
    let result = app::run(event_loop, data, pipe);
    shutdown();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Entry point for Chromium's bootstrap.exe, which sets up the sandbox and loads this DLL.
#[cfg(windows)]
#[unsafe(no_mangle)]
unsafe extern "C" fn RunWinMain(
    instance: sys::HINSTANCE, _command: *const u8, _show: i32, sandbox: *mut u8, _version: *mut u8,
) -> i32 {
    (run(&MainArgs { instance }, sandbox) != ExitCode::SUCCESS) as i32
}
