use std::process::Command;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        // Find Chromium next to the program, wherever the folder is moved.
        Ok("linux") => println!("cargo::rustc-link-arg-bins=-Wl,-rpath,$ORIGIN"),
        Ok("macos") if std::env::var_os("CARGO_FEATURE_CHECK_ONLY").is_none() => swift(),
        _ => {}
    }
}

/// Compiles the part that uses the system's Liquid Glass. Needs Xcode 26.
fn swift() {
    println!("cargo::rerun-if-changed=macos/Glass.swift");
    let out = std::env::var("OUT_DIR").unwrap();
    let arch = if std::env::var("CARGO_CFG_TARGET_ARCH").unwrap() == "aarch64" { "arm64" } else { "x86_64" };
    let status = Command::new("xcrun")
        .args(["swiftc", "-parse-as-library", "-emit-library", "-static", "-O", "-swift-version", "5"])
        .args(["-module-name", "ShizukuGlass", "-target", &format!("{arch}-apple-macos12.0")])
        .args(["-o", &format!("{out}/libShizukuGlass.a"), "macos/Glass.swift"])
        .status()
        .expect("xcrun runs; install Xcode 26");
    assert!(status.success(), "macos/Glass.swift does not compile; it needs Xcode 26");
    println!("cargo::rustc-link-search=native={out}");
    println!("cargo::rustc-link-lib=static=ShizukuGlass");
    // Swift's own libraries: part of the system, plus helpers for older systems from Xcode.
    let ask = |args: &[&str]| {
        let out = Command::new("xcrun").args(args).output().expect("xcrun runs");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    println!("cargo::rustc-link-search=native={}/usr/lib/swift", ask(&["--sdk", "macosx", "--show-sdk-path"]));
    let compiler = ask(&["--find", "swiftc"]);
    println!("cargo::rustc-link-search=native={}/lib/swift/macosx", compiler.trim_end_matches("/bin/swiftc"));
    println!("cargo::rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}
