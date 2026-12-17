# Written by scripts/release/package_managers.py for each release.
class Pawket < Formula
  desc "Save video and audio from a link as MP4, MP3 and more, on your own computer"
  homepage "https://github.com/repo-ing/pawket"
  license "MIT"

  depends_on "ffmpeg"
  depends_on "yt-dlp"

  on_macos do
    on_arm do
      url "https://github.com/repo-ing/pawket/releases/download/v0.3.7/pawket-macos-arm64.zip"
      sha256 "4bf21b5d37a74d37df0b973a72ab2b80d5b64a15c28ffc35d1698ae37c7ab6cf"
    end
    on_intel do
      url "https://github.com/repo-ing/pawket/releases/download/v0.3.7/pawket-macos-x64.zip"
      sha256 "108987fb7a3c6788d757423cfc9e1b0428ca6e9e2b5f4d5b351c3d250a1bf09b"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/repo-ing/pawket/releases/download/v0.3.7/pawket-linux-x64.zip"
      sha256 "c49a1ec4abb1f352267475691b62989ba7ab660d0dc743843a97c4088afc516c"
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
