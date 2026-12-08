#!/bin/sh
# groupn-desktop's postinstall and postremove: the menus see the desktop file and the icons as
# they come and go. A failed refresh only leaves a stale menu, so it never fails the package.
set -e

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache --quiet --force /usr/share/icons/hicolor || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database --quiet /usr/share/applications || true
fi
# KDE keeps its own per-user menu cache, and root cannot rebuild another user's.
if command -v kbuildsycoca6 >/dev/null 2>&1; then
    echo "GrouPN: on KDE Plasma, if the menu shows an old GrouPN icon, run as your user:"
    echo "GrouPN:     kbuildsycoca6 --noincremental"
fi
