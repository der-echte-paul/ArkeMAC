//! Only retry locally denied operations. Paths are arguments, never AppleScript source.
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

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

pub(super) fn trash(paths: &[&Path]) -> Result<Vec<Option<PathBuf>>, ShellError> {
    let args = paths
        .iter()
        .map(|p| {
            // Never allow Finder to resolve a protected symlink to its target.
            if std::fs::symlink_metadata(p)?.is_symlink() {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
            }
            p.to_str().ok_or_else(invalid)
        })
        .collect::<Result<Vec<_>, ShellError>>()?;
    let result = script(include_str!("trash.applescript"), &args)?;
    Ok(trash_destinations(paths, &result))
}

fn trash_destinations(paths: &[&Path], result: &str) -> Vec<Option<PathBuf>> {
    let mut destinations: Vec<PathBuf> = serde_json::from_str(result).unwrap_or_default();
    // Finder may reorder a batch. Never offer Undo for an ambiguous mapping.
    if paths.len() == 1 && destinations.len() == 1 {
        return vec![destinations.pop().filter(|p| p.is_absolute())];
    }
    let mut unique = std::collections::HashMap::new();
    for path in destinations.into_iter().filter(|p| p.is_absolute()) {
        if let Some(name) = path.file_name() {
            unique
                .entry(name.to_owned())
                .and_modify(|v| *v = None)
                .or_insert(Some(path));
        }
    }
    let mut seen = std::collections::HashSet::new();
    for path in paths {
        if let Some(name) = path.file_name()
            && !seen.insert(name)
        {
            unique.remove(name);
        }
    }
    paths
        .iter()
        .map(|p| unique.remove(p.file_name()?).flatten())
        .collect()
}

const AUTHORIZE: &str = include_str!("authorize.applescript");
const TRANSFER: &str = include_str!("transfer.applescript");

/// A private, lazily started AppleScript process for one operation. Only the
/// fixed transfer helper runs with privileges. No credential passes through Arke.
#[derive(Default)]
pub(super) struct Session {
    child: Option<Child>,
    pub(super) count: usize,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            // wait closes stdin, ending the script even on cancellation or error.
            let _ = child.wait();
        }
    }
}

impl Session {
    fn start(script: &str) -> io::Result<Child> {
        Command::new("/usr/bin/osascript")
            .args(["-e", script, "--", TRANSFER])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
    }

    fn request(
        &mut self,
        source: &Path,
        target: &Path,
        verb: &str,
        title: &str,
    ) -> Result<(), ShellError> {
        let prompt = if self.count > 1 {
            let count = rust_i18n::t!("sel.count", count = self.count);
            format!("Arke — {count}\n{title}")
        } else {
            format!("Arke — {title}")
        };
        let payload = serde_json::to_vec(&[
            &prompt,
            verb,
            source.to_str().ok_or_else(invalid)?,
            target.to_str().ok_or_else(invalid)?,
        ])
        .map_err(io::Error::other)?;
        if payload.len() > 99_999_999 {
            return Err(invalid());
        }
        if self.child.is_none() {
            self.child = Some(Self::start(AUTHORIZE)?);
        }
        let child = self.child.as_mut().ok_or_else(invalid)?;
        let input = child.stdin.as_mut().ok_or_else(invalid)?;
        write!(input, "{:08}", payload.len())?;
        input.write_all(&payload)?;
        // One request at a time keeps progress, rollback and cancellation in order.
        let mut line = String::new();
        io::BufReader::new(child.stdout.as_mut().ok_or_else(invalid)?).read_line(&mut line)?;
        let [reply]: [String; 1] = serde_json::from_str(&line).map_err(io::Error::other)?;
        match reply.as_str() {
            "ok" => Ok(()),
            "cancel" => Err(io::Error::from(io::ErrorKind::Interrupted).into()),
            _ => Err(io::Error::other(reply.trim_start_matches("error ").to_owned()).into()),
        }
    }

    pub(super) fn transfer(
        &mut self,
        source: &Path,
        target: &Path,
        moving: bool,
    ) -> Result<(), ShellError> {
        let (verb, title) = if moving {
            (
                "move",
                rust_i18n::t!("elevate.title_move", place = target.display()),
            )
        } else {
            (
                "copy",
                rust_i18n::t!("elevate.title_copy", place = target.display()),
            )
        };
        self.request(
            source,
            target,
            verb,
            &format!("{title}\n{}", source.display()),
        )
    }

    pub(super) fn create(&mut self, target: &Path, folder: bool) -> Result<(), ShellError> {
        // Stage as the current user so the new item is writable by its creator.
        // Moving with FileManager also keeps create_new's exclusive destination.
        let staging = tempfile::tempdir()?;
        let item = staging.path().join("item");
        let parent = target.parent().ok_or_else(invalid)?;
        let title = if folder {
            std::fs::create_dir(&item)?;
            rust_i18n::t!("elevate.title_new_folder", place = parent.display())
        } else {
            std::fs::File::create_new(&item)?;
            rust_i18n::t!("elevate.title_new_file", place = parent.display())
        };
        self.request(
            &item,
            target,
            "move",
            &format!("{title}\n{}", target.display()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_matches_reordered_finder_results_and_skips_ambiguous_names() {
        let paths = ["/one/a", "/one/b", "/one/c", "/two/c"].map(Path::new);
        assert_eq!(
            trash_destinations(&paths, r#"["/Trash/b","/Trash/c","/Trash/a",""]"#),
            [Some("/Trash/a".into()), Some("/Trash/b".into()), None, None]
        );
        assert_eq!(trash_destinations(&paths, "[]"), vec![None; 4]);
    }

    #[test]
    fn one_session_handles_multiple_replies_and_cancellation() {
        // Exercise the real pipe and framing with no authorization or file access.
        let stub = AUTHORIZE.replace(
            "set reply to do shell script cmd with prompt promptText with administrator privileges",
            "if verb is \"cancel\" then error number -128\nset reply to targetPath",
        );
        assert!(!stub.contains("do shell script"));
        let mut session = Session {
            child: Some(Session::start(&stub).unwrap()),
            count: 3,
        };
        let pid = session.child.as_ref().unwrap().id();
        let source = Path::new("/test/名\n'quoted'");
        for verb in ["copy", "move"] {
            session
                .request(source, Path::new("ok"), verb, "Test")
                .unwrap();
            assert_eq!(session.child.as_ref().unwrap().id(), pid);
        }
        let result = session.request(source, Path::new("unused"), "cancel", "Test");
        assert!(matches!(result, Err(ShellError::Io(e)) if e.kind() == io::ErrorKind::Interrupted));
    }

    #[test]
    fn helper_preserves_names_and_never_replaces_existing_items() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("a ' $(echo bad) ü");
        let copy = tmp.path().join("b & c");
        let target = tmp.path().join("destination");
        std::fs::write(&source, "original").unwrap();
        let run = |verb, src: &Path, dst: &Path| {
            script(
                TRANSFER,
                &[verb, src.to_str().unwrap(), dst.to_str().unwrap()],
            )
        };
        run("copy", &source, &copy).unwrap();
        std::fs::write(&source, "changed").unwrap();
        assert!(run("copy", &source, &copy).is_err());
        assert!(run("move", &source, &copy).is_err());
        assert!(run("delete", &source, &copy).is_err());
        run("move", &copy, &target).unwrap();
        assert!(!copy.exists());
        assert_eq!(std::fs::read(&target).unwrap(), b"original");
        assert_eq!(std::fs::read(&source).unwrap(), b"changed");
    }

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
