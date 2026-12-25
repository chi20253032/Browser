//! Makes Shizuku the program that opens web addresses. Windows and macOS leave the last
//! word to the user, so there it only appears in the list or asks through the system.

#[cfg(target_os = "linux")]
pub fn make_default() -> Result<&'static str, String> {
    use std::process::Command;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let folder = dirs::data_dir().ok_or("ホームフォルダーがありません")?.join("applications");
    // Inside quotes, the desktop entry format wants these four escaped.
    let path = exe.to_string_lossy().replace('\\', "\\\\\\\\").replace('"', "\\\\\"").replace('`', "\\\\`").replace('$', "\\\\$");
    let entry = format!("[Desktop Entry]\nType=Application\nName=Shizuku\nComment=ウェブブラウザ\nExec=\"{path}\" %u\nTerminal=false\n\
        Categories=Network;WebBrowser;\nMimeType=text/html;application/xhtml+xml;x-scheme-handler/http;x-scheme-handler/https;\nStartupNotify=true\n");
    std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(folder.join("shizuku.desktop"), entry))
        .map_err(|e| format!("登録できません: {e}"))?;
    let mut done = false;
    for kind in ["x-scheme-handler/http", "x-scheme-handler/https", "text/html"] {
        done = Command::new("xdg-mime").args(["default", "shizuku.desktop", kind]).status().is_ok_and(|s| s.success());
        if !done { break }
    }
    if done { Ok("既定のブラウザにしました") } else { Err("xdg-mimeを実行できません。システム設定で選んでください".into()) }
}

#[cfg(windows)]
pub fn make_default() -> Result<&'static str, String> {
    use windows_registry::CURRENT_USER;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy().into_owned();
    let write = || -> windows_registry::Result<()> {
        let command = format!("\"{exe}\" \"%1\"");
        let icon = format!("{exe},0");
        let class = CURRENT_USER.create(r"Software\Classes\ShizukuURL")?;
        class.set_string("", "Shizuku")?;
        class.set_string("URL Protocol", "")?;
        class.create("DefaultIcon")?.set_string("", &icon)?;
        class.create(r"shell\open\command")?.set_string("", &command)?;
        let client = CURRENT_USER.create(r"Software\Clients\StartMenuInternet\Shizuku")?;
        client.set_string("", "Shizuku")?;
        client.create(r"shell\open\command")?.set_string("", &format!("\"{exe}\""))?;
        let can = client.create("Capabilities")?;
        can.set_string("ApplicationName", "Shizuku")?;
        can.set_string("ApplicationDescription", "ウェブブラウザ")?;
        can.set_string("ApplicationIcon", &icon)?;
        for scheme in ["http", "https"] { can.create("URLAssociations")?.set_string(scheme, "ShizukuURL")? }
        for end in [".html", ".htm"] { can.create("FileAssociations")?.set_string(end, "ShizukuURL")? }
        CURRENT_USER.create(r"Software\RegisteredApplications")?
            .set_string("Shizuku", r"Software\Clients\StartMenuInternet\Shizuku\Capabilities")
    };
    write().map_err(|e| format!("登録できません: {e}"))?;
    std::process::Command::new("explorer").arg("ms-settings:defaultapps?registeredAppUser=Shizuku").spawn()
        .map_err(|e| e.to_string())?;
    Ok("開いた設定画面で「既定値に設定」を押してください")
}

#[cfg(target_os = "macos")]
pub fn make_default() -> Result<&'static str, String> {
    crate::mac::make_default();
    Ok("表示された確認で「Shizukuを使用」を選んでください")
}
