//! Query the system catalog without maintaining a second file list.
use super::{Found, NotSearchable};
use arke_core::{
    index_query::{NameMatch, Query},
    rank,
};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub(crate) const PROVIDER: &str = if cfg!(windows) {
    "Windows Search"
} else {
    "Spotlight"
};

// Only send literal name fragments to the catalog. Arke checks the full expression locally.
#[cfg(any(windows, target_os = "macos", test))]
fn fragments(q: &Query) -> Vec<String> {
    q.text
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .filter(|s| !s.starts_with('!'))
        .map(|s| s.trim_matches(['\'', '"', '^', '$']))
        .map(str::to_owned)
        .chain(q.globs.iter().map(|g| g.literal_fragment()))
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(any(target_os = "macos", test))]
fn spotlight(q: &Query) -> String {
    let literal = |s: &str| {
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('*', "\\*")
            .replace('?', "\\?")
    };
    let mut clauses: Vec<_> = fragments(q)
        .iter()
        .map(|s| format!(r#"kMDItemFSName == "*{}*"cd"#, literal(s)))
        .collect();
    if let Some((lo, hi)) = q.modified {
        // Spotlight date values are seconds since 2001-01-01 UTC.
        clauses.push(format!(
            "kMDItemFSContentChangeDate >= {}",
            lo.saturating_sub(978307200)
        ));
        if hi != i64::MAX {
            clauses.push(format!(
                "kMDItemFSContentChangeDate < {}",
                hi.saturating_sub(978307200)
            ));
        }
    }
    if !q.ext.is_empty() {
        let terms = q
            .ext
            .iter()
            .map(|s| format!(r#"kMDItemFSName == "*.{}"cd"#, literal(s)))
            .collect::<Vec<_>>();
        clauses.push(format!("({})", terms.join(" || ")));
    }
    if let Some((lo, hi)) = q.size {
        clauses.push(format!("kMDItemFSSize >= {lo}"));
        if hi != u64::MAX {
            clauses.push(format!("kMDItemFSSize <= {hi}"));
        }
    }
    if clauses.is_empty() {
        return r#"kMDItemFSName == "*""#.into();
    }
    clauses.join(" && ")
}

#[cfg(any(windows, test))]
fn windows_sql(q: &Query) -> String {
    let literal = |s: &str| {
        s.replace('\'', "''")
            .replace('[', "[[]")
            .replace('%', "[%]")
            .replace('_', "[_]")
    };
    let mut clauses = vec!["System.ItemUrl LIKE 'file:%'".to_string()];
    clauses.extend(
        fragments(q)
            .iter()
            .map(|s| format!("System.FileName LIKE '%{}%'", literal(s))),
    );
    if !q.ext.is_empty() {
        let terms = q
            .ext
            .iter()
            .map(|s| format!("System.FileName LIKE '%.{}'", literal(s)))
            .collect::<Vec<_>>();
        clauses.push(format!("({})", terms.join(" OR ")));
    }
    if let Some((lo, hi)) = q.size {
        clauses.push(format!("System.Size >= {lo}"));
        if hi != u64::MAX {
            clauses.push(format!("System.Size <= {hi}"));
        }
    }
    format!(
        "SELECT TOP 10000 System.ItemPathDisplay FROM SystemIndex WHERE {} ORDER BY System.DateModified DESC",
        clauses.join(" AND ")
    )
}

#[cfg(target_os = "macos")]
fn command(q: &Query) -> Command {
    let mut cmd = Command::new("/usr/bin/mdfind");
    cmd.arg("-0").arg(spotlight(q));
    cmd
}

#[cfg(windows)]
fn command(q: &Query) -> Command {
    use std::os::windows::process::CommandExt;
    // The script is constant. Search text is never evaluated as PowerShell.
    let mut cmd = Command::new(
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
    );
    cmd.creation_flags(0x0800_0000)
        .env("ARKE_SEARCH_SQL", windows_sql(q))
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$db = New-Object -ComObject ADODB.Connection
$db.Open('Provider=Search.CollatorDSO;Extended Properties=''Application=Windows'';')
$rs = $db.Execute($env:ARKE_SEARCH_SQL)
while (!$rs.EOF) {
    [Console]::Write([string]$rs.Fields.Item(0).Value + [char]0)
    $rs.MoveNext()
}
$rs.Close()
$db.Close()
"#,
        ]);
    cmd
}

#[cfg(not(any(windows, target_os = "macos")))]
fn command(_: &Query) -> Command {
    unreachable!("system provider unavailable")
}

fn paths(q: &Query, cancel: &AtomicBool) -> Result<Vec<PathBuf>, NotSearchable> {
    let mut child = command(q)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| NotSearchable::System)?;
    let stdout = child.stdout.take().ok_or(NotSearchable::System)?;
    let (tx, rx) = flume::bounded(1);
    crate::explorer::spawn_thread("catalog-reader", move || {
        let result = BufReader::new(stdout)
            .split(0)
            .take(10000)
            .map(|bytes| {
                String::from_utf8(bytes?)
                    .map(PathBuf::from)
                    .map_err(std::io::Error::other)
            })
            .collect::<std::io::Result<Vec<_>>>();
        let _ = tx.send(result);
    });
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) || started.elapsed() > Duration::from_secs(15) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if cancel.load(Ordering::Relaxed) {
                NotSearchable::Cancelled
            } else {
                NotSearchable::System
            });
        }
        match rx.recv_timeout(Duration::from_millis(25)) {
            Ok(Ok(paths)) if paths.len() == 10000 => {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(paths);
            }
            Ok(Ok(paths)) if child.wait().is_ok_and(|s| s.success()) => return Ok(paths),
            Err(flume::RecvTimeoutError::Timeout) => continue,
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(NotSearchable::System);
            }
        }
    }
}

pub(super) fn search(
    text: &str,
    limit: usize,
    cancel: &AtomicBool,
    signals: &rank::RankSignals,
) -> Result<Found, NotSearchable> {
    // Coalesce keystrokes before starting a process.
    std::thread::sleep(Duration::from_millis(140));
    if cancel.load(Ordering::Relaxed) {
        return Err(NotSearchable::Cancelled);
    }
    let mut q = Query::parse(text, crate::platform::sys::clock());
    q.names = NameMatch::Exact;
    let paths = paths(&q, cancel)?;
    let mut hits = arke_core::index::catalog_hits(
        &q,
        paths
            .into_iter()
            .filter(|p| p.is_absolute())
            .take_while(|_| !cancel.load(Ordering::Relaxed)),
    );
    if cancel.load(Ordering::Relaxed) {
        return Err(NotSearchable::Cancelled);
    }
    if q.text.is_empty() {
        hits.sort_by_key(|h| std::cmp::Reverse(h.modified));
    }
    Ok(Found {
        exact: rank::merge(hits, Vec::new(), &q, signals, limit),
        similar: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{SearchProvider, Settings};

    #[test]
    fn provider_defaults_and_legacy_index() {
        let mut s = Settings::default();
        let expected = if cfg!(any(windows, target_os = "macos")) {
            SearchProvider::System
        } else {
            SearchProvider::Folders
        };
        assert_eq!(s.search_provider(), expected);
        let old: Settings = serde_json::from_str(r#"{"global_search":true}"#).unwrap();
        assert_eq!(old.search_provider(), SearchProvider::Arke);
        for provider in [SearchProvider::Folders, SearchProvider::Arke, expected] {
            s.set_search_provider(provider);
            let restored: Settings =
                serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
            assert_eq!(restored.search_provider(), provider);
        }
    }

    #[test]
    fn catalog_predicates_escape_input_and_keep_extensions() {
        let q = Query {
            text: "O'Brien_100%".into(),
            ext: vec!["pdf".into(), "doc".into()],
            ..Query::default()
        };
        let sql = windows_sql(&q);
        assert!(sql.contains("LIKE '%O''Brien[_]100[%]%'"));
        assert!(sql.contains("LIKE '%.pdf' OR System.FileName LIKE '%.doc'"));
        let q = Query {
            text: r#"one"two"#.into(),
            ..q
        };
        assert!(spotlight(&q).contains(r#"*one\"two*"#));
        assert!(spotlight(&q).contains("*.pdf"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires an active Spotlight catalog indexing Safari"]
    fn spotlight_finds_safari() {
        let hits = search(
            "Safari.app",
            100,
            &AtomicBool::new(false),
            &super::super::rank_signals(None),
        )
        .unwrap();
        assert!(hits.exact.iter().any(|h| h.path.ends_with("Safari.app")));
    }
}
