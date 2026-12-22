#!/bin/sh
# Builds NORVA and installs it for the current user (no root needed).
#   ./install.sh               install into ~/.local
#   ./install.sh --uninstall   remove it again (your profile is left alone)
set -eu

src=$(cd "$(dirname "$0")" && pwd)
prefix=${PREFIX:-$HOME/.local}
bin=$prefix/bin/norva
desktop=$prefix/share/applications/norva.desktop
icon=$prefix/share/icons/hicolor/scalable/apps/norva.svg

refresh() {
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$prefix/share/applications" || true
    fi
}

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$bin" "$desktop" "$icon"
    refresh
    echo "NORVA removed."
    exit 0
fi

cargo build --release --locked --manifest-path "$src/Cargo.toml"

install -Dm755 "${CARGO_TARGET_DIR:-$src/target}/release/norva" "$bin"
install -Dm644 "$src/assets/norva-logo.svg" "$icon"
mkdir -p "$(dirname "$desktop")"
# The full path, so the menu entry works even if the bin folder is not on PATH.
sed "s|^Exec=norva|Exec=$bin|" "$src/assets/norva.desktop" >"$desktop"
refresh

echo "Installed $bin"
echo "Start NORVA from your application menu. To make it the default browser,"
echo "use Settings > Default browser inside NORVA."
