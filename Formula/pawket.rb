# Written by scripts/release/package_managers.py for each release.
class Pawket < Formula
  desc "Save video and audio from a link as MP4, MP3 and more, on your own computer"
  homepage "https://github.com/repo-ing/pawket"
  license "MIT"

  depends_on "ffmpeg"
  depends_on "yt-dlp"

  on_macos do
    on_arm do
      url "https://github.com/repo-ing/pawket/releases/download/v0.4.0/pawket-macos-arm64.zip"
      sha256 "7cc73cc38ffbcc9e34ac2dc2c7593304a340f0cf81faccbe22703325cf03c1c2"
    end
    on_intel do
      url "https://github.com/repo-ing/pawket/releases/download/v0.4.0/pawket-macos-x64.zip"
      sha256 "c6879ba557b5d463052acd2d87783b63c720017c4f29d527dad18442240ee148"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/repo-ing/pawket/releases/download/v0.4.0/pawket-linux-arm64.zip"
      sha256 "34d2e5dc118fb2d1a9324100048f731abbd8b06f3482ccc093bc625d185167a7"
    end
    on_intel do
      url "https://github.com/repo-ing/pawket/releases/download/v0.4.0/pawket-linux-x64.zip"
      sha256 "8d1ef92157a6c3d82bb88db711a9fcce5121fc8ca4db43a3e0cbf8a341d249b7"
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
