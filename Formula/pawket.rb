# Written by scripts/release/package_managers.py for each release.
class Pawket < Formula
  desc "Save video and audio from a link as MP4, MP3 and more, on your own computer"
  homepage "https://github.com/repo-ing/pawket"
  license "MIT"

  depends_on "ffmpeg"
  depends_on "yt-dlp"

  on_macos do
    on_arm do
      url "https://github.com/repo-ing/pawket/releases/download/v0.3.8/pawket-macos-arm64.zip"
      sha256 "a57a891bcdfa30d1eafcba4a8e497ecbda0f195e643b60c84633da9a24a43313"
    end
    on_intel do
      url "https://github.com/repo-ing/pawket/releases/download/v0.3.8/pawket-macos-x64.zip"
      sha256 "53540ea6a5b33b85c93ac04e0308d984ef49bfea15ae7ea8c66ab0e16a9a1fdd"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/repo-ing/pawket/releases/download/v0.3.8/pawket-linux-arm64.zip"
      sha256 "49c4c09248657bc278a12e4224c060020073f68ba23aa21a475973aeac80488a"
    end
    on_intel do
      url "https://github.com/repo-ing/pawket/releases/download/v0.3.8/pawket-linux-x64.zip"
      sha256 "a71dfaf6ed7f586ac5c57f4650d035a934abbf6e964cea40a7e96f142100afae"
    end
  end

  def install
    bin.install "pawket"
    pkgshare.install "extension"
    doc.install "START.md"
  end

  def caveats
    <<~EOS
      Open Pawket in your browser:  pawket serve --open
      Save from the command line:   pawket get URL --format mp3
      The Chrome extension is in #{opt_pkgshare}/extension (Load unpacked).
    EOS
  end

  test do
    assert_match "pawket #{version}", shell_output("#{bin}/pawket --version")
  end
end
