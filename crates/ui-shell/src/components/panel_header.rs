// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::badge::IntBadge;
use crate::components::button::IntIconButton;
use crate::components::palette::IntUiPalette;
use crate::{
    BUTTON_HEIGHT_COMPACT_PX, CONTROL_GAP_PX, CONTROL_PADDING_X_COMPACT_PX, PANEL_HEADER_HEIGHT_PX,
    PANEL_PADDING_X_PX,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Single Islands pill tab inside an `IntPanelHeader`.
pub struct IntPanelTab {
    pub id: ElementId,
    pub label: SharedString,
    pub count: Option<usize>,
    pub selected: bool,
    pub on_click: Option<ClickHandler>,
}

impl IntPanelTab {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            count: None,
            selected,
            on_click: None,
        }
    }

    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

/// Unified 36px IntelliJ Islands tool-window header bar supporting single-title mode
/// or multi-tab Islands pill mode (`24px` tall, `6px` radius, focused blue pill vs
/// unfocused neutral pill), optional leading tool-window label, trailing toolbar actions,
/// and standard collapse (`minus.svg`) button.
#[derive(IntoElement)]
pub struct IntPanelHeader {
    title: SharedString,
    leading_label: Option<SharedString>,
    count: Option<usize>,
    active: bool,
    window_active: bool,
    tabs: Vec<IntPanelTab>,
    collapse_tooltip: Option<SharedString>,
    on_collapse: Option<ClickHandler>,
    palette: IntUiPalette,
    actions: Vec<AnyElement>,
}

impl IntPanelHeader {
    pub fn new(title: impl Into<SharedString>, palette: &IntUiPalette) -> Self {
        Self {
            title: title.into(),
            leading_label: None,
            count: None,
            active: false,
            window_active: true,
            tabs: Vec::new(),
            collapse_tooltip: None,
            on_collapse: None,
            palette: palette.clone(),
            actions: Vec::new(),
        }
    }

    /// Optional leading tool-window label (e.g., `"Git"` before `Log | Console | Reflog` pills).
    pub fn leading_label(mut self, label: impl Into<SharedString>) -> Self {
        self.leading_label = Some(label.into());
        self
    }

    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Track whether the host OS window is currently focused (dims active tab pills when blurred).
    pub fn window_active(mut self, active: bool) -> Self {
        self.window_active = active;
        self
    }

    /// Resolves `(bg, border)` for the active Islands tab pill.
    /// Returns `None` in single-title mode (`tabs.is_empty()`), active blue pill when
    /// `pane_focused && window_active`, and neutral inactive pill otherwise.
    pub fn resolved_tab_pill_colors(&self) -> Option<(u32, u32)> {
        if self.tabs.is_empty() {
            return None;
        }
        let t = self.palette.tokens;
        if self.active && self.window_active {
            Some((t.island_tab_active_bg, t.island_tab_active_border))
        } else {
            Some((t.island_tab_inactive_bg, t.island_tab_inactive_border))
        }
    }

    pub fn tab(mut self, tab: IntPanelTab) -> Self {
        self.tabs.push(tab);
        self
    }

    pub fn tabs(mut self, tabs: impl IntoIterator<Item = IntPanelTab>) -> Self {
        self.tabs.extend(tabs);
        self
    }

    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.actions.push(el.into_any_element());
        self
    }

    pub fn on_collapse(
        mut self,
        tooltip: impl Into<SharedString>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.collapse_tooltip = Some(tooltip.into());
        self.on_collapse = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for IntPanelHeader {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let pill_colors = self.resolved_tab_pill_colors();
        let t = self.palette.tokens;
        let palette = self.palette.clone();
        let pane_focused = self.active && self.window_active;

        let left_cluster = if self.tabs.is_empty() {
            div()
                .flex()
                .items_center()
                .gap(palette.s(CONTROL_GAP_PX as f32))
                .min_w_0()
                .pl(palette.s(4.0))
                .child(
                    div()
                        .text_size(palette.font(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if pane_focused {
                            t.text_bright
                        } else {
                            t.text_primary
                        }))
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(self.title),
                )
                .when_some(self.count, |el, n| {
                    el.child(IntBadge::neutral(n.to_string(), &palette))
                })
        } else {
            let (pill_bg, pill_border) =
                pill_colors.unwrap_or((t.island_tab_inactive_bg, t.island_tab_inactive_border));
            div()
                .flex_1()
                .flex()
                .items_center()
                .gap(palette.s(2.0))
                .min_w_0()
                .overflow_hidden()
                .when_some(self.leading_label, |el, label| {
                    el.child(
                        div()
                            .pr(palette.s(4.0))
                            .text_size(palette.font(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.text_primary))
                            .whitespace_nowrap()
                            .child(label),
                    )
                })
                .children(self.tabs.into_iter().map(|tab| {
                    let mut pill = div()
                        .id(tab.id)
                        .h(palette.s(BUTTON_HEIGHT_COMPACT_PX as f32))
                        .px(palette.s(CONTROL_PADDING_X_COMPACT_PX as f32))
                        .rounded(palette.s(6.0))
                        .flex()
                        .items_center()
                        .gap(palette.s(4.0))
                        .flex_shrink_0()
                        .cursor_pointer()
                        .when(tab.selected, |el| {
                            el.bg(rgb(pill_bg))
                                .border_1()
                                .border_color(rgb(pill_border))
                        })
                        .when(!tab.selected, |el| {
                            el.hover(move |s| s.bg(rgb(t.hover_surface)))
                        })
                        .child(
                            div()
                                .text_size(palette.font(13.0))
                                .font_weight(if tab.selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(rgb(if tab.selected && pane_focused {
                                    t.text_bright
                                } else if tab.selected {
                                    t.text_primary
                                } else {
                                    t.text_secondary
                                }))
                                .whitespace_nowrap()
                                .child(tab.label),
                        )
                        .when_some(tab.count, |el, n| {
                            el.child(IntBadge::neutral(n.to_string(), &palette))
                        });
                    if let Some(cb) = tab.on_click {
                        pill = pill.on_click(move |ev, window, cx| cb(ev, window, cx));
                    }
                    pill
                }))
        };

        let collapse_btn = self.on_collapse.map(|cb| {
            let mut btn =
                IntIconButton::new("panel-header-collapse", "icons/ui/minus.svg", &palette)
                    .toolbar()
                    .on_click(move |ev, window, cx| cb(ev, window, cx));
            if let Some(tip) = self.collapse_tooltip {
                btn = btn.tooltip(tip);
            }
            btn
        });

        div()
            .h(palette.s(PANEL_HEADER_HEIGHT_PX as f32))
            .w_full()
            .px(palette.s(PANEL_PADDING_X_PX as f32))
            .flex()
            .items_center()
            .justify_between()
            .gap(palette.s(CONTROL_GAP_PX as f32))
            .border_b_1()
            .border_color(rgb(t.island_border))
            .flex_shrink_0()
            .child(left_cluster)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(palette.s(2.0))
                    .flex_shrink_0()
                    .children(self.actions)
                    .when_some(collapse_btn, |el, btn| el.child(btn)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_theme_intui::IntUiMode;

    #[::core::prelude::v1::test]
    fn panel_header_resolves_single_title_and_window_blur_pill_states() {
        let p = IntUiPalette::from_mode(IntUiMode::Dark);
        let t = p.tokens;

        let single = IntPanelHeader::new("Commit", &p).active(true);
        assert_eq!(single.resolved_tab_pill_colors(), None);

        let focused = IntPanelHeader::new("Git", &p)
            .active(true)
            .window_active(true)
            .tab(IntPanelTab::new("t-log", "Log", true));
        assert_eq!(
            focused.resolved_tab_pill_colors(),
            Some((t.island_tab_active_bg, t.island_tab_active_border))
        );

        let blurred_window = IntPanelHeader::new("Git", &p)
            .active(true)
            .window_active(false)
            .tab(IntPanelTab::new("t-log", "Log", true));
        assert_eq!(
            blurred_window.resolved_tab_pill_colors(),
            Some((t.island_tab_inactive_bg, t.island_tab_inactive_border))
        );

        let unfocused_pane = IntPanelHeader::new("Git", &p)
            .active(false)
            .window_active(true)
            .tab(IntPanelTab::new("t-log", "Log", true));
        assert_eq!(
            unfocused_pane.resolved_tab_pill_colors(),
            Some((t.island_tab_inactive_bg, t.island_tab_inactive_border))
        );
    }
}
