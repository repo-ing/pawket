#!/bin/sh
# Starts an emulator with the given Android version and waits until it is ready.
set -eu
cd "$(dirname "$0")/.."
image="system-images;android-$1;google_apis;x86_64"
tools="$ANDROID_HOME/cmdline-tools/latest/bin"
adb="$ANDROID_HOME/platform-tools/adb"
# The tool that makes it and the emulator disagree about where it goes.
export ANDROID_AVD_HOME="$HOME/.android/avd"
mkdir -p "$ANDROID_AVD_HOME"
df -h / | tail -1
yes 2> /dev/null | "$tools/sdkmanager" "$image" emulator platform-tools > /dev/null
echo no | "$tools/avdmanager" create avd --force --name phone --device pixel_6 --package "$image" > /dev/null
nohup "$ANDROID_HOME/emulator/emulator" -avd phone -no-window -no-audio -no-boot-anim -no-snapshot \
    -gpu swiftshader_indirect -partition-size 4096 > emulator.log 2>&1 &
emulator=$!
tries=0
until [ "$("$adb" shell getprop sys.boot_completed 2> /dev/null | tr -d '\r')" = 1 ]; do
    tries=$((tries + 1))
    if [ $tries -gt 150 ] || ! kill -0 $emulator 2> /dev/null; then
        tail -40 emulator.log
        exit 1
    fi
    sleep 2
done
"$adb" shell input keyevent 82
echo "ready after $tries tries"
