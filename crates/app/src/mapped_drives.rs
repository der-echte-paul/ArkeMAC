// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Windows drive letters are reusable. Keep the UNC target as the identity of
//! a saved share and check it again on the worker before changing a mapping.

use std::path::{Path, PathBuf};

use crate::explorer::Services;
use crate::settings::{Settings, SettingsStore};
use crate::shell::{NetConnect, NetError, Place, PlaceKind, Shell, ShellError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mapping {
    pub(crate) share: PathBuf,
    pub(crate) letter: char,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Save,
    Disconnect,
    Reconnect,
    /// Remove the Windows mapping and the Arke entry.
    Remove,
    /// Only an entry in Arke remains.
    Forget,
}

impl Action {
    pub(crate) const fn icon(self) -> crate::assets::Icon {
        use crate::assets::Icon;
        match self {
            Self::Save => Icon::Plus,
            Self::Disconnect => Icon::Power,
            Self::Reconnect => Icon::Link,
            Self::Remove | Self::Forget => Icon::Close,
        }
    }
}

fn same(a: &Path, b: &Path) -> bool {
    arke_core::path::same(a, b) || a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

impl Mapping {
    fn new(letter: char, share: &Path) -> Option<Self> {
        let unc = share.to_str()?.strip_prefix(r"\\")?;
        let (server, folder) = unc.split_once('\\')?;
        if !letter.is_ascii_alphabetic()
            || server.is_empty()
            || matches!(server, "." | "?")
            || folder.trim_matches('\\').is_empty()
            || unc.contains(['/', '\0'])
        {
            return None;
        }
        Some(Self {
            share: share.to_owned(),
            letter: letter.to_ascii_uppercase(),
        })
    }

    pub(crate) fn root(&self) -> PathBuf {
        format!(r"{}:\", self.letter).into()
    }

    pub(crate) fn label(&self) -> String {
        format!(
            "{} ({}:)",
            crate::place_names::share_label(&self.share),
            self.letter
        )
    }

    /// The drive look worker reads the local mapping table. Shortcuts to UNC
    /// paths are not mapped letters and must never be disconnected by name.
    pub(crate) fn read(shell: &dyn Shell, root: &Path) -> Option<Self> {
        let [letter, b':', b'\\'] = *root.to_str()?.as_bytes() else {
            return None;
        };
        let target = shell.net_probe()?.unc(root)?;
        Self::new(char::from(letter), &target)
    }

    pub(crate) fn saved(&self, settings: &Settings) -> bool {
        settings
            .windows_drives
            .iter()
            .any(|(share, letter)| *letter == self.letter && same(share, &self.share))
    }

    pub(crate) fn remember(
        &self,
        store: &mut SettingsStore,
        action: Action,
        cx: &mut gpui::Context<SettingsStore>,
    ) {
        store
            .disconnected_drives
            .retain(|d| !same(&d.share, &self.share));
        match action {
            Action::Disconnect | Action::Reconnect => {
                if !store
                    .settings
                    .windows_drives
                    .keys()
                    .any(|path| same(path, &self.share))
                {
                    store.disconnected_drives.push(self.clone());
                }
                cx.notify();
            }
            Action::Save | Action::Remove | Action::Forget => {
                store.update(
                    |st| {
                        st.windows_drives.retain(|share, letter| {
                            !same(share, &self.share)
                                || (action != Action::Save && *letter != self.letter)
                        });
                        if action == Action::Save {
                            st.windows_drives.insert(self.share.clone(), self.letter);
                        }
                    },
                    cx,
                );
                cx.notify();
            }
        }
    }

    /// A temporary mapping can disappear entirely after disconnection. Its
    /// row still opens the share by UNC, never a possibly reassigned letter.
    pub(crate) fn missing<'a>(
        store: &'a SettingsStore,
        places: &'a [Place],
    ) -> impl Iterator<Item = Self> + 'a {
        store
            .settings
            .windows_drives
            .iter()
            .filter_map(|(share, letter)| Self::new(*letter, share))
            .chain(store.disconnected_drives.iter().cloned())
            .filter(|drive| drive.absent_from(places))
    }

    fn absent_from(&self, places: &[Place]) -> bool {
        let root = self.root();
        !places.iter().any(|place| {
            matches!(place.kind, PlaceKind::Drive { remote: true, .. })
                && place
                    .path
                    .as_os_str()
                    .eq_ignore_ascii_case(root.as_os_str())
                && crate::drive_looks::mapping(&place.path)
                    .is_none_or(|current| same(&self.share, &current.share))
        })
    }

    pub(crate) fn missing_at(store: &SettingsStore, places: &[Place], path: &Path) -> Option<Self> {
        path.to_str()?.strip_prefix(r"\\")?;
        store
            .settings
            .windows_drives
            .iter()
            .find(|(share, _)| same(share, path))
            .and_then(|(share, letter)| Self::new(*letter, share))
            .or_else(|| {
                store
                    .disconnected_drives
                    .iter()
                    .find(|d| same(&d.share, path))
                    .cloned()
            })
            .filter(|drive| drive.absent_from(places))
    }

    /// The sidebar button and context menu must agree on what a click does.
    pub(crate) fn connection_action(&self, path: &Path) -> Action {
        if same(path, &self.share) || crate::drive_looks::is_unconnected(path) {
            Action::Reconnect
        } else {
            Action::Disconnect
        }
    }

    /// Recheck the target after a menu was opened. Never replace a mapping
    /// or cancel a drive belonging to another server.
    pub(crate) fn run(&self, action: Action, services: &Services) -> Result<(), ShellError> {
        let shell = &services.shell;
        let root = self.root();
        let probe = shell.net_probe().ok_or(ShellError::Unsupported)?;
        let current = probe.unc(&root);
        if current
            .as_ref()
            .is_some_and(|target| !same(target, &self.share))
        {
            return Err(NetError::LetterUsed.into());
        }
        match action {
            Action::Reconnect if current.is_some() => {
                // A Windows mapping can still exist while its server is offline.
                probe
                    .reconnect(&root)
                    .unwrap_or_else(|| services.fs.stat(&root).map(|_| ()))
                    .map_err(|error| {
                        if arke_core::net::describe(&error, true).1
                            == arke_core::net::FailKind::NeedsLogin
                        {
                            NetError::BadLogin.into()
                        } else {
                            error.into()
                        }
                    })
            }
            Action::Reconnect => {
                shell.net_connect(&NetConnect {
                    share: self.share.clone(),
                    drive: Some(self.letter),
                    credentials: None,
                    remember: false,
                })?;
                Ok(())
            }
            Action::Disconnect if current.is_some() => shell.net_disconnect(&root),
            Action::Remove if current.is_some() => shell.net_forget_drive(&root),
            _ => Err(NetError::NotFound.into()),
        }
    }
}
