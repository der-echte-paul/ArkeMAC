// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Shared fallback shell. macOS supplies places, file operations and clipboard integration.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(target_os = "macos")]
use crate::platform::macos;
use crate::shell::{
    ClipboardFiles, FileOp, OpOutcome, OpProgress, Place, SettledOp, Shell, ShellError, ShellMenu,
    Undo, WindowRef,
};

/// The operating system's shell, where Arke has none yet.
#[derive(Default)]
pub(crate) struct SystemShell;

impl Shell for SystemShell {
    #[cfg(target_os = "macos")]
    fn connects_smb(&self) -> bool {
        true
    }

    #[cfg(target_os = "macos")]
    fn smb_mounter(&self) -> Option<macos::smb::Mounter> {
        Some(macos::smb::connect)
    }

    #[cfg(target_os = "macos")]
    fn drives_now(&self) -> Option<Vec<(PathBuf, u32)>> {
        macos::volumes::drives()
    }

    #[cfg(target_os = "macos")]
    fn is_ejectable(&self, root: &Path) -> bool {
        macos::volumes::is_ejectable(root)
    }

    #[cfg(target_os = "macos")]
    fn eject_drive(&self, root: &Path) -> Result<(), ShellError> {
        macos::volumes::eject(root)
    }

    #[cfg(target_os = "macos")]
    fn net_disconnect(&self, drive: &Path) -> Result<(), ShellError> {
        macos::smb::disconnect(drive)
    }

    #[cfg(target_os = "macos")]
    fn cloud_scan(&self, dir: &Path, _: &[Arc<str>]) -> crate::shell::CloudScan {
        crate::shell::CloudScan {
            sync_root: macos::cloud::is_cloud(dir),
            ..Default::default()
        }
    }

    #[cfg(target_os = "macos")]
    fn cloud_item_states(
        &self,
        dir: &Path,
        items: &[(Arc<str>, bool)],
    ) -> Vec<(Arc<str>, arke_core::entry::CloudSync)> {
        macos::cloud::folder_states(dir, items)
    }

    #[cfg(target_os = "macos")]
    fn load_places(&self) -> Vec<Place> {
        macos::places(&arke_platform::paths::home())
    }

    #[cfg(not(target_os = "macos"))]
    fn load_places(&self) -> Vec<Place> {
        Vec::new()
    }

    #[cfg(target_os = "macos")]
    fn open(&self, path: &Path, _sort: Option<arke_core::SortSpec>) -> Result<(), ShellError> {
        macos::open(path, &[])
    }

    #[cfg(not(target_os = "macos"))]
    fn open(&self, _path: &Path, _sort: Option<arke_core::SortSpec>) -> Result<(), ShellError> {
        Err(ShellError::Unsupported)
    }

    #[cfg(target_os = "macos")]
    fn type_apps(&self, path: &Path, icon_px: u32) -> Vec<crate::shell::TypeApp> {
        if !path.is_absolute() || arke_core::archive_path::in_archive(path) {
            return Vec::new();
        }
        macos::native::type_apps(path, icon_px)
    }

    #[cfg(target_os = "macos")]
    fn open_with_type_app(
        &self,
        path: &Path,
        id: &str,
        _sort: Option<arke_core::SortSpec>,
    ) -> Result<bool, ShellError> {
        if !path.is_absolute() || arke_core::archive_path::in_archive(path) {
            return Err(ShellError::Unsupported);
        }
        let app = Path::new(id);
        if !app.is_absolute() || !app.is_dir() {
            return Ok(false);
        }
        macos::open(path, &["-a", id])?;
        Ok(true)
    }

    #[cfg(target_os = "macos")]
    fn choose_app(&self, path: &Path, _owner: Option<WindowRef>) -> Result<(), ShellError> {
        if !path.is_absolute() || arke_core::archive_path::in_archive(path) {
            return Err(ShellError::Unsupported);
        }
        if let Some(app) = macos::native::choose_app(path, false)? {
            macos::open(path, &["-a", &app])?;
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn default_app(&self, path: &Path) -> Option<String> {
        if !path.is_absolute() || arke_core::archive_path::in_archive(path) {
            return None;
        }
        macos::native::default_app(path)
    }

    #[cfg(target_os = "macos")]
    fn set_default_app(&self, path: &Path, _owner: Option<WindowRef>) -> Result<(), ShellError> {
        if !path.is_absolute() || arke_core::archive_path::in_archive(path) {
            return Err(ShellError::Unsupported);
        }
        macos::native::choose_app(path, true).map(drop)
    }

    /// Environment variables aren't expanded here: the text stays as written.
    fn expand_env(&self, input: &str) -> String {
        input.to_owned()
    }

    fn format_time(&self, time: SystemTime) -> String {
        #[cfg(target_os = "macos")]
        if let Some(text) = macos::dates::full(time) {
            return text;
        }
        utc_text(time)
    }

    #[cfg(target_os = "macos")]
    fn format_time_short(&self, time: SystemTime) -> String {
        macos::dates::short(time, SystemTime::now()).unwrap_or_else(|| self.format_time(time))
    }

    #[cfg(target_os = "macos")]
    fn local_parts(&self, time: SystemTime) -> Option<[u16; 6]> {
        macos::dates::parts(time)
    }

    #[cfg(target_os = "macos")]
    fn file_op(&self, op: &FileOp, owner: Option<WindowRef>) -> Result<OpOutcome, ShellError> {
        self.file_op_undoable(op, owner).0
    }

    #[cfg(target_os = "macos")]
    fn file_op_undoable(
        &self,
        op: &FileOp,
        owner: Option<WindowRef>,
    ) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
        self.file_op_tracked(op, owner, &Arc::default())
    }

    #[cfg(target_os = "macos")]
    fn file_op_tracked(
        &self,
        op: &FileOp,
        owner: Option<WindowRef>,
        progress: &Arc<OpProgress>,
    ) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
        self.file_op_settled(&SettledOp::unchecked(op.clone()), owner, progress)
    }

    #[cfg(target_os = "macos")]
    fn file_op_settled(
        &self,
        op: &SettledOp,
        _owner: Option<WindowRef>,
        progress: &Arc<OpProgress>,
    ) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
        macos::file_ops::run(op, progress)
    }

    #[cfg(target_os = "macos")]
    fn undo(&self, undo: &Undo, owner: Option<WindowRef>) -> Result<OpOutcome, ShellError> {
        self.undo_tracked(undo, owner, &Arc::default())
    }

    #[cfg(target_os = "macos")]
    fn undo_tracked(
        &self,
        undo: &Undo,
        _owner: Option<WindowRef>,
        progress: &Arc<OpProgress>,
    ) -> Result<OpOutcome, ShellError> {
        macos::file_ops::undo(undo, progress)
    }

    #[cfg(target_os = "macos")]
    fn recycle_bin_watch_dirs(&self) -> Vec<PathBuf> {
        macos::trash::watch_dirs()
    }

    #[cfg(target_os = "macos")]
    fn recycle_bin_holds_any(&self) -> bool {
        macos::trash::occupied()
    }

    #[cfg(target_os = "macos")]
    fn recycle_bin(
        &self,
        found: &mut dyn FnMut(Vec<crate::shell::RecycledItem>) -> bool,
    ) -> Result<usize, ShellError> {
        macos::trash::list(found)
    }

    #[cfg(target_os = "macos")]
    fn recycle_restore(
        &self,
        items: &[crate::shell::RecycledItem],
        _: Option<WindowRef>,
    ) -> Result<OpOutcome, ShellError> {
        macos::trash::run(items, None, None)
    }

    #[cfg(target_os = "macos")]
    fn recycle_restore_to(
        &self,
        items: &[crate::shell::RecycledItem],
        dest: &Path,
        _: Option<WindowRef>,
    ) -> Result<OpOutcome, ShellError> {
        macos::trash::run(items, Some(dest), None)
    }

    #[cfg(target_os = "macos")]
    fn recycle_purge(
        &self,
        items: &[crate::shell::RecycledItem],
        progress: &OpProgress,
    ) -> Result<OpOutcome, ShellError> {
        macos::trash::run(items, None, Some(progress))
    }

    #[cfg(target_os = "macos")]
    fn set_clipboard_files(&self, files: &ClipboardFiles) -> Result<u32, ShellError> {
        macos::clipboard::set(files)
    }
    #[cfg(target_os = "macos")]
    fn clipboard_files(&self) -> Result<Option<(ClipboardFiles, u32)>, ShellError> {
        macos::clipboard::get()
    }
    #[cfg(target_os = "macos")]
    fn clear_clipboard_if(&self, seq: u32) {
        macos::clipboard::clear(seq)
    }
    #[cfg(target_os = "macos")]
    fn clipboard_seq(&self) -> u32 {
        macos::clipboard::seq()
    }
    #[cfg(target_os = "macos")]
    fn clipboard_has_files(&self) -> bool {
        macos::clipboard::has_files()
    }

    #[cfg(not(target_os = "macos"))]
    fn file_op(&self, _op: &FileOp, _owner: Option<WindowRef>) -> Result<OpOutcome, ShellError> {
        Err(ShellError::Unsupported)
    }

    #[cfg(not(target_os = "macos"))]
    fn file_op_settled(
        &self,
        _op: &SettledOp,
        _owner: Option<WindowRef>,
        _progress: &Arc<OpProgress>,
    ) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
        (Err(ShellError::Unsupported), None)
    }

    #[cfg(not(target_os = "macos"))]
    fn set_clipboard_files(&self, _files: &ClipboardFiles) -> Result<u32, ShellError> {
        Err(ShellError::Unsupported)
    }

    #[cfg(not(target_os = "macos"))]
    fn clipboard_files(&self) -> Result<Option<(ClipboardFiles, u32)>, ShellError> {
        Ok(None)
    }

    #[cfg(not(target_os = "macos"))]
    fn clear_clipboard_if(&self, _seq: u32) {}

    #[cfg(not(target_os = "macos"))]
    fn clipboard_seq(&self) -> u32 {
        0
    }

    #[cfg(not(target_os = "macos"))]
    fn clipboard_has_files(&self) -> bool {
        false
    }

    #[cfg(target_os = "macos")]
    fn is_local_disk(&self, path: &Path) -> bool {
        macos::native::local(path)
    }

    #[cfg(not(target_os = "macos"))]
    fn is_local_disk(&self, _path: &Path) -> bool {
        false
    }

    /// Not told here, so no path counts as a fixed disk (the cautious answer).
    fn is_fixed_disk(&self, _path: &Path) -> bool {
        false
    }

    #[cfg(target_os = "macos")]
    fn file_icon(&self, path: &Path, size: u32) -> Option<arke_core::thumbs::Thumbnail> {
        macos::native::icon(path.to_str()?, false, size)
    }

    #[cfg(target_os = "macos")]
    fn type_icon(&self, ext: &str, size: u32) -> Option<arke_core::thumbs::Thumbnail> {
        macos::native::icon(ext, true, size)
    }

    #[cfg(not(target_os = "macos"))]
    fn file_icon(&self, _path: &Path, _size: u32) -> Option<arke_core::thumbs::Thumbnail> {
        None
    }

    fn shell_menu(
        &self,
        _paths: &[PathBuf],
        _background: bool,
        _extended: bool,
    ) -> Result<ShellMenu, ShellError> {
        Err(ShellError::Unsupported)
    }

    fn invoke_shell_menu(
        &self,
        _session: u64,
        _id: u32,
        _client_point: (i32, i32),
        _owner: Option<WindowRef>,
    ) -> Result<(), ShellError> {
        Err(ShellError::Unsupported)
    }

    fn release_shell_menu(&self, _session: u64) {}

    #[cfg(target_os = "macos")]
    fn set_clipboard_text(&self, text: &str) -> Result<(), ShellError> {
        macos::clipboard::set_text(text)
    }

    #[cfg(not(target_os = "macos"))]
    fn set_clipboard_text(&self, _text: &str) -> Result<(), ShellError> {
        Err(ShellError::Unsupported)
    }

    #[cfg(target_os = "macos")]
    fn reveal_in_explorer(&self, path: &Path, select: bool) -> Result<(), ShellError> {
        macos::open(
            path,
            if select {
                &["-R"]
            } else {
                &["-b", "com.apple.finder"]
            },
        )
    }

    #[cfg(not(target_os = "macos"))]
    fn reveal_in_explorer(&self, _path: &Path, _select: bool) -> Result<(), ShellError> {
        Err(ShellError::Unsupported)
    }

    /// No ANSI code page here: the bytes are read as UTF-8.
    fn decode_ansi(&self, bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// `time` as `YYYY-MM-DD HH:MM` in UTC (the local time zone isn't read here, as in
/// `sys::clock`); empty before 1970.
fn utc_text(time: SystemTime) -> String {
    let Some(secs) = time
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_secs()).ok())
    else {
        return String::new();
    };
    let (year, month, day) = arke_core::time::civil_from_days(secs.div_euclid(86_400));
    let of_day = secs.rem_euclid(86_400);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        of_day / 3600,
        of_day % 3600 / 60
    )
}
