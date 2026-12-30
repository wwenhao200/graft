// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! In-app Performance & Crash Diagnostics modal built with `IntModalDialog`.

use crate::workbench::{DiagnosticsTab, GraftWindow};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use graft_i18n::translate;
use graft_ui_shell::components::{
    IntButton, IntButtonVariant, IntModalDialog, IntUiPalette, ScrollableElement,
};

const BUCKET_LABELS: [&str; 8] = [
    "<8ms",
    "8-16.7ms",
    "16.7-33ms",
    "33-50ms",
    "50-100ms",
    "100-200ms",
    "200-500ms",
    ">=500ms",
];

impl GraftWindow {
    pub(crate) fn render_diagnostics_modal(
        &self,
        p: &IntUiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = p.tokens;
        let fallback_snap;
        let snap = match self.diagnostics.snapshot.as_ref() {
            Some(s) => s,
            None => {
                fallback_snap = graft_observability::DiagnosticsSnapshot::default();
                &fallback_snap
            }
        };
        let active_tab = self.diagnostics.tab;

        let crash_free_pct = format!("{:.1}%", snap.session_stats.crash_free_rate() * 100.0);
        let frame_summary = format!(
            "{:.1}ms / {} jank",
            snap.frame.p95_ms, snap.frame.jank_count
        );
        let memory_summary = format!(
            "{} / {} MB",
            snap.memory.current_rss_mb, snap.memory.peak_rss_mb
        );
        let reporting_mode = if snap.remote_upload_enabled
            && snap
                .remote_endpoint
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
        {
            format!(
                "{} ({})",
                translate("diagnostics.mode.remote_reserved"),
                snap.outbox_pending_batches
            )
        } else {
            translate("diagnostics.mode.local_only")
        };

        let metric_card = |label: String, value: String, highlight: bool| -> AnyElement {
            div()
                .flex_1()
                .min_w_0()
                .px(p.s(10.0))
                .py(p.s(8.0))
                .rounded(p.s(6.0))
                .bg(rgb(t.panel_surface))
                .border_1()
                .border_color(rgb(t.hairline_border))
                .flex()
                .flex_col()
                .gap(p.s(3.0))
                .child(
                    div()
                        .text_size(p.font(11.0))
                        .text_color(rgb(t.text_muted))
                        .whitespace_nowrap()
                        .child(label),
                )
                .child(
                    div()
                        .text_size(p.font(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if highlight {
                            t.git_modified
                        } else {
                            t.text_primary
                        }))
                        .whitespace_nowrap()
                        .child(value),
                )
                .into_any_element()
        };

        let summary_strip = div()
            .w_full()
            .flex()
            .gap(p.s(8.0))
            .child(metric_card(
                translate("diagnostics.metric.crash_free"),
                crash_free_pct,
                snap.last_unclean_exit.is_some(),
            ))
            .child(metric_card(
                translate("diagnostics.metric.frame_p95"),
                frame_summary,
                snap.severe_freeze_count > 0 || snap.frame.severe_jank_count > 0,
            ))
            .child(metric_card(
                translate("diagnostics.metric.memory"),
                memory_summary,
                false,
            ))
            .child(metric_card(
                translate("diagnostics.metric.reporting"),
                reporting_mode,
                false,
            ));

        let tab_btn = |id: &'static str, tab: DiagnosticsTab, label: String| -> AnyElement {
            let selected = active_tab == tab;
            div()
                .id(id)
                .px(p.s(10.0))
                .py(p.s(5.0))
                .rounded(p.s(5.0))
                .cursor_pointer()
                .text_size(p.font(12.0))
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .bg(rgb(if selected {
                    t.selected_active
                } else {
                    t.island_bg
                }))
                .text_color(rgb(if selected {
                    t.text_primary
                } else {
                    t.text_secondary
                }))
                .hover(move |s| s.bg(rgb(t.hover_surface)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.diagnostics.tab = tab;
                    this.refresh_diagnostics_snapshot();
                    cx.notify();
                }))
                .child(label)
                .into_any_element()
        };

        let tab_bar = div()
            .w_full()
            .flex()
            .items_center()
            .gap(p.s(6.0))
            .pb(p.s(6.0))
            .border_b_1()
            .border_color(rgb(t.hairline_border))
            .child(tab_btn(
                "diag-tab-perf",
                DiagnosticsTab::Performance,
                translate("diagnostics.tab.performance"),
            ))
            .child(tab_btn(
                "diag-tab-slow",
                DiagnosticsTab::SlowOps,
                translate("diagnostics.tab.slow_ops"),
            ))
            .child(tab_btn(
                "diag-tab-crashes",
                DiagnosticsTab::Crashes,
                translate("diagnostics.tab.crashes"),
            ));

        let tab_content: AnyElement = match active_tab {
            DiagnosticsTab::Performance => {
                let max_bucket = snap.frame.buckets.iter().copied().max().unwrap_or(1).max(1);
                let startup_line = format!(
                    "Startup: init={}ms  first_frame={}ms  repo_ready={}ms  |  Total frames: {}  Dropped(>16.7ms): {}  Freezes(warn/severe): {}/{}",
                    snap.startup
                        .init_ms
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "-".to_string()),
                    snap.startup
                        .first_frame_ms
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "-".to_string()),
                    snap.startup
                        .first_repo_ready_ms
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "-".to_string()),
                    snap.frame.total_frames,
                    snap.frame.dropped_count,
                    snap.warning_freeze_count,
                    snap.severe_freeze_count,
                );
                let attr = snap.memory.attribution;
                let attribution_line = format!(
                    "Memory attribution: commits={}  files={}  changes_cache={}KB  diff_tabs={}  file_tabs={}  dir_entries={}  windows={}  ptys={}",
                    attr.commits,
                    attr.status_entries,
                    attr.changes_cache_kb,
                    attr.diff_tabs,
                    attr.file_tabs,
                    attr.project_dir_entries,
                    snap.memory.open_windows,
                    snap.memory.active_ptys,
                );
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(p.s(10.0))
                    .child(
                        div()
                            .text_size(p.font(12.0))
                            .text_color(rgb(t.text_secondary))
                            .child(startup_line),
                    )
                    .child(
                        div()
                            .font_family(p.mono_font.clone())
                            .text_size(p.font(11.0))
                            .text_color(rgb(t.text_muted))
                            .child(attribution_line),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(p.s(4.0))
                            .children((0..8).map(|i| {
                                let count = snap.frame.buckets[i];
                                let ratio = (count as f32 / max_bucket as f32).clamp(0.0, 1.0);
                                let bar_w = (ratio * 280.0).max(if count > 0 { 4.0 } else { 0.0 });
                                let bar_color = if i >= 5 {
                                    t.git_deleted
                                } else if i >= 3 {
                                    t.git_modified
                                } else {
                                    t.accent
                                };
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap(p.s(8.0))
                                    .child(
                                        div()
                                            .w(p.s(74.0))
                                            .font_family(p.mono_font.clone())
                                            .text_size(p.font(11.0))
                                            .text_color(rgb(t.text_muted))
                                            .child(BUCKET_LABELS[i]),
                                    )
                                    .child(
                                        div()
                                            .w(p.s(280.0))
                                            .h(p.s(10.0))
                                            .rounded(p.s(3.0))
                                            .bg(rgb(t.panel_surface))
                                            .child(
                                                div()
                                                    .w(p.s(bar_w))
                                                    .h_full()
                                                    .rounded(p.s(3.0))
                                                    .bg(rgb(bar_color)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(p.mono_font.clone())
                                            .text_size(p.font(11.0))
                                            .text_color(rgb(t.text_secondary))
                                            .child(count.to_string()),
                                    )
                            })),
                    )
                    .when(!snap.recent_slow_frames.is_empty(), |el| {
                        el.child(div().flex().flex_col().gap(p.s(4.0)).children(
                            snap.recent_slow_frames.iter().take(6).map(|sf| {
                                let detail_suffix = sf
                                    .detail
                                    .as_deref()
                                    .map(|d| format!(" ({d})"))
                                    .unwrap_or_default();
                                div()
                                    .px(p.s(8.0))
                                    .py(p.s(4.0))
                                    .rounded(p.s(4.0))
                                    .bg(rgb(t.panel_surface))
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_primary))
                                    .child(format!(
                                        "[SlowFrame] {} {:.1}ms in {}{}",
                                        sf.surface, sf.duration_ms, sf.active_view, detail_suffix
                                    ))
                            }),
                        ))
                    })
                    .child(if snap.recent_freezes.is_empty() {
                        div()
                            .text_size(p.font(12.0))
                            .text_color(rgb(t.text_muted))
                            .child(translate("diagnostics.no_freezes"))
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_col()
                            .gap(p.s(4.0))
                            .children(snap.recent_freezes.iter().rev().take(8).map(|f| {
                                div()
                                    .px(p.s(8.0))
                                    .py(p.s(4.0))
                                    .rounded(p.s(4.0))
                                    .bg(rgb(t.panel_surface))
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_primary))
                                    .child(format!(
                                        "[{:?}] {}ms in view={}",
                                        f.severity, f.duration_ms, f.active_view
                                    ))
                            }))
                            .into_any_element()
                    })
                    .into_any_element()
            }
            DiagnosticsTab::SlowOps => {
                if snap.recent_slow_ops.is_empty() {
                    div()
                        .py(p.s(16.0))
                        .text_size(p.font(12.0))
                        .text_color(rgb(t.text_muted))
                        .child(translate("diagnostics.no_slow_ops"))
                        .into_any_element()
                } else {
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(p.s(4.0))
                        .children(snap.recent_slow_ops.iter().take(18).map(|op| {
                            div()
                                .w_full()
                                .px(p.s(8.0))
                                .py(p.s(4.0))
                                .rounded(p.s(4.0))
                                .bg(rgb(t.panel_surface))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(p.s(8.0))
                                .font_family(p.mono_font.clone())
                                .text_size(p.font(11.0))
                                .child(
                                    div()
                                        .text_color(rgb(t.text_primary))
                                        .child(format!("[{:?}] {}", op.category, op.name)),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(if !op.ok {
                                            t.git_deleted
                                        } else {
                                            t.git_modified
                                        }))
                                        .child(format!(
                                            "{}ms{}",
                                            op.duration_ms,
                                            if op.ok { "" } else { " (ERR)" }
                                        )),
                                )
                        }))
                        .into_any_element()
                }
            }
            DiagnosticsTab::Crashes => div()
                .w_full()
                .flex()
                .flex_col()
                .gap(p.s(8.0))
                .when_some(snap.last_unclean_exit.as_ref(), |el, info| {
                    el.child(
                        div()
                            .w_full()
                            .px(p.s(10.0))
                            .py(p.s(8.0))
                            .rounded(p.s(6.0))
                            .bg(rgb(t.panel_surface))
                            .border_1()
                            .border_color(rgb(t.git_modified))
                            .flex()
                            .flex_col()
                            .gap(p.s(3.0))
                            .child(
                                div()
                                    .text_size(p.font(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.git_modified))
                                    .child(translate("diagnostics.unclean_exit_banner")),
                            )
                            .child(
                                div()
                                    .font_family(p.mono_font.clone())
                                    .text_size(p.font(11.0))
                                    .text_color(rgb(t.text_secondary))
                                    .child(format!(
                                        "version={}  last_view={}  last_rss={}MB",
                                        info.prev_version, info.last_active_view, info.last_rss_mb
                                    )),
                            ),
                    )
                })
                .child(if snap.crash_logs.is_empty() {
                    div()
                        .py(p.s(8.0))
                        .text_size(p.font(12.0))
                        .text_color(rgb(t.text_muted))
                        .child(translate("diagnostics.no_crashes"))
                        .into_any_element()
                } else {
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(p.s(6.0))
                        .children(snap.crash_logs.iter().take(6).map(|entry| {
                            div()
                                .w_full()
                                .px(p.s(8.0))
                                .py(p.s(6.0))
                                .rounded(p.s(5.0))
                                .bg(rgb(t.panel_surface))
                                .border_1()
                                .border_color(rgb(t.hairline_border))
                                .flex()
                                .flex_col()
                                .gap(p.s(3.0))
                                .child(
                                    div()
                                        .flex()
                                        .justify_between()
                                        .font_family(p.mono_font.clone())
                                        .text_size(p.font(11.0))
                                        .text_color(rgb(t.text_primary))
                                        .child(entry.filename.clone())
                                        .child(format!("{} B", entry.size_bytes)),
                                )
                                .child(
                                    div()
                                        .font_family(p.mono_font.clone())
                                        .text_size(p.font(11.0))
                                        .text_color(rgb(t.text_muted))
                                        .child(
                                            entry
                                                .preview
                                                .lines()
                                                .take(3)
                                                .collect::<Vec<_>>()
                                                .join(" | "),
                                        ),
                                )
                        }))
                        .into_any_element()
                })
                .into_any_element(),
        };

        let export_btn =
            IntButton::new("diag-export-btn", translate("diagnostics.export_bundle"), p)
                .variant(IntButtonVariant::Primary)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.export_diagnostics_bundle(cx);
                }));

        let open_logs_btn =
            IntButton::new("diag-open-logs-btn", translate("diagnostics.open_logs"), p).on_click(
                cx.listener(|this, _, _, cx| {
                    this.open_logs_folder(cx);
                }),
            );

        let copy_btn = IntButton::new(
            "diag-copy-summary-btn",
            translate("diagnostics.copy_summary"),
            p,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.copy_diagnostics_summary(cx);
        }));

        let close_btn = IntButton::new("diag-close-btn", translate("diagnostics.close"), p)
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_diagnostics(cx);
            }));

        IntModalDialog::new("diagnostics-modal", translate("diagnostics.title"), p)
            .native_window()
            .width(720.0)
            .height(500.0)
            .card_bg(t.island_bg)
            .on_close(cx.listener(|this, _, _, cx| {
                this.close_diagnostics(cx);
            }))
            .body(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(p.s(10.0))
                    .child(summary_strip)
                    .child(tab_bar)
                    .child(
                        div()
                            .id("diag-tab-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .child(tab_content),
                    ),
            )
            .footer(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(p.s(graft_ui_shell::BUTTON_GROUP_GAP_PX as f32))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.s(graft_ui_shell::BUTTON_GROUP_GAP_PX as f32))
                            .child(export_btn)
                            .child(open_logs_btn)
                            .child(copy_btn),
                    )
                    .child(close_btn),
            )
            .into_any_element()
    }
}
