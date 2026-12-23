# Written by scripts/release/package_managers.py for each release.
class Pawket < Formula
  desc "Save video and audio from a link as MP4, MP3 and more, on your own computer"
  homepage "https://github.com/repo-ing/pawket"
  license "MIT"

  depends_on "ffmpeg"
  depends_on "yt-dlp"

  on_macos do
    on_arm do
      url "https://github.com/repo-ing/pawket/releases/download/v0.5.0/pawket-macos-arm64.zip"
      sha256 "d1ca9206b6cfc534430be2380edb57572d9e0376e49cf1dcd767e02b5c75e91c"
    end
    on_intel do
      url "https://github.com/repo-ing/pawket/releases/download/v0.5.0/pawket-macos-x64.zip"
      sha256 "cdafdbb86dd6887a055416b588c25a8a94c65550ab2eed67df0307c3f6215991"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/repo-ing/pawket/releases/download/v0.5.0/pawket-linux-arm64.zip"
      sha256 "cc38b75b643bf2a5d0027fcfee19114129a4b66996d81556965c7cea7c2d0bd4"
    end
    on_intel do
      url "https://github.com/repo-ing/pawket/releases/download/v0.5.0/pawket-linux-x64.zip"
      sha256 "2e07efb5fdb38682f6c38faa9c4a3da2eab776cff1ed5eccf24172337826a2bd"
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
