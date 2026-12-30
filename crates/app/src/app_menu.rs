// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

//! Native OS application menu bar (macOS top system menu bar, including fullscreen slide-down).

use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::*;
use graft_i18n::AppLocale;

gpui_kit::actions!(
    graft_menu,
    [
        QuitApp,
        HideApp,
        HideOtherApps,
        UnhideAllApps,
        OpenSettings,
        CheckForUpdates,
        NewRepository,
        OpenRepository,
        CloneRepository,
        RefreshRepository,
        CloseWindow,
        GitFetch,
        GitPull,
        GitPush,
        GitNewBranch,
        GitStash,
        TogglePalette,
        ToggleTheme,
        ToggleDockPlacement,
        ToggleFullscreen,
        MinimizeWindow,
        ZoomWindow,
    ]
);

/// Register global app-level menu actions, macOS system keybindings, and the native menu bar.
pub(crate) fn install_app_menus(locale: AppLocale, cx: &mut App) {
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-q", QuitApp, None),
        KeyBinding::new("cmd-m", MinimizeWindow, None),
        KeyBinding::new("ctrl-cmd-f", ToggleFullscreen, None),
    ]);

    cx.on_action(|_: &QuitApp, cx| crate::workbench::request_quit_with_confirm(cx));
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOtherApps, cx| cx.hide_other_apps());
    cx.on_action(|_: &UnhideAllApps, cx| cx.unhide_other_apps());

    refresh_app_menus(locale, cx);
}

/// Update the native OS menu bar labels for the active locale.
pub(crate) fn refresh_app_menus(locale: AppLocale, cx: &App) {
    cx.set_menus(build_app_menus(locale));
}

pub(crate) fn build_app_menus(locale: AppLocale) -> Vec<Menu> {
    let zh = locale == AppLocale::ZhCn;
    let lbl = |en: &'static str, cn: &'static str| if zh { cn } else { en };

    vec![
        Menu::new("Graft").items([
            MenuItem::action(lbl("Settings…", "设置…"), OpenSettings),
            MenuItem::action(lbl("Check for Updates…", "检查更新…"), CheckForUpdates),
            MenuItem::separator(),
            MenuItem::os_submenu(lbl("Services", "服务"), SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(lbl("Hide Graft", "隐藏 Graft"), HideApp),
            MenuItem::action(lbl("Hide Others", "隐藏其他"), HideOtherApps),
            MenuItem::action(lbl("Show All", "全部显示"), UnhideAllApps),
            MenuItem::separator(),
            MenuItem::action(lbl("Quit Graft", "退出 Graft"), QuitApp),
        ]),
        Menu::new(lbl("File", "文件")).items([
            MenuItem::action(lbl("New Repository…", "新建仓库…"), NewRepository),
            MenuItem::action(lbl("Open Repository…", "打开仓库…"), OpenRepository),
            MenuItem::action(lbl("Clone Repository…", "克隆仓库…"), CloneRepository),
            MenuItem::separator(),
            MenuItem::action(lbl("Refresh Repository", "刷新仓库"), RefreshRepository),
            MenuItem::separator(),
            MenuItem::action(lbl("Close Window", "关闭窗口"), CloseWindow),
        ]),
        Menu::new(lbl("Edit", "编辑")).items([
            MenuItem::os_action(lbl("Undo", "撤销"), Undo, OsAction::Undo),
            MenuItem::os_action(lbl("Redo", "重做"), Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(lbl("Cut", "剪切"), Cut, OsAction::Cut),
            MenuItem::os_action(lbl("Copy", "拷贝"), Copy, OsAction::Copy),
            MenuItem::os_action(lbl("Paste", "粘贴"), Paste, OsAction::Paste),
            MenuItem::os_action(lbl("Select All", "全选"), SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("Git").items([
            MenuItem::action(lbl("Fetch", "获取 (Fetch)"), GitFetch),
            MenuItem::action(lbl("Pull / Update Project", "拉取 / 更新项目"), GitPull),
            MenuItem::action(lbl("Push…", "推送…"), GitPush),
            MenuItem::separator(),
            MenuItem::action(lbl("New Branch…", "新建分支…"), GitNewBranch),
            MenuItem::action(lbl("Stash Changes", "暂存变更 (Stash)"), GitStash),
        ]),
        Menu::new(lbl("View", "视图")).items([
            MenuItem::action(
                lbl("Search Everywhere", "全局搜索 / 命令面板"),
                TogglePalette,
            ),
            MenuItem::action(lbl("Toggle Theme", "切换主题"), ToggleTheme),
            MenuItem::action(
                lbl("Toggle Git Log Placement", "切换 Git 日志布局"),
                ToggleDockPlacement,
            ),
            MenuItem::separator(),
            MenuItem::action(lbl("Toggle Full Screen", "进入/退出全屏"), ToggleFullscreen),
        ]),
        Menu::new(lbl("Window", "窗口")).items([
            MenuItem::action(lbl("Minimize", "最小化"), MinimizeWindow),
            MenuItem::action(lbl("Zoom", "缩放"), ZoomWindow),
        ]),
    ]
}

#[cfg(test)]
mod tests {
    use super::build_app_menus;
    use graft_i18n::AppLocale;

    #[test]
    fn builds_complete_native_menu_bar_for_both_locales() {
        let en = build_app_menus(AppLocale::En);
        assert_eq!(en.len(), 6);
        assert_eq!(en[0].name.as_ref(), "Graft");
        assert_eq!(en[1].name.as_ref(), "File");
        assert_eq!(en[2].name.as_ref(), "Edit");
        assert_eq!(en[3].name.as_ref(), "Git");
        assert_eq!(en[4].name.as_ref(), "View");
        assert_eq!(en[5].name.as_ref(), "Window");

        let zh = build_app_menus(AppLocale::ZhCn);
        assert_eq!(zh.len(), 6);
        assert_eq!(zh[0].name.as_ref(), "Graft");
        assert_eq!(zh[1].name.as_ref(), "文件");
        assert_eq!(zh[2].name.as_ref(), "编辑");
        assert_eq!(zh[3].name.as_ref(), "Git");
        assert_eq!(zh[4].name.as_ref(), "视图");
        assert_eq!(zh[5].name.as_ref(), "窗口");
    }
}
