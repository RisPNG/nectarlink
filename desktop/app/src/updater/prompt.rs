// SPDX-License-Identifier: GPL-3.0-or-later
// Additional permission: LICENSES/APP-STORE-EXCEPTION.md

use super::*;

/// Once the new version may be installed: how long until setup has asked this copy to quit, at
/// the latest.
#[cfg(windows)]
const INSTALLER_CLOSES_WITHIN: Duration = Duration::from_secs(3 * 60);

/// The installer with Windows' administrator prompt (no update task). The
/// prompt is for the updater, not the download: a file
/// in a folder this account can change could be swapped between being
/// checked and being run, so it's checked and run only once elevated, from
/// a copy only administrators can change. The download staged here is
/// reused when it matches. As with the task, the new version is tried first,
/// and a failure is said here.
///
/// The installer then asks this copy to quit (`make_way`), and what's started
/// here opens the new version: the installer may run in the administrator's
/// account, and doesn't know this one.
#[cfg(windows)]
pub(super) fn install_with_prompt(update: &Update, _staged: &Path) -> Result<(), String> {
    use crate::platform::elevated;
    let failed = |e: String| {
        tracing::warn!(error = e, "update failed");
        result::count(Outcome::NotStarted);
        tr!("Updater", "The update couldn't be started. Try again.")
    };
    // Other programs of this account can change the updater of a copy that's only its own.
    let updater = if only_me() { Err("it didn't start by itself".into()) } else { working_updater() };
    let exe = match updater {
        Ok(exe) => exe,
        // A virus scanner may have removed or blocked it. Setup brings it back.
        Err(e) => {
            tracing::warn!(error = e, "nothing can install the update; opening the download page");
            result::count(Outcome::NotStarted);
            let _ = crate::platform::shell::open_url(&update.notes_url);
            return Err(tr!(
                "Updater",
                "NectarLink's updater is missing. Install the new version from the download page."
            ));
        }
    };
    let before = result::last_so_far();
    let arguments = format!("{} {}", nectarlink_update::service::ELEVATED_ARG, channel().as_str());
    let process = match elevated::start(&exe, &arguments) {
        Ok(process) => process,
        Err(elevated::Error::Declined) => {
            // The user's own choice: not a failure to count.
            tracing::info!("the administrator prompt was declined");
            return Err(tr!("Updater", "The update couldn't be started. Try again."));
        }
        Err(elevated::Error::Other(e)) => return Err(failed(e)),
    };
    let gone = || process.exit_code().is_some();
    let ready = match trial::wait_and_try(before.as_ref(), None, gone, || ()) {
        Ok(ready) => ready,
        Err(outcome) => {
            tracing::warn!(?outcome, "the elevated update didn't install");
            result::count(outcome);
            return Err(stopped_text(result::stopped(outcome)));
        }
    };
    match hand_over(ready.as_deref(), true) {
        Ok(()) => {}
        Err(NotInstalled::Update(outcome)) => {
            result::count(outcome);
            return Err(stopped_text(result::stopped(outcome)));
        }
        Err(e) => return Err(failed(format!("{e:?}"))),
    }
    // Setup closes this copy, which ends this wait too.
    std::thread::spawn(move || {
        process.wait(INSTALLER_CLOSES_WITHIN);
        cancel_opener();
        let outcome = result::last().map_or(Outcome::Other, |last| last.outcome);
        tracing::warn!(?outcome, "the installer stopped before it closed this copy");
        result::count(outcome);
        crate::bridge::updater::installer_stopped(stopped_text(result::stopped(outcome)));
    });
    Ok(())
}

/// Root-executed shell script that copies a user-staged `.deb` into a
/// root-owned `0700` directory (`/var/cache/nectarlink-update`), verifies its
/// SHA-256 digest as root on the root-owned copy, and only then runs
/// `dpkg -i`. Prevents TOCTOU replacement in the user-writable cache directory.
/// apt waits up to two minutes for another package manager, such as the system's own updates;
/// dnf does by itself, and zypper with `ZYPP_LOCK_TIMEOUT`.
#[cfg(target_os = "linux")]
pub(super) const PRIVILEGED_DEB_INSTALL_SCRIPT: &str = "\
dir=\"/var/cache/nectarlink-update\"\n\
rm -rf -- \"$dir\"\n\
install -d -m 0700 -o 0 -g 0 \"$dir\"\n\
trap 'rm -rf -- \"$dir\"' EXIT\n\
dst=\"$dir/nectarlink-update.deb\"\n\
install -m 0600 -o 0 -g 0 \"$1\" \"$dst\"\n\
printf '%s  %s\\n' \"$2\" \"$dst\" | sha256sum -c --status -\n\
apt-get -o DPkg::Lock::Timeout=120 install -y -- \"$dst\" || dpkg -i -- \"$dst\"\n";

/// Installs the RPM in `$1` with whichever package manager the system has.
/// Its SHA-256 is checked before this runs; release RPMs aren't GPG-signed.
/// zypper also ends with 102 or 103 when it installed it and asks for a restart, and with 106
/// when it installed it and skipped a repository it couldn't reach. After 107 it's in too: a
/// package's own script failed, which needn't be ours.
#[cfg(target_os = "linux")]
macro_rules! rpm_install_command {
    () => {
        "\
if command -v dnf >/dev/null 2>&1; then dnf install -y --nogpgcheck -- \"$1\"; \
elif command -v zypper >/dev/null 2>&1; then ZYPP_LOCK_TIMEOUT=120 zypper --non-interactive install --allow-unsigned-rpm -- \"$1\" \
|| { code=$?; case $code in 102|103|106|107) ;; *) (exit $code) ;; esac; }; \
else rpm -U --replacepkgs -- \"$1\"; fi"
    };
}

#[cfg(all(test, target_os = "linux"))]
pub(super) const RPM_INSTALL_COMMAND: &str = rpm_install_command!();

/// The `.rpm` counterpart of [`PRIVILEGED_DEB_INSTALL_SCRIPT`].
#[cfg(target_os = "linux")]
pub(super) const PRIVILEGED_RPM_INSTALL_SCRIPT: &str = concat!(
    "\
dir=\"/var/cache/nectarlink-update\"\n\
rm -rf -- \"$dir\"\n\
install -d -m 0700 -o 0 -g 0 \"$dir\"\n\
trap 'rm -rf -- \"$dir\"' EXIT\n\
dst=\"$dir/nectarlink-update.rpm\"\n\
install -m 0600 -o 0 -g 0 \"$1\" \"$dst\"\n\
printf '%s  %s\\n' \"$2\" \"$dst\" | sha256sum -c --status -\n\
set -- \"$dst\"\n",
    rpm_install_command!(),
    "\n"
);

#[cfg(target_os = "linux")]
const PRIVILEGED_TAR_INSTALL_SCRIPT: &str = "\
dir=\"/var/cache/nectarlink-update\"\n\
rm -rf -- \"$dir\"\n\
install -d -m 0700 -o 0 -g 0 \"$dir\"\n\
trap 'rm -rf -- \"$dir\"' EXIT\n\
dst=\"$dir/nectarlink-update.tar.gz\"\n\
install -m 0600 -o 0 -g 0 \"$1\" \"$dst\"\n\
printf '%s  %s\\n' \"$2\" \"$dst\" | sha256sum -c --status -\n\
tar -C \"$dir\" -xzf \"$dst\"\n\
set -- \"$dir\"/Nectarlink-*/install.sh\n\
[ -x \"$1\" ] && \"$1\"\n";

/// The path this app was started from, to start the new version from after a
/// package update. Linux adds " (deleted)" once the file there was replaced (by
/// an earlier update while this kept running); the path itself is still right.
#[cfg(target_os = "linux")]
pub(crate) fn installed_exe() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(strip_deleted(exe))
}

#[cfg(target_os = "linux")]
pub(super) fn strip_deleted(exe: std::path::PathBuf) -> std::path::PathBuf {
    use std::os::unix::ffi::OsStrExt;
    let bytes = exe.as_os_str().as_bytes();
    match bytes.strip_suffix(b" (deleted)") {
        Some(path) => std::path::PathBuf::from(std::ffi::OsStr::from_bytes(path)),
        None => exe,
    }
}

/// Starts the new version once this one has quit. If that can't be arranged
/// the app stays open (it would otherwise just disappear) and says the update
/// is in place.
#[cfg(target_os = "linux")]
fn relaunch_after_install(exe: &Path, shown: bool) -> Result<(), String> {
    spawn_relauncher(exe, shown).map_err(|e| {
        tracing::warn!(error = e, "installed, but can't start the new version");
        tr!("Updater", "The update is installed. Restart NectarLink to use it.")
    })
}

/// Puts `staged` in the AppImage's place. The new copy is on disk before it
/// takes the old one's place, or a power cut could leave an empty program.
/// `running` is the file as it was when this copy started: one replaced since
/// is left alone.
#[cfg(target_os = "linux")]
pub(super) fn replace_appimage(
    staged: &Path,
    target: &Path,
    running: &std::fs::Metadata,
) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let parent = target.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    let mut next = tempfile::NamedTempFile::new_in(parent)?;
    std::io::copy(&mut std::fs::File::open(staged)?, &mut next)?;
    next.as_file().set_permissions(std::fs::Permissions::from_mode(0o755))?;
    next.as_file().sync_all()?;
    let now = target.symlink_metadata()?;
    if !now.is_file() || (now.dev(), now.ino()) != (running.dev(), running.ino()) {
        return Err(std::io::Error::other("the running AppImage has been replaced"));
    }
    next.persist(target)?;
    Ok(())
}

/// The AppImage this copy runs from and the file as first seen.
#[cfg(target_os = "linux")]
pub(super) fn running_appimage() -> Option<&'static (PathBuf, std::fs::Metadata)> {
    static IMAGE: std::sync::OnceLock<Option<(PathBuf, std::fs::Metadata)>> = std::sync::OnceLock::new();
    IMAGE
        .get_or_init(|| {
            let path = crate::platform::appimage::own()?;
            let seen = path.symlink_metadata().ok()?;
            Some((path, seen))
        })
        .as_ref()
}

/// Whether trying again can't help: this account may not write there.
#[cfg(target_os = "linux")]
pub(super) fn not_ours_to_change(e: &std::io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem)
}

/// This copy can't install the update, however often it's asked: the release page opens, and
/// this says so.
#[cfg(target_os = "linux")]
fn by_hand(update: &Update, why: &str) -> String {
    tracing::warn!(error = why, "the update has to be installed by hand");
    if let Err(e) = crate::platform::shell::open_url(&update.notes_url) {
        tracing::warn!(error = e, "can't open the release page");
    }
    tr!("Updater", "NectarLink can't install the update by itself here. Download it from the release page.")
}

/// Runs `script` as root with the download and its SHA-256. Without `pkexec`, or a program that
/// asks for the password (some window managers have none), it's the user's to install.
#[cfg(target_os = "linux")]
fn install_as_root(script: &str, staged: &str, update: &Update) -> Result<(), String> {
    use crate::platform::elevated;
    let why = match elevated::run_script(script, &[staged, &update.sha256]) {
        Ok(0) => return Ok(()),
        Ok(code) => format!("the install as root exited with status {code}"),
        Err(elevated::Error::Declined) => "the administrator prompt was declined".into(),
        Err(e) if e.not_authorized() => "the administrator's password wasn't given".into(),
        Err(e) => return Err(by_hand(update, &e.to_string())),
    };
    tracing::warn!(error = why, "update failed");
    Err(tr!("Updater", "The update couldn't be started. Try again."))
}

/// Installs `staged`. A copy this account owns is replaced without asking; anything else needs an
/// administrator, which only an install somebody `asked` for may ask.
#[cfg(target_os = "linux")]
pub(super) fn install_linux(update: &Update, staged: &Path, asked: bool) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let failed = |e: String| {
        tracing::warn!(error = e, "update failed");
        result::count(Outcome::Other);
        tr!("Updater", "The update couldn't be started. Try again.")
    };
    let expected = update.sha256.clone();
    if expected.len() != 64 || !expected.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(StageError::Damaged.for_user());
    }
    if sha256_file(staged).map_err(|e| failed(e.to_string()))? != expected {
        let _ = std::fs::remove_file(staged);
        return Err(StageError::Damaged.for_user());
    }

    let staged_name = staged.file_name().and_then(|s| s.to_str()).unwrap_or_default();
    // Read before installing: once a package replaces the binary, Linux names
    // the running one "<path> (deleted)", which can't be started.
    let mut exe = installed_exe();
    if staged_name.ends_with(".AppImage") {
        let (path, seen) =
            running_appimage().ok_or_else(|| failed("the running AppImage is unavailable".into()))?;
        replace_appimage(staged, path, seen).map_err(|e| {
            if not_ours_to_change(&e) {
                return by_hand(update, &e.to_string());
            }
            tracing::warn!(error = %e, "can't replace the AppImage");
            StageError::Disk(e.to_string()).for_user()
        })?;
        exe = Some(path.clone());
    } else if staged_name.ends_with(".tar.gz")
        && exe.as_ref().is_some_and(|path| {
            let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
            !resolved.starts_with("/opt") && !resolved.starts_with("/usr")
        })
    {
        let dir = prepare_unix_staging_dir().map_err(|e| failed(e.to_string()))?;
        let extract_dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir_in(dir)
            .map_err(|e| failed(e.to_string()))?;
        let status = std::process::Command::new("sh")
            .args([
                "-e",
                "-c",
                "tar -C \"$2\" -xzf \"$1\" && set -- \"$2\"/Nectarlink-*/install.sh && [ -x \"$1\" ] && \"$1\"",
                "sh",
            ])
            .arg(staged)
            .arg(extract_dir.path())
            .stdin(std::process::Stdio::null())
            .status()
            .map_err(|e| failed(e.to_string()))?;
        if !status.success() {
            return Err(failed(format!("user .tar.gz install exited with status {status}")));
        }
    } else {
        if !asked {
            return Err(failed("this update needs permission".into()));
        }
        let script = if staged_name.ends_with(".deb") {
            PRIVILEGED_DEB_INSTALL_SCRIPT
        } else if staged_name.ends_with(".rpm") {
            PRIVILEGED_RPM_INSTALL_SCRIPT
        } else if staged_name.ends_with(".tar.gz") {
            PRIVILEGED_TAR_INSTALL_SCRIPT
        } else {
            return crate::platform::shell::open_url(&update.notes_url).map_err(failed);
        };
        install_as_root(script, &staged.to_string_lossy(), update)?;
    }
    if let Some(exe) = exe {
        relaunch_after_install(&exe, asked)?;
    }
    quit_for_update();
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(super) fn install_with_prompt(_update: &Update, _staged: &Path) -> Result<(), String> {
    Err("Updates are not supported on this platform.".into())
}
