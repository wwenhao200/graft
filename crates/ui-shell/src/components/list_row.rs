// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::ROW_HEIGHT_DEFAULT_PX;
use crate::components::palette::IntUiPalette;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::ops::Range;
use std::rc::Rc;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Resolve Int UI selection background distinguishing `Selected-Active` (`#2E436E`/`#D4E2FF`)
/// from unfocused `Selected-Inactive` (`#43454A`/`#DFE1E5`).
pub fn selection_background(
    selected: bool,
    pane_active: bool,
    palette: &IntUiPalette,
) -> Option<u32> {
    if !selected {
        None
    } else if pane_active {
        Some(palette.tokens.selected_active)
    } else {
        Some(palette.tokens.selected_inactive)
    }
}

/// Partition `text` into non-overlapping `(slice, is_match)` segments for Speed Search highlighting.
/// Safely clamps to valid UTF-8 char boundaries so CJK and emoji labels never panic.
pub fn split_highlight_segments(text: &str, ranges: &[Range<usize>]) -> Vec<(String, bool)> {
    if ranges.is_empty() {
        return vec![(text.to_string(), false)];
    }
    let mut out = Vec::new();
    let mut cursor = 0usize;
    for r in ranges {
        let start = r.start.clamp(cursor, text.len());
        let end = r.end.clamp(start, text.len());
        if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            continue;
        }
        if start > cursor {
            out.push((text[cursor..start].to_string(), false));
        }
        if end > start {
            out.push((text[start..end].to_string(), true));
        }
        cursor = end;
    }
    if cursor < text.len() {
        out.push((text[cursor..].to_string(), false));
    }
    if out.is_empty() {
        out.push((text.to_string(), false));
    }
    out
}

/// Dense 22–24px IntelliJ tree/list row with `Selected-Active` / `Selected-Inactive`,
/// Speed Search highlight rendering, muted secondary path, and trailing/hover actions.
#[derive(IntoElement)]
pub struct IntListRow {
    id: ElementId,
    height_px: f32,
    indent_depth: usize,
    rounded: bool,
    selected: bool,
    pane_active: bool,
    focused: bool,
    disabled: bool,
    palette: IntUiPalette,
    leading: Option<AnyElement>,
    label: Option<SharedString>,
    label_color: Option<u32>,
    label_weight: Option<FontWeight>,
    label_highlights: Vec<Range<usize>>,
    secondary: Option<SharedString>,
    no_truncate_secondary: bool,
    tooltip: Option<SharedString>,
    trailing: Vec<AnyElement>,
    hover_actions: Vec<AnyElement>,
    on_click: Option<ClickHandler>,
}

impl IntListRow {
    pub fn new(id: impl Into<ElementId>, palette: &IntUiPalette) -> Self {
        Self {
            id: id.into(),
            height_px: ROW_HEIGHT_DEFAULT_PX as f32,
            indent_depth: 0,
            rounded: true,
            selected: false,
            pane_active: true,
            focused: false,
            disabled: false,
            palette: palette.clone(),
            leading: None,
            label: None,
            label_color: None,
            label_weight: None,
            label_highlights: Vec::new(),
            secondary: None,
            no_truncate_secondary: false,
            tooltip: None,
            trailing: Vec::new(),
            hover_actions: Vec::new(),
            on_click: None,
        }
    }

    pub fn height(mut self, height_px: u32) -> Self {
        self.height_px = height_px as f32;
        self
    }

    /// Tree indentation depth (`14px` per level).
    pub fn indent(mut self, depth: usize) -> Self {
        self.indent_depth = depth;
        self
    }

    pub fn square(mut self) -> Self {
        self.rounded = false;
        self
    }

    pub fn selected(mut self, selected: bool, pane_active: bool) -> Self {
        self.selected = selected;
        self.pane_active = pane_active;
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading = Some(el.into_any_element());
        self
    }

    pub fn label(mut self, text: impl Into<SharedString>) -> Self {
        self.label = Some(text.into());
        self
    }

    pub fn label_color(mut self, color: u32) -> Self {
        self.label_color = Some(color);
        self
    }

    pub fn label_weight(mut self, weight: FontWeight) -> Self {
        self.label_weight = Some(weight);
        self
    }

    pub fn highlight_ranges(mut self, ranges: Vec<Range<usize>>) -> Self {
        self.label_highlights = ranges;
        self
    }

    pub fn secondary(mut self, text: impl Into<SharedString>) -> Self {
        self.secondary = Some(text.into());
        self
    }

    /// Allow label and secondary path text to expand naturally for horizontal scroll containers.
    pub fn no_truncate_secondary(mut self) -> Self {
        self.no_truncate_secondary = true;
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn trailing(mut self, el: impl IntoElement) -> Self {
        self.trailing.push(el.into_any_element());
        self
    }

    pub fn hover_action(mut self, el: impl IntoElement) -> Self {
        self.hover_actions.push(el.into_any_element());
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

impl RenderOnce for IntListRow {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.palette.tokens;
        let sel_bg = selection_background(self.selected, self.pane_active, &self.palette);
        // Official Jewel `SimpleListItemColors`: selected rows retain crisp Gray12 / Gray1 text
        let text_col = if self.disabled {
            t.disabled_fg
        } else {
            self.label_color.unwrap_or(t.text_primary)
        };
        let has_hover_actions = !self.hover_actions.is_empty();
        let has_trailing = !self.trailing.is_empty();
        let hover_overlay_bg = sel_bg.unwrap_or(t.hover_surface);
        let group_name = SharedString::from(format!("int-row-{}", self.id));

        let no_trunc = self.no_truncate_secondary;
        let label_weight = self.label_weight;
        let label_el = self.label.map(|text| {
            let segments = split_highlight_segments(&text, &self.label_highlights);
            let mut container = div()
                .flex()
                .items_center()
                .when(!no_trunc, |el| {
                    el.min_w_0()
                        .flex_shrink(1.0)
                        .overflow_hidden()
                        .text_ellipsis()
                })
                .when(no_trunc, |el| el.flex_shrink_0())
                .whitespace_nowrap()
                .text_size(self.palette.font(13.0))
                .when_some(label_weight, |el, w| el.font_weight(w))
                .text_color(rgb(text_col));
            for (seg, is_match) in segments {
                container = container.child(
                    div()
                        .when(is_match, |el| {
                            el.rounded(self.palette.s(3.0))
                                .bg(rgb(t.speed_search_match_bg))
                                .text_color(rgb(t.text_bright))
                                .font_weight(FontWeight::SEMIBOLD)
                        })
                        .child(seg),
                );
            }
            container
        });

        let p = &self.palette;
        let left_pad = p.s_f32(6.0 + (self.indent_depth as f32) * 14.0);
        let mut row = div()
            .id(self.id)
            .relative()
            .group(group_name.clone())
            .h(p.s(self.height_px))
            .min_w_full()
            .when(!no_trunc, |el| el.w_full().min_w_0().overflow_hidden())
            .pl(px(left_pad))
            .pr(p.s(6.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(p.s(5.0))
            .when(self.rounded, |el| el.rounded(p.s(4.0)))
            .when_some(sel_bg, |el, bg| el.bg(rgb(bg)))
            .when(self.focused && !self.disabled, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .when(self.rounded, |d| d.rounded(p.s(4.0)))
                        .border_1()
                        .border_color(rgb(t.focus_ring)),
                )
            })
            .when(!self.disabled && sel_bg.is_none(), |el| {
                el.hover(move |s| s.bg(rgb(t.hover_surface)))
                    .active(move |s| s.bg(rgb(t.pressed_surface)))
            })
            .when(!self.disabled, |el| el.cursor_pointer())
            .when_some(self.leading, |el, leading| {
                el.child(div().flex_shrink_0().flex().items_center().child(leading))
            })
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(p.s(6.0))
                    .when(!no_trunc, |el| el.min_w_0().overflow_hidden())
                    .when_some(label_el, |el, lbl| el.child(lbl))
                    .when_some(self.secondary, |el, sec| {
                        el.child(
                            div()
                                .when(!no_trunc, |el| {
                                    el.min_w_0()
                                        .flex_1()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                })
                                .when(no_trunc, |el| el.flex_shrink_0())
                                .whitespace_nowrap()
                                .text_size(p.font(12.0))
                                .text_color(rgb(t.text_muted))
                                .child(sec),
                        )
                    }),
            )
            .when(has_trailing, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.s(4.0))
                        .flex_shrink_0()
                        .children(self.trailing),
                )
            })
            .when(has_hover_actions, |el| {
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(p.s(if has_trailing { 26.0 } else { 6.0 }))
                        .pl(p.s(4.0))
                        .flex()
                        .items_center()
                        .gap(p.s(2.0))
                        .bg(rgb(hover_overlay_bg))
                        .opacity(0.0)
                        .group_hover(group_name, |s| s.opacity(1.0))
                        .children(self.hover_actions),
                )
            });

        if let Some(tip) = self.tooltip {
            row = row.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
        }

        if !self.disabled
            && let Some(cb) = self.on_click
        {
            row = row.on_click(move |ev, window, cx| cb(ev, window, cx));
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_theme_intui::IntUiMode;

    #[::core::prelude::v1::test]
    fn list_row_builder_accepts_no_truncate_weight_and_tooltip() {
        let p = IntUiPalette::from_mode(IntUiMode::Dark);
        let row = IntListRow::new("row-test", &p)
            .label("Changes")
            .label_weight(FontWeight::SEMIBOLD)
            .secondary("3 files")
            .no_truncate_secondary()
            .tooltip("Changes — 3 files");
        assert!(row.no_truncate_secondary);
        assert_eq!(row.label_weight, Some(FontWeight::SEMIBOLD));
        assert_eq!(row.tooltip.as_deref(), Some("Changes — 3 files"));
    }
}
