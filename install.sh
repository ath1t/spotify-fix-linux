#!/usr/bin/env bash
set -euo pipefail

FLATPAK_ID="com.spotify.Client"
FLATPAK_CONFIG_DIR="${HOME}/.var/app/${FLATPAK_ID}/config"
FLATPAK_FLAGS_FILE="${FLATPAK_CONFIG_DIR}/spotify-flags.conf"

APPS_DIR="${HOME}/.local/share/applications"
DEB_SYS_DESKTOP="/usr/share/spotify/spotify.desktop"
DEB_ALT_DESKTOP="/usr/share/applications/spotify.desktop"
DEB_USER_DESKTOP="${APPS_DIR}/spotify.desktop"

SNAP_SYS_DESKTOP="/var/lib/snapd/desktop/applications/spotify_spotify.desktop"
SNAP_USER_DESKTOP="${APPS_DIR}/spotify_spotify.desktop"

GREEN='\033[0;32m'
BLUE='\033[0;34m'
YELLOW='\033[1;33m'
RED='\033[0;31m'
NC='\033[0m'

info()    { echo -e "${BLUE}[INFO]${NC} $1"; }
success() { echo -e "${GREEN}[OK]${NC} $1"; }
warn()    { echo -e "${YELLOW}[WARN]${NC} $1"; }
error()   { echo -e "${RED}[ERROR]${NC} $1"; exit 1; }

refresh_desktop_db() {
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "${APPS_DIR}" 2>/dev/null || true
    fi
}

stop_spotify() {
    if pgrep -f "/spotify" >/dev/null 2>&1; then
        warn "Stopping running Spotify instances so changes take effect..."
        command -v flatpak >/dev/null 2>&1 && flatpak kill "${FLATPAK_ID}" 2>/dev/null || true
        pkill -f "/spotify" 2>/dev/null || true
    fi
}

has_flatpak() {
    command -v flatpak >/dev/null 2>&1 && flatpak info "${FLATPAK_ID}" >/dev/null 2>&1
}

has_snap() {
    command -v snap >/dev/null 2>&1 && snap list spotify >/dev/null 2>&1 && [[ -f "${SNAP_SYS_DESKTOP}" ]]
}

get_deb_desktop() {
    if [[ -f "${DEB_SYS_DESKTOP}" ]]; then
        echo "${DEB_SYS_DESKTOP}"
    elif [[ -f "${DEB_ALT_DESKTOP}" ]]; then
        echo "${DEB_ALT_DESKTOP}"
    else
        echo ""
    fi
}

has_deb() {
    [[ -n "$(get_deb_desktop)" ]] && command -v spotify >/dev/null 2>&1
}

patch_desktop_exec() {
    local src="$1"
    local dst="$2"
    local exec_line="$3"

    mkdir -p "${APPS_DIR}"
    cp "${src}" "${dst}"
    sed -i "s|^Exec=.*|${exec_line}|" "${dst}"
}

install_flatpak() {
    info "[Flatpak] Applying XWayland override for ${FLATPAK_ID}..."
    flatpak override --user \
        --socket=x11 \
        --nosocket=wayland \
        --unset-env=WAYLAND_DISPLAY \
        "${FLATPAK_ID}"

    mkdir -p "${FLATPAK_CONFIG_DIR}"
    printf '%s\n' "--ozone-platform=x11" > "${FLATPAK_FLAGS_FILE}"
    success "[Flatpak] Override and spotify-flags.conf configured."
}

revert_flatpak() {
    info "[Flatpak] Reverting overrides for ${FLATPAK_ID}..."
    flatpak override --user --reset "${FLATPAK_ID}" 2>/dev/null || true
    if [[ -f "${FLATPAK_FLAGS_FILE}" ]]; then
        rm -f "${FLATPAK_FLAGS_FILE}"
        info "[Flatpak] Removed ${FLATPAK_FLAGS_FILE}"
    fi
    success "[Flatpak] Reverted to defaults."
}

install_snap() {
    info "[Snap] Patching user desktop entry..."
    patch_desktop_exec \
        "${SNAP_SYS_DESKTOP}" \
        "${SNAP_USER_DESKTOP}" \
        "Exec=/snap/bin/spotify --ozone-platform=x11 %U"
    refresh_desktop_db
    success "[Snap] Created ${SNAP_USER_DESKTOP}"
}

revert_snap() {
    if [[ -f "${SNAP_USER_DESKTOP}" ]]; then
        rm -f "${SNAP_USER_DESKTOP}"
        refresh_desktop_db
        success "[Snap] Removed ${SNAP_USER_DESKTOP}"
    else
        info "[Snap] No user override found."
    fi
}

install_deb() {
    local src
    src="$(get_deb_desktop)"
    info "[APT/.deb] Patching user desktop entry from ${src}..."
    patch_desktop_exec \
        "${src}" \
        "${DEB_USER_DESKTOP}" \
        "Exec=spotify --enable-features=UseOzonePlatform --ozone-platform=x11 %U"
    refresh_desktop_db
    success "[APT/.deb] Created ${DEB_USER_DESKTOP}"
}

revert_deb() {
    if [[ -f "${DEB_USER_DESKTOP}" ]]; then
        rm -f "${DEB_USER_DESKTOP}"
        refresh_desktop_db
        success "[APT/.deb] Removed ${DEB_USER_DESKTOP}"
    else
        info "[APT/.deb] No user override found."
    fi
}

run_install() {
    local found=0

    if has_flatpak; then
        install_flatpak
        found=$((found + 1))
    fi
    if has_snap; then
        install_snap
        found=$((found + 1))
    fi
    if has_deb; then
        install_deb
        found=$((found + 1))
    fi

    if [[ "${found}" -eq 0 ]]; then
        error "No supported Spotify installation (Flatpak, Snap, or APT/.deb) was detected."
    fi

    stop_spotify
    echo ""
    success "Applied XWayland title bar fix to ${found} Spotify installation(s)."
    info "Relaunch Spotify from your app grid to see the change."
}

run_revert() {
    local reverted=0

    if has_flatpak || [[ -f "${FLATPAK_FLAGS_FILE}" ]]; then
        revert_flatpak
        reverted=$((reverted + 1))
    fi
    if [[ -f "${SNAP_USER_DESKTOP}" ]]; then
        revert_snap
        reverted=$((reverted + 1))
    fi
    if [[ -f "${DEB_USER_DESKTOP}" ]]; then
        revert_deb
        reverted=$((reverted + 1))
    fi

    if [[ "${reverted}" -eq 0 ]]; then
        warn "No overrides found to revert."
    else
        stop_spotify
        echo ""
        success "Reverted ${reverted} Spotify override(s). Restart Spotify to restore defaults."
    fi
}

case "${1:-install}" in
    install|--install|-i)
        run_install
        ;;
    revert|--revert|uninstall|--uninstall|-u)
        run_revert
        ;;
    -h|--help)
        echo "Usage: ./install.sh [install|revert]"
        echo "  install  (default) Auto-detect and fix Flatpak, Snap, and APT/.deb Spotify"
        echo "  revert             Undo all applied Spotify overrides"
        ;;
    *)
        error "Unknown option: $1 (try ./install.sh --help)"
        ;;
esac
