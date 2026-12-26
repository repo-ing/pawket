#!/bin/sh
# Installs the app on the connected phone or emulator, uses it, and says how it
# went. Other links: `on_device.sh -e video LINK -e song LINK`.
set -eu
cd "$(dirname "$0")/.."
adb install -r app/build/outputs/apk/debug/app-debug.apk
adb install -r -t app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
adb shell pm grant ing.repo.pawket android.permission.POST_NOTIFICATIONS 2>/dev/null || true
said=$(adb shell am instrument -w "$@" ing.repo.pawket.test/ing.repo.pawket.Check)
echo "$said"
case $said in *result=PASSED*) ;; *) adb logcat -d -s Pawket python.stdout python.stderr AndroidRuntime | tail -60; exit 1 ;; esac
