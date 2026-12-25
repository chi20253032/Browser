//! Chromium's child processes on macOS. Other systems reuse the main program.
#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    let args = cef::args::Args::new();
    let mut sandbox = cef::sandbox::Sandbox::new();
    sandbox.initialize(args.as_main_args());
    let exe = std::env::current_exe().expect("path of this program");
    let loader = cef::library_loader::LibraryLoader::new(&exe, true);
    assert!(loader.load(), "Chromium framework not found");
    let _ = cef::api_hash(cef::sys::CEF_API_VERSION_LAST, 0);
    let code = cef::execute_process(Some(args.as_main_args()), None, std::ptr::null_mut());
    std::process::ExitCode::from(code.clamp(0, 255) as u8)
}

#[cfg(not(target_os = "macos"))]
fn main() {}
