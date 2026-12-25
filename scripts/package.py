#!/usr/bin/env python3
"""Builds the desktop app and puts it in dist/ together with Chromium.

usage: scripts/package.py [--debug] [--no-build]
"""
import os, platform, plistlib, shutil, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
VERSION = "0.1.0"
profile = "debug" if "--debug" in sys.argv else "release"
target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / profile


def cef_dir():
    """The Chromium that cef-dll-sys linked against."""
    base = Path(os.environ["CEF_PATH"]) if "CEF_PATH" in os.environ else target / "build"
    found = sorted(base.glob("**/archive.json"), key=lambda p: p.stat().st_mtime)
    if not found:
        sys.exit(f"Chromium files not found below {base}")
    return found[-1].parent


def copy_tree(src, dst, skip=()):
    shutil.copytree(src, dst, symlinks=True, dirs_exist_ok=True,
                    ignore=lambda d, names: [n for n in names if n in skip or n.endswith((".lib", ".a", ".pdb"))])


def flat(name):
    """Windows and Linux: everything in one folder."""
    out = DIST / name
    cef = cef_dir()
    skip = {"cmake", "include", "libcef_dll", "tests", "CMakeLists.txt", "archive.json", "bootstrap.exe",
            "bootstrapc.exe", "chrome-sandbox"}
    copy_tree(cef, out, skip)
    if platform.system() == "Windows":
        # Chromium's launcher sets up the sandbox, then loads the DLL of the same name.
        shutil.copy2(cef / "bootstrap.exe", out / "shizuku.exe")
        shutil.copy2(target / "shizuku_app.dll", out / "shizuku.dll")
    else:
        shutil.copy2(target / "shizuku", out / "shizuku")
        # Chromium comes with symbols that only its developers need.
        subprocess.run(["strip", "--strip-unneeded", str(out / "libcef.so"), str(out / "shizuku")], check=True)
    return out


def deb(app):
    """For Debian and Ubuntu. Ubuntu only lets programs it was told about build a sandbox."""
    root = DIST / "deb"
    shutil.copytree(app, root / "opt/shizuku", symlinks=True)

    def write(path, text, mode=0o644):
        (root / path).parent.mkdir(parents=True, exist_ok=True)
        (root / path).write_text(text)
        (root / path).chmod(mode)

    size = sum(f.stat().st_size for f in app.rglob("*") if f.is_file()) // 1024
    write("DEBIAN/control", f"""Package: shizuku
Version: {VERSION}
Architecture: amd64
Maintainer: Shizuku <noreply@shizuku.invalid>
Installed-Size: {size}
Section: web
Priority: optional
Provides: www-browser
Depends: ca-certificates, libasound2 | libasound2t64, libatk-bridge2.0-0 | libatk-bridge2.0-0t64, libatk1.0-0 | libatk1.0-0t64, libatspi2.0-0 | libatspi2.0-0t64, libc6 (>= 2.39), libcairo2, libcups2 | libcups2t64, libdbus-1-3, libexpat1, libgbm1, libglib2.0-0 | libglib2.0-0t64, libnspr4, libnss3, libpango-1.0-0, libudev1, libx11-6, libx11-xcb1, libxcb1, libxcomposite1, libxcursor1, libxdamage1, libxext6, libxfixes3, libxi6, libxkbcommon0, libxkbcommon-x11-0, libxrandr2
Recommends: libvulkan1, mesa-vulkan-drivers, xdg-utils, fonts-noto-cjk
Description: Web browser made of glass
""")
    write("etc/apparmor.d/shizuku", """abi <abi/4.0>,
include <tunables/global>

profile shizuku /opt/shizuku/shizuku flags=(unconfined) {
  userns,
  include if exists <local/shizuku>
}
""")
    write("DEBIAN/conffiles", "/etc/apparmor.d/shizuku\n")
    # Older systems do not know the rule and do not need it.
    write("DEBIAN/postinst", """#!/bin/sh
set -e
if [ "$1" = configure ] && [ -e /etc/apparmor.d/abi/4.0 ] && [ -d /sys/kernel/security/apparmor ]; then
  apparmor_parser -r -T -W /etc/apparmor.d/shizuku || echo "shizuku: AppArmor did not take the profile" >&2
fi
""", 0o755)
    write("usr/share/applications/shizuku.desktop", """[Desktop Entry]
Type=Application
Name=Shizuku
Exec=/opt/shizuku/shizuku %u
Icon=web-browser
Categories=Network;WebBrowser;
MimeType=text/html;application/xhtml+xml;x-scheme-handler/http;x-scheme-handler/https;
""")
    (root / "usr/bin").mkdir(parents=True)
    (root / "usr/bin/shizuku").symlink_to("/opt/shizuku/shizuku")
    subprocess.run(["dpkg-deb", "--root-owner-group", "-Zxz", "-z1", "--build", str(root), str(DIST / "shizuku-linux.deb")], check=True)
    shutil.rmtree(root)


def mac():
    app = DIST / "Shizuku.app"
    frameworks = app / "Contents/Frameworks"
    framework = "Chromium Embedded Framework.framework"

    def bundle(path, name, binary, identifier, helper):
        macos = path / "Contents/MacOS"
        macos.mkdir(parents=True)
        shutil.copy2(target / binary, macos / name)
        info = {
            "CFBundleName": name, "CFBundleDisplayName": name, "CFBundleExecutable": name,
            "CFBundleIdentifier": identifier, "CFBundlePackageType": "APPL",
            "CFBundleInfoDictionaryVersion": "6.0", "CFBundleVersion": VERSION,
            "CFBundleShortVersionString": VERSION, "CFBundleDevelopmentRegion": "ja",
            "LSMinimumSystemVersion": "12.0", "NSHighResolutionCapable": True,
            "NSSupportsAutomaticGraphicsSwitching": True, "LSFileQuarantineEnabled": True,
            "NSCameraUsageDescription": "許可したWebサイトがカメラを使います。",
            "NSMicrophoneUsageDescription": "許可したWebサイトがマイクを使います。",
            "NSLocationUsageDescription": "許可したWebサイトが位置情報を使います。",
        }
        if helper:
            info["LSUIElement"] = True
        else:
            # What macOS looks for in a program that can be the default browser.
            info["CFBundleURLTypes"] = [{"CFBundleURLName": "Web", "CFBundleURLSchemes": ["http", "https"]}]
            info["CFBundleDocumentTypes"] = [{"CFBundleTypeName": "HTML", "CFBundleTypeRole": "Viewer",
                                              "LSItemContentTypes": ["public.html", "public.xhtml"]}]
        (path / "Contents/Info.plist").write_bytes(plistlib.dumps(info))

    bundle(app, "Shizuku", "shizuku", "app.shizuku.desktop", False)
    found = list(cef_dir().glob(f"**/{framework}"))
    copy_tree(found[0], frameworks / framework)
    for kind in ["", " (GPU)", " (Renderer)", " (Plugin)", " (Alerts)"]:
        name = f"Shizuku Helper{kind}"
        suffix = kind.strip(" ()").lower()
        bundle(frameworks / f"{name}.app", name, "shizuku_helper",
               "app.shizuku.desktop.helper" + (f".{suffix}" if suffix else ""), True)
    # An ad-hoc signature: enough to run locally, not to pass Gatekeeper on other Macs.
    parts = [*frameworks.glob("*.framework/Libraries/*.dylib"), frameworks / framework,
             *frameworks.glob("*.app"), app]
    for part in parts:
        subprocess.run(["codesign", "--force", "--sign", "-", str(part)], check=True)
    return app


if "--no-build" not in sys.argv:
    subprocess.run(["cargo", "build", "-p", "shizuku", "--locked"] + ([] if profile == "debug" else ["--release"]),
                   cwd=ROOT, check=True)
shutil.rmtree(DIST, ignore_errors=True)
DIST.mkdir()
system = platform.system()
out = mac() if system == "Darwin" else flat(f"shizuku-{'windows' if system == 'Windows' else 'linux'}")
if system == "Linux" and shutil.which("dpkg-deb"):
    deb(out)
print(out)
