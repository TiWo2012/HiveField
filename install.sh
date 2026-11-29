#!/bin/sh
# hiveField installer — downloads and installs a hiveField Terminal release
# from GitHub (https://github.com/TiWo2012/HiveField) into a user-local bin
# directory.
#
# Usage (piped straight into sh, no clone needed):
#
#   curl -fsSL https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.sh | sh
#
# Environment overrides (also honored by the app's built-in updater, see
# src-tauri/src/updater.rs — the two MUST agree on the install location):
#
#   HF_VERSION      release tag to install, e.g. "v0.2.0" or "0.2.0"
#                   (default: the latest release)
#   HF_INSTALL_DIR  directory to install into
#                   (default: $HOME/.local/bin, created if missing)
#
# On Linux the installer also registers a .desktop menu entry (and app
# icon) under $XDG_DATA_HOME (default ~/.local/share) so hiveField shows up
# in the application launcher — see install_desktop_entry(). The project
# icon ships inside this script (install_bundled_icon), so the entry gets a
# real icon even when the release asset is a bare binary or an older release
# without one. On macOS it
# registers a minimal .app bundle in ~/Applications (Launchpad/Spotlight) —
# see install_app_bundle(). Both are best-effort and rewritten on every
# install/update.
#
# Prints where the binary was installed. Exits non-zero on any failure.
set -e

REPO="TiWo2012/HiveField"
BIN_NAME="hivefield"

say() { printf '%s\n' "$*"; }
die() { say "error: $*" >&2; exit 1; }

# Resolve the install directory. Must mirror updater.rs `install_dir()`.
install_dir() {
    if [ -n "${HF_INSTALL_DIR:-}" ]; then
        printf '%s' "$HF_INSTALL_DIR"
    elif [ -n "${HOME:-}" ]; then
        printf '%s' "$HOME/.local/bin"
    else
        die "HOME is not set; set HF_INSTALL_DIR to choose an install location"
    fi
}

# Write the project icon that is bundled inside this script to $1. The blob
# is src-tauri/icons/128x128.png (base64), so no network access or release
# asset is needed; it is the fallback when the release ships no hivefield.png.
# Only used on Linux (the .desktop entry), where `base64 -d` is available.
install_bundled_icon() {
    command -v base64 >/dev/null 2>&1 || return 1
    base64 -d > "$1" <<'HIVEIELD_ICON_PNG'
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
HIVEIELD_ICON_PNG
}

# Linux only: install the app icon (when the release ships one) and write a
# .desktop menu entry so hiveField shows up in the application launcher. The
# entry lives in $XDG_DATA_HOME/applications (default
# $HOME/.local/share/applications) and the icon in the hicolor theme under
# the same data dir — the standard user-local locations, no root needed.
# Best-effort: a failure here must not undo a successful binary install.
# Must mirror updater.rs `register_desktop_entry()` — same paths, same entry.
install_desktop_entry() {
    bin_path="$1"
    stagedir="$2"

    if [ -z "${XDG_DATA_HOME:-}" ] && [ -z "${HOME:-}" ]; then
        return 1
    fi
    if [ -n "${XDG_DATA_HOME:-}" ]; then
        data_home="$XDG_DATA_HOME"
    else
        data_home="$HOME/.local/share"
    fi

    # Prefer the hivefield.png shipped in the release tarball; older releases
    # and bare-binary assets have none, so fall back to the icon bundled in
    # this script. Only if that also fails use a stock terminal icon.
    icon_src=""
    for candidate in "$stagedir/hivefield.png" "$stagedir/128x128.png"; do
        [ -f "$candidate" ] && icon_src="$candidate" && break
    done
    if [ -z "$icon_src" ]; then
        icon_src="$(find "$stagedir" -type f \( -name 'hivefield.png' -o -name '128x128.png' \) 2>/dev/null | head -n1)"
    fi
    icon_dir="$data_home/icons/hicolor/128x128/apps"
    if [ -n "$icon_src" ] && mkdir -p "$icon_dir" && cp "$icon_src" "$icon_dir/hivefield.png"; then
        icon_name="hivefield"
    elif mkdir -p "$icon_dir" && install_bundled_icon "$icon_dir/hivefield.png"; then
        icon_name="hivefield"
    else
        rm -f "$icon_dir/hivefield.png" 2>/dev/null || true
        icon_name="utilities-terminal"
    fi
    if [ "$icon_name" = "hivefield" ]; then
        # Refresh icon caches when the tooling exists (best-effort) so the
        # launcher picks the icon up immediately.
        if command -v gtk-update-icon-cache >/dev/null 2>&1; then
            gtk-update-icon-cache -f -t "$data_home/icons/hicolor" >/dev/null 2>&1 || true
        fi
    fi

    apps_dir="$data_home/applications"
    mkdir -p "$apps_dir" || return 1
    desktop_file="$apps_dir/hivefield.desktop"
    {
        printf '[Desktop Entry]\n'
        printf 'Type=Application\n'
        printf 'Version=1.0\n'
        printf 'Name=hiveField Terminal\n'
        printf 'GenericName=Terminal\n'
        printf 'Comment=A desktop terminal for coding-agent workflows\n'
        printf 'Exec="%s"\n' "$bin_path"
        printf 'Icon=%s\n' "$icon_name"
        printf 'Terminal=false\n'
        printf 'Categories=TerminalEmulator;System;Utility;\n'
        printf 'Keywords=terminal;shell;console;\n'
        printf 'StartupNotify=true\n'
    } > "$desktop_file" || return 1
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$apps_dir" >/dev/null 2>&1 || true
    fi
    say "Registered a desktop menu entry ($desktop_file)"
}

# macOS only: create/refresh a minimal .app bundle in $HOME/Applications so
# hiveField shows up in Launchpad, Spotlight, and Finder's Applications. The
# bundle wraps a copy of the installed binary plus an Info.plist (the
# release tarball optionally ships the icon as hivefield.icns). It is
# rewritten on every install/update so it always runs the current binary.
# Best-effort: a failure here must not undo a successful binary install.
# Must mirror updater.rs `register_app_bundle()` — same paths, same plist.
install_app_bundle() {
    bin_path="$1"
    stagedir="$2"
    version="${3#v}"

    [ -n "${HOME:-}" ] || return 1
    apps_dir="$HOME/Applications"
    app_dir="$apps_dir/hiveField Terminal.app"
    tmp_app="$apps_dir/hiveField Terminal.app.new.$$"

    mkdir -p "$apps_dir" || return 1
    rm -rf "$tmp_app"
    mkdir -p "$tmp_app/Contents/MacOS" "$tmp_app/Contents/Resources" || { rm -rf "$tmp_app"; return 1; }

    cp "$bin_path" "$tmp_app/Contents/MacOS/hivefield" || { rm -rf "$tmp_app"; return 1; }
    chmod +x "$tmp_app/Contents/MacOS/hivefield" 2>/dev/null || true

    # New releases ship hivefield.icns in the tarball; older releases have
    # none, in which case Launchpad shows a generic icon.
    icns=""
    for candidate in "$stagedir/hivefield.icns" "$stagedir/icon.icns"; do
        [ -f "$candidate" ] && icns="$candidate" && break
    done
    if [ -z "$icns" ]; then
        icns="$(find "$stagedir" -type f -name '*.icns' 2>/dev/null | head -n1)"
    fi
    if [ -n "$icns" ]; then
        cp "$icns" "$tmp_app/Contents/Resources/icon.icns" || true
    fi

    # Finder/About show the short version (drop the "-build.N" suffix);
    # CFBundleVersion carries the full tag so Launchpad can tell builds apart.
    short_version="${version%%-build.*}"
    cat > "$tmp_app/Contents/Info.plist" <<EOF || { rm -rf "$tmp_app"; return 1; }
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>hiveField</string>
  <key>CFBundleDisplayName</key>
  <string>hiveField Terminal</string>
  <key>CFBundleIdentifier</key>
  <string>dev.hivefield.terminal</string>
  <key>CFBundleExecutable</key>
  <string>hivefield</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleVersion</key>
  <string>$version</string>
  <key>CFBundleShortVersionString</key>
  <string>$short_version</string>
  <key>LSMinimumSystemVersion</key>
  <string>10.13</string>
</dict>
</plist>
EOF

    # Swap the new bundle in (rename over a non-empty dir fails on unix, so
    # drop the old one first; Launchpad re-indexes ~/Applications).
    rm -rf "$app_dir" && mv "$tmp_app" "$app_dir" || { rm -rf "$tmp_app"; return 1; }
    say "Registered the app in Launchpad ($app_dir)"
}

# Map `uname` output to the OS/arch keys used in release asset names.
detect_platform() {
    os="$(uname -s 2>/dev/null || printf 'unknown')"
    mach="$(uname -m 2>/dev/null || printf 'unknown')"
    case "$os" in
        Linux) os_key="linux" ;;
        Darwin) os_key="macos" ;;
        MINGW*|MSYS*|CYGWIN*) os_key="windows" ;;
        *) die "unsupported OS: $os" ;;
    esac
    case "$mach" in
        x86_64|amd64) arch="x86_64" ;;
        aarch64|arm64) arch="aarch64" ;;
        *) die "unsupported architecture: $mach" ;;
    esac
}

# Resolve the release tag: HF_VERSION override, else the latest release.
resolve_version() {
    if [ -n "${HF_VERSION:-}" ]; then
        version="$HF_VERSION"
        case "$version" in v*) ;; *) version="v$version" ;; esac
        say "Installing hiveField $version"
        return
    fi
    say "Checking GitHub for the latest hiveField release…"
    json="$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest")" \
        || die "failed to query GitHub releases for $REPO"
    version="$(printf '%s' "$json" \
        | grep -o '"tag_name"[[:space:]]*:[[:space:]]*"[^"]*"' | head -n1 \
        | cut -d'"' -f4)"
    [ -n "$version" ] || die "could not determine the latest release version"
    say "Latest release: $version"
}

# Print the SHA-256 digest of a file, using whichever standard tool the host
# provides. Runs on Linux (sha256sum) and macOS (shasum); openssl is a last
# resort. Fails when no hasher is available so verification can never be
# silently skipped.
sha256_file() {
    file="$1"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$file" | cut -d' ' -f1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$file" | cut -d' ' -f1
    elif command -v openssl >/dev/null 2>&1; then
        openssl dgst -sha256 "$file" | sed -E 's/^.*= //'
    else
        return 1
    fi
}

# Verify a downloaded asset against the release's `checksums.txt`. The file is
# generated by .github/workflows/release.yml in `sha256sum` format
# (`<hex>  <name>`), one line per published asset. A missing checksums file,
# a missing entry for the asset, or a digest mismatch is fatal: installers
# must never run an unverified binary (see docs/INFRA_PLAN.md §5). Both the
# built-in updater (updater.rs `verify_checksum`) and install.ps1 implement
# the same contract.
verify_checksum() {
    asset_file="$1"
    asset_name="$2"
    checksums="$tmpdir/checksums.txt"

    say "Verifying SHA-256 checksum for $asset_name…"
    if ! curl -fsSL --max-time 60 \
        "https://github.com/$REPO/releases/download/$version/checksums.txt" \
        -o "$checksums" 2>/dev/null; then
        die "release $version does not publish checksums.txt; refusing to install an unverified binary"
    fi

    expected="$(awk -v name="$asset_name" '
        NF >= 2 {
            file = $2
            sub(/^\*/, "", file)
            if (file == name) {
                print tolower($1)
                exit
            }
        }
    ' "$checksums")"
    [ -n "$expected" ] || die "checksums.txt for release $version has no entry for $asset_name; refusing to install"

    actual="$(sha256_file "$asset_file" | tr 'A-Z' 'a-z')" \
        || die "no SHA-256 tool available (need sha256sum, shasum, or openssl); refusing to install"
    if [ "$actual" != "$expected" ]; then
        die "SHA-256 mismatch for $asset_name (expected $expected, got $actual); refusing to install"
    fi
    say "Checksum verified."
}

# Asset candidates for this platform, in order of preference. Must mirror the
# repo-root `install-assets.json` contract (updater.rs embeds that file) and
# updater.rs `asset_candidates()`: canonical tarball, bare platform binary,
# then the plain `hivefield` binary older releases publish. The names are
# asserted by scripts/install-assets.test.ts.
asset_candidates() {
    if [ "$os_key" = "windows" ]; then
        printf '%s\n' "hivefield-windows-$arch.exe"
        return
    fi
    printf '%s\n' "hivefield-$os_key-$arch.tar.gz"
    printf '%s\n' "hivefield-$os_key-$arch"
    printf '%s\n' "$BIN_NAME"
}

download_and_install() {
    INSTALL_DIR="$(install_dir)"

    tmpdir="$(mktemp -d "${TMPDIR:-/tmp}/hivefield-install.XXXXXX")"
    trap 'rm -rf "$tmpdir"' EXIT INT TERM

    # Try each candidate until one downloads; a failed probe must not abort
    # the whole install (curl -f exits non-zero on 404 and writes nothing).
    asset=""
    for candidate in $(asset_candidates); do
        url="https://github.com/$REPO/releases/download/$version/$candidate"
        if curl -fsSL --max-time 120 "$url" -o "$tmpdir/$candidate" 2>/dev/null; then
            asset="$candidate"
            say "Downloading $candidate…"
            break
        fi
    done
    [ -n "$asset" ] || die "no downloadable asset for $os_key-$arch in release $version"

    # Verify the download against the release's published SHA-256 before it is
    # extracted or installed.
    verify_checksum "$tmpdir/$asset" "$asset"

    # Extract tarballs (the canonical linux/macos asset); a raw binary is
    # used as-is.
    case "$asset" in
        *.tar.gz|*.tgz)
            tar -xzf "$tmpdir/$asset" -C "$tmpdir" || die "failed to extract $asset"
            ;;
    esac

    # Locate the binary — a tarball may nest it in a directory.
    bin=""
    for candidate in "$tmpdir/$BIN_NAME" "$tmpdir/$BIN_NAME.exe"; do
        [ -f "$candidate" ] && bin="$candidate" && break
    done
    if [ -z "$bin" ]; then
        bin="$(find "$tmpdir" -type f \( -name "$BIN_NAME" -o -name "$BIN_NAME.exe" \) | head -n1)"
    fi
    [ -n "$bin" ] || die "release $version does not contain a '$BIN_NAME' binary"

    mkdir -p "$INSTALL_DIR" || die "failed to create $INSTALL_DIR"
    dest="$INSTALL_DIR/$BIN_NAME"
    [ "$os_key" = "windows" ] && dest="$INSTALL_DIR/$BIN_NAME.exe"
    cp "$bin" "$dest" || die "failed to install to $dest"
    chmod +x "$dest" 2>/dev/null || true

    # Linux: register a .desktop menu entry so the app shows up in the
    # application launcher (best-effort, see install_desktop_entry).
    if [ "$os_key" = "linux" ]; then
        install_desktop_entry "$dest" "$tmpdir" || \
            say "warning: could not register a desktop menu entry — hivefield is still installed and runnable"
    fi

    # macOS: register a Launchpad .app bundle (best-effort, see
    # install_app_bundle).
    if [ "$os_key" = "macos" ]; then
        install_app_bundle "$dest" "$tmpdir" "$version" || \
            say "warning: could not register the app in Launchpad — hivefield is still installed and runnable"
    fi

    say ""
    say "Installed hiveField $version to $dest"
    case ":$PATH:" in
        *":$INSTALL_DIR:"*) ;;
        *)
            say "Note: $INSTALL_DIR is not on your PATH — add it with:"
            say "  export PATH=\"$INSTALL_DIR:\$PATH\""
            ;;
    esac
}

detect_platform
resolve_version
download_and_install
