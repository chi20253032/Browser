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
print(out)
