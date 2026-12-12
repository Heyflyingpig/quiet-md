//! 同步: cloud sync's pieces (`crate::cloud::ui`) and the status components they are built from
//! (`design::status`): Settings › Sync in each state, folder rows in each sync state, the sidebar's
//! marks and the dot's explanation, the conflict bar, then Progress / Avatar / Spinner / StatusDot /
//! Notice on their own. Made-up data (`Cloud::sample`); a click says what it would do.

use super::*;
use crate::cloud::Cloud;
use crate::cloud::ui::{Act, OnAct, conflict, e2ee, page, sidebar};
use crate::design::{Avatar, Card, Notice, Progress, Separator, Spinner, StatusDot};
use fdl_core::remote::cloud::status::*;

type Cx<'a> = Context<'a, Gallery>;

const STATES: [(&str, &str); 28] = [("signed-out", "未登录"), ("closed-beta", "不在测试名单"), ("signing-in", "登录中"), ("synced", "已同步"), ("syncing", "同步中"), ("attention", "需要处理"), ("offline", "离线"), ("full", "空间满"), ("expired", "登录过期"), ("e2ee", "新设备请求"), ("e2ee-allowing", "核对数字"), ("e2ee-qr", "显示二维码"), ("e2ee-waiting", "本机等待允许"), ("e2ee-browser", "网页等待允许"), ("e2ee-first", "网页先开应用"), ("e2ee-several", "多个请求"),
    ("own-setup", "自己的服务器"), ("own-token", "等令牌"), ("own-deploying", "部署中"), ("own-connected", "已连接"), ("own-link", "添加设备"),
    ("own-known", "之前连接过"), ("own-address", "只有地址"), ("own-address-cf", "只有地址·有授权"), ("own-recover", "找回等令牌"), ("own-keep", "部署后存链接"), ("own-gone", "连接断开"), ("own-bad", "认不出链接")];

fn sample(state: &str) -> CloudStatus {
    if let Some(own) = state.strip_prefix("own-") {
        if own == "setup" { return CloudStatus { setup: Some(Setup::Choose), ..Default::default() } }
        if own == "token" { return CloudStatus { setup: Some(Setup::Token { china: true, recover: None }), ..Default::default() } }
        if own == "deploying" { return CloudStatus { setup: Some(Setup::Deploying { step: 3, of: 6 }), ..Default::default() } }
        let addr = "https://quiet-sync.han.workers.dev";
        if own == "known" { return CloudStatus { setup: Some(Setup::Choose), known: vec![addr.into(), "https://sync.han.example".into()], ..Default::default() } }
        if own == "address" || own == "address-cf" { return CloudStatus { setup: Some(Setup::Address { base: addr.into(), cloudflare: own == "address-cf" }), ..Default::default() } }
        if own == "recover" { return CloudStatus { setup: Some(Setup::Token { china: false, recover: Some(addr.into()) }), ..Default::default() } }
        if own == "bad" { return CloudStatus { setup: Some(Setup::Failed { message: crate::cloud::ui::own::not_a_link().into() }), ..Default::default() } }
        let mut s = Cloud::sample("synced");
        s.account = AccountState::SignedIn { email: String::new(), name: "Quiet".into(), picture: None };
        s.usage = Some(fdl_core::remote::cloud::api::Usage { current: 312 << 20, history: 41 << 20, quota: 4 << 30, pending: 0 });
        s.sign_ins.clear();
        s.server = Some(OwnServer { base: "https://quiet-sync.han.workers.dev".into(), info: Some(fdl_core::remote::cloud::api::ServerInfo { version: "0.2.2".into(), storage: "do".into(), region: "apac".into(), key: "set".into(), quota: 4 << 30 }), cloudflare: true });
        if own == "keep" { s.setup = Some(Setup::Keep { link: "https://quiet-sync.han.workers.dev/pair#qk_5k2m7q3x9w4z6v8t2r5n7p3c4d6f8h2j4k6m8n2p4q6r8s".into(), app_link: "quietmd://open?view=sync&connect=https%3A%2F%2Fquiet-sync.han.workers.dev%2Fpair%23qk_5k2m7q3x9w4z6v8t2r5n7p3c4d6f8h2j4k6m8n2p4q6r8s".into() }) }
        if own == "gone" { s.account = AccountState::Expired { email: String::new() }; for f in s.folders.iter_mut().filter(|f| f.library.is_some()) { f.state = SyncState::Attention(Reason::SignIn) } }
        if own == "link" { s.setup = Some(Setup::Link { link: "https://quiet-sync.han.workers.dev/pair#qp_5k2m7q3x9w4z6v8t2r5n7p3c4d".into(), app_link: "quietmd://open?view=sync&connect=https%3A%2F%2Fquiet-sync.han.workers.dev%2Fpair%23qp_5k2m7q3x9w4z6v8t2r5n7p3c4d".into(), expires: Some(fdl_core::remote::cloud::now() + 600_000), key: false }) }
        return s;
    }
    if state == "expired" {
        let mut s = Cloud::sample("synced");
        s.account = AccountState::Expired { email: "han.meimei@example.com".into() };
        for f in s.folders.iter_mut().filter(|f| f.library.is_some()) { f.state = SyncState::Attention(Reason::SignIn) }
        return s;
    }
    let mut s = Cloud::sample(state);
    // 已同步 with edits to review (设置 › 同步 › 待确认的改动): one from another device, one the other way
    // round, one whose file was deleted since
    if state == "synced" && let Some(f) = s.folders.iter_mut().find(|f| f.library.is_some()) {
        let now = fdl_core::remote::cloud::now();
        let p = |path: &str, device: &str, reverse: bool, gone: bool, places: usize, ago: u64| fdl_core::remote::cloud::conflict::Pending { record: format!("{path}.json").into(), path: path.into(), device: device.into(), time: now - ago, places, reverse, outside: false, gone };
        let list = vec![p("Thesis/Evidence Board.xml", "Han’s iPad", false, false, 2, 3_600_000), p("Heart/Harvey’s Argument, Mapped.xml", "Han’s iPhone", true, false, 1, 86_400_000), p("Weekly/2026-12-01.md", "Office PC", false, true, 1, 2 * 86_400_000)];
        f.conflicts = list.len();
        s.pending.insert(f.key.clone(), list);
    }
    s
}

/// Acts only say what they would do.
fn on(cx: &mut Cx) -> OnAct {
    let me = cx.entity().downgrade();
    std::rc::Rc::new(move |act: Act, _, cx| { let _ = me.update(cx, |g, cx| g.say(format!("{act:?}"), cx)); })
}

fn folder(key: &str, name: &str, state: SyncState) -> FolderSync { FolderSync { key: key.into(), name: name.into(), library: Some(format!("lib-{key}")), state, conflicts: 0 } }

fn bar(place: conflict::Place, theirs: &str, places: usize) -> conflict::Bar {
    conflict::Bar { record: "record.json".into(), device: "Han’s iPad".into(), place, theirs: theirs.into(), places, reverse: false, outside: false, stale: false }
}

pub fn sync(g: &mut Gallery, _w: &mut Window, cx: &mut Cx) -> Div {
    let on = on(cx);
    let now = fdl_core::remote::cloud::now();
    let picked = g.at(("sync-state", 0)).min(STATES.len() - 1);
    // two rows, Quiet's service and a server of one's own: one would run past the window
    let (mut seg, mut own) = (Segmented::new(), Segmented::new());
    for (i, (key, label)) in STATES.iter().enumerate() {
        let s = Segment::new(("sync-st", i), *label).selected(picked == i).on_click(tap(cx, move |g, _, _| { g.pick.insert(("sync-state", 0), i); }));
        if key.starts_with("own-") { own = own.child(s) } else { seg = seg.child(s) }
    }
    // the home, or one of its pages (the folded rows open on the home)
    const SUBS: [(Option<page::Sub>, &str); 7] = [(None, "首页"), (Some(page::Sub::SignIns), "登录方式"), (Some(page::Sub::Devices), "登录的设备"), (Some(page::Sub::Space), "云端空间"), (Some(page::Sub::Export), "导出数据"), (Some(page::Sub::Conflicts), "待确认的改动"), (Some(page::Sub::Encryption), "端到端加密")];
    let sub = g.at(("sync-sub", 0)).min(SUBS.len() - 1);
    let mut subs = Segmented::new();
    for (i, (_, label)) in SUBS.iter().enumerate() {
        subs = subs.child(Segment::new(("sync-sub", i), *label).selected(sub == i).on_click(tap(cx, move |g, _, _| { g.pick.insert(("sync-sub", 0), i); })));
    }
    let view = page::View { sub: SUBS[sub].0, elsewhere: true, deleted: true };
    let live = div().flex().flex_col().gap(px(16.)).child(seg).child(own).child(subs)
        .child(div().w(px(640.)).child(page::page(&sample(STATES[picked].0), view, &on, None, None)));

    // every sync state of a folder's row
    let states = vec![
        folder("a", "Quiet Notes", SyncState::Synced { at: now - 120_000 }),
        FolderSync { conflicts: 2, ..folder("b", "Work", SyncState::Synced { at: now - 3 * 3_600_000 }) },
        folder("c", "Archive", SyncState::Syncing { phase: Phase::FirstUpload, done: 312, total: 2048, bytes: None }),
        folder("d", "Photos", SyncState::Syncing { phase: Phase::Downloading, done: 3, total: 12, bytes: None }),
        folder("e", "Videos", SyncState::Syncing { phase: Phase::Uploading, done: 0, total: 1, bytes: Some((420 << 20, 900 << 20)) }),
        folder("f", "Research", SyncState::Syncing { phase: Phase::Checking, done: 0, total: 0, bytes: None }),
        folder("g", "Travel", SyncState::Paused { done: 800, total: 2048 }),
        folder("h", "Recipes", SyncState::Offline),
        FolderSync { library: None, ..folder("i", "Scratch", SyncState::Off) },
    ];
    let reasons = vec![
        Reason::QuotaFull, Reason::TooLarge { files: vec![("videos/demo.mov".into(), 3 << 30)] }, Reason::TooLarge { files: vec![("a.mov".into(), 3 << 30), ("b.mov".into(), 2 << 30)] },
        Reason::BadNames { files: vec!["Plan: Q1?.md".into()] }, Reason::SignIn, Reason::Upgrade, Reason::FirstChoice, Reason::LibraryGone, Reason::OtherSync, Reason::LocalOnly,
        Reason::Local { message: "Permission denied".into() }, Reason::Other { message: "The service is busy".into() },
    ];
    let quota = 2u64 << 30;
    let rows = |list: Vec<FolderSync>, id: &'static str| {
        let n = list.len();
        let mut c = Card::new(id).w(px(640.));
        for (i, f) in list.iter().enumerate() { // in another sync service already: iCloud on, Dropbox off
            let drive = match f.key.as_str() { "a" => Some("icloud"), "i" => Some("dropbox"), _ => None };
            c = c.child(page::folder_row(f, true, &on, None, drive, false, i == 0)); if i + 1 < n { c = c.child(Separator::new()); } }
        c
    };
    let attention: Vec<FolderSync> = reasons.into_iter().enumerate().map(|(i, r)| folder(&format!("r{i}"), "Quiet Notes", SyncState::Attention(r))).collect();

    // the sidebar's heading with its mark
    let heading = |f: &FolderSync| div().w(px(240.)).h(px(32.)).px(px(10.)).rounded(px(8.)).flex().items_center()
        .child(div().pl(px(2.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(crate::theme::Theme::sidebar_section()).child(f.name.clone()))
        .child(div().ml(px(2.)).size(px(18.)).flex().items_center().justify_center().child(icon("chevron-down", 12., crate::theme::Theme::sidebar_chevron())))
        .children(sidebar::mark(f, |_, _, _| {}, |_, _| {}));
    let marks = row()
        .child(item("已同步（无标记）", heading(&folder("m1", "Quiet Notes", SyncState::Synced { at: now - 60_000 }))))
        .child(item("同步中", heading(&folder("m2", "Archive", SyncState::Syncing { phase: Phase::Uploading, done: 3, total: 9, bytes: None }))))
        .child(item("已暂停", heading(&folder("m5", "Travel", SyncState::Paused { done: 3, total: 9 }))))
        .child(item("离线", heading(&folder("m3", "Recipes", SyncState::Offline))))
        .child(item("需要处理", heading(&folder("m4", "Work", SyncState::Attention(Reason::QuotaFull)))))
        .child(item("已同步，悬停（云，提示写端到端加密）", heading(&folder("m6", "Diary", SyncState::Synced { at: now - 60_000 })).child(div().flex_1()).child(sidebar::cloud(&folder("m6", "Diary", SyncState::Synced { at: now - 60_000 }), true, 1.))));
    let pop = sidebar::explain(&folder("p", "Work", SyncState::Attention(Reason::QuotaFull)), Some(quota), &on);

    let open = g.is(("sync-fold", 0));
    let fold = cx.listener(|g, _: &(), _, cx| { g.flip(("sync-fold", 0)); cx.notify(); });
    let say = |cx: &mut Cx| { let me = cx.entity().downgrade(); move |k: crate::cloud::Keep, _: &mut Window, cx: &mut App| { let _ = me.update(cx, |g, cx| g.say(format!("{k:?}"), cx)); } };
    let blocks = conflict::Place::Blocks { parent: vec![], start: 2, len: 1, ours: String::new() };
    let bars = div().w(px(640.)).flex().flex_col().gap(px(12.))
        .child(item("一段两边都改过（点「Han’s iPad 的版本」展开）", conflict::bar_el("g-bar-1", &bar(blocks.clone(), "Ship the beta on Friday, after the last round of fixes.", 1), open, true, say(cx), move |w, cx| fold(&(), w, cx)).w(px(640.))))
        .child(item("这里删掉的内容在另一台上改过", conflict::bar_el("g-bar-2", &bar(conflict::Place::Blocks { parent: vec![], start: 4, len: 0, ours: String::new() }, "A paragraph rewritten there.", 1), false, true, say(cx), |_, _| {}).w(px(640.))))
        .child(item("标题、图标或封面；一份记录有 3 处", conflict::bar_el("g-bar-3", &bar(conflict::Place::Head, "Weekly notes", 3), false, true, say(cx), |_, _| {}).w(px(640.))))
        .child(item("整个文件（不是文档，或没有共同的底）", conflict::bar_el("g-bar-4", &bar(conflict::Place::Whole, "", 1), false, true, say(cx), |_, _| {}).w(px(640.))))
        .child(item("反过来：这里已换成另一台的，折叠里是我的", conflict::bar_el("g-bar-5", &conflict::Bar { reverse: true, ..bar(blocks.clone(), "Ship the beta on Thursday.", 1) }, true, true, say(cx), |_, _| {}).w(px(640.))))
        .child(item("编辑时 Agent 也改了同一段（保存时合并）", conflict::bar_el("g-bar-6", &conflict::Bar { outside: true, device: "Claude Code".into(), ..bar(blocks.clone(), "Ship the beta on Friday.", 1) }, false, true, say(cx), |_, _| {}).w(px(640.))));

    // end-to-end encryption's notices, each state of a pairing
    let base = Cloud::sample("synced").e2ee;
    let with = |p: Option<Pairing>, waiting: bool, joins: bool, remind: bool| E2ee { pairing: p, waiting, joins: if joins { vec![fdl_core::remote::cloud::status::E2eeJoin { id: "p1".into(), since: 0 }] } else { vec![] }, remind, ..base.clone() };
    let e2ee_states = [
        ("新设备请求接入（轮询到 join_requests）", with(None, false, true, false)),
        ("允许后连接中", with(Some(Pairing::Allowing { digits: None }), false, false, false)),
        ("核对四位数", with(Some(Pairing::Allowing { digits: Some("4729".into()) }), false, false, false)),
        ("配对没完成", with(Some(Pairing::Stopped("The digits didn’t match, so it stopped. Nothing was shared.".into())), false, false, false)),
        ("本机等待允许（自动请求中）", with(Some(Pairing::Asking { digits: None }), true, false, false)),
        ("本机等待：显示四位数", with(Some(Pairing::Asking { digits: Some("4729".into()) }), true, false, false)),
        ("本机等待：对方没允许", with(Some(Pairing::Stopped("The other device didn’t allow it.".into())), true, false, false)),
        ("只剩一台设备、无系统托管：提醒一次", with(None, false, false, true)),
        ("同时有两条请求：都不给允许", E2ee { joins: vec![fdl_core::remote::cloud::status::E2eeJoin { id: "p1".into(), since: 0 }, fdl_core::remote::cloud::status::E2eeJoin { id: "p2".into(), since: 0 }], ..base.clone() }),
        ("恢复码不对（本机等待）", with(Some(Pairing::Stopped("That recovery code isn’t right. Check it and try again.".into())), true, false, false)),
    ];
    let e2ee_alerts = div().w(px(640.)).flex().flex_col().gap(px(12.)).children(e2ee_states.into_iter().map(|(label, e)| item(label, div().w(px(640.)).flex().flex_col().gap(px(8.)).children(e2ee::alerts(&e, &on)))));

    let comps = row()
        .child(item("Progress 0 / 40% / 15%+5% / 100%", div().w(px(240.)).flex().flex_col().gap(px(12.)).child(Progress::new(0.)).child(Progress::new(0.4)).child(Progress::new(0.15).then(0.05)).child(Progress::new(1.))))
        .child(item("Avatar 32 / 40 / 无名字", div().flex().items_center().gap(px(12.)).child(Avatar::new("Han Meimei")).child(Avatar::new("韩梅梅").sized(40.)).child(Avatar::new(""))))
        .child(item("Avatar tinted（评论）", div().flex().items_center().gap(px(12.)).children(["韩梅梅", "李雷", "Claude", "Codex"].map(|n| Avatar::new(n).tinted(n).sized(28.)))))
        .child(item("Spinner 12 / 16 / 22", div().flex().items_center().gap(px(16.)).child(Spinner::new(12.).id("g-sp1")).child(Spinner::new(16.).id("g-sp2")).child(Spinner::new(22.).id("g-sp3").color(color::foreground()))))
        .child(item("StatusDot", div().flex().items_center().gap(px(12.)).child(StatusDot::new()).child(StatusDot::new().size(px(7.))).child(StatusDot::new().color(color::destructive()))))
        .child(item("Notice", Notice::new("Cloud storage is full (2 GB). New changes are kept on this computer only.").title("Work").w(px(360.))
            .action(crate::design::Button::primary("g-notice").sized(crate::design::ButtonSize::Sm).label("Manage storage…").on_click(says(cx, "Manage storage…")))));

    div().flex().flex_col().gap(px(32.))
        .child(group("可操作：设置 › 同步（切换状态）", live))
        .child(group("状态对照：文件夹的各种同步状态", div().child(rows(states, "g-sync-states"))))
        .child(group("状态对照：需要处理的每种原因（页顶的提示，一句话加按钮）", div().w(px(640.)).flex().flex_col().gap(px(12.)).children(page::alerts(&CloudStatus { folders: attention, usage: Some(fdl_core::remote::cloud::api::Usage { current: 1 << 30, history: 0, quota, pending: 0 }), ..Default::default() }, &on))))
        .child(group("状态对照：端到端加密的提示（页顶，只在需要时）", e2ee_alerts))
        .child(group("端到端加密：没有文件夹时页面中间的提示（网页等待允许 / 显示四位数 / 先开应用）", div().w(px(440.)).flex().flex_col().gap(px(12.))
            .children(["e2ee-browser", "e2ee-asking", "e2ee-first"].into_iter().filter_map(|st| e2ee::waiting_note(&Cloud::sample(st).e2ee)))))
        .child(group("端到端加密：文件夹页和手机首页顶上的提示（等待加入、3 个加密文件夹打不开 / 一台新设备请求加入）", div().w(px(640.)).flex().flex_col().gap(px(12.))
            .children(e2ee::home_alerts(&Cloud::sample("e2ee-waiting").e2ee, 3, &on))
            .children(e2ee::home_alerts(&Cloud::sample("e2ee").e2ee, 0, &on))))
        .child(group("端到端加密：给手机扫的二维码", div().child(e2ee::qr("quietmd://pair?p=demo&k=0123456789abcdef"))))
        .child(group("状态对照：侧栏标记", marks))
        .child(group("状态对照：点黄点打开的说明", div().child(pop)))
        .child(group("状态对照：冲突提示条", bars))
        .child(group("状态组件", comps))
}

