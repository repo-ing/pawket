#!/bin/sh
# Pictures of every step on the connected phone or emulator. Android 13 and
# newer can change one app's language, so there it takes them in Spanish too.
set -u
cd "$(dirname "$0")/.."
mkdir -p pictures
clip='https://www.w3schools.com/html/mov_bbb.mp4'

picture() { adb exec-out screencap -p > "pictures/$look-$1.png"; }

# Presses a button by its id, wherever this screen puts it.
press() {
    adb shell uiautomator dump /sdcard/page.xml > /dev/null
    spot=$(adb shell cat /sdcard/page.xml | sed -n "s/.*resource-id=\"ing.repo.pawket:id\/$1\"[^>]*bounds=\"\[\([0-9]*\),\([0-9]*\)\]\[\([0-9]*\),\([0-9]*\)\]\".*/\1 \2 \3 \4/p")
    # shellcheck disable=SC2086
    set -- $spot
    [ $# = 4 ] && adb shell input tap $((($1 + $3) / 2)) $((($2 + $4) / 2))
}

share() {
    adb shell "am start -W -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT '$1' -n ing.repo.pawket/.MainActivity" > /dev/null
    sleep 2
}

steps() {
    adb shell am force-stop ing.repo.pawket
    adb shell am start -W -n ing.repo.pawket/.MainActivity > /dev/null
    sleep 3
    picture 1-paste
    share 'no link here'
    picture 2-not-a-link
    share "$clip"
    picture 3-choose
    press video
    sleep 1
    picture 4-getting
    sleep 12
    picture 5-saved
    press back
    sleep 1
    picture 6-earlier
    share 'https://192.168.1.1/a.mp4'
    press video
    sleep 4
    picture 7-trouble
}

look=english
steps
look=big-text
adb shell settings put system font_scale 1.5
steps
adb shell settings put system font_scale 1.0
if [ "$(adb shell getprop ro.build.version.sdk | tr -d '\r')" -ge 33 ]; then
    look=spanish
    adb shell cmd locale set-app-locales ing.repo.pawket --locales es-MX
    steps
    adb shell cmd locale set-app-locales ing.repo.pawket --locales ''
fi
