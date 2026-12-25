#!/bin/sh
# Install or update Pawket from its latest GitHub release. Quit Pawket first.
#
#   curl -fsSL https://raw.githubusercontent.com/repo-ing/pawket/main/install.sh | sh
#
# Settings (all optional): PAWKET_REPO (owner/name), PAWKET_INSTALL_DIR,
# PAWKET_BIN_DIR, and PAWKET_ZIP to install a trusted ZIP you already have.
set -eu

repo="${PAWKET_REPO:-repo-ing/pawket}"
install_dir="${PAWKET_INSTALL_DIR:-$HOME/.local/share/pawket}"
bin_dir="${PAWKET_BIN_DIR:-$HOME/.local/bin}"
tmp='' stage='' link_stage='' lock=''
had_install=0 had_link=0 switching=0 complete=0

fail() { printf 'Pawket install: %s\n' "$1" >&2; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || fail "this installer needs '$1'. Please install it and try again."; }
exists() { [ -e "$1" ] || [ -L "$1" ]; }
quote() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }

cleanup() {
  status=$?
  set +e
  trap - 0 HUP INT TERM
  # Keep the backup if even rollback fails; never delete the last working copy.
  keep_stage=0
  if [ "$complete" = 0 ] && [ "$switching" = 1 ]; then
    if [ -d "$stage/previous" ]; then
      if exists "$install_dir" && ! mv "$install_dir" "$stage/failed"; then
        keep_stage=1
      elif ! mv "$stage/previous" "$install_dir"; then
        keep_stage=1
      fi
      if [ "$keep_stage" = 1 ]; then
        printf 'Pawket install: rollback needs help. Your previous install is preserved at %s/previous\n' "$stage" >&2
      fi
    elif [ "$had_install" = 0 ] && [ ! -d "$stage/new" ] && exists "$install_dir"; then
      mv "$install_dir" "$stage/failed" || keep_stage=1
    fi
    if [ "$had_link" = 0 ] && [ -L "$bin_dir/pawket" ] &&
       [ "$(readlink "$bin_dir/pawket")" = "$install_dir/pawket" ]; then
      rm -f "$bin_dir/pawket"
    fi
  fi
  [ -z "$link_stage" ] || rm -rf "$link_stage"
  [ -z "$stage" ] || [ "$keep_stage" = 1 ] || rm -rf "$stage"
  [ -z "$tmp" ] || rm -rf "$tmp"
  [ -z "$lock" ] || rmdir "$lock"
  exit "$status"
}
trap cleanup 0
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) platform=macos-arm64 ;;
  Darwin-x86_64) platform=macos-x64 ;;
  Linux-x86_64 | Linux-amd64) platform=linux-x64 ;;
  Linux-aarch64 | Linux-arm64) platform=linux-arm64 ;;
  *) fail "there's no ready-made build for $(uname -s) $(uname -m) yet. Build from source: https://github.com/$repo#build-from-source" ;;
esac
# The program for M chips needs macOS 15. Older systems get their own build.
if [ "$platform" = macos-arm64 ]; then
  system=$(sw_vers -productVersion 2>/dev/null) || system=''
  system=${system%%.*}
  case "$system" in
    '' | *[!0-9]*) ;;
    *) [ "$system" -ge 15 ] || platform=macos-arm64-older ;;
  esac
fi
need unzip
need readlink

# Resolve parent directories, but do not follow a symlink at the install itself.
case "$install_dir" in /*) ;; *) install_dir="$(pwd -P)/$install_dir" ;; esac
case "$bin_dir" in /*) ;; *) bin_dir="$(pwd -P)/$bin_dir" ;; esac
while [ "${install_dir%/}" != "$install_dir" ]; do install_dir=${install_dir%/}; done
case "${install_dir##*/}" in '' | . | ..) fail "choose a dedicated PAWKET_INSTALL_DIR folder." ;; esac
mkdir -p "$(dirname "$install_dir")" "$bin_dir"
install_parent=$(CDPATH='' cd -P "$(dirname "$install_dir")" && pwd -P)
install_dir="$install_parent/${install_dir##*/}"
bin_dir=$(CDPATH='' cd -P "$bin_dir" && pwd -P)
case "$bin_dir/" in "$install_dir/"*) fail "PAWKET_BIN_DIR must be outside PAWKET_INSTALL_DIR." ;; esac

lock_path="$install_parent/.${install_dir##*/}.install-lock"
mkdir "$lock_path" 2>/dev/null || fail "another install may be running. If it stopped, remove the empty lock folder: $lock_path"
lock=$lock_path

# A managed link must point directly to this install, including relative links.
managed_link() {
  [ -L "$bin_dir/pawket" ] || return 1
  target=$(readlink "$bin_dir/pawket") || return 1
  case "$target" in /*) ;; *) target="$bin_dir/$target" ;; esac
  target_parent=$(CDPATH='' cd -P "$(dirname "$target")" 2>/dev/null && pwd -P) || return 1
  [ "$target_parent/${target##*/}" = "$install_dir/pawket" ]
}

if exists "$install_dir"; then
  if ! { [ -d "$install_dir" ] && [ ! -L "$install_dir" ] &&
    [ -f "$install_dir/pawket" ] && [ ! -L "$install_dir/pawket" ] &&
    [ -x "$install_dir/pawket" ] && [ -f "$install_dir/START.md" ]; }; then
    fail "$install_dir exists and isn't a Pawket install. Set PAWKET_INSTALL_DIR to another folder."
  fi
  [ ! -L "$install_dir/.pawket-install" ] || fail "the install marker is a symbolic link; nothing was replaced."
  # Accept old installer versions, which had no marker, only with their link.
  if [ ! -f "$install_dir/.pawket-install" ] ||
     [ "$(cat "$install_dir/.pawket-install")" != 'pawket-installer-v1' ]; then
    managed_link || fail "$install_dir isn't an installer-managed Pawket folder. Set PAWKET_INSTALL_DIR to another folder."
  fi
  had_install=1
fi
if exists "$bin_dir/pawket"; then
  if [ "$had_install" != 1 ] || ! managed_link; then
    fail "$bin_dir/pawket already exists and isn't this Pawket install's link. Set PAWKET_BIN_DIR to another folder."
  fi
  had_link=1
fi

tmp=$(mktemp -d)
zip="pawket-$platform.zip"
if [ -n "${PAWKET_ZIP:-}" ]; then
  cp "$PAWKET_ZIP" "$tmp/$zip" || fail "couldn't read PAWKET_ZIP: $PAWKET_ZIP"
else
  need curl
  base="https://github.com/$repo/releases/latest/download"
  printf 'Downloading %s…\n' "$zip"
  curl -fsSL "$base/$zip" -o "$tmp/$zip" || fail "couldn't download $base/$zip"
  curl -fsSL "$base/SHA256SUMS" -o "$tmp/SHA256SUMS" || fail "couldn't download the checksums"
  expected=$(awk -v name="$zip" '$2 == name { print $1 }' "$tmp/SHA256SUMS")
  if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "$tmp/$zip" | awk '{ print $1 }')
  else
    need shasum
    actual=$(shasum -a 256 "$tmp/$zip" | awk '{ print $1 }')
  fi
  if [ -z "$expected" ] || [ "$expected" != "$actual" ]; then
    fail "the download didn't match its checksum, so nothing was installed."
  fi
fi

unzip -q "$tmp/$zip" -d "$tmp/unpacked" || fail "couldn't unpack the ZIP; your current install is unchanged."
package="$tmp/unpacked/Pawket"
if ! { [ -f "$package/pawket" ] && [ ! -L "$package/pawket" ] &&
  [ -x "$package/pawket" ] && [ -f "$package/START.md" ]; }; then
  fail "the ZIP doesn't contain a complete Pawket program."
fi
[ -z "$(find "$package" -type l -print)" ] || fail "the ZIP contains unexpected symbolic links."

# Stage beside the destination so both renames stay on the same filesystem.
# Preserve extra files: the portable Linux launcher can store history and
# downloads in this very directory. Copying must finish before touching it.
stage=$(mktemp -d "$install_parent/.pawket-install.XXXXXX")
mkdir "$stage/new"
if [ "$had_install" = 1 ]; then
  cp -pR "$install_dir/." "$stage/new/" || fail "couldn't stage the update; your current install is unchanged."
fi

# Copy release files without following old links into a user's data elsewhere.
overlay() {
  for source in "$1/"* "$1/".[!.]* "$1/"..?*; do
    exists "$source" || continue
    destination="$2/${source##*/}"
    [ ! -L "$destination" ] || fail "a release file would replace a symbolic link: $destination"
    if [ -d "$source" ]; then
      mkdir -p "$destination" || fail "a release folder conflicts with an existing file."
      # A subshell gives recursive calls their own source/destination variables.
      (overlay "$source" "$destination")
    else
      [ ! -d "$destination" ] || fail "a release file conflicts with an existing folder."
      cp -p "$source" "$destination" || fail "couldn't stage the new release."
    fi
  done
}
overlay "$package" "$stage/new"
printf 'pawket-installer-v1\n' > "$stage/new/.pawket-install"
# Test on the destination filesystem: a system's /tmp may disallow execution.
version=$("$stage/new/pawket" --version) || fail "the downloaded program couldn't start; your current install is unchanged."
case "$version" in 'pawket '*) ;; *) fail "the ZIP doesn't contain a recognizable Pawket program." ;; esac
link_stage=$(mktemp -d "$bin_dir/.pawket-link.XXXXXX")
ln -s "$install_dir/pawket" "$link_stage/pawket"

# Check again before replacing anything, in case the destination changed.
if [ "$had_link" = 1 ]; then
  managed_link || fail "the pawket link changed during installation; nothing was replaced."
else
  ! exists "$bin_dir/pawket" || fail "a pawket executable appeared during installation; nothing was replaced."
fi
switching=1
if [ "$had_install" = 1 ]; then
  mv "$install_dir" "$stage/previous" || fail "couldn't prepare the update."
fi
mv "$stage/new" "$install_dir" || fail "couldn't install the new release; restoring the previous install."
mv -f "$link_stage/pawket" "$bin_dir/pawket" || fail "couldn't install the command link; restoring the previous install."
complete=1

printf '\nPawket is installed: %s\n' "$bin_dir/pawket"
# shellcheck disable=SC2016 # The hint prints $PATH for the user's shell to expand.
case ":${PATH:-}:" in
  *":$bin_dir:"*) ;;
  *) printf 'Add it to your PATH:  export PATH='; quote "$bin_dir"; printf ':"$PATH"\n' ;;
esac
printf '\nStart it:   '; quote "$bin_dir/pawket"; printf ' serve --open\n'
cat <<'NEXT'

For HLS links, SoundCloud, MP3, WAV and FLAC, also install FFmpeg. For YouTube,
TikTok and playlists, add yt-dlp. Pawket finds them on its own.
  macOS:   brew install ffmpeg yt-dlp deno
  Linux:   your package manager's ffmpeg, plus yt-dlp (pipx install yt-dlp)

To update, quit Pawket and run this installer again with the same settings.
NEXT
