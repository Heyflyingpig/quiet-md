//! Settings › Sync › a synced folder's 镜像到 Git 仓库 (docs/design/history-and-sync.md §6.2, as
//! `quiet sync mirror`): its ⋯ opens a form under the folder's row (the repository's https address,
//! the branch, an access token kept in the keychain); saved, it pushes, and from then on a line under
//! the row says where to and when it last pushed, with 立即推送. A sync that moved the folder pushes it
//! again, at most once a minute; a push that failed waits for the next change or 重试. One way only:
//! nothing comes back from the repository. Desktop only (`cloud::desktop` keeps the mirrors).

use crate::app::Workspace;
use crate::cloud::Cloud;
use crate::design::{Button, ButtonSize, Field, FieldSize, Spinner, color, geo};
use crate::input::{TextField, TextFieldEvent};
use crate::settings::tr;
use fdl_core::git_export::OtherHistory;
use fdl_core::git_push::{Diverged, Refused};
use fdl_core::mirror::{self, Mirror};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// At most one push a minute after syncs (GitHub asks for no more than 6 a minute).
const AFTER_SYNC_MS: u64 = 60_000;

#[derive(Default)]
pub struct Mirrors {
    form: Option<Form>,
    busy: HashSet<String>,
    /// Waiting out the minute before a push after a sync.
    waiting: HashSet<String>,
    /// The cloud commit each folder last tried to push from: a sync that didn't move it pushes nothing.
    tried: HashMap<String, String>,
    failed: HashMap<String, Failure>,
    /// Files left out of the last push (over GitHub's 100 MB).
    too_big: HashMap<String, usize>,
}
impl Global for Mirrors {}

struct Failure { text: String, force: bool }

struct Form {
    key: String,
    url: Entity<TextField>,
    branch: Entity<TextField>,
    token: Entity<TextField>,
    existing: bool,
    error: Option<String>,
    _subs: Vec<Subscription>,
}

/// `https://github.com/a/b.git` as people read it: `github.com/a/b`.
fn short(url: &str) -> String { url.trim_start_matches("https://").trim_start_matches("http://").trim_end_matches(".git").to_string() }

fn failure(e: &anyhow::Error) -> Failure {
    if e.downcast_ref::<Diverged>().is_some() {
        Failure { text: tr("远端分支上有不是从这里推的提交。可以换一个分支，或者覆盖它。", "The remote branch has commits that weren’t pushed from here. Use another branch, or overwrite it.").into(), force: true }
    } else if e.downcast_ref::<OtherHistory>().is_some() {
        Failure { text: tr("这个文件夹的历史和上次镜像的对不上了。可以换一个分支，或者覆盖远端分支重新推。", "This folder’s history no longer matches what was mirrored. Use another branch, or overwrite the remote branch and start over.").into(), force: true }
    } else if let Some(r) = e.downcast_ref::<Refused>() {
        Failure { text: match r {
            Refused::Login(_) => tr("仓库拒绝了这个令牌。检查令牌有没有过期、能不能写这个仓库。", "The repository refused the token. Check that it hasn’t expired and can write to this repository."),
            Refused::NotFound => tr("找不到这个仓库：地址不对，或者令牌看不到它。", "Repository not found: the address is wrong, or the token can’t see it."),
        }.into(), force: false }
    } else {
        Failure { text: crate::localized_format!("没推上去：{}", "Couldn’t push: {}", crate::settings::diagnostic(&format!("{e:#}"))), force: false }
    }
}

/// Folder `key` synced (`cloud::desktop`): with a mirror and a commit not pushed from yet, push it,
/// a minute after the last push at the soonest.
pub fn synced(key: &str, cx: &mut App) {
    let Some(place) = Cloud::mirror_place(cx) else { return };
    let Some(m) = place.get(key) else { return };
    let head = Cloud::synced_commit(key, cx);
    let st = cx.default_global::<Mirrors>();
    if head.is_some() && st.tried.get(key) == head.as_ref() { return }
    if st.busy.contains(key) || !st.waiting.insert(key.to_string()) { return }
    let wait = (m.pushed_at + AFTER_SYNC_MS).saturating_sub(fdl_core::time::now_ms());
    let key = key.to_string();
    cx.spawn(async move |cx| {
        if wait > 0 { cx.background_executor().timer(Duration::from_millis(wait)).await; }
        cx.update(|cx| { cx.default_global::<Mirrors>().waiting.remove(&key); push(&key, false, cx) });
    }).detach();
}

/// Push folder `key`'s mirror now; the line under its row follows.
fn push(key: &str, force: bool, cx: &mut App) {
    let Some(root) = cx.global::<crate::shared_store::SharedStore>().shown_tops().into_iter().find(|t| t.0 == key).map(|t| t.2) else { return };
    let head = Cloud::synced_commit(key, cx);
    {
        let st = cx.default_global::<Mirrors>();
        if !st.busy.insert(key.to_string()) { return }
        if let Some(h) = head { st.tried.insert(key.to_string(), h); }
    }
    let task = Cloud::mirror_push(key, root, force, cx);
    let key = key.to_string();
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        let r = task.await;
        cx.update(|cx| {
            let st = cx.default_global::<Mirrors>();
            st.busy.remove(&key);
            match r {
                Ok(r) => { st.failed.remove(&key); st.too_big.insert(key, r.too_big.len()); }
                Err(e) => { st.failed.insert(key, failure(&e)); }
            }
            cx.refresh_windows();
        });
    }).detach();
}

/// A mirror's line under its folder's row, drawn from this alone (the 组件库 panel shows each state).
pub struct Line {
    /// `github.com/a/b · main`
    pub place: String,
    pub busy: bool,
    /// When it last pushed (ms); 0: not yet.
    pub pushed_at: u64,
    /// Why the last push failed, and whether overwriting the remote branch would do.
    pub failed: Option<(String, bool)>,
    pub too_big: usize,
}

/// 立即推送 / 重试 (false) or 覆盖远端分支 (true).
pub type OnPush = std::rc::Rc<dyn Fn(bool, &mut Window, &mut App)>;

pub fn line(key: &str, l: &Line, on: OnPush) -> AnyElement {
    let g = geo();
    let text = if l.busy { crate::localized_format!("正在推送到 {}…", "Pushing to {}…", l.place) }
        else if l.pushed_at == 0 { crate::localized_format!("镜像到 {} · 还没推送", "Mirrored to {} · not pushed yet", l.place) }
        else { crate::localized_format!("镜像到 {} · {}推送", "Mirrored to {} · pushed {}", l.place, crate::cloud::ui::ago(l.pushed_at)) };
    let id = |s: &str| SharedString::from(format!("mirror-{s}-{key}"));
    let small = |s: &str| div().text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).child(crate::ui::ui_para(SharedString::from(s.to_string())));
    let act = |force: bool| { let on = on.clone(); move |_: &ClickEvent, window: &mut Window, cx: &mut App| on(force, window, cx) };
    div().w_full().px(px(g.item_px)).pb(px(g.item_py)).flex().flex_col().gap(px(6.))
        .child(div().w_full().flex().items_center().gap(px(8.))
            .when(l.busy, |d| d.child(Spinner::new(12.).id(id("spin"))))
            .child(div().flex_1().min_w_0().text_color(color::muted_foreground()).child(small(&text)))
            .when(!l.busy && l.failed.is_none(), |d| d.child(Button::outline(id("now")).sized(ButtonSize::Xs).label(tr("立即推送", "Push Now")).on_click(act(false)))))
        .when(l.too_big > 0, |d| d.child(div().text_color(color::muted_foreground()).child(small(&crate::localized_count!(l.too_big, "{} 个文件超过 100 MB，没有推送", "{} file over 100 MB was left out", "{} files over 100 MB were left out", l.too_big)))))
        .when_some(l.failed.clone().filter(|_| !l.busy), |d, (text, force)| d
            .child(div().text_color(color::destructive()).child(small(&text)))
            .child(div().flex().gap(px(8.))
                .child(Button::outline(id("retry")).sized(ButtonSize::Xs).label(tr("重试", "Try Again")).on_click(act(false)))
                .when(force, |d| d.child(Button::destructive(id("force")).sized(ButtonSize::Xs).label(tr("覆盖远端分支", "Overwrite Remote Branch")).on_click(act(true))))))
        .into_any_element()
}

/// A failure as the line says it (the 组件库 panel's samples).
pub fn sample_failure(diverged: bool) -> (String, bool) {
    let e: anyhow::Error = if diverged { Diverged { remote: "0".repeat(40) }.into() } else { Refused::Login(401).into() };
    let f = failure(&e);
    (f.text, f.force)
}

impl Workspace {
    /// The folder's ⋯ › 镜像到 Git 仓库…: the form under its row, filled with the mirror it has.
    pub(crate) fn open_mirror_form(&mut self, key: &str, cx: &mut Context<Self>) {
        let old = Cloud::mirror_place(cx).and_then(|p| p.get(key).map(|m| { let t = p.token(&m.url).is_some(); (m, t) }));
        let has_token = old.as_ref().is_some_and(|o| o.1);
        let field = |placeholder: SharedString, text: &str, cx: &mut Context<Self>| cx.new(|cx| { let mut f = TextField::new(placeholder, cx); f.set_text(text, cx); f });
        let url = field("https://github.com/you/notes".into(), &old.as_ref().map(|o| o.0.url.clone()).unwrap_or_default(), cx);
        let branch = field("main".into(), old.as_ref().map(|o| o.0.branch.as_str()).filter(|b| *b != "main").unwrap_or(""), cx);
        let token = field(if has_token { tr("已保存的令牌，留空不改", "Saved token; leave empty to keep it") } else { "github_pat_…" }.into(), "", cx);
        token.update(cx, |f, _| f.masked = true);
        let k = key.to_string();
        let subs = [&url, &branch, &token].map(|f| { let k = k.clone(); cx.subscribe(f, move |w, _, ev: &TextFieldEvent, cx| match ev {
            TextFieldEvent::Submit => w.save_mirror(&k, cx),
            TextFieldEvent::Cancel => w.close_mirror_form(cx),
            _ => {}
        }) }).into();
        let focus = url.focus_handle(cx);
        cx.default_global::<Mirrors>().form = Some(Form { key: k, url, branch, token, existing: old.is_some(), error: None, _subs: subs });
        cx.defer(move |cx| if let Some(w) = cx.active_window() { let _ = w.update(cx, |_, window, cx| window.focus(&focus, cx)); });
        cx.notify();
    }

    fn close_mirror_form(&mut self, cx: &mut Context<Self>) {
        cx.default_global::<Mirrors>().form = None;
        cx.notify();
    }

    /// 保存并推送: the address made `https://…/name.git`, the token into the keychain, then a push. A
    /// new address or branch starts the local copy over (as `quiet sync mirror URL`).
    fn save_mirror(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(place) = Cloud::mirror_place(cx) else { return };
        let Some(f) = cx.global::<Mirrors>().form.as_ref().filter(|f| f.key == key) else { return };
        let (url, branch, token) = (f.url.read(cx).text.trim().to_string(), f.branch.read(cx).text.trim().to_string(), f.token.read(cx).text.trim().to_string());
        let branch = if branch.is_empty() { "main".to_string() } else { branch };
        let r = (|| -> Result<(), String> {
            let url = mirror::normalize(&url).map_err(|_| tr("要填 https:// 开头的仓库地址。", "Enter the repository’s https:// address.").to_string())?;
            let old = place.get(key);
            // a corrected address keeps the token saved for the old one
            let token = if token.is_empty() && place.token(&url).is_none() { old.as_ref().and_then(|o| place.token(&o.url)).unwrap_or_default() } else { token };
            if token.is_empty() && place.token(&url).is_none() { return Err(tr("要填访问令牌。", "Enter an access token.").into()) }
            if !token.is_empty() { place.set_token(&url, &token).map_err(|e| e.to_string())?; }
            let keep = old.as_ref().is_some_and(|o| o.url == url && o.branch == branch);
            if !keep { let _ = std::fs::remove_dir_all(place.dir.join(key).join("repo.git")); }
            if let Some(o) = old.as_ref().filter(|o| o.url != url) { place.forget_token(&o.url) }
            place.save(key, &Mirror { url, branch, ..old.filter(|_| keep).unwrap_or_default() }).map_err(|e| e.to_string())
        })();
        match r {
            Err(e) => { if let Some(f) = cx.default_global::<Mirrors>().form.as_mut() { f.error = Some(e) } cx.notify() }
            Ok(()) => {
                let st = cx.default_global::<Mirrors>();
                (st.form, _) = (None, st.failed.remove(key));
                push(key, false, cx);
            }
        }
    }

    /// 停止镜像: the settings, the local copy and the token go; the repository is left as it is.
    fn stop_mirror(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(p) = Cloud::mirror_place(cx) && let Err(e) = p.remove(key) { self.show_toast_kind(crate::ui::ToastKind::Error, &e.to_string(), cx) }
        let st = cx.default_global::<Mirrors>();
        st.form = None;
        st.failed.remove(key);
        cx.notify();
    }

    /// What goes under each synced folder's row in Settings › Sync: its form while open, else its mirror's line.
    pub(crate) fn mirror_rows(&self, cx: &mut Context<Self>) -> HashMap<String, AnyElement> {
        let Some(place) = Cloud::mirror_place(cx) else { return HashMap::new() };
        let keys: Vec<String> = Cloud::status(cx).folders.iter().filter(|f| f.library.as_deref().is_some_and(|l| !l.is_empty())).map(|f| f.key.clone()).collect();
        let mut out = HashMap::new();
        for key in keys {
            let open = cx.try_global::<Mirrors>().and_then(|m| m.form.as_ref()).is_some_and(|f| f.key == key);
            if open { out.insert(key.clone(), self.mirror_form(cx)); continue }
            if let Some(m) = place.get(&key) { out.insert(key.clone(), self.mirror_line(&key, &m, cx)); }
        }
        out
    }

    fn mirror_line(&self, key: &str, m: &Mirror, cx: &mut Context<Self>) -> AnyElement {
        let st = cx.default_global::<Mirrors>();
        let busy = st.busy.contains(key) || st.waiting.contains(key) && m.pushed_at == 0;
        let shown = Line { place: format!("{} · {}", short(&m.url), m.branch), busy, pushed_at: m.pushed_at, failed: st.failed.get(key).map(|f| (f.text.clone(), f.force)), too_big: st.too_big.get(key).copied().unwrap_or(0) };
        let k = key.to_string();
        line(key, &shown, std::rc::Rc::new(move |force, _, cx| push(&k, force, cx)))
    }

    fn mirror_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let g = geo();
        let Some(f) = cx.global::<Mirrors>().form.as_ref() else { return div().into_any_element() };
        let (key, url, branch, token, existing, error) = (f.key.clone(), f.url.clone(), f.branch.clone(), f.token.clone(), f.existing, f.error.clone());
        // as 网络代理's field: drawn without a window, so no focus ring
        let input = |id: &str, e: &Entity<TextField>| Field::new(SharedString::from(format!("mirror-{id}"))).sized(FieldSize::Sm).child(div().flex_1().min_w_0().child(e.clone()));
        let label = |s: &str| div().text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).text_color(color::muted_foreground()).child(s.to_string());
        let (k1, k2) = (key.clone(), key.clone());
        div().w_full().px(px(g.item_px)).pb(px(g.item_py)).child(
            div().w_full().p(px(12.)).rounded(px(crate::design::R)).border_1().border_color(color::border()).flex().flex_col().gap(px(10.))
                .child(div().flex().flex_col().gap(px(2.))
                    .child(div().text_size(px(g.text)).line_height(px(g.text * 1.5)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).child(tr("镜像到 Git 仓库", "Mirror to a Git repository")))
                    .child(div().text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).text_color(color::muted_foreground())
                        .child(crate::ui::ui_para(tr("每次同步后，把这个文件夹的版本历史推到 Git 仓库，一次改动一个提交。只推过去，不从仓库拉回来。", "After each sync, this folder’s history goes to a Git repository, one commit per change. Nothing comes back from the repository.")))))
                .child(div().flex().flex_col().gap(px(4.)).child(label(tr("仓库地址", "Repository address"))).child(input("url", &url)))
                .child(div().flex().gap(px(8.))
                    .child(div().w(px(120.)).flex().flex_col().gap(px(4.)).child(label(tr("分支", "Branch"))).child(input("branch", &branch)))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).child(label(tr("访问令牌", "Access token"))).child(input("token", &token))))
                .child(div().text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).text_color(color::muted_foreground())
                    .child(crate::ui::ui_para(tr("GitHub 上用 Fine-grained token，给这个仓库 Contents 的读写权限。令牌存在这台电脑的钥匙串里。", "On GitHub, use a fine-grained token with read and write access to this repository’s Contents. The token is kept in this computer’s keychain."))))
                .children(error.map(|e| div().text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).text_color(color::destructive()).child(crate::ui::ui_para(e))))
                .child(div().flex().items_center().gap(px(8.))
                    .when(existing, |d| d.child(Button::outline("mirror-stop").sized(ButtonSize::Sm).label(tr("停止镜像", "Stop Mirroring")).on_click(cx.listener(move |w, _, _, cx| w.stop_mirror(&k1, cx)))))
                    .child(div().flex_1())
                    .child(Button::outline("mirror-cancel").sized(ButtonSize::Sm).label(tr("取消", "Cancel")).on_click(cx.listener(|w, _, _, cx| w.close_mirror_form(cx))))
                    .child(Button::primary("mirror-save").sized(ButtonSize::Sm).label(tr("保存并推送", "Save and Push")).on_click(cx.listener(move |w, _, _, cx| w.save_mirror(&k2, cx))))))
            .into_any_element()
    }
}
