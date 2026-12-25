# spotify-fix-linux

Fix Spotify's broken title bar / window decorations on Linux Wayland by forcing it to run through XWayland.

On Wayland sessions (GNOME, KDE Plasma, Hyprland, etc.) the Spotify desktop client — an Electron/Chromium app — can render with a missing, doubled, or unusable native title bar. This tool auto-detects how Spotify is installed and applies the XWayland workaround for that package format. No system files are modified: everything is a per-user override you can undo with one command.

**Supported installs**

- **Flatpak** (`com.spotify.Client`)
- **Snap** (`spotify`)
- **APT / .deb** (Spotify's official Debian/Ubuntu package)

If more than one is installed, all of them are fixed in one run.

## Install

### From source (Rust)

```bash
git clone https://github.com/ath1t/spotify-fix-linux.git
cd spotify-fix-linux
cargo build --release
./target/release/spotify-fix
```

Or install the binary into `~/.cargo/bin`:

```bash
cargo install --path .
spotify-fix
```

### Legacy Bash script

The original single-file `install.sh` is kept in the repo and behaves identically:

```bash
./install.sh
```

> ⚠️ **Caution:** the tool stops any running Spotify instances so the changes take effect. Save anything you need in Spotify (e.g. an unsaved playlist edit) before running it.

Then relaunch Spotify from your app grid.

## Revert

Undo every override:

```bash
spotify-fix revert
# or: ./install.sh revert
```

Restart Spotify afterwards to return to the default (native Wayland) behaviour.

## How it works

Spotify is Chromium-based, so it accepts Chromium's Ozone platform flags. Forcing `--ozone-platform=x11` makes it run as an X11 client through XWayland, where the compositor/window manager draws a normal title bar again. The flag is delivered differently per package format:

### Flatpak

```bash
flatpak override --user \
  --socket=x11 \
  --nosocket=wayland \
  --unset-env=WAYLAND_DISPLAY \
  com.spotify.Client
```

plus `~/.var/app/com.spotify.Client/config/spotify-flags.conf` containing `--ozone-platform=x11`, which the Flatpak wrapper reads on launch.

Revert resets the user override (`flatpak override --user --reset`) and removes the flags file.

### Snap

Copies the Snap desktop entry to `~/.local/share/applications/spotify_spotify.desktop` (user entries shadow system ones) with the Exec line changed to:

```ini
Exec=/snap/bin/spotify --ozone-platform=x11 %U
```

Revert deletes that user desktop entry.

### APT / .deb

Copies the package desktop entry (`/usr/share/spotify/spotify.desktop` or `/usr/share/applications/spotify.desktop`) to `~/.local/share/applications/spotify.desktop` with:

```ini
Exec=spotify --enable-features=UseOzonePlatform --ozone-platform=x11 %U
```

Revert deletes that user desktop entry.

After patching a desktop entry, the desktop database is refreshed (`update-desktop-database`) when available, and running Spotify instances are stopped so the next launch picks up the change.

## Requirements

- Linux with a Wayland session and XWayland available (standard on GNOME/KDE; most compositors ship it)
- Rust toolchain to build from source (no runtime dependencies; zero crate dependencies), or Bash for the legacy script
- Spotify installed via Flatpak, Snap, or APT/.deb
- No root/sudo needed — all changes are per-user

## Usage

```text
spotify-fix [install|revert]
  install  (default) Auto-detect and fix Flatpak, Snap, and APT/.deb Spotify
  revert             Undo all applied Spotify overrides
```

Aliases: `--install`/`-i`, `--revert`/`uninstall`/`--uninstall`/`-u`, `-h`/`--help`.

## Notes

- Running through XWayland can slightly change scaling behaviour on fractional-scaling setups; if Spotify looks blurry, that's the usual XWayland trade-off. Revert any time.
- Package updates won't remove the fix: Flatpak overrides and user desktop entries persist across updates.
- If Spotify one day fixes its native Wayland title bar, just run `spotify-fix revert`.

## License

MIT — see [LICENSE](LICENSE).

---

*Not affiliated with, endorsed by, or sponsored by Spotify AB. "Spotify" is a trademark of Spotify AB. This is an unofficial community workaround.*
