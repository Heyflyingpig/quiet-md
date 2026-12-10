//! The one-way mirror of a folder's history to a Git remote (docs/design/
//! history-and-sync.md §6.2): the history is exported (`git_export`) into a
//! bare repository kept on this computer, then its branch pushed (`git_push`).
//! The cloud stays the truth; nothing comes back from the mirror. The export is
//! the same on every device, so two devices mirroring one library push the same
//! commits: one of them finds the remote up to date.
//!
//! Each folder's mirror lives in `<dir>/<folder key>/`: `mirror.json` (where to,
//! which branch, the last push) and `repo.git`. The token is in the system
//! keychain (service `quiet-mirror`, the remote's address), or in `token`
//! beside them where there is no keychain (tests, `QUIET_CLOUD_HOME`).

use crate::git_export::{self, Source};
use crate::git_push::{Pushed, Remote};
use crate::remote::Http;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
const KEYCHAIN_SERVICE: &str = "quiet-mirror";
/// GitHub refuses files past 100 MiB; GitHub asks for no more than 6 pushes a minute.
pub const GITHUB_MAX_FILE: u64 = 100 << 20;
pub const MIN_INTERVAL_MS: u64 = 10_000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mirror {
    pub url: String,
    #[serde(default = "main")]
    pub branch: String,
    /// When it last pushed (ms), and what the remote's branch is since.
    #[serde(default)]
    pub pushed_at: u64,
    #[serde(default)]
    pub head: Option<String>,
}
fn main() -> String { "main".into() }

pub struct Place { pub dir: PathBuf, pub keychain: bool }

impl Place {
    fn folder(&self, key: &str) -> PathBuf { self.dir.join(key) }

    pub fn get(&self, key: &str) -> Option<Mirror> { crate::vfs::read(self.folder(key).join("mirror.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()) }

    pub fn all(&self) -> Vec<(String, Mirror)> {
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return vec![] };
        let mut out: Vec<(String, Mirror)> = rd.flatten().filter_map(|e| { let k = e.file_name().to_string_lossy().to_string(); self.get(&k).map(|m| (k, m)) }).collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    pub fn save(&self, key: &str, m: &Mirror) -> Result<()> {
        let d = self.folder(key);
        crate::vfs::create_dir_all(&d)?;
        crate::store::write_atomic(&d.join("mirror.json"), &serde_json::to_vec_pretty(m)?)
    }

    /// Stop mirroring `key`: its settings, local repository and token go; the remote is left as it is.
    pub fn remove(&self, key: &str) -> Result<()> {
        if let Some(m) = self.get(key) { self.forget_token(&m.url) }
        match std::fs::remove_dir_all(self.folder(key)) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()), _ => Ok(()) }
    }

    #[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
    fn entry(&self, url: &str) -> Option<keyring::Entry> { if self.keychain { keyring::Entry::new(KEYCHAIN_SERVICE, url).ok() } else { None } }
    #[cfg(any(target_family = "wasm", target_os = "ios", target_os = "android"))]
    fn entry(&self, _url: &str) -> Option<NoKeychain> { None }

    fn token_file(&self, url: &str) -> PathBuf { self.dir.join("tokens").join(crate::sync_base::blob_sha(url.as_bytes())) }

    pub fn token(&self, url: &str) -> Option<String> {
        if let Some(e) = self.entry(url) && let Ok(t) = e.get_password() && !t.is_empty() { return Some(t) }
        crate::vfs::read_to_string(self.token_file(url)).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
    }

    pub fn set_token(&self, url: &str, token: &str) -> Result<()> {
        if let Some(e) = self.entry(url) && e.set_password(token).is_ok() { return Ok(()) }
        let p = self.token_file(url);
        if let Some(d) = p.parent() { crate::vfs::create_dir_all(d)?; }
        crate::store::write_atomic(&p, token.as_bytes())?;
        #[cfg(unix)]
        { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)); }
        Ok(())
    }

    /// The token kept for `url` goes (a mirror moved to another address).
    pub fn forget_token(&self, url: &str) {
        if let Some(e) = self.entry(url) { let _ = e.delete_credential(); }
        let _ = crate::vfs::remove_file(self.token_file(url));
    }

    /// Export what is new and push it. `force`: overwrite a remote branch something else pushed to.
    pub fn run(&self, key: &str, src: &dyn Source, http: &dyn Http, force: bool) -> Result<Report> {
        let mut m = self.get(key).context("这个文件夹没有设镜像")?;
        let repo_dir = self.folder(key).join("repo.git");
        let o = git_export::Options { branch: m.branch.clone(), checkout: false, max_file: github(&m.url).then_some(GITHUB_MAX_FILE) };
        // The folder's history changed (another library, local history to the cloud's): `force` starts the mirror over.
        let out = match git_export::export(src, &repo_dir, &o) {
            Err(e) if force && e.downcast_ref::<git_export::OtherHistory>().is_some() => { std::fs::remove_dir_all(&repo_dir)?; git_export::export(src, &repo_dir, &o)? }
            r => r?,
        };
        let repo = gix::open(&repo_dir)?;
        let branch = format!("refs/heads/{}", m.branch);
        let pushed = if out.head.is_none() { Pushed::UpToDate } else {
            let remote = Remote { http, url: m.url.clone(), token: self.token(&m.url) };
            remote.push(&repo, &branch, &branch, force)?
        };
        m.pushed_at = crate::time::now_ms();
        m.head = out.head.clone();
        self.save(key, &m)?;
        Ok(Report { added: out.added, incomplete: out.incomplete.len(), too_big: out.too_big, pushed })
    }
}

#[cfg(any(target_family = "wasm", target_os = "ios", target_os = "android"))]
struct NoKeychain;
#[cfg(any(target_family = "wasm", target_os = "ios", target_os = "android"))]
impl NoKeychain {
    fn get_password(&self) -> Result<String> { anyhow::bail!("no keychain") }
    fn set_password(&self, _: &str) -> Result<()> { anyhow::bail!("no keychain") }
    fn delete_credential(&self) -> Result<()> { Ok(()) }
}

pub fn github(url: &str) -> bool { url.starts_with("https://github.com/") }

/// `https://host/owner/name(.git)`, made to end in `.git` (what smart HTTP wants on GitHub, harmless elsewhere).
pub fn normalize(url: &str) -> Result<String> {
    let u = url.trim().trim_end_matches('/');
    anyhow::ensure!(u.starts_with("https://") || u.starts_with("http://"), "要 https:// 开头的仓库地址（不支持 SSH）");
    Ok(if u.ends_with(".git") { u.to_string() } else { format!("{u}.git") })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub added: usize,
    pub incomplete: usize,
    pub too_big: Vec<(String, u64)>,
    pub pushed: Pushed,
}

/// Mirrors kept beside the cloud's state of `home_dir`.
pub fn place_in(home_dir: &Path, keychain: bool) -> Place { Place { dir: home_dir.join("mirrors"), keychain } }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_export::tests::Fake;
    use crate::git_push::tests::{Backend, git};

    #[test]
    fn mirrors_appends_and_starts_over_only_when_forced() {
        let base = crate::vfs::temp_dir().join(format!("quiet-mirror-{}", uuid::Uuid::new_v4().simple()));
        let Some(http) = Backend::new(&base.join("srv")) else { eprintln!("no git: skipped"); return };
        std::fs::create_dir_all(base.join("srv")).unwrap();
        git(&base.join("srv"), &["init", "-q", "--bare", "m.git"]);
        git(&base.join("srv/m.git"), &["config", "http.receivepack", "true"]);
        let place = place_in(&base.join("home"), false);
        place.save("k", &Mirror { url: normalize("http://git.test/m").unwrap(), branch: "main".into(), ..Mirror::default() }).unwrap();
        place.set_token("http://git.test/m.git", "secret").unwrap();
        assert_eq!(place.token("http://git.test/m.git").as_deref(), Some("secret"));
        let src = Fake::default();
        src.add("c1", &[("a.md", Some("one"))]);
        let r = place.run("k", &src, &http, false).unwrap();
        assert!(matches!(r.pushed, Pushed::Moved { old: None, .. }) && r.added == 1);
        src.add("c2", &[("a.md", Some("two")), ("b/", None)]);
        assert_eq!(place.run("k", &src, &http, false).unwrap().added, 1);
        assert_eq!(place.run("k", &src, &http, false).unwrap().pushed, Pushed::UpToDate);
        let remote = base.join("srv/m.git");
        assert_eq!(git(&remote, &["log", "--format=%an|%s", "main"]).lines().count(), 2);
        assert_eq!(git(&remote, &["show", "main:a.md"]), "two");
        git(&remote, &["fsck", "--strict"]);
        // The folder now has another history: refused, then started over with `force`.
        let other = Fake::default();
        other.add("x1", &[("z.md", Some("zz"))]);
        let e = place.run("k", &other, &http, false).unwrap_err();
        assert!(e.downcast_ref::<git_export::OtherHistory>().is_some(), "{e}");
        let r = place.run("k", &other, &http, true).unwrap();
        assert!(matches!(r.pushed, Pushed::Moved { old: Some(_), .. }));
        assert_eq!(git(&remote, &["show", "main:z.md"]), "zz");
        place.remove("k").unwrap();
        assert!(place.get("k").is_none() && place.token("http://git.test/m.git").is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn addresses_are_https_and_end_in_git() {
        assert_eq!(normalize("https://github.com/a/b/").unwrap(), "https://github.com/a/b.git");
        assert_eq!(normalize(" https://gitea.example/a/b.git ").unwrap(), "https://gitea.example/a/b.git");
        assert!(normalize("git@github.com:a/b.git").is_err());
        assert!(github("https://github.com/a/b.git") && !github("https://gitea.example/a/b.git"));
    }
}
