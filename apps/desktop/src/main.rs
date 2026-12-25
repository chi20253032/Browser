#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

/// On Windows the sandbox needs Chromium's bootstrap.exe, which loads this
/// program as a DLL (see `RunWinMain` in lib.rs). The packaged app does that.
#[cfg(windows)]
fn main() {
    eprintln!("Run the packaged shizuku.exe; see README.md");
    std::process::exit(1);
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    #[cfg(target_os = "macos")]
    let _library = {
        let exe = std::env::current_exe().expect("path of this program");
        let loader = cef::library_loader::LibraryLoader::new(&exe, false);
        assert!(loader.load(), "Chromium framework not found; run the packaged app");
        loader
    };
    let args = cef::args::Args::new();
    shizuku_app::run(args.as_main_args(), std::ptr::null_mut())
}
