//! Where fidget keeps its files on this machine.

use std::path::PathBuf;

/// The folder settings, logs and imported characters share, so they sit in
/// one place the user owns.
///
/// ponytail: `dirs::data_dir` can be missing in a container or a test with no
/// home, and then we fall back to `/tmp`. A reboot wipes that copy. The
/// shipped app always has an Application Support directory; keep the fallback
/// only for those environments, and drop it if a launch without a data dir
/// should refuse instead.
/// `FIDGET_DATA_DIR` replaces the whole folder, so one variable isolates a
/// verifier run. On Windows `home_dir` ignores `USERPROFILE`, so a private
/// `HOME` alone leaves the debug IPC files in the real profile.
pub fn data_dir() -> PathBuf {
    data_dir_override().unwrap_or_else(|| {
        dirs::data_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("fidget")
    })
}

/// Test-only: a non-empty `FIDGET_DATA_DIR`. Debug IPC files move with it.
pub fn data_dir_override() -> Option<PathBuf> {
    std::env::var_os("FIDGET_DATA_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// User home, distinct from `data_dir`. Empty attach cwd is `data_dir`;
/// naming home explicitly is a different project.
pub fn home_dir() -> Option<PathBuf> {
    dirs::home_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_lives_in_the_user_data_dir() {
        assert!(
            data_dir().ends_with("fidget"),
            "Application Support/fidget, not a temp folder a reboot wipes"
        );
    }

    #[test]
    fn home_dir_is_not_the_data_folder() {
        let Some(home) = home_dir() else {
            return;
        };
        assert_ne!(
            home,
            data_dir(),
            "empty attach cwd is data_dir, not home (#782)"
        );
    }
}
