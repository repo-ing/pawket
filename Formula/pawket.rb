# Written by scripts/release/package_managers.py for each release.
class Pawket < Formula
  desc "Save video and audio from a link as MP4, MP3 and more, on your own computer"
  homepage "https://github.com/repo-ing/pawket"
  license "MIT"

  depends_on "ffmpeg"
  depends_on "yt-dlp"

  on_macos do
    on_arm do
      on_sequoia :or_newer do
        url "https://github.com/repo-ing/pawket/releases/download/v0.6.0/pawket-macos-arm64.zip"
        sha256 "dc08b6605c14435dec377810562f19a34c88cfe9c2bcc6fa5c3f55248239e25b"
      end
      on_sonoma :or_older do
        url "https://github.com/repo-ing/pawket/releases/download/v0.6.0/pawket-macos-arm64-older.zip"
        sha256 "1da46f79a3909d14a9fd1e82513515616d741322363db97b03589760a5e41196"
      end
    end
    on_intel do
      url "https://github.com/repo-ing/pawket/releases/download/v0.6.0/pawket-macos-x64.zip"
      sha256 "0aeec94a54c29c5792beb93066e626ad4096c1a234e20b357d2698518ea50442"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/repo-ing/pawket/releases/download/v0.6.0/pawket-linux-arm64.zip"
      sha256 "4db7688efe17eecf424ee5081e69a2c1c736fd241b8b5de1b9396b28ec9b50e1"
    end
    on_intel do
      url "https://github.com/repo-ing/pawket/releases/download/v0.6.0/pawket-linux-x64.zip"
      sha256 "d3d76d722bc99bdc25138d1a718e72c09bb0fdece14148b217a0a456107bd6a4"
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
