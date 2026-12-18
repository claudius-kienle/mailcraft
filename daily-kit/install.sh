#!/usr/bin/env bash
# Build the checked-out MailCraft and install it as "MailCraft (daily)" under ~/.local.
set -euo pipefail
kit="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$kit/.." && pwd)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$repo/target-daily}"
command -v pixi >/dev/null || { echo "pixi is needed: https://pixi.sh" >&2; exit 1; }
pixi run --manifest-path "$kit/pixi.toml" bash -c "cd '$repo' && cargo build --locked --release -p mailcraft"
dest="$HOME/.local/opt/mailcraft-daily"
mkdir -p "$dest" "$HOME/.local/bin" "$HOME/.local/share/applications" "$HOME/.local/share/icons/hicolor"
install -m 755 "$CARGO_TARGET_DIR/release/mailcraft" "$dest/mailcraft.new"
mv -f "$dest/mailcraft.new" "$dest/mailcraft"
git -C "$repo" log -1 --format='%h %cd' --date=short > "$dest/BUILT-FROM"
cat > "$HOME/.local/bin/mailcraft-daily" <<'SH'
#!/bin/sh
# MailCraft daily build (daily-kit): calendar and address-book servers switched on.
export MAILCRAFT_DAV=1
exec "$HOME/.local/opt/mailcraft-daily/mailcraft" "$@"
SH
chmod 755 "$HOME/.local/bin/mailcraft-daily"
cp -r "$repo/assets/app-icon/hicolor/." "$HOME/.local/share/icons/hicolor/"
gtk-update-icon-cache -q -t "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
# Named after the window's app id, so the desktop matches the running window to it.
cat > "$HOME/.local/share/applications/io.github.billsecond.mailcraft.desktop" <<DESK
[Desktop Entry]
Type=Application
Name=MailCraft (daily)
Comment=Mail and calendar, own build with CalDAV writing
Exec=$HOME/.local/bin/mailcraft-daily %U
Icon=io.github.billsecond.mailcraft
Terminal=false
Categories=Network;Email;Calendar;
MimeType=message/rfc822;application/mbox;text/calendar;text/vcard;x-scheme-handler/mailto;
StartupWMClass=io.github.billsecond.mailcraft
DESK
update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
echo "installed: $(cat "$dest/BUILT-FROM")"
