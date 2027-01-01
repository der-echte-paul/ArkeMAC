// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Compute names only. The regular file operation handles execution, undo and PhotoView.
use regex::{NoExpand, RegexBuilder};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

use super::{Row, Target};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Scope {
    #[default]
    Stem,
    Full,
    Extension,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum LetterCase {
    #[default]
    Keep,
    Lower,
    Upper,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent options in the rename dialog"
)]
#[derive(Default, Clone)]
pub(super) struct Rules {
    pub find: String,
    pub replace: String,
    pub scope: Scope,
    pub case: LetterCase,
    pub regex: bool,
    pub sensitive: bool,
    pub first_only: bool,
    pub number: bool,
}

fn split(name: &str, folder: bool, scope: Scope) -> Option<(&str, &str, &str)> {
    let ext = (!folder)
        .then(|| Path::new(name).extension()?.to_str())
        .flatten();
    match (scope, ext) {
        (Scope::Extension, None) => None,
        (Scope::Extension, Some(e)) => Some((&name[..name.len() - e.len()], "", e)),
        (Scope::Stem, Some(e)) => {
            let (stem, suffix) = name.split_at(name.len() - e.len() - 1);
            Some(("", suffix, stem))
        }
        _ => Some(("", "", name)),
    }
}

fn occupied(path: &Path, new: &Path) -> bool {
    if let Err(err) = std::fs::symlink_metadata(new) {
        return err.kind() != std::io::ErrorKind::NotFound;
    }
    // A case-only change on a case-insensitive volume can resolve to the source itself.
    if path.to_string_lossy().to_lowercase() != new.to_string_lossy().to_lowercase() {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(a), Ok(b)) = (path.symlink_metadata(), new.symlink_metadata()) {
            return (a.dev(), a.ino()) != (b.dev(), b.ino()) || (!a.is_dir() && a.nlink() > 1);
        }
        true
    }
    #[cfg(not(unix))]
    {
        // In a Windows directory with per-directory case sensitivity,
        // two distinct entries are possible. Require identical canonical paths.
        !matches!((path.canonicalize(), new.canonicalize()), (Ok(a), Ok(b)) if a == b)
    }
}

impl Rules {
    pub(super) fn preview(
        &self,
        targets: &[Target],
        skip: &HashSet<usize>,
    ) -> Result<Vec<Row>, String> {
        let pattern = if self.regex {
            self.find.clone()
        } else {
            regex::escape(&self.find)
        };
        let re = RegexBuilder::new(&pattern)
            .case_insensitive(!self.sensitive)
            .size_limit(2 << 20)
            .build()
            .map_err(|_err| t!("batch.bad_regex").into_owned())?;
        let limit = usize::from(self.first_only);
        let mut names: HashMap<String, usize> = HashMap::new();
        let mut rows: Vec<Row> = Vec::with_capacity(targets.len());
        let mut serial = 0;
        let folders: HashSet<_> = targets
            .iter()
            .enumerate()
            .filter(|(i, (_, dir))| *dir && !skip.contains(i))
            .map(|(_, (p, _))| p.as_path())
            .collect();
        for (i, (path, folder)) in targets.iter().enumerate() {
            if skip.contains(&i) {
                rows.push(Row::default());
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                rows.push(Row::invalid());
                continue;
            };
            let Some((prefix, suffix, text)) = split(name, *folder, self.scope) else {
                rows.push(Row::default());
                continue;
            };
            if self.find.is_empty() && !self.number && self.case == LetterCase::Keep
                || !re.is_match(text)
            {
                rows.push(Row::default());
                continue;
            }
            let mut changed = if self.find.is_empty() {
                text.to_owned()
            } else if self.regex {
                re.replacen(text, limit, &self.replace).into_owned()
            } else {
                re.replacen(text, limit, NoExpand(&self.replace))
                    .into_owned()
            };
            changed = match self.case {
                LetterCase::Keep => changed,
                LetterCase::Lower => changed.to_lowercase(),
                LetterCase::Upper => changed.to_uppercase(),
            };
            if self.number {
                serial += 1;
                let _ = write!(changed, " ({serial})");
            }
            let prefix = if changed.is_empty() && self.scope == Scope::Extension {
                prefix.strip_suffix('.').unwrap_or(prefix)
            } else {
                prefix
            };
            let new = format!("{prefix}{changed}{suffix}");
            if new == name {
                rows.push(Row::default());
                continue;
            }
            if arke_core::path::validate_file_name(&new).is_err()
                || !path.is_absolute()
                || path.ancestors().skip(1).any(|p| folders.contains(p))
                || path.symlink_metadata().is_err()
            {
                rows.push(Row::invalid());
                continue;
            }
            let to = path.with_file_name(&new);
            let mut item = Row::change(new);
            let key = arke_core::path::key(&to).to_lowercase();
            if let Some(other) = names.insert(key, i) {
                rows[other].conflict();
                item.conflict();
            } else if occupied(path, &to) {
                item.conflict();
            }
            rows.push(item);
        }
        Ok(rows)
    }
}
