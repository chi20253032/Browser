#!/bin/bash
# Photographs and films the system's glass in the iOS simulator. Usage: lab.sh <output folder>
set -eu
out=$1; mkdir -p "$out"; build=build/lab; id=app.shizuku.lab
device=$(xcrun simctl list devices available -j | python3 -c "
import json,sys
all=[d for r,ds in json.load(sys.stdin)['devices'].items() if 'iOS-26' in r for d in ds if d['name'].startswith('iPhone')]
print(next((d for d in all if d['name']=='iPhone 17'),all[0])['udid'])")
xcrun simctl boot "$device" || true; xcrun simctl bootstatus "$device"
xcodebuild -project apps/ios/Shizuku.xcodeproj -scheme GlassLab -destination "id=$device" -derivedDataPath $build CODE_SIGNING_ALLOWED=NO -quiet build-for-testing
xcrun simctl install "$device" $build/Build/Products/Debug-iphonesimulator/GlassLab.app
xcrun simctl list devices | grep "$device" > "$out/device.txt"; xcodebuild -version >> "$out/device.txt"

shoot() { # name, arguments...
  local name=$1; shift
  xcrun simctl launch --terminate-running-process "$device" $id "$@" >/dev/null
  sleep 1.6; xcrun simctl io "$device" screenshot "$out/$name.png" 2>/dev/null
}
for look in light dark; do
  xcrun simctl ui "$device" appearance $look; sleep 1
  for scene in grey0 grey15 grey30 grey45 grey60 grey75 grey90 grey100 red green blue check4 check16 check48 edge rampx rampy mix; do
    [ $look = light ] && shoot "$scene" -scene $scene
    shoot "$scene-$look" -scene $scene -glass YES
  done
  shoot "merge-$look" -scene check16 -glass YES -merge YES
done
xcrun simctl ui "$device" appearance light

film() { # name, command...
  local name=$1; shift
  xcrun simctl io "$device" recordVideo --codec h264 --force "$out/$name.mp4" & local camera=$!
  sleep 2; "$@"; kill -INT $camera; wait $camera || true
}
play() { xcrun simctl launch --terminate-running-process "$device" $id -motion "$1" >/dev/null; sleep 11; }
touch_it() { xcodebuild -project apps/ios/Shizuku.xcodeproj -scheme GlassLab -destination "id=$device" -derivedDataPath $build -quiet test-without-building "-only-testing:GlassLabTests/Touch/$1"; }
for m in morph smooth appear; do film $m play $m; done
film press touch_it testPress
film menu touch_it testMenu
ls -l "$out"
