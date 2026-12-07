#!/bin/sh
# Installs a built groupn-linux for the current user, for the GNOME and KDE checklists: the
# binary in ~/.local/bin, the .desktop file (named after the app id, so GNOME matches the
# window to it) with an absolute Exec path, and the app icons in ~/.local/share/icons/hicolor.
# Arguments after the binary go on the Exec line, such as `--agent-socket fake` for runs
# against fake-agent.
# Usage: install-local.sh path/to/groupn-linux [app arguments...]
set -eu

binary=${1:?usage: install-local.sh path/to/groupn-linux [app arguments...]}
shift
here=$(dirname "$0")
bin_dir="$HOME/.local/bin"
apps_dir="$HOME/.local/share/applications"
icons_dir="$HOME/.local/share/icons"

mkdir -p "$bin_dir" "$apps_dir" "$icons_dir"
cp -R "$here/app/data/icons/hicolor" "$icons_dir/"
install -m 0755 "$binary" "$bin_dir/groupn-linux.new"
mv "$bin_dir/groupn-linux.new" "$bin_dir/groupn-linux"
exec_line="$bin_dir/groupn-linux${*:+ $*}"
sed "s|^Exec=.*|Exec=$exec_line|" "$here/app/data/groupn.app.desktop" \
    > "$apps_dir/groupn.app.desktop"
sha256sum "$bin_dir/groupn-linux"
echo "Exec=$exec_line"
