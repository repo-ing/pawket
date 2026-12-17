# Written by scripts/release/package_managers.py for each release.
class Pawket < Formula
  desc "Save video and audio from a link as MP4, MP3 and more, on your own computer"
  homepage "https://github.com/repo-ing/pawket"
  version "0.3.6"
  license "MIT"

  depends_on "ffmpeg"
  depends_on "yt-dlp"

  on_macos do
    on_arm do
      url "https://github.com/repo-ing/pawket/releases/download/v0.3.6/pawket-macos-arm64.zip"
      sha256 "06b8b25d0b0ab9b9bb972654def9b3a02ae5b7ee2851975ae42f6f770f2a236d"
    end
    on_intel do
      url "https://github.com/repo-ing/pawket/releases/download/v0.3.6/pawket-macos-x64.zip"
      sha256 "c04bd1d4e024e1eee7b4e5a8e731e9a83de3a1a27177240547400572be4076e7"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/repo-ing/pawket/releases/download/v0.3.6/pawket-linux-x64.zip"
      sha256 "1f7b734cceba63ad1baaa8bde29af886ae5c9aa6d9353c0c9aaf7d1e6bab8e58"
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
