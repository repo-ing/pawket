#!/bin/bash
# Uses Pawket's phone page on a simulated iPhone, from Safari to Photos.
# Needs a Mac with Xcode and an iPhone simulator, FFmpeg, jq, and the internet
# for one small video by the Blender Foundation (CC BY).
#
#   scripts/iphone/simulator/run.sh path/to/pawket results [test ...]
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
pawket=$1
mkdir -p "$2/shots" "$2/pawket"
out=$(cd "$2" && pwd)
shift 2
tests=("$@")
[ ${#tests[@]} -gt 0 ] || tests=(SaveVideo SaveSong HomeScreenIcon Shortcut ToPhotos TextChanges BigText)
clip=https://download.blender.org/durian/trailer/sintel_trailer-480p.mp4
port=4351

# The address a phone on the same Wi-Fi would use: Safari gives a page from
# this computer itself more rights than that.
address=$(ipconfig getifaddr en0 || ipconfig getifaddr en1) || { echo "This Mac isn't on a network"; exit 1; }
PAWKET_PHONE_ADDRESS=$address "$pawket" serve --port $port --output "$out/pawket" > "$out/pawket.log" 2>&1 &
server=$!
sim=
finish() {
  kill -INT $server 2>/dev/null
  [ -z "$sim" ] || xcrun simctl shutdown "$sim" 2>/dev/null
}
trap finish EXIT
for _ in $(seq 50); do curl -fs -o /dev/null http://127.0.0.1:$port/health && break; sleep 0.2; done
token=$(curl -fs http://127.0.0.1:$port/ | sed -n 's/.*pawket-token" content="\([a-z0-9]*\)".*/\1/p')
link=$(curl -fs -H "x-pawket-token: $token" -H 'content-type: application/json' -d '{}' http://127.0.0.1:$port/v1/phone/on | jq -r '.link // empty')
[ -n "$link" ] || { echo "The phone link didn't turn on"; cat "$out/pawket.log"; exit 1; }

# The newest plain iPhone this Xcode has.
sim=$(xcrun simctl list devices available --json | jq -r '
  [.devices | to_entries[] | select(.key | test("iOS")) | {os: (.key | [scan("[0-9]+") | tonumber]), it: .value[]}
    | select(.it.name | test("^iPhone [0-9]+$"))] | sort_by(.os) | last | .it.udid // empty')
[ -n "$sim" ] || { echo "No iPhone simulator here"; xcrun simctl list devices available; exit 1; }
xcrun simctl list devices available | grep "$sim"
xcrun simctl bootstatus "$sim" -b > "$out/boot.log" 2>&1
# A new iPhone is busy with itself at first, too busy to show anything.
settle() {
  local since=$SECONDS start
  for _ in $(seq 20); do
    sleep 10
    start=$SECONDS
    xcrun simctl io "$sim" screenshot "$out/warm.png" > /dev/null 2>&1 && [ $((SECONDS - start)) -lt 3 ] && [ $((SECONDS - since)) -gt 60 ] && break
  done
}
settle
# And Safari takes so long to open the first time that a test gives up on it.
xcrun simctl openurl "$sim" "${link%%#*}health"
settle
echo "Ready after $SECONDS s"
xcrun simctl listapps "$sim" | grep -o 'CFBundleIdentifier = "[^"]*"' | sort -u > "$out/apps.txt"
home=$(xcrun simctl getenv "$sim" HOME)

xcodebuild build-for-testing -quiet -project "$here/Phone.xcodeproj" -scheme PhoneTests \
  -destination "id=$sim" -derivedDataPath "$out/build" 2>&1 | tail -40
[ "${PIPESTATUS[0]}" -eq 0 ] || exit 1

failed=0
for test in "${tests[@]}"; do
  size=large
  case $test in BigText) size=accessibility-extra-extra-extra-large ;; esac
  xcrun simctl ui "$sim" content_size $size
  printf %s "$clip" | xcrun simctl pbcopy "$sim"
  xcrun simctl terminate "$sim" com.apple.mobilesafari 2>/dev/null
  start=$SECONDS
  # While the page is open, for the test that watches it change.
  [ "$test" != TextChanges ] || (sleep 60; xcrun simctl ui "$sim" content_size accessibility-extra-extra-extra-large) &
  TEST_RUNNER_PAWKET_LINK=$link TEST_RUNNER_PAWKET_CLIP=$clip TEST_RUNNER_PAWKET_SHOTS=$out/shots \
    xcodebuild test-without-building -project "$here/Phone.xcodeproj" -scheme PhoneTests \
    -destination "id=$sim" -derivedDataPath "$out/build" -only-testing "PhoneTests/PhoneTests/test$test" \
    -test-timeouts-enabled YES -default-test-execution-time-allowance 600 > "$out/$test.log" 2>&1
  code=$?
  word=passed
  xcrun simctl spawn "$sim" log show --style compact --last "$((SECONDS - start + 5))s" --info \
    --predicate 'process == "Shortcuts" OR process == "siriactionsd" OR process == "BackgroundShortcutRunner"' 2>/dev/null | sed 's/#k=[a-z0-9]*/#k=…/g' | tail -6000 > "$out/$test.phone.log"
  [ $code -eq 0 ] || { word=FAILED; failed=1; }
  echo "$test: $word in $((SECONDS - start)) s"
  grep -h -E 'NOTE: |error: ' "$out/$test.log" | sort -u | sed 's/#k=[a-z0-9]*/#k=…/g; s/^/    /'
  find "$home" \( -name 'sintel*' -o -path '*/Media/DCIM/*' \) -type f -newer "$out/boot.log" 2>/dev/null | while read -r file; do
    about=$(ffmpeg -hide_banner -i "$file" 2>&1 | grep -o -E 'Duration: [0-9:.]+|(Video|Audio): [a-z0-9]+' | tr '\n' ' ')
    echo "    on the phone: $(basename "$(dirname "$file")")/$(basename "$file") $about"
  done
done
rm -rf "$out/build"
exit $failed
