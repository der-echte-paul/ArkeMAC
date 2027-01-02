#!/bin/sh
# Install a trusted local build with ARKE_BUNDLE_PATH=/path/to/arke.tar.gz.
# Use --uninstall to remove the program and keep settings.
set -eu

app_id=io.github.koimsurai.Arke

main() {
    if [ "$(uname -s)" != Linux ]; then
        fail "this installer is for Linux; for Windows see https://gitlab.tomcom.de/paule/Arke/-/packages"
    fi
    [ -n "${HOME:-}" ] || fail "HOME is not set"
    local_dir="$HOME/.local"
    app="$local_dir/arke.app"
    bin_dir="$local_dir/bin"
    data_home="${XDG_DATA_HOME:-$HOME/.local/share}"
    case "$data_home" in /*) ;; *) data_home="$HOME/.local/share" ;; esac
    entry="$data_home/applications/$app_id.desktop"

    case "${1:-}" in
        --uninstall)
            uninstall
            return
            ;;
        "") ;;
        *) fail "unknown option $1 (only --uninstall is supported)" ;;
    esac

    tarball=${ARKE_BUNDLE_PATH:-}
    [ -n "$tarball" ] || fail "set ARKE_BUNDLE_PATH to a trusted local build"
    [ -f "$tarball" ] || fail "$tarball not found"
    mkdir -p "$local_dir"
    # Unpacked next to where it goes, so putting it in place is a rename, not a copy.
    work=$(mktemp -d "$local_dir/.arke-install.XXXXXX")
    trap 'rm -rf "$work"' EXIT INT TERM


    mkdir "$work/unpacked"
    tar -xzf "$tarball" -C "$work/unpacked"
    [ -x "$work/unpacked/arke.app/bin/arke" ] || fail "$tarball has no arke.app/bin/arke"

    # The new copy goes in by two renames; the old one (Arke may be running from it) goes after.
    if [ -e "$app" ]; then
        mv "$app" "$work/previous"
    fi
    if ! mv "$work/unpacked/arke.app" "$app"; then
        [ -e "$work/previous" ] && mv "$work/previous" "$app"
        fail "could not put Arke in $app"
    fi

    mkdir -p "$bin_dir"
    ln -sfn "$app/bin/arke" "$bin_dir/arke"
    install_menu_entry

    if version=$("$app/bin/arke" --version 2>/dev/null); then
        echo "Installed ${version#arke } in $app"
    else
        echo "Installed Arke in $app, but it doesn't start here yet: it needs libraries every" >&2
        echo "desktop has (xcb, xkbcommon, xkbcommon-x11; see" >&2
        echo "https://gitlab.tomcom.de/paule/Arke/-/blob/main/packaging/linux/README.md)." >&2
    fi
    case ":${PATH:-}:" in
        *":$bin_dir:"*) echo "Start it from the application menu, or run: arke" ;;
        *)
            echo "Start it from the application menu, or run: $bin_dir/arke"
            echo "($bin_dir isn't on your PATH; add it there to run plain \`arke\`.)"
            ;;
    esac
}

fail() {
    echo "install.sh: $*" >&2
    exit 1
}

# The menu entry Arke ships (`arke --desktop-entry`, Exec=arke) with the full path to this copy,
# since ~/.local/bin is often not on the PATH a desktop session starts programs with; the icons
# where the icon theme looks for the user's own.
install_menu_entry() {
    for icon in "$app"/share/icons/hicolor/*/apps/"$app_id".*; do
        [ -f "$icon" ] || continue
        relative=${icon#"$app/share/"}
        mkdir -p "$(dirname "$data_home/$relative")"
        cp -f "$icon" "$data_home/$relative"
    done
    mkdir -p "$data_home/applications"
    program=$(exec_word "$app/bin/arke")
    while IFS= read -r line || [ -n "$line" ]; do
        case "$line" in
            "Exec=arke" | "Exec=arke "*) printf 'Exec=%s%s\n' "$program" "${line#Exec=arke}" ;;
            *) printf '%s\n' "$line" ;;
        esac
    done <"$app/share/applications/$app_id.desktop" >"$entry.tmp"
    mv "$entry.tmp" "$entry"
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$data_home/applications" >/dev/null 2>&1 || true
    fi
    refresh_icon_cache
}

# Brings the cache of the user's icons up to date where there is one: a desktop that is running
# reads the icons from it alone, so it doesn't see the ones just copied or removed (#1704). Where
# there is none it reads the folders, and making one here would go stale with the next program's
# icons. `-t`: the user's folder has no index.theme of its own.
refresh_icon_cache() {
    if [ -f "$data_home/icons/hicolor/icon-theme.cache" ] &&
        command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t "$data_home/icons/hicolor" >/dev/null 2>&1 || true
    fi
}

# A path as one word of an Exec line (Desktop Entry spec): quoted when it has a character the
# spec reserves, `%` doubled, and the backslashes of the quoting escaped once more for the file.
exec_word() {
    case "$1" in
        *[!A-Za-z0-9_./+@-]*)
            printf '"%s"' "$(printf '%s' "$1" | sed -e 's/[\\"`$]/\\&/g' -e 's/\\/\\\\/g' -e 's/%/%%/g')"
            ;;
        *) printf '%s' "$1" ;;
    esac
}

uninstall() {
    if [ -L "$bin_dir/arke" ] && [ "$(readlink "$bin_dir/arke")" = "$app/bin/arke" ]; then
        rm -f "$bin_dir/arke"
    fi
    rm -f "$entry"
    rm -f "$data_home"/icons/hicolor/*/apps/"$app_id".*
    rm -rf "$app"
    if command -v update-desktop-database >/dev/null 2>&1 && [ -d "$data_home/applications" ]; then
        update-desktop-database "$data_home/applications" >/dev/null 2>&1 || true
    fi
    refresh_icon_cache
    echo "Removed Arke from $app (your settings in ~/.config/arke stay)"
}

main "$@"
