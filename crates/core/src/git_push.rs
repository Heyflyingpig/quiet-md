//! Pushing a local Git branch to a smart HTTP remote (GitHub, Gitea, any
//! `https://…/repo.git`), for the mirror (docs/design/history-and-sync.md §6.2).
//! gix keeps the objects but has no push (gix-protocol does fetch only), so the
//! wire is ours: the receive-pack advertisement, then one POST of the ref update
//! and a pack of what the remote lacks. The pack is undeltified (the remote
//! stores it as it likes); requests go through [`Http`], so the proxy settings
//! and every platform's client apply. Protocol v2 covers upload-pack only: a
//! push is v0/v1 receive-pack everywhere.

use crate::remote::{Http, Request};
use anyhow::{Result, anyhow, bail};
use gix::ObjectId;
use std::collections::HashSet;
use std::io::Write as _;

/// A remote and how to sign in to it.
pub struct Remote<'a> {
    pub http: &'a dyn Http,
    /// `https://github.com/owner/name.git`.
    pub url: String,
    /// A token, sent as the password of `x-access-token` (GitHub's form; Gitea and GitLab take any user name).
    pub token: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pushed {
    /// The remote had it already.
    UpToDate,
    /// Moved from `old` (None: the branch was new) to the local tip; `objects` sent.
    Moved { old: Option<String>, objects: usize, bytes: usize },
}

/// The remote's branch isn't behind ours: something else pushed there.
#[derive(Debug)]
pub struct Diverged { pub remote: String }
impl std::fmt::Display for Diverged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "远端的分支有不是从这里推的提交（{}）", &self.remote[..12.min(self.remote.len())]) }
}
impl std::error::Error for Diverged {}

/// The remote refused: the token is wrong or can't write (401, 403), or the repository isn't there for it (404).
#[derive(Debug)]
pub enum Refused { Login(u16), NotFound }
impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self { Refused::Login(s) => write!(f, "远端拒绝了登录（{s}）：检查令牌和它的权限（要能写这个仓库）"), Refused::NotFound => write!(f, "找不到远端仓库（404）：地址不对，或令牌看不到它") }
    }
}
impl std::error::Error for Refused {}

fn pkt(s: &[u8]) -> Vec<u8> { let mut v = format!("{:04x}", s.len() + 4).into_bytes(); v.extend_from_slice(s); v }

/// A pkt-line stream: Some(line) for data, None for a flush or delimiter.
pub fn pkt_lines(mut b: &[u8]) -> Result<Vec<Option<Vec<u8>>>> {
    let mut out = vec![];
    while b.len() >= 4 {
        let n = usize::from_str_radix(std::str::from_utf8(&b[..4])?, 16)?;
        if n < 4 { out.push(None); b = &b[4..]; continue }
        if n > b.len() { bail!("pkt-line 被截断") }
        out.push(Some(b[4..n].to_vec()));
        b = &b[n..];
    }
    Ok(out)
}

impl Remote<'_> {
    fn headers(&self, content: Option<&str>) -> Vec<(String, String)> {
        use base64::Engine as _;
        let mut h = vec![("User-Agent".to_string(), "git/quiet".to_string())];
        if let Some(t) = &self.token { h.push(("Authorization".into(), format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{t}"))))) }
        if let Some(c) = content { h.push(("Content-Type".into(), c.into())); h.push(("Accept".into(), c.replace("request", "result"))) }
        h
    }

    fn send(&self, method: &str, url: String, content: Option<&str>, body: Option<Vec<u8>>) -> Result<Vec<u8>> {
        let r = self.http.send(Request { method: method.into(), url, headers: self.headers(content), body }).map_err(|e| anyhow!("{e}"))?;
        match r.status {
            200..=299 => Ok(r.body),
            401 | 403 => Err(Refused::Login(r.status).into()),
            404 => Err(Refused::NotFound.into()),
            s => bail!("远端回答 {s}：{}", String::from_utf8_lossy(&r.body).chars().take(200).collect::<String>()),
        }
    }

    /// The remote's refs, as receive-pack advertises them.
    pub fn refs(&self) -> Result<Vec<(String, ObjectId)>> {
        let b = self.send("GET", format!("{}/info/refs?service=git-receive-pack", self.url.trim_end_matches('/')), None, None)?;
        let mut out = vec![];
        for p in pkt_lines(&b)?.into_iter().flatten() {
            if p.starts_with(b"# service") { continue }
            let line = p.split(|c| *c == 0).next().unwrap_or(&[]);
            let s = std::str::from_utf8(line)?.trim_end();
            let Some((id, name)) = s.split_once(' ') else { continue };
            if name == "capabilities^{}" { continue }
            out.push((name.to_string(), ObjectId::from_hex(id.as_bytes())?));
        }
        Ok(out)
    }

    /// Make the remote's `remote_ref` what `local_ref` is here. Refuses when
    /// the remote's branch has commits we don't (`Diverged`), unless `force`.
    pub fn push(&self, repo: &gix::Repository, local_ref: &str, remote_ref: &str, force: bool) -> Result<Pushed> {
        let new = repo.find_reference(local_ref)?.into_fully_peeled_id()?.detach();
        let refs = self.refs()?;
        let old = refs.iter().find(|r| r.0 == remote_ref).map(|r| r.1);
        if old == Some(new) { return Ok(Pushed::UpToDate) }
        if let Some(o) = old && !force && !(repo.has_object(o) && is_ancestor(repo, o, new)?) { return Err(Diverged { remote: o.to_string() }.into()) }
        // What the remote has that we know too: everything its tips reach.
        let known: Vec<ObjectId> = refs.iter().map(|r| r.1).filter(|id| repo.has_object(*id)).collect();
        let have: HashSet<ObjectId> = closure(repo, &known, &HashSet::new())?.into_iter().collect();
        let ids = closure(repo, &[new], &have)?;
        let pack = pack(repo, &ids)?;
        let zero = ObjectId::null(gix::hash::Kind::Sha1);
        let mut body = pkt(format!("{} {new} {remote_ref}\0report-status agent=quiet\n", old.unwrap_or(zero)).as_bytes());
        body.extend_from_slice(b"0000");
        let bytes = pack.len();
        body.extend(pack);
        let r = self.send("POST", format!("{}/git-receive-pack", self.url.trim_end_matches('/')), Some("application/x-git-receive-pack-request"), Some(body))?;
        let lines: Vec<String> = pkt_lines(&r)?.into_iter().flatten().map(|l| String::from_utf8_lossy(&l).trim_end().to_string()).collect();
        if let Some(bad) = lines.iter().find(|l| l.starts_with("unpack ") && *l != "unpack ok") { bail!("远端解包失败：{bad}") }
        if let Some(ng) = lines.iter().find(|l| l.starts_with("ng ")) { bail!("远端拒绝了更新：{}", ng.trim_start_matches("ng ")) }
        if !lines.iter().any(|l| l == &format!("ok {remote_ref}")) { bail!("远端没有确认更新：{lines:?}") }
        Ok(Pushed::Moved { old: old.map(|o| o.to_string()), objects: ids.len(), bytes })
    }
}

fn is_ancestor(repo: &gix::Repository, old: ObjectId, new: ObjectId) -> Result<bool> {
    let mut id = Some(new);
    let mut seen = HashSet::new();
    let mut stack = vec![];
    while let Some(c) = id.take().or_else(|| stack.pop()) {
        if c == old { return Ok(true) }
        if !seen.insert(c) { continue }
        stack.extend(repo.find_commit(c)?.parent_ids().map(|p| p.detach()));
    }
    Ok(false)
}

/// Every object `tips` reach, not going into what `have` holds; submodules (gitlinks) left out.
pub fn closure(repo: &gix::Repository, tips: &[ObjectId], have: &HashSet<ObjectId>) -> Result<Vec<ObjectId>> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    let mut stack = tips.to_vec();
    while let Some(id) = stack.pop() {
        if have.contains(&id) || !seen.insert(id) { continue }
        let obj = repo.find_object(id)?;
        match obj.kind {
            gix::object::Kind::Commit => {
                let c = obj.clone().try_into_commit()?;
                stack.push(c.tree_id()?.detach());
                stack.extend(c.parent_ids().map(|p| p.detach()));
            }
            gix::object::Kind::Tree => {
                let t = obj.clone().try_into_tree()?;
                for e in t.decode()?.entries.iter() { if !e.mode.is_commit() { stack.push(e.oid.to_owned()) } }
            }
            _ => {}
        }
        out.push(id);
    }
    Ok(out)
}

/// A pack (version 2, no deltas) of `ids`.
pub fn pack(repo: &gix::Repository, ids: &[ObjectId]) -> Result<Vec<u8>> {
    let mut p = b"PACK".to_vec();
    p.extend_from_slice(&2u32.to_be_bytes());
    p.extend_from_slice(&(ids.len() as u32).to_be_bytes());
    for id in ids {
        let o = repo.find_object(*id)?;
        let t: u8 = match o.kind { gix::object::Kind::Commit => 1, gix::object::Kind::Tree => 2, gix::object::Kind::Blob => 3, gix::object::Kind::Tag => 4 };
        let mut n = o.data.len();
        let mut b = (t << 4) | (n & 15) as u8;
        n >>= 4;
        while n > 0 { p.push(b | 0x80); b = (n & 127) as u8; n >>= 7; }
        p.push(b);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&o.data)?;
        p.extend(z.finish()?);
    }
    let d = sha1_smol::Sha1::from(&p).digest().bytes();
    p.extend_from_slice(&d);
    Ok(p)
}

#[cfg(test)]
pub(crate) mod tests;
