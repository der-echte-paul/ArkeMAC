// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Tools for a fixed snapshot of the local context-menu selection.
mod images;
mod rename;
mod view;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::explorer::{Explorer, ops::OpFollowUp};
use crate::shell::FileOp;
use crate::text_input::{InputEvent, TextInput};
use gpui::{
    App, AppContext, Bounds, Context, Entity, Focusable, Subscription, Task, TitlebarOptions,
    WeakEntity, Window, WindowBounds, WindowOptions, px, size,
};
use images::{Mode, Size};
use rename::Rules;

type Target = (PathBuf, bool);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tool {
    Rename,
    Resize,
}

impl Tool {
    fn title(self) -> String {
        match self {
            Self::Rename => t!("batch.rename"),
            Self::Resize => t!("batch.resize"),
        }
        .into_owned()
    }
}

pub(crate) fn pictures(targets: &[Target]) -> bool {
    targets.iter().all(|(p, dir)| !*dir && images::supported(p))
}

#[derive(Default, Clone, PartialEq, Eq, Debug)]
struct Row {
    name: String,
    note: String,
    blocked: bool,
}
impl Row {
    fn invalid() -> Self {
        Self::error(t!("batch.invalid").into_owned())
    }
    fn error(note: String) -> Self {
        Self {
            note,
            blocked: true,
            ..Self::default()
        }
    }
    fn change(name: String) -> Self {
        Self {
            name,
            ..Self::default()
        }
    }
    fn conflict(&mut self) {
        self.note = t!("batch.conflict").into_owned();
        self.blocked = true;
    }
}

pub(crate) fn open(tool: Tool, targets: Vec<Target>, owner: WeakEntity<Explorer>, cx: &mut App) {
    if targets.is_empty()
        || targets
            .iter()
            .any(|(path, _)| arke_core::site::off_disk(path))
    {
        return;
    }
    let bounds = Bounds::centered(None, size(px(800.), px(584.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(tool.title().into()),
            ..Default::default()
        }),
        window_min_size: Some(size(px(620.), px(460.))),
        app_id: crate::app_windows::window_app_id(),
        ..Default::default()
    };
    if let Err(e) = cx.open_window(options, move |window, cx| {
        cx.new(|cx| Batch::new(tool, targets, owner, window, cx))
    }) {
        log::warn!("Failed to open batch tools: {e}");
    }
}

struct Batch {
    tool: Tool,
    owner: WeakEntity<Explorer>,
    targets: Arc<[Target]>,
    skip: Arc<HashSet<usize>>,
    fields: [Entity<TextInput>; 2],
    _subscriptions: [Subscription; 2],
    rules: Rules,
    size: Size,
    rows: Arc<Vec<Row>>,
    scroll: gpui::UniformListScrollHandle,
    scrollbar_drag: crate::scrollbar::ScrollbarDrag,
    status: String,
    preview: Option<Task<()>>,
    busy: bool,
    finished: bool,
}

impl Batch {
    fn new(
        tool: Tool,
        targets: Vec<Target>,
        owner: WeakEntity<Explorer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let defaults = if tool == Tool::Resize {
            ["1920", "1080"]
        } else {
            ["", ""]
        };
        let fields = defaults.map(|value| {
            cx.new(|cx| {
                let mut field = TextInput::new("", cx);
                field.set_max_len(512);
                field.set_text(value, cx);
                field
            })
        });
        let subscriptions = fields.each_ref().map(|field| {
            cx.subscribe_in(
                field,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Changed => this.refresh(cx),
                    InputEvent::Cancel => window.remove_window(),
                    InputEvent::Confirm => this.submit(window, cx),
                },
            )
        });
        window.focus(&fields[0].focus_handle(cx), cx);
        let mut batch = Self {
            tool,
            owner,
            targets: targets.into(),
            skip: Arc::default(),
            fields,
            _subscriptions: subscriptions,
            rules: Rules::default(),
            size: Size {
                width: 1920,
                height: 1080,
                mode: Mode::Fit,
                shrink: true,
            },
            rows: Arc::default(),
            scroll: gpui::UniformListScrollHandle::new(),
            scrollbar_drag: crate::scrollbar::ScrollbarDrag::default(),
            status: String::new(),
            preview: None,
            busy: false,
            finished: false,
        };
        batch.refresh(cx);
        batch
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.finished {
            return;
        }
        let [a, b] = self
            .fields
            .each_ref()
            .map(|field| field.read(cx).text().to_owned());
        self.size.width = a.trim().parse().unwrap_or_default();
        self.size.height = b.trim().parse().unwrap_or_default();
        self.rules.find = a;
        self.rules.replace = b;
        self.status = t!("home.loading").into_owned();
        let (tool, targets, skip, rules, size) = (
            self.tool,
            Arc::clone(&self.targets),
            Arc::clone(&self.skip),
            self.rules.clone(),
            self.size,
        );
        self.preview = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            let plan = crate::ask::on_thread("batch-preview", move || match tool {
                Tool::Rename => rules.preview(&targets, &skip),
                Tool::Resize => size.preview(&targets, &skip),
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.preview = None;
                match plan {
                    Some(Ok(rows)) => {
                        this.rows = Arc::new(rows);
                        this.status = String::new();
                    }
                    other => {
                        this.rows = Arc::default();
                        this.status = other
                            .and_then(Result::err)
                            .unwrap_or_else(|| t!("batch.invalid").into_owned());
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn ready(&self) -> bool {
        !self.busy
            && !self.finished
            && self.preview.is_none()
            && !self.rows.iter().any(|row| row.blocked)
            && self.rows.iter().any(|row| !row.name.is_empty())
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready() {
            return;
        }
        self.busy = true;
        self.status = t!("home.loading").into_owned();
        cx.notify();
        if self.tool == Tool::Resize {
            self.write_images(cx);
            return;
        }
        let (targets, rules, skip) = (
            Arc::clone(&self.targets),
            self.rules.clone(),
            Arc::clone(&self.skip),
        );
        cx.spawn_in(window, async move |this, cx| {
            // Check the disk again: a formerly free destination may now be occupied.
            let check =
                crate::ask::on_thread("batch-recheck", move || rules.preview(&targets, &skip))
                    .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                if !matches!(check,Some(Ok(ref rows)) if rows==this.rows.as_ref()) {
                    this.refresh(cx);
                    return;
                }
                let items = this
                    .targets
                    .iter()
                    .zip(this.rows.iter())
                    .filter(|(_, r)| !r.name.is_empty())
                    .map(|((path, _), row)| (path.clone(), row.name.clone()))
                    .collect();
                if this
                    .owner
                    .update(cx, |owner, cx| {
                        owner.run_op(FileOp::RenameMany { items }, OpFollowUp::default(), cx);
                    })
                    .is_ok()
                {
                    window.remove_window();
                } else {
                    this.status = t!("batch.invalid").into_owned();
                    this.finished = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn write_images(&self, cx: &mut Context<Self>) {
        let size = self.size;
        let work: Vec<_> = self
            .targets
            .iter()
            .zip(self.rows.iter())
            .enumerate()
            .filter(|(_, (_, row))| !row.name.is_empty())
            .map(|(i, ((p, _), row))| (i, p.clone(), row.name.clone()))
            .collect();
        let total = work.len();
        cx.spawn(async move |this, cx| {
            let mut success = 0;
            for (step, (i, path, name)) in work.into_iter().enumerate() {
                if this.upgrade().is_none() {
                    return;
                }
                let result =
                    crate::ask::on_thread("batch-resize", move || size.write(&path, &name)).await;
                if this
                    .update(cx, |this, cx| {
                        let row = &mut Arc::make_mut(&mut this.rows)[i];
                        match result {
                            Some(Ok(())) => {
                                success += 1;
                                row.note = format!("✓ {}", row.note);
                            }
                            other => {
                                row.blocked = true;
                                row.note = other.and_then(Result::err).map_or_else(
                                    || t!("batch.image_error").into_owned(),
                                    |e| e.to_string(),
                                );
                            }
                        }
                        this.status = format!("{} / {total}", step + 1);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.finished = true;
                this.status = format!("✓ {success} / {total}");
                if let Some(parent) = this.targets[0].0.parent() {
                    let _ = this
                        .owner
                        .update(cx, |owner, cx| owner.reload_if_showing(parent, cx));
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) fn is_tool_window(w: gpui::AnyWindowHandle) -> bool {
    w.downcast::<Batch>().is_some()
}
