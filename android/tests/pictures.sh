#!/bin/sh
# Pictures of the app on the connected phone or emulator, light and dark.
set -u
cd "$(dirname "$0")/.."
mkdir -p pictures
clip='https://www.w3schools.com/html/mov_bbb.mp4'
for look in no yes; do
    adb shell cmd uimode night $look > /dev/null
    adb shell am force-stop ing.repo.pawket
    adb shell am start -W -n ing.repo.pawket/.MainActivity > /dev/null
    sleep 3
    adb exec-out screencap -p > "pictures/night-$look-1-open.png"
    adb shell "am start -W -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT $clip -n ing.repo.pawket/.MainActivity" > /dev/null
    sleep 2
    adb exec-out screencap -p > "pictures/night-$look-2-shared.png"
    # The first of the two buttons, wherever this screen puts it.
    adb shell uiautomator dump /sdcard/page.xml > /dev/null
    spot=$(adb shell cat /sdcard/page.xml | sed -n 's/.*resource-id="ing.repo.pawket:id\/video"[^>]*bounds="\[\([0-9]*\),\([0-9]*\)\]\[\([0-9]*\),\([0-9]*\)\]".*/\1 \2 \3 \4/p')
    # shellcheck disable=SC2086
    set -- $spot
    [ $# = 4 ] && adb shell input tap $((($1 + $3) / 2)) $((($2 + $4) / 2))
    sleep 12
    adb exec-out screencap -p > "pictures/night-$look-3-saved.png"
done
