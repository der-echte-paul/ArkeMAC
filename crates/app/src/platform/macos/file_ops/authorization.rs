//! One retry at the failing item. Paths are arguments, never AppleScript source.
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{ShellError, invalid};
use crate::platform::macos::native;

pub(super) fn retry<T>(
    result: Result<T, ShellError>,
    paths: &[&Path],
    authorized: impl FnOnce() -> Result<T, ShellError>,
) -> Result<T, ShellError> {
    match result {
        Err(ShellError::Io(e))
            if e.kind() == io::ErrorKind::PermissionDenied
                && paths.iter().all(|p| {
                    p.is_absolute()
                        && p.file_name().is_some()
                        && p.to_str().is_some()
                        && p.parent().is_some_and(native::local)
                }) =>
        {
            authorized()
        }
        other => other,
    }
}

fn script(source: &str, args: &[&str]) -> Result<String, ShellError> {
    let output = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(source)
        .args(args)
        .output()?;
    if !output.status.success() {
        return Err(
            io::Error::other(String::from_utf8_lossy(&output.stderr).trim().to_owned()).into(),
        );
    }
    let text = String::from_utf8(output.stdout).map_err(|_| invalid())?;
    let reply = text.strip_suffix('\n').unwrap_or(&text);
    if reply == "cancel" {
        return Err(io::Error::from(io::ErrorKind::Interrupted).into());
    }
    reply
        .strip_prefix("ok")
        .map(str::to_owned)
        .ok_or_else(invalid)
}

pub(super) fn trash(path: &Path) -> Result<Option<PathBuf>, ShellError> {
    // Don't coerce a symlink to an AppleScript alias that might resolve its target.
    if path.is_symlink() {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
    }
    let result = script(
        include_str!("trash.applescript"),
        &[path.to_str().ok_or_else(invalid)?],
    )?;
    Ok(Path::new(&result)
        .is_absolute()
        .then(|| PathBuf::from(result)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_local_permission_denial_retries_once() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("item");
        let denied = || Err::<(), _>(io::Error::from(io::ErrorKind::PermissionDenied).into());
        retry(Ok(()), &[&file], || panic!()).unwrap();
        let conflict = Err::<(), _>(io::Error::from(io::ErrorKind::AlreadyExists).into());
        assert!(retry(conflict, &[&file], || panic!()).is_err());
        assert!(retry(denied(), &[Path::new("/")], || panic!()).is_err());
        assert!(retry(denied(), &[Path::new("relative")], || panic!()).is_err());
        retry(denied(), &[&file], || Ok(())).unwrap();
        assert!(retry(denied(), &[&file], denied).is_err());
    }
}
