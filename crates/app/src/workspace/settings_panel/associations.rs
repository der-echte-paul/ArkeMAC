//! macOS owns these defaults. Keep the pending selection local to the panel,
//! outside settings backups, imports and resets.
use gpui::{AnyElement, Context, div, prelude::*};

use super::{Page, SettingsPanel, rows};
use crate::assets::Icon;
use crate::components::{Button, ButtonVariant, Checkbox};
use crate::theme;

pub(super) const ID: &str = "mac-associations";
const TAR: usize = 3;
const SHARED: usize = 4;
const GROUPS: [(&str, &str, &[&str]); 5] = [
    ("associate-zip", "ZIP", &["zip"]),
    ("associate-rar", "RAR", &["rar"]),
    ("associate-7z", "7Z", &["7z"]),
    (
        "associate-tar",
        "TAR, TGZ, TBZ, TBZ2, TXZ, TZST",
        &["tar", "tgz", "tbz", "tbz2", "txz", "tzst"],
    ),
    (
        "associate-shared",
        "TAR.GZ, TAR.BZ2, TAR.XZ, TAR.ZST",
        &["gz", "bz2", "xz", "zst"],
    ),
];

#[derive(Default)]
pub(super) struct Associations {
    selected: [bool; GROUPS.len()],
    current: Vec<&'static str>,
    unchanged: Vec<&'static str>,
    busy: bool,
}

impl Associations {
    fn assigned(&self, index: usize) -> bool {
        GROUPS[index].2.iter().all(|ext| self.current.contains(ext))
    }

    fn toggle(&mut self, index: usize, on: bool) {
        self.selected[index] = on;
        if index == TAR && !on {
            self.selected[SHARED] = false;
        }
        self.unchanged.clear();
    }

    fn pending(&self) -> Vec<&'static str> {
        GROUPS
            .iter()
            .enumerate()
            .filter(|(index, _)| self.selected[*index])
            .flat_map(|(_, group)| group.2.iter().copied())
            .filter(|ext| !self.current.contains(ext))
            .collect()
    }
}

// Stop prompting after a refusal. Still report all actual defaults, including
// aliases (e.g. tbz and tbz2 can denote the same type).
fn update(requested: &[&str], mut handler: impl FnMut(&str, bool) -> bool) -> Vec<&'static str> {
    let mut stopped = false;
    let mut current = Vec::new();
    for &ext in GROUPS.iter().flat_map(|group| group.2) {
        let apply = !stopped && requested.contains(&ext);
        if handler(ext, apply) {
            current.push(ext);
        } else if apply {
            stopped = true;
        }
    }
    current
}

impl SettingsPanel {
    pub(super) fn refresh_associations(&mut self, apply: bool, cx: &mut Context<Self>) {
        if self.associations.busy {
            return;
        }
        let requested = if apply {
            self.associations.pending()
        } else {
            Vec::new()
        };
        self.associations.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let work = requested.clone();
            let current = crate::ask::on_thread("archive-defaults", move || {
                update(&work, crate::platform::archive_default)
            })
            .await
            .unwrap_or_default();
            let _ = this.update(cx, |panel, cx| {
                let state = &mut panel.associations;
                state.busy = false;
                state.unchanged = requested
                    .into_iter()
                    .filter(|ext| !current.contains(ext))
                    .collect();
                state.current = current;
                for i in 0..GROUPS.len() {
                    if state.assigned(i) {
                        state.selected[i] = false;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    #[cfg(test)]
    pub(crate) fn pending_associations(&self) -> Option<Vec<&'static str>> {
        (!self.associations.busy).then(|| self.associations.pending())
    }
}

pub(super) fn card(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    let state = &p.panel.associations;
    let check = |index: usize| {
        let (id, label, _) = GROUPS[index];
        let assigned = state.assigned(index);
        let view = cx.entity().downgrade();
        Checkbox::new(id, label, assigned || state.selected[index])
            .key_stop()
            .disabled(assigned || state.busy)
            .on_toggle(move |on, _, cx| {
                let _ = view.update(cx, |panel, cx| {
                    panel.associations.toggle(index, on);
                    cx.notify();
                });
            })
    };
    let body = div()
        .flex()
        .flex_col()
        .items_start()
        .gap(theme::s_12())
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_x(theme::s_24())
                .gap_y(theme::s_8())
                .children((0..TAR).map(check)),
        )
        .child(check(TAR))
        .when(state.selected[TAR] || state.assigned(TAR), |body| {
            body.child(
                div()
                    .pl(theme::s_24())
                    .flex()
                    .flex_col()
                    .gap(theme::s_6())
                    .child(check(SHARED))
                    .child(rows::row_desc(t!("settings.mac_shared_types"))),
            )
        })
        .when(!state.current.is_empty(), |body| {
            body.child(rows::row_desc(t!(
                "settings.mac_assigned",
                formats = state.current.join(", ")
            )))
        })
        .when(!state.unchanged.is_empty() && !state.busy, |body| {
            body.child(rows::row_desc(t!(
                "settings.mac_unchanged",
                formats = state.unchanged.join(", ")
            )))
        })
        .child(
            Button::new(
                "associate-apply",
                t!("settings.mac_set_default").into_owned(),
            )
            .selector("associate-apply")
            .variant(ButtonVariant::Primary)
            .in_row()
            .key_stop()
            .disabled(state.busy || state.pending().is_empty())
            .on_click(cx.listener(|panel, _, _, cx| panel.refresh_associations(true, cx))),
        );
    let summary = if state.busy {
        t!("info.loading").into_owned()
    } else {
        String::new()
    };
    rows::expander(
        ID,
        Icon::Zip,
        t!("settings.mac_associations"),
        t!("settings.mac_associations_desc"),
        rows::readable(summary),
        p.panel.expanded.contains(ID),
        body.into_any_element(),
        cx,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_associations_skip_defaults_and_stop_prompting_after_refusal() {
        let mut state = Associations::default();
        state.current.push("zip");
        for i in 0..GROUPS.len() {
            state.toggle(i, true);
        }
        let mut prompted = Vec::new();
        let current = update(&state.pending(), |ext, apply| {
            if apply {
                prompted.push(ext.to_owned());
            }
            matches!(ext, "zip" | "rar" | "txz")
        });
        assert_eq!(prompted, ["rar", "7z"]);
        assert_eq!(current, ["zip", "rar", "txz"]);
    }

    #[test]
    fn mac_associations_keep_shared_types_opt_in() {
        let mut state = Associations::default();
        state.toggle(TAR, true);
        assert_eq!(state.pending(), GROUPS[TAR].2);
        state.toggle(SHARED, true);
        assert!(state.pending().contains(&"gz"));
        state.toggle(TAR, false);
        assert!(state.pending().is_empty());
    }
}
