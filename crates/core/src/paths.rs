//! Where fidget keeps its files on this machine.

use std::path::PathBuf;

/// The folder settings, logs and imported characters share.
///
/// ponytail: with no `dirs::data_dir` (a container, a test with no home) this
/// falls back to `/tmp`, which a reboot wipes. The shipped app always has one;
/// make a launch without it refuse instead if that copy ever matters.
pub fn data_dir() -> PathBuf {
    data_dir_override().unwrap_or_else(|| {
        dirs::data_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("fidget")
    })
}

/// A non-empty `FIDGET_DATA_DIR`, which isolates a verifier run, debug IPC
/// files included. On Windows `home_dir` ignores `USERPROFILE`, so a private
/// `HOME` alone leaves those files in the real profile.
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
