//! spotify-fix — Rust rewrite of ath1t/spotify-fix-linux `install.sh`.
//!
//! Behaviour is preserved 1:1 from the Bash original:
//! - auto-detect Flatpak / Snap / APT-.deb Spotify, fix all that are present
//! - Flatpak: `flatpak override --user --socket=x11 --nosocket=wayland
//!   --unset-env=WAYLAND_DISPLAY com.spotify.Client` + `spotify-flags.conf`
//! - Snap / APT: copy the system desktop entry into
//!   `~/.local/share/applications/` with the Exec line forced to XWayland
//! - `revert` undoes every override; running Spotify is stopped after changes
//! - same CLI aliases, messages, colours and exit codes as the script
//!
//! One deliberate safety difference: `stop_spotify` excludes our own PID
//! and our ancestors. The script used `pkill -f /spotify`, which would also
//! match (and kill) this binary — and the shell that launched it — when
//! invoked via a path containing `/spotify` (e.g. `./spotify-fix`).
//! We SIGTERM the same matched PIDs minus ourselves/ancestors.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{exit, Command, Stdio};

const FLATPAK_ID: &str = "com.spotify.Client";

const GREEN: &str = "\x1b[0;32m";
const BLUE: &str = "\x1b[0;34m";
const YELLOW: &str = "\x1b[1;33m";
const RED: &str = "\x1b[0;31m";
const NC: &str = "\x1b[0m";

fn info(msg: &str) {
    println!("{BLUE}[INFO]{NC} {msg}");
}
fn success(msg: &str) {
    println!("{GREEN}[OK]{NC} {msg}");
}
fn warn(msg: &str) {
    println!("{YELLOW}[WARN]{NC} {msg}");
}
fn error(msg: &str) -> ! {
    println!("{RED}[ERROR]{NC} {msg}");
    exit(1)
}

/// All filesystem locations the tool touches. System paths are fields
/// (not constants) so tests can point them at a temp tree.
#[derive(Debug, Clone)]
struct Paths {
    flatpak_config_dir: PathBuf,
    flatpak_flags_file: PathBuf,
    apps_dir: PathBuf,
    deb_sys_desktop: PathBuf,
    deb_alt_desktop: PathBuf,
    deb_user_desktop: PathBuf,
    snap_sys_desktop: PathBuf,
    snap_user_desktop: PathBuf,
}

impl Paths {
    fn from_home(home: &Path) -> Self {
        let flatpak_config_dir = home.join(".var/app").join(FLATPAK_ID).join("config");
        let apps_dir = home.join(".local/share/applications");
        Paths {
            flatpak_flags_file: flatpak_config_dir.join("spotify-flags.conf"),
            flatpak_config_dir,
            deb_sys_desktop: PathBuf::from("/usr/share/spotify/spotify.desktop"),
            deb_alt_desktop: PathBuf::from("/usr/share/applications/spotify.desktop"),
            deb_user_desktop: apps_dir.join("spotify.desktop"),
            snap_sys_desktop: PathBuf::from(
                "/var/lib/snapd/desktop/applications/spotify_spotify.desktop",
            ),
            snap_user_desktop: apps_dir.join("spotify_spotify.desktop"),
            apps_dir,
        }
    }

    /// First existing APT/.deb desktop entry, like `get_deb_desktop`.
    fn deb_desktop(&self) -> Option<PathBuf> {
        if self.deb_sys_desktop.is_file() {
            Some(self.deb_sys_desktop.clone())
        } else if self.deb_alt_desktop.is_file() {
            Some(self.deb_alt_desktop.clone())
        } else {
            None
        }
    }
}

/// `command -v <name>`: an executable file named `name` on `$PATH`.
fn has_command(name: &str) -> bool {
    let Some(path) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&path).any(|dir| is_executable(&dir.join(name)))
}

#[cfg(unix)]
fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}
#[cfg(not(unix))]
fn is_executable(p: &Path) -> bool {
    p.is_file()
}

/// Run a command with output discarded; true iff it exits 0.
/// Mirrors `cmd >/dev/null 2>&1` checks in the script.
fn runs_ok(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Run a command inheriting stdout/stderr; Err on spawn failure or
/// non-zero exit (the script's `set -e` behaviour for these calls).
fn run(program: &str, args: &[&str]) -> Result<(), String> {
    match Command::new(program).args(args).status() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("{program} exited with {s}")),
        Err(e) => Err(format!("failed to run {program}: {e}")),
    }
}

fn has_flatpak() -> bool {
    has_command("flatpak") && runs_ok("flatpak", &["info", FLATPAK_ID])
}

fn has_snap(paths: &Paths) -> bool {
    has_command("snap")
        && runs_ok("snap", &["list", "spotify"])
        && paths.snap_sys_desktop.is_file()
}

fn has_deb(paths: &Paths) -> bool {
    paths.deb_desktop().is_some() && has_command("spotify")
}

fn refresh_desktop_db(paths: &Paths) {
    if has_command("update-desktop-database") {
        let _ = runs_ok(
            "update-desktop-database",
            &[&paths.apps_dir.to_string_lossy()],
        );
    }
}

/// PIDs whose full command line matches `/spotify`, excluding ourselves.
fn spotify_pids() -> Vec<u32> {
    let out = Command::new("pgrep")
        .args(["-f", "/spotify"])
        .stderr(Stdio::null())
        .output();
    let Ok(out) = out else { return Vec::new() };
    if !out.status.success() {
        return Vec::new();
    }
    let excluded = self_and_ancestors();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.trim().parse::<u32>().ok())
        .filter(|pid| !excluded.contains(pid))
        .collect()
}

/// Our PID plus every ancestor PID (via /proc), so we never kill the
/// shell/terminal that launched us if its command line mentions /spotify.
fn self_and_ancestors() -> Vec<u32> {
    let mut pids = vec![std::process::id()];
    let mut cur = std::process::id();
    for _ in 0..64 {
        let Ok(stat) = fs::read_to_string(format!("/proc/{cur}/stat")) else {
            break;
        };
        // comm may contain spaces/parens; ppid is 2nd field after last ')'.
        let Some(rest) = stat.rsplit(')').next() else {
            break;
        };
        let ppid: u32 = match rest.split_whitespace().nth(1).and_then(|f| f.parse().ok()) {
            Some(p) if p > 1 => p,
            _ => break,
        };
        pids.push(ppid);
        cur = ppid;
    }
    pids
}

fn stop_spotify() {
    let pids = spotify_pids();
    if pids.is_empty() {
        return;
    }
    warn("Stopping running Spotify instances so changes take effect...");
    if has_command("flatpak") {
        let _ = runs_ok("flatpak", &["kill", FLATPAK_ID]);
    }
    // SIGTERM, same as `pkill -f /spotify` (minus our own PID, see header).
    let pid_args: Vec<String> = pids.iter().map(|p| p.to_string()).collect();
    let arg_refs: Vec<&str> = pid_args.iter().map(|s| s.as_str()).collect();
    let _ = runs_ok("kill", &arg_refs);
}

/// Replace every `Exec=...` line, like `sed -i "s|^Exec=.*|<exec_line>|"`.
fn patch_exec_content(content: &str, exec_line: &str) -> String {
    let mut out = String::with_capacity(content.len());
    for line in content.split_inclusive('\n') {
        let (text, nl) = match line.strip_suffix('\n') {
            Some(t) => (t, "\n"),
            None => (line, ""),
        };
        if text.starts_with("Exec=") {
            out.push_str(exec_line);
        } else {
            out.push_str(text);
        }
        out.push_str(nl);
    }
    out
}

fn patch_desktop_exec(
    paths: &Paths,
    src: &Path,
    dst: &Path,
    exec_line: &str,
) -> Result<(), String> {
    fs::create_dir_all(&paths.apps_dir)
        .map_err(|e| format!("failed to create {}: {e}", paths.apps_dir.display()))?;
    let content = fs::read_to_string(src)
        .map_err(|e| format!("failed to read {}: {e}", src.display()))?;
    fs::write(dst, patch_exec_content(&content, exec_line))
        .map_err(|e| format!("failed to write {}: {e}", dst.display()))
}

fn install_flatpak(paths: &Paths) -> Result<(), String> {
    info(&format!(
        "[Flatpak] Applying XWayland override for {FLATPAK_ID}..."
    ));
    run(
        "flatpak",
        &[
            "override",
            "--user",
            "--socket=x11",
            "--nosocket=wayland",
            "--unset-env=WAYLAND_DISPLAY",
            FLATPAK_ID,
        ],
    )?;
    fs::create_dir_all(&paths.flatpak_config_dir).map_err(|e| {
        format!(
            "failed to create {}: {e}",
            paths.flatpak_config_dir.display()
        )
    })?;
    fs::write(&paths.flatpak_flags_file, "--ozone-platform=x11\n").map_err(|e| {
        format!(
            "failed to write {}: {e}",
            paths.flatpak_flags_file.display()
        )
    })?;
    success("[Flatpak] Override and spotify-flags.conf configured.");
    Ok(())
}

fn revert_flatpak(paths: &Paths) {
    info(&format!("[Flatpak] Reverting overrides for {FLATPAK_ID}..."));
    let _ = runs_ok(
        "flatpak",
        &["override", "--user", "--reset", FLATPAK_ID],
    );
    if paths.flatpak_flags_file.is_file() {
        let _ = fs::remove_file(&paths.flatpak_flags_file);
        info(&format!(
            "[Flatpak] Removed {}",
            paths.flatpak_flags_file.display()
        ));
    }
    success("[Flatpak] Reverted to defaults.");
}

fn install_snap(paths: &Paths) -> Result<(), String> {
    info("[Snap] Patching user desktop entry...");
    patch_desktop_exec(
        paths,
        &paths.snap_sys_desktop.clone(),
        &paths.snap_user_desktop.clone(),
        "Exec=/snap/bin/spotify --ozone-platform=x11 %U",
    )?;
    refresh_desktop_db(paths);
    success(&format!(
        "[Snap] Created {}",
        paths.snap_user_desktop.display()
    ));
    Ok(())
}

fn revert_snap(paths: &Paths) {
    if paths.snap_user_desktop.is_file() {
        let _ = fs::remove_file(&paths.snap_user_desktop);
        refresh_desktop_db(paths);
        success(&format!(
            "[Snap] Removed {}",
            paths.snap_user_desktop.display()
        ));
    } else {
        info("[Snap] No user override found.");
    }
}

fn install_deb(paths: &Paths) -> Result<(), String> {
    // has_deb() guarantees a desktop entry; fall back defensively.
    let src = paths
        .deb_desktop()
        .ok_or_else(|| "no APT/.deb desktop entry found".to_string())?;
    info(&format!(
        "[APT/.deb] Patching user desktop entry from {}...",
        src.display()
    ));
    patch_desktop_exec(
        paths,
        &src,
        &paths.deb_user_desktop.clone(),
        "Exec=spotify --enable-features=UseOzonePlatform --ozone-platform=x11 %U",
    )?;
    refresh_desktop_db(paths);
    success(&format!(
        "[APT/.deb] Created {}",
        paths.deb_user_desktop.display()
    ));
    Ok(())
}

fn revert_deb(paths: &Paths) {
    if paths.deb_user_desktop.is_file() {
        let _ = fs::remove_file(&paths.deb_user_desktop);
        refresh_desktop_db(paths);
        success(&format!(
            "[APT/.deb] Removed {}",
            paths.deb_user_desktop.display()
        ));
    } else {
        info("[APT/.deb] No user override found.");
    }
}

fn run_install(paths: &Paths) {
    let mut found = 0;
    let mut apply = |result: Result<(), String>| {
        if let Err(e) = result {
            error(&e);
        }
        found += 1;
    };
    if has_flatpak() {
        apply(install_flatpak(paths));
    }
    if has_snap(paths) {
        apply(install_snap(paths));
    }
    if has_deb(paths) {
        apply(install_deb(paths));
    }
    if found == 0 {
        error("No supported Spotify installation (Flatpak, Snap, or APT/.deb) was detected.");
    }
    stop_spotify();
    println!();
    success(&format!(
        "Applied XWayland title bar fix to {found} Spotify installation(s)."
    ));
    info("Relaunch Spotify from your app grid to see the change.");
}

fn run_revert(paths: &Paths) {
    let mut reverted = 0;
    if has_flatpak() || paths.flatpak_flags_file.is_file() {
        revert_flatpak(paths);
        reverted += 1;
    }
    if paths.snap_user_desktop.is_file() {
        revert_snap(paths);
        reverted += 1;
    }
    if paths.deb_user_desktop.is_file() {
        revert_deb(paths);
        reverted += 1;
    }
    if reverted == 0 {
        warn("No overrides found to revert.");
    } else {
        stop_spotify();
        println!();
        success(&format!(
            "Reverted {reverted} Spotify override(s). Restart Spotify to restore defaults."
        ));
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Install,
    Revert,
    Help,
}

/// Parse the first argument exactly like the script's `case "${1:-install}"`
/// (extra arguments are ignored, as in Bash).
fn parse_action(arg: Option<&str>) -> Result<Action, String> {
    match arg.unwrap_or("install") {
        "install" | "--install" | "-i" => Ok(Action::Install),
        "revert" | "--revert" | "uninstall" | "--uninstall" | "-u" => Ok(Action::Revert),
        "-h" | "--help" => Ok(Action::Help),
        other => Err(format!(
            "Unknown option: {other} (try ./install.sh --help)"
        )),
    }
}

fn print_help() {
    println!("Usage: ./install.sh [install|revert]");
    println!("  install  (default) Auto-detect and fix Flatpak, Snap, and APT/.deb Spotify");
    println!("  revert             Undo all applied Spotify overrides");
}

fn main() {
    let arg = env::args().nth(1);
    let action = match parse_action(arg.as_deref()) {
        Ok(a) => a,
        Err(e) => error(&e),
    };
    if action == Action::Help {
        print_help();
        return;
    }
    let Some(home) = env::var_os("HOME").filter(|h| !h.is_empty()) else {
        error("HOME is not set.");
    };
    let paths = Paths::from_home(Path::new(&home));
    match action {
        Action::Install => run_install(&paths),
        Action::Revert => run_revert(&paths),
        Action::Help => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_defaults_to_install() {
        assert_eq!(parse_action(None), Ok(Action::Install));
        for a in ["install", "--install", "-i"] {
            assert_eq!(parse_action(Some(a)), Ok(Action::Install), "{a}");
        }
    }

    #[test]
    fn parse_revert_aliases() {
        for a in ["revert", "--revert", "uninstall", "--uninstall", "-u"] {
            assert_eq!(parse_action(Some(a)), Ok(Action::Revert), "{a}");
        }
    }

    #[test]
    fn parse_help_and_unknown() {
        assert_eq!(parse_action(Some("-h")), Ok(Action::Help));
        assert_eq!(parse_action(Some("--help")), Ok(Action::Help));
        assert_eq!(
            parse_action(Some("bogus")),
            Err("Unknown option: bogus (try ./install.sh --help)".to_string())
        );
        // The script is case-sensitive.
        assert!(parse_action(Some("Install")).is_err());
    }

    #[test]
    fn patch_exec_replaces_all_exec_lines_only() {
        let src = "[Desktop Entry]\nName=Spotify\nExec=spotify %U\nIcon=spotify\n\
                   [Desktop Action play]\nExec=spotify --play\nX-Exec=keep\n";
        let out = patch_exec_content(src, "Exec=/snap/bin/spotify --ozone-platform=x11 %U");
        assert_eq!(
            out,
            "[Desktop Entry]\nName=Spotify\n\
             Exec=/snap/bin/spotify --ozone-platform=x11 %U\nIcon=spotify\n\
             [Desktop Action play]\nExec=/snap/bin/spotify --ozone-platform=x11 %U\nX-Exec=keep\n"
        );
    }

    #[test]
    fn patch_exec_preserves_missing_final_newline() {
        assert_eq!(
            patch_exec_content("Exec=old", "Exec=new %U"),
            "Exec=new %U"
        );
        assert_eq!(patch_exec_content("Name=x", "Exec=new"), "Name=x");
        assert_eq!(patch_exec_content("", "Exec=new"), "");
    }

    #[test]
    fn paths_match_script_layout() {
        let p = Paths::from_home(Path::new("/home/thio"));
        assert_eq!(
            p.flatpak_flags_file,
            PathBuf::from(
                "/home/thio/.var/app/com.spotify.Client/config/spotify-flags.conf"
            )
        );
        assert_eq!(
            p.deb_user_desktop,
            PathBuf::from("/home/thio/.local/share/applications/spotify.desktop")
        );
        assert_eq!(
            p.snap_user_desktop,
            PathBuf::from("/home/thio/.local/share/applications/spotify_spotify.desktop")
        );
        assert_eq!(
            p.snap_sys_desktop,
            PathBuf::from("/var/lib/snapd/desktop/applications/spotify_spotify.desktop")
        );
    }

    #[test]
    fn deb_desktop_prefers_spotify_dir_then_alt() {
        let dir = env::temp_dir().join(format!("sfl-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut p = Paths::from_home(&dir);
        p.deb_sys_desktop = dir.join("sys.desktop");
        p.deb_alt_desktop = dir.join("alt.desktop");
        assert_eq!(p.deb_desktop(), None);
        fs::write(&p.deb_alt_desktop, "x").unwrap();
        assert_eq!(p.deb_desktop(), Some(p.deb_alt_desktop.clone()));
        fs::write(&p.deb_sys_desktop, "x").unwrap();
        assert_eq!(p.deb_desktop(), Some(p.deb_sys_desktop.clone()));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn patch_desktop_exec_writes_user_entry() {
        let dir = env::temp_dir().join(format!("sfl-patch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("spotify.desktop");
        fs::write(&src, "[Desktop Entry]\nExec=spotify %U\n").unwrap();
        let p = Paths::from_home(&dir);
        patch_desktop_exec(
            &p,
            &src,
            &p.deb_user_desktop.clone(),
            "Exec=spotify --enable-features=UseOzonePlatform --ozone-platform=x11 %U",
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(&p.deb_user_desktop).unwrap(),
            "[Desktop Entry]\nExec=spotify --enable-features=UseOzonePlatform --ozone-platform=x11 %U\n"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
