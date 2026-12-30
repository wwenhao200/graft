// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

use crate::components::button::IntIconButton;
use crate::components::palette::{IconSize, IntUiPalette};
use crate::{
    ALERT_WIDTH_DEFAULT_PX, ALERT_WIDTH_WIDE_PX, BUTTON_GROUP_GAP_PX, DIALOG_FOOTER_HEIGHT_PX,
    DIALOG_PADDING_X_PX, DIALOG_PADDING_Y_PX, OVERLAY_RADIUS_PX,
};
use gpui_kit::component::theme::Theme;
use gpui_kit::component::{Root, TitleBar};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_theme_intui::IntUiTokens;
use std::rc::Rc;

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
type DismissHandler = Rc<dyn Fn(&(), &mut Window, &mut App) + 'static>;

/// Step a popover highlight index forward or backward with wrap-around.
pub fn popover_step_index(current: usize, delta: isize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let len = count as isize;
    ((current % count) as isize + delta).rem_euclid(len) as usize
}

/// Shared full-viewport transparent backdrop for anchored popovers and context menus.
/// Enforces consistent Left / Right / Middle mouse-down + wheel scroll dismissal while
/// stopping propagation so underlying panes never receive stray clicks or scrolls.
#[derive(IntoElement)]
pub struct IntPopoverBackdrop {
    id: ElementId,
    on_dismiss: Option<DismissHandler>,
    children: Vec<AnyElement>,
}

impl IntPopoverBackdrop {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            on_dismiss: None,
            children: Vec::new(),
        }
    }

    pub fn on_dismiss(mut self, handler: impl Fn(&(), &mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }

    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.children.push(el.into_any_element());
        self
    }
}

impl RenderOnce for IntPopoverBackdrop {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut backdrop = div().id(self.id).absolute().inset_0().occlude();
        if let Some(cb) = self.on_dismiss {
            let cb_left = Rc::clone(&cb);
            let cb_right = Rc::clone(&cb);
            let cb_mid = Rc::clone(&cb);
            let cb_scroll = Rc::clone(&cb);
            backdrop = backdrop
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    cb_left(&(), window, cx);
                })
                .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    cx.stop_propagation();
                    cb_right(&(), window, cx);
                })
                .on_mouse_down(MouseButton::Middle, move |_, window, cx| {
                    cx.stop_propagation();
                    cb_mid(&(), window, cx);
                })
                .on_scroll(move |_, window, cx| {
                    cx.stop_propagation();
                    cb_scroll(&(), window, cx);
                });
        } else {
            backdrop = backdrop
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation());
        }
        backdrop.children(self.children)
    }
}

/// Elevated Int UI floating popover card (`8px` radius, subtle shadow, backdrop click-away).
#[derive(IntoElement)]
pub struct IntPopoverCard {
    id: ElementId,
    top_px: f32,
    left_px: f32,
    raw_position: bool,
    non_occluding: bool,
    width_px: f32,
    advertiser: Option<SharedString>,
    palette: IntUiPalette,
    on_dismiss: Option<DismissHandler>,
    children: Vec<AnyElement>,
}

impl IntPopoverCard {
    pub fn new(id: impl Into<ElementId>, palette: &IntUiPalette) -> Self {
        Self {
            id: id.into(),
            top_px: 42.0,
            left_px: 10.0,
            raw_position: false,
            non_occluding: false,
            width_px: 360.0,
            advertiser: None,
            palette: palette.clone(),
            on_dismiss: None,
            children: Vec::new(),
        }
    }

    pub fn advertiser(mut self, hint: impl Into<SharedString>) -> Self {
        self.advertiser = Some(hint.into());
        self
    }

    pub fn position(mut self, left_px: f32, top_px: f32) -> Self {
        self.left_px = left_px;
        self.top_px = top_px;
        self.raw_position = false;
        self
    }

    /// Position using already-scaled window logical coordinates (e.g. from mouse events).
    pub fn screen_position(mut self, left_px: f32, top_px: f32) -> Self {
        self.left_px = left_px;
        self.top_px = top_px;
        self.raw_position = true;
        self
    }

    /// Render as a floating card without a full-window blocking backdrop so dragging and
    /// scrolling outside the card continue uninterrupted.
    pub fn non_occluding(mut self) -> Self {
        self.non_occluding = true;
        self
    }

    pub fn width(mut self, width_px: f32) -> Self {
        self.width_px = width_px;
        self
    }

    pub fn on_dismiss(mut self, handler: impl Fn(&(), &mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }

    pub fn child(mut self, el: impl IntoElement) -> Self {
        self.children.push(el.into_any_element());
        self
    }
}

impl RenderOnce for IntPopoverCard {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        crate::components::focus_ring::set_tab_stops_suppressed(false);
        let t = self.palette.tokens;
        let p = &self.palette;
        let on_dismiss = self.on_dismiss;
        let non_occluding = self.non_occluding;
        let scroll_dismiss = if non_occluding {
            on_dismiss.clone()
        } else {
            None
        };

        let card = div()
            .id(self.id.clone())
            .absolute()
            .top(if self.raw_position {
                px(self.top_px)
            } else {
                p.s(self.top_px)
            })
            .left(if self.raw_position {
                px(self.left_px)
            } else {
                p.s(self.left_px)
            })
            .w(p.s(self.width_px))
            .rounded(p.s(OVERLAY_RADIUS_PX as f32))
            .bg(rgb(t.popover_surface))
            .border_1()
            .border_color(rgb(t.popup_border))
            .shadow(p.overlay_shadow())
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_scroll(move |_, window, cx| {
                if let Some(cb) = scroll_dismiss.as_ref() {
                    cb(&(), window, cx);
                } else {
                    cx.stop_propagation();
                }
            })
            .on_click(|_, _, cx| cx.stop_propagation())
            .children(self.children)
            .when_some(self.advertiser, |el, hint| {
                el.child(
                    div()
                        .px(p.s(12.0))
                        .py(p.s(6.0))
                        .bg(rgb(t.popup_advertiser_bg))
                        .flex()
                        .items_center()
                        .text_size(p.font(12.0))
                        .line_height(p.line_height(16.0))
                        .text_color(rgb(t.text_muted))
                        .child(hint),
                )
            });

        if non_occluding {
            card.into_any_element()
        } else {
            let mut backdrop =
                IntPopoverBackdrop::new(SharedString::from(format!("{}-backdrop", self.id)));
            if let Some(cb) = on_dismiss {
                backdrop = backdrop.on_dismiss(move |_, window, cx| cb(&(), window, cx));
            }
            backdrop.child(card).into_any_element()
        }
    }
}

/// Centered Int UI desktop modal dialog (`8px` radius, dimmed scrim, subtle shadow, header/body/footer).
#[derive(IntoElement)]
pub struct IntModalDialog {
    id: ElementId,
    title: SharedString,
    title_icon: Option<AnyElement>,
    width_px: f32,
    height_px: Option<f32>,
    top_offset_px: Option<f32>,
    card_bg: Option<u32>,
    header_bar: bool,
    headless: bool,
    native_window: bool,
    flush_body: bool,
    flush_footer: bool,
    dismiss_on_backdrop: bool,
    palette: IntUiPalette,
    on_close: Option<ClickHandler>,
    on_card_click: Option<ClickHandler>,
    body: Vec<AnyElement>,
    footer: Vec<AnyElement>,
}

impl IntModalDialog {
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        palette: &IntUiPalette,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            title_icon: None,
            width_px: 480.0,
            height_px: None,
            top_offset_px: None,
            card_bg: None,
            header_bar: false,
            headless: false,
            native_window: false,
            flush_body: false,
            flush_footer: false,
            dismiss_on_backdrop: false,
            palette: palette.clone(),
            on_close: None,
            on_card_click: None,
            body: Vec::new(),
            footer: Vec::new(),
        }
    }

    /// Optional leading icon rendered next to the dialog title (e.g. app icon in IDEA Settings).
    pub fn title_icon(mut self, icon: impl IntoElement) -> Self {
        self.title_icon = Some(icon.into_any_element());
        self
    }

    pub fn width(mut self, width_px: f32) -> Self {
        self.width_px = width_px;
        self
    }

    pub fn height(mut self, height_px: f32) -> Self {
        self.height_px = Some(height_px);
        self
    }

    pub fn top_offset(mut self, top_px: f32) -> Self {
        self.top_offset_px = Some(top_px);
        self
    }

    pub fn card_bg(mut self, bg: u32) -> Self {
        self.card_bg = Some(bg);
        self
    }

    /// Render a `36px` IDEA window-style header bar with bottom hairline border (IDEA Settings style).
    pub fn header_bar(mut self, enabled: bool) -> Self {
        self.header_bar = enabled;
        self
    }

    /// Omit the title bar completely (e.g. Search Everywhere / Command Palette).
    pub fn headless(mut self) -> Self {
        self.headless = true;
        self
    }

    /// Render full-bleed inside a native OS dialog window (`IntNativeDialogWindow`),
    /// omitting the backdrop scrim, floating card frame, and custom traffic-light header.
    pub fn native_window(mut self) -> Self {
        self.native_window = true;
        self
    }

    /// Mount body children flush inside a flex-1 container without default `20px` padding.
    pub fn flush_body(mut self) -> Self {
        self.flush_body = true;
        self
    }

    /// Mount footer children flush without default padded right-aligned wrapper.
    pub fn flush_footer(mut self) -> Self {
        self.flush_footer = true;
        self
    }

    /// Allow clicking outside the dialog on the dimmed scrim to dismiss it (default `false` for true modals).
    pub fn dismiss_on_backdrop(mut self, enabled: bool) -> Self {
        self.dismiss_on_backdrop = enabled;
        self
    }

    pub fn on_close(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }

    pub fn on_card_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_card_click = Some(Rc::new(handler));
        self
    }

    pub fn body(mut self, el: impl IntoElement) -> Self {
        self.body.push(el.into_any_element());
        self
    }

    pub fn footer(mut self, el: impl IntoElement) -> Self {
        self.footer.push(el.into_any_element());
        self
    }
}

impl RenderOnce for IntModalDialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        crate::components::focus_ring::set_tab_stops_suppressed(false);
        let modal_key = ElementId::Name(SharedString::from(format!("modal-focus-{}", self.id)));
        let modal_fh = window
            .use_keyed_state(modal_key, cx, |_, cx| cx.focus_handle().tab_stop(false))
            .read(cx)
            .clone();
        let fh_trap = modal_fh.clone();
        window.defer(cx, move |window, cx| {
            if !fh_trap.contains_focused(window, cx) {
                window.focus(&fh_trap, cx);
            }
        });
        let t = self.palette.tokens;
        let scrim = rgba(t.modal_scrim_rgba);
        let close_cb = self.on_close.clone();

        let p = &self.palette;
        let card_bg = self.card_bg.unwrap_or(t.popover_surface);
        let dialog_radius = (OVERLAY_RADIUS_PX as f32).max(10.0);
        let card_click_cb = self.on_card_click;
        let mut card = if self.native_window {
            div()
                .id(self.id.clone())
                .track_focus(&modal_fh)
                .size_full()
                .bg(rgb(card_bg))
                .overflow_hidden()
                .flex()
                .flex_col()
                .on_click(move |ev, window, cx| {
                    if let Some(cb) = &card_click_cb {
                        cb(ev, window, cx);
                    }
                })
        } else {
            div()
                .id(self.id.clone())
                .track_focus(&modal_fh)
                .w(p.s(self.width_px))
                .max_w_full()
                .when_some(self.height_px, |el, h| el.h(p.s(h)).max_h_full())
                .rounded(p.s(dialog_radius))
                .bg(rgb(card_bg))
                .border_1()
                .border_color(rgb(t.popup_border))
                .shadow(p.overlay_shadow())
                .overflow_hidden()
                .flex()
                .flex_col()
                .on_click(move |ev, window, cx| {
                    cx.stop_propagation();
                    if let Some(cb) = &card_click_cb {
                        cb(ev, window, cx);
                    }
                })
        };

        if !self.headless && !self.native_window {
            let has_icon = self.title_icon.is_some();
            let header = if cfg!(target_os = "macos") {
                let mut red_dot = div()
                    .id(SharedString::from(format!("{}-close", self.id)))
                    .w(p.s(12.0))
                    .h(p.s(12.0))
                    .rounded_full()
                    .bg(rgb(0xFF5F57))
                    .border_1()
                    .border_color(rgba(0x00000028))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0xFF3B30)));
                if let Some(cb) = close_cb {
                    red_dot = red_dot.on_click(move |ev, window, cx| {
                        cx.stop_propagation();
                        cb(ev, window, cx);
                    });
                }
                let mid_dot = div()
                    .w(p.s(12.0))
                    .h(p.s(12.0))
                    .rounded_full()
                    .bg(rgb(if p.is_dark() { 0x4B4D52 } else { 0xD0D0D0 }))
                    .border_1()
                    .border_color(if p.is_dark() {
                        rgba(0xFFFFFF18)
                    } else {
                        rgba(0x00000018)
                    });
                let green_dot = div()
                    .w(p.s(12.0))
                    .h(p.s(12.0))
                    .rounded_full()
                    .bg(rgb(0x28C840))
                    .border_1()
                    .border_color(rgba(0x00000028));

                div()
                    .h(p.s(crate::DIALOG_TITLEBAR_HEIGHT_PX as f32))
                    .w_full()
                    .rounded_t(p.s((dialog_radius - 1.0).max(0.0)))
                    .px(p.s(14.0))
                    .when(self.header_bar, |el| {
                        el.bg(rgb(card_bg))
                            .border_b_1()
                            .border_color(rgb(t.hairline_border))
                    })
                    .flex()
                    .items_center()
                    .gap(p.s(12.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(8.0))
                            .flex_shrink_0()
                            .child(red_dot)
                            .child(mid_dot)
                            .child(green_dot),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(p.s(10.0))
                            .when_some(self.title_icon, |el, icon| el.child(icon))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(p.font(13.0))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(rgb(t.text_primary))
                                    .child(self.title),
                            ),
                    )
            } else {
                let mut close_btn = IntIconButton::new(
                    SharedString::from(format!("{}-close", self.id)),
                    "icons/ui/close.svg",
                    &self.palette,
                )
                .dialog_close();
                if let Some(cb) = close_cb {
                    close_btn = close_btn.on_click(move |ev, window, cx| cb(ev, window, cx));
                }
                div()
                    .h(p.s(crate::DIALOG_TITLEBAR_HEIGHT_PX as f32))
                    .w_full()
                    .rounded_t(p.s((dialog_radius - 1.0).max(0.0)))
                    .pl(p.s(if has_icon { 14.0 } else { 16.0 }))
                    .pr_0()
                    .when(self.header_bar, |el| {
                        el.bg(rgb(card_bg))
                            .border_b_1()
                            .border_color(rgb(t.hairline_border))
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(p.s(10.0))
                            .when_some(self.title_icon, |el, icon| el.child(icon))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(p.font(13.0))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(rgb(t.text_primary))
                                    .child(self.title),
                            ),
                    )
                    .child(close_btn)
            };
            card = card.child(header);
        }

        if self.flush_body {
            card = card.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .children(self.body),
            );
        } else {
            card = card.child(
                div()
                    .when(self.native_window, |el| {
                        el.flex_1().min_h_0().w_full().overflow_hidden()
                    })
                    .px(p.s(DIALOG_PADDING_X_PX as f32))
                    .pt(p.s(if self.header_bar || self.native_window {
                        DIALOG_PADDING_Y_PX as f32
                    } else {
                        8.0
                    }))
                    .pb(p.s(16.0))
                    .flex()
                    .flex_col()
                    .gap(p.s(12.0))
                    .children(self.body),
            );
        }

        if !self.footer.is_empty() {
            if self.flush_footer {
                card = card.children(self.footer);
            } else {
                card = card.child(
                    div()
                        .flex_shrink_0()
                        .px(p.s(DIALOG_PADDING_X_PX as f32))
                        .when(self.header_bar, |el| {
                            el.min_h(p.s(DIALOG_FOOTER_HEIGHT_PX as f32))
                                .py(p.s(12.0))
                                .border_t_1()
                                .border_color(rgb(t.hairline_border))
                        })
                        .when(!self.header_bar, |el| el.pt(p.s(4.0)).pb(p.s(16.0)))
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(p.s(BUTTON_GROUP_GAP_PX as f32))
                        .children(self.footer),
                );
            }
        }

        if self.native_window {
            return card.into_any_element();
        }

        let mut overlay = div()
            .id(SharedString::from(format!("{}-scrim", self.id)))
            .absolute()
            .inset_0()
            .bg(scrim)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .justify_center()
            .when_some(self.top_offset_px, |el, top| el.items_start().pt(p.s(top)))
            .when(self.top_offset_px.is_none(), |el| el.items_center());

        if self.dismiss_on_backdrop {
            if let Some(cb) = self.on_close {
                overlay = overlay.on_click(move |ev, window, cx| cb(ev, window, cx));
            }
        } else {
            overlay = overlay.on_click(|_, _, cx| cx.stop_propagation());
        }

        overlay.child(card).into_any_element()
    }
}

/// Configuration for opening a standalone native OS dialog window via [`open_native_dialog_window`].
pub struct IntNativeDialogOptions {
    pub title: SharedString,
    pub width_px: f32,
    pub height_px: f32,
}

type DialogTitleFn<T> = Box<dyn Fn(&T, &App) -> SharedString>;
type DialogOpenFn<T> = Box<dyn Fn(&T, &App) -> bool>;
type DialogRenderFn<T> =
    Box<dyn Fn(&mut T, &IntUiPalette, &mut Window, &mut Context<T>) -> AnyElement>;
type DialogEscapeFn<T> = Box<dyn Fn(&mut T, &mut Window, &mut Context<T>) -> bool>;
type DialogCloseFn<T> = Rc<dyn Fn(&mut T, &mut Context<T>)>;

/// Reusable native OS dialog window host (`TitleBar` + live theme/zoom sync + owner observation
/// + `Esc` interception + automatic window close when `is_open` flips false).
pub struct IntNativeDialogWindow<T: 'static> {
    owner: Entity<T>,
    title_fn: DialogTitleFn<T>,
    is_open_fn: DialogOpenFn<T>,
    render_fn: DialogRenderFn<T>,
    on_escape_fn: DialogEscapeFn<T>,
    on_close_fn: DialogCloseFn<T>,
    closing: bool,
    _subscription: Subscription,
}

impl<T: 'static> IntNativeDialogWindow<T> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        owner: Entity<T>,
        window: &mut Window,
        title_fn: impl Fn(&T, &App) -> SharedString + 'static,
        is_open_fn: impl Fn(&T, &App) -> bool + 'static,
        render_fn: impl Fn(&mut T, &IntUiPalette, &mut Window, &mut Context<T>) -> AnyElement + 'static,
        on_escape_fn: impl Fn(&mut T, &mut Window, &mut Context<T>) -> bool + 'static,
        on_close_fn: impl Fn(&mut T, &mut Context<T>) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.observe(&owner, |_, _, cx| cx.notify());
        let on_close_rc: DialogCloseFn<T> = Rc::new(on_close_fn);
        let owner_for_close = owner.clone();
        let close_cb = Rc::clone(&on_close_rc);
        window.on_window_should_close(cx, move |_window, cx| {
            owner_for_close.update(cx, |owner, owner_cx| {
                close_cb(owner, owner_cx);
            });
            true
        });
        Self {
            owner,
            title_fn: Box::new(title_fn),
            is_open_fn: Box::new(is_open_fn),
            render_fn: Box::new(render_fn),
            on_escape_fn: Box::new(on_escape_fn),
            on_close_fn: on_close_rc,
            closing: false,
            _subscription: subscription,
        }
    }
}

impl<T: 'static> Render for IntNativeDialogWindow<T> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = IntUiPalette::from_theme(Theme::global(cx));
        let t = p.tokens;
        let is_open = (self.is_open_fn)(self.owner.read(cx), cx);
        if !is_open {
            if !self.closing {
                self.closing = true;
                window.defer(cx, |window, _| {
                    window.remove_window();
                });
            }
            return div()
                .size_full()
                .bg(rgb(t.panel_surface))
                .into_any_element();
        }

        let title_text = (self.title_fn)(self.owner.read(cx), cx);
        let content = self.owner.update(cx, |owner, owner_cx| {
            (self.render_fn)(owner, &p, window, owner_cx)
        });

        let on_close_btn = Rc::clone(&self.on_close_fn);
        let owner_for_close_btn = self.owner.clone();

        div()
            .id("int-native-dialog-window-root")
            .size_full()
            .bg(rgb(t.panel_surface))
            .text_color(rgb(t.text_primary))
            .font_family(p.ui_font.clone())
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    let consumed = this.owner.update(cx, |owner, owner_cx| {
                        (this.on_escape_fn)(owner, window, owner_cx)
                    });
                    if !consumed {
                        let close_cb = Rc::clone(&this.on_close_fn);
                        this.owner.update(cx, |owner, owner_cx| {
                            close_cb(owner, owner_cx);
                        });
                        window.remove_window();
                    }
                }
            }))
            .child(
                TitleBar::new()
                    .h(p.s(crate::DIALOG_TITLEBAR_HEIGHT_PX as f32))
                    .bg(rgb(t.panel_surface))
                    .border_b_1()
                    .border_color(rgb(t.hairline_border))
                    .when(!cfg!(target_os = "macos"), |el| {
                        el.window_controls(false).pl(px(0.0)).pr(px(0.0))
                    })
                    .when(cfg!(target_os = "macos") && window.is_fullscreen(), |el| {
                        el.pl(px(0.0))
                    })
                    .child(
                        div()
                            .h_full()
                            .w_full()
                            .pl(p.s(14.0))
                            .pr(p.s(if cfg!(target_os = "macos") { 14.0 } else { 0.0 }))
                            .flex()
                            .items_center()
                            .gap(p.s(10.0))
                            .overflow_hidden()
                            .when(!cfg!(target_os = "macos"), |el| {
                                el.child(
                                    div()
                                        .w(p.s(18.0))
                                        .h(p.s(18.0))
                                        .flex_shrink_0()
                                        .rounded(p.s(4.0))
                                        .bg(rgb(t.accent))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(p.icon(
                                            "icons/ui/graft-mark.svg",
                                            IconSize::Xs,
                                            t.accent_fg,
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(p.font(13.0))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(rgb(t.text_primary))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(title_text),
                            )
                            .when(!cfg!(target_os = "macos"), |el| {
                                el.child(
                                    div()
                                        .id("int-native-dialog-win-close")
                                        .group("native-dialog-close")
                                        .w(p.s(44.0))
                                        .h_full()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(move |s| {
                                            s.bg(rgb(t.dialog_close_hover_bg))
                                                .text_color(rgb(t.dialog_close_hover_fg))
                                        })
                                        .active(move |s| {
                                            s.bg(rgb(t.dialog_close_pressed_bg))
                                                .text_color(rgb(t.dialog_close_hover_fg))
                                        })
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            let cb = Rc::clone(&on_close_btn);
                                            owner_for_close_btn.update(cx, |owner, owner_cx| {
                                                cb(owner, owner_cx);
                                            });
                                            window.remove_window();
                                        })
                                        .child(
                                            svg()
                                                .path("icons/ui/close.svg")
                                                .size(p.s(IconSize::Sm.px_f32()))
                                                .text_color(rgb(t.text_secondary))
                                                .group_hover("native-dialog-close", move |s| {
                                                    s.text_color(rgb(t.dialog_close_hover_fg))
                                                })
                                                .flex_shrink_0(),
                                        ),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(content),
            )
            .into_any_element()
    }
}

/// Computes the logical OS window size for a native dialog, scaling the base content
/// dimensions by the active `ui_scale`, accounting for the custom `TitleBar` height,
/// and clamping within the available display bounds so controls are never clipped.
pub fn scaled_native_dialog_size(
    width_px: f32,
    height_px: f32,
    ui_scale: f32,
    max_size: Option<(f32, f32)>,
) -> (f32, f32) {
    const TITLEBAR_CHROME_HEIGHT_PX: f32 = crate::DIALOG_TITLEBAR_HEIGHT_PX as f32;
    let scale = ui_scale.clamp(0.75, 2.5);
    let mut w = (width_px * scale).round();
    let mut h = ((height_px + TITLEBAR_CHROME_HEIGHT_PX) * scale).round();
    if let Some((max_w, max_h)) = max_size {
        if max_w > 0.0 {
            w = w.min(max_w.max(320.0));
        }
        if max_h > 0.0 {
            h = h.min(max_h.max(200.0));
        }
    }
    (w, h)
}

/// Opens a standalone native OS dialog window hosting an [`IntNativeDialogWindow`].
#[allow(clippy::too_many_arguments)]
pub fn open_native_dialog_window<T: 'static>(
    owner: Entity<T>,
    options: IntNativeDialogOptions,
    title_fn: impl Fn(&T, &App) -> SharedString + 'static,
    is_open_fn: impl Fn(&T, &App) -> bool + 'static,
    render_fn: impl Fn(&mut T, &IntUiPalette, &mut Window, &mut Context<T>) -> AnyElement + 'static,
    on_escape_fn: impl Fn(&mut T, &mut Window, &mut Context<T>) -> bool + 'static,
    on_close_fn: impl Fn(&mut T, &mut Context<T>) + 'static,
    cx: &mut App,
) -> Task<Result<WindowHandle<Root>>> {
    let ui_scale = IntUiPalette::from_theme(Theme::global(cx)).ui_scale();
    let max_size = cx.primary_display().map(|display| {
        let bounds = display.bounds();
        let w: f32 = bounds.size.width.into();
        let h: f32 = bounds.size.height.into();
        ((w * 0.92).round(), (h * 0.88).round())
    });
    let (win_w, win_h) =
        scaled_native_dialog_size(options.width_px, options.height_px, ui_scale, max_size);
    let mut win_opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(win_w), px(win_h)),
            cx,
        ))),
        kind: if cfg!(target_os = "macos") {
            WindowKind::Normal
        } else {
            WindowKind::Floating
        },
        is_minimizable: false,
        is_movable: true,
        focus: true,
        ..TitleBar::window_options()
    };
    if let Some(tb) = win_opts.titlebar.as_mut() {
        tb.title = Some(options.title);
    }
    cx.open_window(win_opts, move |window, cx| {
        let view = cx.new(|cx| {
            IntNativeDialogWindow::new(
                owner.clone(),
                window,
                title_fn,
                is_open_fn,
                render_fn,
                on_escape_fn,
                on_close_fn,
                cx,
            )
        });
        cx.new(|cx| Root::new(view, window, cx))
    })
}

/// Semantic icon type for headless `IntAlertDialog`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntAlertKind {
    Question,
    Warning,
    Error,
    Info,
}

impl IntAlertKind {
    pub fn icon_path(self) -> &'static str {
        match self {
            Self::Question => "icons/ui/question.svg",
            Self::Warning => "icons/ui/warning.svg",
            Self::Error => "icons/ui/error.svg",
            Self::Info => "icons/ui/info.svg",
        }
    }

    pub fn icon_color(self, t: &IntUiTokens) -> u32 {
        match self {
            Self::Question => t.accent,
            Self::Warning => t.warning,
            Self::Error => t.danger,
            Self::Info => t.accent,
        }
    }
}

/// Logical slot for OS-native alert button ordering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertButtonSlot {
    Primary,
    Secondary,
}

/// Returns `[Secondary, Primary]` on macOS and `[Primary, Secondary]` on Windows/other.
pub fn alert_button_order(is_macos: bool) -> [AlertButtonSlot; 2] {
    if is_macos {
        [AlertButtonSlot::Secondary, AlertButtonSlot::Primary]
    } else {
        [AlertButtonSlot::Primary, AlertButtonSlot::Secondary]
    }
}

/// Headless IntelliJ Int UI Alert Dialog (`int-ui-spec/comp-alert.json`: `370px` default /
/// `440px` wide, `28×28` semantic icon, `16px SemiBold` title, `13px/18px` body, optional
/// detail line & checkbox, OS-native button order).
#[derive(IntoElement)]
pub struct IntAlertDialog {
    id: ElementId,
    title: SharedString,
    body: SharedString,
    body_extra: Option<AnyElement>,
    kind: IntAlertKind,
    wide: bool,
    dismiss_on_backdrop: bool,
    checkbox: Option<AnyElement>,
    primary_action: Option<AnyElement>,
    secondary_action: Option<AnyElement>,
    extra_action: Option<AnyElement>,
    tertiary_action: Option<AnyElement>,
    on_cancel: Option<ClickHandler>,
    palette: IntUiPalette,
}

impl IntAlertDialog {
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        body: impl Into<SharedString>,
        palette: &IntUiPalette,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            body: body.into(),
            body_extra: None,
            kind: IntAlertKind::Question,
            wide: false,
            dismiss_on_backdrop: false,
            checkbox: None,
            primary_action: None,
            secondary_action: None,
            extra_action: None,
            tertiary_action: None,
            on_cancel: None,
            palette: palette.clone(),
        }
    }

    pub fn kind(mut self, kind: IntAlertKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn wide(mut self, wide: bool) -> Self {
        self.wide = wide;
        self
    }

    pub fn dismiss_on_backdrop(mut self, enabled: bool) -> Self {
        self.dismiss_on_backdrop = enabled;
        self
    }

    /// Optional extra content rendered directly beneath the body text (e.g. mono path).
    pub fn body_extra(mut self, el: impl IntoElement) -> Self {
        self.body_extra = Some(el.into_any_element());
        self
    }

    pub fn checkbox(mut self, el: impl IntoElement) -> Self {
        self.checkbox = Some(el.into_any_element());
        self
    }

    pub fn primary_action(mut self, el: impl IntoElement) -> Self {
        self.primary_action = Some(el.into_any_element());
        self
    }

    pub fn secondary_action(mut self, el: impl IntoElement) -> Self {
        self.secondary_action = Some(el.into_any_element());
        self
    }

    /// Optional middle action in 3-button alerts (e.g. "New Window" between Primary and Cancel).
    pub fn extra_action(mut self, el: impl IntoElement) -> Self {
        self.extra_action = Some(el.into_any_element());
        self
    }

    pub fn tertiary_action(mut self, el: impl IntoElement) -> Self {
        self.tertiary_action = Some(el.into_any_element());
        self
    }

    pub fn on_cancel(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_cancel = Some(Rc::new(handler));
        self
    }

    pub fn resolved_width_px(&self) -> f32 {
        if self.wide {
            ALERT_WIDTH_WIDE_PX as f32
        } else {
            ALERT_WIDTH_DEFAULT_PX as f32
        }
    }
}

impl RenderOnce for IntAlertDialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        crate::components::focus_ring::set_tab_stops_suppressed(false);
        let modal_key = ElementId::Name(SharedString::from(format!("alert-focus-{}", self.id)));
        let modal_fh = window
            .use_keyed_state(modal_key, cx, |_, cx| cx.focus_handle().tab_stop(false))
            .read(cx)
            .clone();
        let fh_trap = modal_fh.clone();
        window.defer(cx, move |window, cx| {
            if !fh_trap.contains_focused(window, cx) {
                window.focus(&fh_trap, cx);
            }
        });
        let width_px = self.resolved_width_px();
        let p = &self.palette;
        let t = p.tokens;
        let scrim = if p.is_dark() {
            hsla(0.0, 0.0, 0.0, 0.48)
        } else {
            hsla(0.0, 0.0, 0.0, 0.22)
        };

        let mut primary = self.primary_action;
        let mut extra = self.extra_action;
        let mut secondary = self.secondary_action;
        let mut ordered_actions: Vec<AnyElement> = Vec::with_capacity(3);
        let is_macos = cfg!(target_os = "macos");
        for slot in alert_button_order(is_macos) {
            match slot {
                AlertButtonSlot::Primary => {
                    if let Some(el) = primary.take() {
                        ordered_actions.push(el);
                    }
                    if !is_macos && let Some(el) = extra.take() {
                        ordered_actions.push(el);
                    }
                }
                AlertButtonSlot::Secondary => {
                    if let Some(el) = secondary.take() {
                        ordered_actions.push(el);
                    }
                    if is_macos && let Some(el) = extra.take() {
                        ordered_actions.push(el);
                    }
                }
            }
        }
        if let Some(el) = extra.take() {
            ordered_actions.push(el);
        }

        // Official Int UI `comp-alert.json`: 28×28 semantic icons
        // (`questionDialog` / `infoDialog` filled blue `#4682FA`/`#3574F0`,
        // `errorDialog` filled red `#E55765`, `warningDialog` amber warning triangle).
        let semantic_icon: AnyElement = match self.kind {
            IntAlertKind::Question => {
                let circle_bg = if p.is_dark() { 0x4682FA } else { 0x3574F0 };
                div()
                    .w(p.s(28.0))
                    .h(p.s(28.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(p.s(25.0))
                            .h(p.s(25.0))
                            .rounded_full()
                            .bg(rgb(circle_bg))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(p.icon("icons/ui/question.svg", IconSize::Sm, t.accent_fg)),
                    )
                    .into_any_element()
            }
            IntAlertKind::Info => {
                let circle_bg = if p.is_dark() { 0x4682FA } else { 0x3574F0 };
                div()
                    .w(p.s(28.0))
                    .h(p.s(28.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(p.s(25.0))
                            .h(p.s(25.0))
                            .rounded_full()
                            .bg(rgb(circle_bg))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(p.font(15.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(t.accent_fg))
                            .child("i"),
                    )
                    .into_any_element()
            }
            IntAlertKind::Error => {
                let circle_bg = 0xE55765;
                div()
                    .w(p.s(28.0))
                    .h(p.s(28.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(p.s(25.0))
                            .h(p.s(25.0))
                            .rounded_full()
                            .bg(rgb(circle_bg))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(p.font(15.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(t.accent_fg))
                            .child("!"),
                    )
                    .into_any_element()
            }
            IntAlertKind::Warning => {
                let tri_bg = if p.is_dark() { 0xF2C55C } else { 0xFFAF0F };
                let glyph_fg = if p.is_dark() { 0x5E4D33 } else { t.accent_fg };
                div()
                    .relative()
                    .w(p.s(28.0))
                    .h(p.s(28.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        svg()
                            .path("icons/ui/warning-triangle.svg")
                            .size(p.s(28.0))
                            .text_color(rgb(tri_bg))
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .pt(p.s(5.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(p.s(2.5))
                            .child(
                                div()
                                    .w(p.s(2.8))
                                    .h(p.s(8.0))
                                    .rounded(p.s(1.4))
                                    .bg(rgb(glyph_fg)),
                            )
                            .child(
                                div()
                                    .w(p.s(2.8))
                                    .h(p.s(2.8))
                                    .rounded_full()
                                    .bg(rgb(glyph_fg)),
                            ),
                    )
                    .into_any_element()
            }
        };

        let close_btn = self.on_cancel.as_ref().map(|cb| {
            let cb = Rc::clone(cb);
            div().absolute().top(p.s(8.0)).right(p.s(8.0)).child(
                IntIconButton::new(
                    SharedString::from(format!("{}-close", self.id)),
                    "icons/ui/close.svg",
                    p,
                )
                .compact()
                .icon_color(t.text_secondary)
                .on_click(move |ev, window, cx| cb(ev, window, cx)),
            )
        });

        let card = div()
            .id(self.id.clone())
            .track_focus(&modal_fh)
            .relative()
            .w(p.s(width_px))
            .max_w_full()
            .p(p.s(DIALOG_PADDING_X_PX as f32))
            .rounded(p.s(OVERLAY_RADIUS_PX as f32))
            .bg(rgb(t.popover_surface))
            .border_1()
            .border_color(rgb(t.popup_border))
            .shadow(p.overlay_shadow())
            .flex()
            .flex_col()
            .gap(p.s(18.0))
            .on_click(|_, _, cx| cx.stop_propagation())
            .when_some(close_btn, |el, btn| el.child(btn))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(p.s(12.0))
                    .child(semantic_icon)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pr(p.s(18.0))
                            .flex()
                            .flex_col()
                            .gap(p.s(8.0))
                            .child(
                                div()
                                    .text_size(p.font(14.0))
                                    .line_height(p.line_height(18.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text_bright))
                                    .child(self.title),
                            )
                            .child(
                                div()
                                    .text_size(p.font(13.0))
                                    .line_height(p.line_height(18.0))
                                    .text_color(rgb(t.text_primary))
                                    .child(self.body),
                            )
                            .when_some(self.body_extra, |el, extra| el.child(extra))
                            .when_some(self.checkbox, |el, cb| el.child(cb)),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(p.s(BUTTON_GROUP_GAP_PX as f32))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .when_some(self.tertiary_action, |el, act| el.child(act)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(BUTTON_GROUP_GAP_PX as f32))
                            .children(ordered_actions),
                    ),
            );

        let mut overlay = div()
            .id(SharedString::from(format!("{}-scrim", self.id)))
            .absolute()
            .inset_0()
            .bg(scrim)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .items_center()
            .justify_center();

        if self.dismiss_on_backdrop
            && let Some(cb) = self.on_cancel
        {
            overlay = overlay.on_click(move |ev, window, cx| cb(ev, window, cx));
        } else {
            overlay = overlay.on_click(|_, _, cx| cx.stop_propagation());
        }

        overlay.child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_theme_intui::IntUiMode;

    #[::core::prelude::v1::test]
    fn alert_dialog_ordering_and_widths_match_int_ui_spec() {
        assert_eq!(
            alert_button_order(false),
            [AlertButtonSlot::Primary, AlertButtonSlot::Secondary]
        );
        assert_eq!(
            alert_button_order(true),
            [AlertButtonSlot::Secondary, AlertButtonSlot::Primary]
        );

        let p = IntUiPalette::from_mode(IntUiMode::Dark);
        let default_alert = IntAlertDialog::new("a1", "Delete branch?", "Cannot undo.", &p);
        assert_eq!(default_alert.resolved_width_px(), 370.0);

        let wide_alert =
            IntAlertDialog::new("a2", "Force push?", "History will be overwritten.", &p)
                .kind(IntAlertKind::Warning)
                .wide(true);
        assert_eq!(wide_alert.resolved_width_px(), 440.0);
        assert_eq!(IntAlertKind::Question.icon_path(), "icons/ui/question.svg");
        assert_eq!(IntAlertKind::Warning.icon_path(), "icons/ui/warning.svg");
        assert_eq!(IntAlertKind::Error.icon_path(), "icons/ui/error.svg");
        assert_eq!(IntAlertKind::Info.icon_path(), "icons/ui/info.svg");
    }

    #[::core::prelude::v1::test]
    fn popover_step_index_wraps_and_handles_empty() {
        assert_eq!(popover_step_index(0, 1, 0), 0);
        assert_eq!(popover_step_index(0, 1, 4), 1);
        assert_eq!(popover_step_index(3, 1, 4), 0);
        assert_eq!(popover_step_index(0, -1, 4), 3);
        assert_eq!(popover_step_index(10, 1, 4), 3);
    }

    #[::core::prelude::v1::test]
    fn scaled_native_dialog_size_respects_ui_scale_and_display_clamp() {
        let (w_1x, h_1x) = scaled_native_dialog_size(800.0, 560.0, 1.0, None);
        assert_eq!((w_1x, h_1x), (800.0, 600.0));

        let scale_16px = 16.0 / 13.0;
        let (w_16, h_16) =
            scaled_native_dialog_size(800.0, 560.0, scale_16px, Some((1760.0, 950.0)));
        assert!(w_16 > 980.0 && w_16 <= 1760.0);
        assert!(h_16 > 730.0 && h_16 <= 950.0);

        let (w_clamped, h_clamped) =
            scaled_native_dialog_size(800.0, 560.0, 2.0, Some((1100.0, 700.0)));
        assert_eq!((w_clamped, h_clamped), (1100.0, 700.0));
    }
}
