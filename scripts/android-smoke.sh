#!/bin/bash
# Starts the app on a connected device, takes screenshots and fails if it is not running.
set -e
adb install -r apps/android/app/build/outputs/apk/debug/app-debug.apk
adb logcat -c
adb shell am start -W -a android.intent.action.VIEW -d https://example.com app.shizuku/.MainActivity
sleep 15
adb exec-out screencap -p > android1.png
size=$(adb shell wm size | grep -oE '[0-9]+x[0-9]+' | tail -1)
w=${size%x*}; h=${size#*x}
adb shell input tap $((w * 90 / 100)) $((h * 8 / 100))   # the menu button
sleep 3
adb exec-out screencap -p > android2.png
# The same with Google's Material 3 Expressive.
adb shell am force-stop app.shizuku
adb shell "run-as app.shizuku sh -c 'echo {\\\"settings\\\":{\\\"look\\\":\\\"expressive\\\"}} > files/data.json'"
adb shell run-as app.shizuku cat files/data.json
adb shell am start -W -a android.intent.action.VIEW -d https://example.com app.shizuku/.MainActivity
sleep 12
adb exec-out screencap -p > android3.png
adb shell input tap $((w * 93 / 100)) $((h * 6 / 100))
sleep 3
adb exec-out screencap -p > android4.png
adb logcat -d -s AndroidRuntime:E Shizuku:E | tail -40
adb shell pidof app.shizuku

# An AI on a computer uses the phone, also while another app is in front.
[ -x target/debug/examples/hub ] || exit 0
adb shell pm grant app.shizuku android.permission.POST_NOTIFICATIONS
mkfifo calls
target/debug/examples/hub 10.0.2.2 < calls > hub.txt 2>&1 &
hub=$!
exec 3> calls
until grep -q '^shizuku:' hub.txt; do sleep 0.2; done
adb shell am start -W -a android.intent.action.VIEW -d "'$(head -1 hub.txt)'" app.shizuku/.MainActivity
for i in $(seq 10); do
  adb shell uiautomator dump /sdcard/ui.xml > /dev/null 2>&1 || true
  at=$(adb shell cat /sdcard/ui.xml | grep -oE 'text="つなぐ"[^>]*bounds="\[[0-9]+,[0-9]+\]\[[0-9]+,[0-9]+\]"' | grep -oE '[0-9]+,[0-9]+\]\[[0-9]+,[0-9]+' | tr '][,' '    ' | head -1)
  [ -n "$at" ] && break
  sleep 2
done
adb exec-out screencap -p > android5.png
read -r x0 y0 x1 y1 <<< "$at"
adb shell input tap $(((x0 + x1) / 2)) $(((y0 + y1) / 2))
answers() { for i in $(seq 90); do [ "$(grep -c '^browser_' hub.txt)" -ge "$1" ] && return; kill -0 $hub 2> /dev/null || break; sleep 1; done; cat hub.txt; adb logcat -d | grep -i shizuku | tail -40; exit 1; }
echo 'browser_open {"urls":["https://example.com"]}' >&3
answers 1
adb exec-out screencap -p > android6.png
adb shell input keyevent HOME
sleep 20
echo 'browser_open {"urls":["https://example.org"]}' >&3
answers 2
tab=$(grep '^browser_open' hub.txt | tail -1 | grep -oE 'タブ[0-9]+' | head -1 | grep -oE '[0-9]+')
echo "browser_read {\"tab\":$tab,\"full\":true}" >&3
echo "browser_look {\"tab\":$tab}" >&3
answers 4
adb shell dumpsys activity services app.shizuku | grep -E 'isForeground|types=' || true
adb shell cmd statusbar expand-notifications; sleep 2
adb exec-out screencap -p > android7.png
exec 3>&-
cut -c1-400 hub.txt | tail -n +2
wait $hub
grep -q '^browser_read.*「Example Domain」.*documentation' hub.txt
# The picture taken behind another app has to show the page, not an empty sheet.
base64 -d look.b64 > android8.png
python3 - <<'P'
from PIL import Image
i = Image.open("android8.png").convert("L")
dark = sum(i.histogram()[:128])
print("picture", i.size, "dark pixels", dark)
assert dark > 200
P

# Everything handed over: no questions, ordinary tabs, and the browser itself.
adb shell cmd statusbar collapse
adb shell am force-stop app.shizuku
adb shell run-as app.shizuku touch files/agent/free
python3 -m http.server 8123 --directory scripts > /dev/null 2>&1 &
server=$!
trap 'kill $server' EXIT
target/debug/examples/hub 10.0.2.2 < calls > hub.txt 2>&1 &
hub=$!
exec 3> calls
until grep -q '^shizuku:' hub.txt; do sleep 0.2; done
adb shell am start -W -a android.intent.action.VIEW -d "'$(head -1 hub.txt)'" app.shizuku/.MainActivity
for i in $(seq 10); do
  adb shell uiautomator dump /sdcard/ui.xml > /dev/null 2>&1 || true
  at=$(adb shell cat /sdcard/ui.xml | grep -oE 'text="つなぐ"[^>]*bounds="\[[0-9]+,[0-9]+\]\[[0-9]+,[0-9]+\]"' | grep -oE '[0-9]+,[0-9]+\]\[[0-9]+,[0-9]+' | tr '][,' '    ' | head -1)
  [ -n "$at" ] && break
  sleep 2
done
adb exec-out screencap -p > android9.png
[ -n "$at" ] || { echo "no question about the computer"; exit 1; }
read -r x0 y0 x1 y1 <<< "$at"
adb shell input tap $(((x0 + x1) / 2)) $(((y0 + y1) / 2))
python3 scripts/free.py http://10.0.2.2:8123/free.html android || { adb exec-out screencap -p > android10.png; adb logcat -d | grep -iE 'shizuku|chromium|AndroidRuntime' | tail -40; exit 1; }
exec 3>&-
wait $hub
adb exec-out screencap -p > android10.png
