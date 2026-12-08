//! 版本历史: the drawer's rows (`crate::history`) — a cloud version, an agent's round shut and opened
//! with its saves, one selected; a folder's changes, the one selected with its files — and, on the
//! desktop, a Git mirror's line under its folder in Settings › Sync (`mirror_settings`) in each state.
//! Made-up data; a click says what it would do.

use super::*;
use crate::design::Popover;
use crate::history::{change_file_row, change_row, cloud_row};

type Cx<'a> = Context<'a, Gallery>;

/// A drawer's width of rows on the popover they sit on.
fn drawer(rows: Vec<AnyElement>) -> Div { div().w(px(crate::history::DRAWER_W)).child(Popover::new("g-hist").w_full().py(px(6.)).flex().flex_col().children(rows)) }

pub fn history(_g: &mut Gallery, _w: &mut Window, cx: &mut Cx) -> Div {
    let doc = drawer(vec![
        cloud_row("g-h1", "15:42".into(), "Claude Code · MacBook".into(), false, false, None).on_click(says(cx, "预览这一版")).into_any_element(),
        cloud_row("g-h2", "15:30".into(), crate::localized_format!("{}的一轮 · {} 次保存", "{}’s round · {} saves", "Claude Code ", 3), false, false, Some(false)).on_click(says(cx, "展开这一轮")).into_any_element(),
        cloud_row("g-h3", "14:05".into(), crate::localized_format!("{}的一轮 · {} 次保存", "{}’s round · {} saves", "Codex ", 2), true, false, Some(true)).on_click(says(cx, "收起这一轮")).into_any_element(),
        cloud_row("g-h4", "14:04".into(), "Codex · MacBook".into(), false, true, None).on_click(says(cx, "预览这次保存")).into_any_element(),
        cloud_row("g-h5", "11:20".into(), crate::settings::tr("命令行 · Mac mini", "Command line · Mac mini").into(), false, false, None).on_click(says(cx, "预览这一版")).into_any_element(),
    ]);
    let folder = drawer(vec![
        change_row("g-f1", "16:10".into(), "Claude Code".into(), crate::localized_format!("改了 {} 个文件", "Changed {} files", 3), true).on_click(says(cx, "选中这次改动")).into_any_element(),
        change_file_row("g-f1a", "周报/第 49 周.xml").on_click(says(cx, "打开这篇，定位到这次改动")).into_any_element(),
        change_file_row("g-f1b", "计划/发布计划.xml").on_click(says(cx, "打开这篇，定位到这次改动")).into_any_element(),
        change_file_row("g-f1c", "README.md").on_click(says(cx, "打开这篇，定位到这次改动")).into_any_element(),
        change_row("g-f2", "15:02".into(), crate::settings::tr("你 · MacBook", "You · MacBook").into(), "发布计划".into(), false).on_click(says(cx, "选中这次改动")).into_any_element(),
        change_row("g-f3", "09:47".into(), crate::settings::tr("命令行 · Mac mini", "Command line · Mac mini").into(), crate::localized_format!("改了 {} 个文件", "Changed {} files", 12), false).on_click(says(cx, "选中这次改动")).into_any_element(),
    ]);
    let body = div().flex().flex_col().gap(px(32.))
        .child(group("文档的版本历史：云端的版本、Agent 的一轮（收起 / 展开、选中）、展开后的每次保存", row().child(doc)))
        .child(group("文件夹的版本历史：选中的改动列出它的文件", row().child(folder)));
    #[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
    let body = body.child(group("设置 › 同步：文件夹的 Git 镜像（推送过、正在推送、还没推送、推送失败、文件太大）", mirrors(cx)));
    body
}

#[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
fn mirrors(cx: &mut Cx) -> Div {
    use crate::design::{Card, Separator};
    use crate::mirror_settings::{Line, line, sample_failure};
    let me = cx.entity().downgrade();
    let on: crate::mirror_settings::OnPush = std::rc::Rc::new(move |force, _, cx| { let _ = me.update(cx, |g, cx| g.say(if force { "覆盖远端分支" } else { "推送" }, cx)); });
    let now = fdl_core::time::now_ms();
    let place = "github.com/han/notes · main".to_string();
    let lines = [
        Line { place: place.clone(), busy: false, pushed_at: now - 180_000, failed: None, too_big: 0 },
        Line { place: place.clone(), busy: true, pushed_at: now - 180_000, failed: None, too_big: 0 },
        Line { place: place.clone(), busy: false, pushed_at: 0, failed: None, too_big: 0 },
        Line { place: place.clone(), busy: false, pushed_at: now - 3_600_000, failed: Some(sample_failure(false)), too_big: 0 },
        Line { place: place.clone(), busy: false, pushed_at: now - 3_600_000, failed: Some(sample_failure(true)), too_big: 0 },
        Line { place, busy: false, pushed_at: now - 60_000, failed: None, too_big: 2 },
    ];
    let n = lines.len();
    let mut c = Card::new("g-mirrors").w(px(640.));
    for (i, l) in lines.iter().enumerate() {
        c = c.child(div().pt(px(crate::design::geo().item_py)).child(line(&format!("g{i}"), l, on.clone())));
        if i + 1 < n { c = c.child(Separator::new()) }
    }
    div().child(c)
}
