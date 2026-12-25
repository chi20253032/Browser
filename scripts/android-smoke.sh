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
adb shell input tap $((w * 90 / 100)) $((h * 92 / 100))   # the menu button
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
