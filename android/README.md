# Pawket for Android

Share a link from any app to **Pawket**, press **Save video** or **Save song**, and it lands in the gallery or the music apps. No computer needed.

- **Works on** Android 10 and newer.
- **One step at a time, always dark:** a link, video or song, saved. It follows the phone’s text size, and speaks English, Spanish and Portuguese.
- **Videos** are MP4, up to 1080p. **Songs** are M4A, the sound as the site has it. Making an MP3 needs FFmpeg, which isn't here.
- **One video or song at a time.** Whole playlists are for the computer version.
- **Stays up to date:** once a day, when opened, it looks for a newer [yt-dlp](https://github.com/yt-dlp/yt-dlp) on PyPI and checks its hash. If the new one doesn't load, it keeps the one it came with.
- **Private addresses are refused,** so a link can't reach your router or other devices.

## How it works

`app/src/main/python/pawket.py` finds the link's files with yt-dlp, which runs in [Chaquopy](https://chaquo.com/chaquopy/)'s Python, and fetches the ones that play everywhere. `Joiner.java` puts picture and sound into one file with Android's own tools. `SaveService.java` keeps a save going while the phone is locked.

## Build and test

You need Java 17, Python 3.11 and the Android SDK (platform 34).

```sh
./gradlew :app:assembleDebug :app:assembleDebugAndroidTest :app:testDebugUnitTest :app:lintDebug
python3.11 -m unittest discover tests   # with yt-dlp installed
sh tests/on_device.sh                   # uses the app on a connected phone
```

The debug build is signed with your own debug key. A build to give out needs a release key, which must never change: phones only accept updates signed with the same one.
