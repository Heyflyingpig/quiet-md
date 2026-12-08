//! Against the real thing: `git http-backend` run per request as a CGI, so the
//! wire format is checked by Git itself (skipped where `git` isn't installed).
use super::*;
use crate::remote::{Response, Result as HttpResult};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub(crate) struct Backend { root: PathBuf, exe: PathBuf }

impl Backend {
    pub(crate) fn new(root: &Path) -> Option<Backend> {
        let exec = std::process::Command::new("git").arg("--exec-path").output().ok()?;
        let exe = PathBuf::from(String::from_utf8(exec.stdout).ok()?.trim()).join("git-http-backend");
        exe.exists().then(|| Backend { root: root.to_path_buf(), exe })
    }
}

impl Http for Backend {
    fn send(&self, req: Request) -> HttpResult<Response> {
        let rest = req.url.strip_prefix("http://git.test").unwrap();
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let body = req.body.unwrap_or_default();
        let ctype = req.headers.iter().find(|h| h.0 == "Content-Type").map(|h| h.1.clone()).unwrap_or_default();
        let mut child = std::process::Command::new(&self.exe)
            .env("GIT_PROJECT_ROOT", &self.root).env("GIT_HTTP_EXPORT_ALL", "1").env("REQUEST_METHOD", &req.method)
            .env("PATH_INFO", path).env("QUERY_STRING", query).env("CONTENT_TYPE", ctype).env("CONTENT_LENGTH", body.len().to_string())
            .env("REMOTE_USER", "test").env("REMOTE_ADDR", "127.0.0.1")
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(&body).unwrap();
        let out = child.wait_with_output().unwrap().stdout;
        let split = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&out[..split]).to_string();
        let status = head.lines().find_map(|l| l.strip_prefix("Status: ")).and_then(|s| s[..3].parse().ok()).unwrap_or(200);
        Ok(Response { status, headers: vec![], body: out[split + 4..].to_vec() })
    }
}

pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let o = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn commit(repo: &gix::Repository, files: &[(&str, &str)], parent: Option<ObjectId>) -> ObjectId {
    let map: BTreeMap<String, ObjectId> = files.iter().map(|(p, b)| (p.to_string(), repo.write_blob(b.as_bytes()).unwrap().detach())).collect();
    let tree = crate::git_export::write_tree(repo, &map).unwrap();
    let sig = gix::actor::Signature { name: "t".into(), email: "t@t".into(), time: gix::date::Time { seconds: 1_765_000_000, offset: 0 } };
    let c = gix::objs::Commit { tree, parents: parent.into_iter().collect(), author: sig.clone(), committer: sig, encoding: None, message: "m\n".into(), extra_headers: vec![] };
    let id = repo.write_object(&c).unwrap().detach();
    repo.reference("refs/heads/main", id, gix::refs::transaction::PreviousValue::Any, "t").unwrap();
    id
}

#[test]
fn pushes_new_then_more_then_refuses_a_diverged_branch() {
    let base = crate::vfs::temp_dir().join(format!("quiet-push-{}", uuid::Uuid::new_v4().simple()));
    let Some(http) = Backend::new(&base) else { eprintln!("no git: skipped"); return };
    std::fs::create_dir_all(&base).unwrap();
    git(&base, &["init", "-q", "--bare", "r.git"]);
    git(&base.join("r.git"), &["config", "http.receivepack", "true"]);
    let repo = gix::init_bare(base.join("local.git")).unwrap();
    let remote = Remote { http: &http, url: "http://git.test/r.git".into(), token: None };
    let c1 = commit(&repo, &[("周报.md", "一"), ("资料/a.txt", "x")], None);
    assert!(matches!(remote.push(&repo, "refs/heads/main", "refs/heads/main", false).unwrap(), Pushed::Moved { old: None, objects: 5, .. }));
    let c2 = commit(&repo, &[("周报.md", "一\n二"), ("资料/a.txt", "x")], Some(c1));
    // Only what's new: the blob, the root tree, the commit.
    assert!(matches!(remote.push(&repo, "refs/heads/main", "refs/heads/main", false).unwrap(), Pushed::Moved { objects: 3, .. }));
    assert_eq!(remote.push(&repo, "refs/heads/main", "refs/heads/main", false).unwrap(), Pushed::UpToDate);
    let r = base.join("r.git");
    git(&r, &["fsck", "--strict"]);
    assert_eq!(git(&r, &["rev-parse", "main"]), c2.to_string());
    // Someone else pushes to the remote: refused, then forced.
    let other = base.join("other");
    git(&base, &["clone", "-q", "-b", "main", r.to_str().unwrap(), other.to_str().unwrap()]);
    std::fs::write(other.join("x.md"), "theirs").unwrap();
    git(&other, &["add", "-A"]);
    git(&other, &["-c", "user.name=o", "-c", "user.email=o@o", "commit", "-qm", "theirs"]);
    git(&other, &["push", "-q", "origin", "HEAD:main"]);
    let c3 = commit(&repo, &[("周报.md", "三")], Some(c2));
    let e = remote.push(&repo, "refs/heads/main", "refs/heads/main", false).unwrap_err();
    assert!(e.downcast_ref::<Diverged>().is_some(), "{e}");
    remote.push(&repo, "refs/heads/main", "refs/heads/main", true).unwrap();
    assert_eq!(git(&r, &["rev-parse", "main"]), c3.to_string());
    git(&r, &["fsck", "--strict"]);
    let _ = std::fs::remove_dir_all(&base);
}
