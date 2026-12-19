//! Observations of read access. Only an explicit check may initiate a new directory read.
use std::io::{Error, ErrorKind};
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

unsafe extern "C" {
    fn arke_open_privacy(full: bool);
    fn arke_record_folder(index: usize, error: i32);
    fn arke_last_folder_check(index: usize, error: *mut i32) -> u64;
    fn arke_check_folder(index: usize) -> i32;
}

// Same order as folders[] in access.m. Match the directory itself, never a child or alias.
fn folder_index(path: &Path, home: &Path) -> Option<usize> {
    let relative = path.strip_prefix(home).ok()?;
    [
        "Desktop",
        "Documents",
        "Downloads",
        "Pictures",
        "Music",
        "Movies",
    ]
    .iter()
    .position(|name| relative == Path::new(name))
}

pub(crate) fn listed(path: &Path, success: bool) {
    if let Some(index) = folder_index(path, &crate::platform::paths::home()) {
        // A failed listing doesn't distinguish denial from a missing folder.
        // SAFETY: the native store checks bounds and doesn't retain pointers.
        unsafe { arke_record_folder(index, if success { 0 } else { -1 }) };
    }
}

pub(crate) fn open_privacy(full: bool) {
    // SAFETY: invoked from the UI thread with no borrowed data.
    unsafe { arke_open_privacy(full) }
}

pub(crate) fn check(index: usize) {
    // SAFETY: the native worker checks the index and owns the directory handle.
    unsafe { arke_check_folder(index) };
}

pub(crate) fn last_check(index: usize) -> Option<(Result<(), ErrorKind>, String)> {
    let mut error = 0;
    // SAFETY: error is writable for this synchronous defaults lookup.
    let seconds = unsafe { arke_last_folder_check(index, &mut error) };
    if seconds == 0 {
        return None;
    }
    let time = UNIX_EPOCH.checked_add(Duration::from_secs(seconds))?;
    let result = if error == 0 {
        Ok(())
    } else {
        Err(Error::from_raw_os_error(error).kind())
    };
    Some((result, super::dates::full(time).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_personal_folder_itself_counts() {
        let home = Path::new("/Users/test");
        assert_eq!(folder_index(&home.join("Downloads"), home), Some(2));
        for other in [
            "Downloads/nested",
            "Pictures2",
            "/Users/other/Documents",
            "/Applications",
        ] {
            assert_eq!(folder_index(&home.join(other), home), None);
        }
    }
}
