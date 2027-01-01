// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

use super::{
    Batch, Context, Mode, Tool,
    rename::{LetterCase, Scope},
};
use crate::components::{Button, ButtonVariant, Checkbox};
use crate::explorer::{item_list, scrolled};
use crate::net_dialog::{field, label};
use crate::theme;
use gpui::{ClickEvent, Div, IntoElement, KeyDownEvent, Render, Window, div, prelude::*, px};
use std::sync::Arc;

fn line() -> Div {
    div().flex().flex_wrap().items_center().gap(theme::s_8())
}
fn text(value: String) -> Div {
    div().flex_1().min_w_0().truncate().child(value)
}

impl Batch {
    fn choice(
        id: &'static str,
        caption: String,
        active: bool,
        set: impl Fn(&mut Self) + 'static,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new(id, caption)
            .key_stop()
            .variant(if active {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Standard
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                set(this);
                this.refresh(cx);
            }))
    }

    fn check(
        id: &'static str,
        caption: String,
        checked: bool,
        set: impl Fn(&mut Self, bool) + 'static,
        cx: &mut Context<Self>,
    ) -> Checkbox {
        let this = cx.weak_entity();
        Checkbox::new(id, caption, checked)
            .key_stop()
            .on_toggle(move |value, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    set(this, value);
                    this.refresh(cx);
                });
            })
    }

    fn controls(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let rename = self.tool == Tool::Rename;
        let labels = if rename {
            [t!("batch.find"), t!("batch.replace")]
        } else {
            [t!("batch.width"), t!("batch.height")]
        };
        let fields = self
            .fields
            .iter()
            .zip(labels)
            .map(|(input, name)| {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(theme::s_4())
                    .child(label(name.into_owned()))
                    .child(field(input, window, cx))
            })
            .collect::<Vec<_>>();
        let options = if rename {
            self.rename_options(cx)
        } else {
            self.image_options(cx)
        };
        div()
            .flex()
            .flex_col()
            .gap(theme::s_8())
            .child(line().children(fields))
            .child(options)
    }

    fn rename_options(&self, cx: &mut Context<Self>) -> Div {
        let options = line()
            .child(Self::check(
                "regex",
                t!("batch.regex").into_owned(),
                self.rules.regex,
                |s, v| s.rules.regex = v,
                cx,
            ))
            .child(Self::check(
                "case",
                t!("batch.case").into_owned(),
                self.rules.sensitive,
                |s, v| s.rules.sensitive = v,
                cx,
            ))
            .child(Self::check(
                "first",
                t!("batch.first").into_owned(),
                self.rules.first_only,
                |s, v| s.rules.first_only = v,
                cx,
            ))
            .child(Self::check(
                "number",
                t!("batch.number").into_owned(),
                self.rules.number,
                |s, v| s.rules.number = v,
                cx,
            ));
        let scope = line().children(
            [
                ("stem", t!("batch.stem"), Scope::Stem),
                ("full", t!("batch.full"), Scope::Full),
                ("ext", t!("col.extension"), Scope::Extension),
            ]
            .map(|(id, name, scope)| {
                Self::choice(
                    id,
                    name.into_owned(),
                    self.rules.scope == scope,
                    move |s| s.rules.scope = scope,
                    cx,
                )
            }),
        );
        let scope = scope.children(
            [
                ("keep", "Aa", LetterCase::Keep),
                ("lower", "aa", LetterCase::Lower),
                ("upper", "AA", LetterCase::Upper),
            ]
            .map(|(id, name, case)| {
                Self::choice(
                    id,
                    name.to_owned(),
                    self.rules.case == case,
                    move |s| s.rules.case = case,
                    cx,
                )
            }),
        );
        div()
            .flex()
            .flex_col()
            .gap(theme::s_8())
            .child(options)
            .child(scope)
    }

    fn image_options(&self, cx: &mut Context<Self>) -> Div {
        let presets = line().children(
            [
                ("small", 854, 480),
                ("medium", 1366, 768),
                ("large", 1920, 1080),
                ("phone", 320, 568),
                ("uhd", 3840, 2160),
            ]
            .map(|(id, w, h)| {
                Button::new(id, format!("{w} × {h}"))
                    .key_stop()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        for (input, value) in this.fields.iter().zip([w, h]) {
                            input.update(cx, |field, cx| field.set_text(value.to_string(), cx));
                        }
                        this.refresh(cx);
                    }))
            }),
        );
        let modes = line()
            .children(
                [
                    ("fit", t!("batch.fit"), Mode::Fit),
                    ("fill", t!("batch.fill"), Mode::Fill),
                    ("stretch", t!("batch.stretch"), Mode::Stretch),
                ]
                .map(|(id, name, mode)| {
                    Self::choice(
                        id,
                        name.into_owned(),
                        self.size.mode == mode,
                        move |s| s.size.mode = mode,
                        cx,
                    )
                }),
            )
            .child(Self::check(
                "shrink",
                t!("batch.shrink").into_owned(),
                self.size.shrink,
                |s, v| s.size.shrink = v,
                cx,
            ));
        div()
            .flex()
            .flex_col()
            .gap(theme::s_8())
            .child(presets)
            .child(modes)
            .child(
                div()
                    .text_size(theme::fs_12())
                    .text_color(theme::text_muted())
                    .child(t!("batch.copies").into_owned()),
            )
    }
}

impl Batch {
    fn preview_list(&self, editable: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (targets, rows, skip, this) = (
            Arc::clone(&self.targets),
            Arc::clone(&self.rows),
            Arc::clone(&self.skip),
            cx.weak_entity(),
        );
        let list = item_list(
            "batch-list",
            targets.len(),
            &self.scroll,
            move |range, _, _| {
                range
                    .map(|i| {
                        let parent = this.clone();
                        let path = &targets[i].0;
                        let old = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        let row = rows.get(i);
                        let on = !skip.contains(&i);
                        let blocked = row.is_some_and(|r| r.blocked);
                        let new = row
                            .filter(|r| !r.name.is_empty())
                            .map_or_else(|| "—".to_owned(), |r| r.name.clone());
                        let note = row.map_or_else(String::new, |r| r.note.clone());
                        let color = if blocked {
                            theme::danger()
                        } else {
                            theme::text_muted()
                        };
                        let check = Checkbox::new(("include", i), old, on)
                            .disabled(!editable)
                            .on_toggle(move |value, _, cx| {
                                let _ = parent.update(cx, |this, cx| {
                                    let skip = std::sync::Arc::make_mut(&mut this.skip);
                                    if value {
                                        skip.remove(&i);
                                    } else {
                                        skip.insert(i);
                                    }
                                    this.refresh(cx);
                                });
                            });
                        div()
                            .w_full()
                            .h(px(50.))
                            .px(theme::s_8())
                            .border_b_1()
                            .border_color(theme::line())
                            .flex()
                            .items_center()
                            .gap(theme::s_8())
                            .child(div().flex_1().min_w_0().overflow_hidden().child(check))
                            .child("→")
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(text(new))
                                    .when(!note.is_empty(), |d| {
                                        d.child(
                                            text(note).text_size(theme::fs_12()).text_color(color),
                                        )
                                    }),
                            )
                            .into_any_element()
                    })
                    .collect()
            },
        )
        .min_h_0()
        .w_full();
        scrolled(list, &self.scroll, &self.scrollbar_drag)
    }
}

impl Render for Batch {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::surface())
            .text_color(theme::text())
            .text_size(theme::fs_13())
            .gap(theme::s_12())
            .p(theme::s_16())
            .on_key_down(
                |e: &KeyDownEvent, window, cx| match e.keystroke.key.as_str() {
                    "escape" => window.remove_window(),
                    "tab" if e.keystroke.modifiers.shift => crate::keynav::prev(window, cx),
                    "tab" => crate::keynav::next(window, cx),
                    _ => {}
                },
            )
            .child(
                div()
                    .text_size(theme::fs_15())
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(self.tool.title()),
            );
        let editable = !self.busy && !self.finished;
        if editable {
            root = root.child(self.controls(window, cx));
        }
        let changes = self
            .rows
            .iter()
            .filter(|r| !r.name.is_empty() && !r.blocked)
            .count();
        let status = if !self.status.is_empty() {
            self.status.clone()
        } else if self.rows.iter().any(|r| r.blocked) {
            t!("batch.review").into_owned()
        } else if changes == 0 && self.tool == Tool::Rename {
            t!("list.no_match").into_owned()
        } else {
            format!("{changes} / {}", self.targets.len())
        };
        let list = self.preview_list(editable, cx);
        let close = if editable {
            t!("confirm.cancel")
        } else {
            t!("window.close")
        };
        let footer = line()
            .child(text(status))
            .child(
                Button::new("batch-close", close.into_owned())
                    .key_stop()
                    .on_click(|_, window, _| window.remove_window()),
            )
            .when(editable, |d| {
                d.child(
                    Button::new("batch-apply", self.tool.title())
                        .key_stop()
                        .variant(ButtonVariant::Primary)
                        .disabled(!self.ready())
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| this.submit(window, cx)),
                        ),
                )
            });
        root.child(list).child(footer)
    }
}
