//! 文件树各行的测试：合并显示的目录、新建条目的输入行、排除规则。

use super::*;

mod rows;

/// 打开含 `src/main/java/{a,b}` 的目录，展开 `src`，并绘制一帧。
fn compact_app(name: &str) -> (App, PathBuf, usize) {
    let dir = sample_folder(name);
    let root = dir.join("project");
    std::fs::create_dir_all(root.join("src/main/java/a")).unwrap();
    std::fs::create_dir_all(root.join("src/main/java/b")).unwrap();
    let mut app = app_with(&root, true);
    let root = app.editor.root().unwrap().to_path_buf();
    let row = row_of(&app, "src");
    let ws = app.editor.workspace.as_mut().unwrap();
    ws.toggle(row);
    ws.select(None);
    paint(&mut app);
    (app, root, row)
}

#[test]
fn show_files_action_toggles_sidebar_visibility() {
    use winc_keymap::Action;

    let mut app = blank_app(false);
    app.set_sidebar_view(SidebarView::Files);
    app.set_sidebar(true);
    app.set_focus(Focus::Editor);

    // 侧栏已在文件视图打开时再次触发 ShowFiles：收起侧栏，焦点回编辑区。
    app.run_action(Action::ShowFiles);
    assert!(!app.panels.sidebar.visible);
    assert_eq!(app.focus, Focus::Editor);

    // 侧栏收起时触发 ShowFiles：打开文件侧栏并聚焦文件树。
    app.run_action(Action::ShowFiles);
    assert!(app.panels.sidebar.visible);
    assert_eq!(app.panels.sidebar.view, SidebarView::Files);
    assert_eq!(app.focus, Focus::Tree);

    // 侧栏在其他视图时触发 ShowFiles：切回文件视图而不是收起。
    app.set_sidebar_view(SidebarView::Search);
    app.run_action(Action::ShowFiles);
    assert!(app.panels.sidebar.visible);
    assert_eq!(app.panels.sidebar.view, SidebarView::Files);
    assert_eq!(app.focus, Focus::Tree);
}
