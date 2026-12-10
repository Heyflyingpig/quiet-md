#!/bin/sh
# Push this worktree's branch to main, however many others push at the same time:
#   scripts/push-main.sh            (commit first; untracked files may stay)
# 1. Rebase onto origin/main and have the pre-push hook check the result, outside the push queue.
# 2. Queue for the push lock (/tmp/quiet-md-push.lock, the one the hook takes); inside it fetch, rebase
#    again if main moved meanwhile and push. The hook reuses step 1's result when the commits that came
#    in touched none of the same files, so the queue holds each push for seconds, not a check.
# A push turned away because main moved is rebased and tried again; a conflict, or a check that fails
# on an unmoved main, stops with the reason. A branch that already merged main merges it again instead
# of rebasing. Exit 0 pushed, 1 check failed, 2 conflict or other trouble.
set -u
# QUIET_PUSH_REMOTE / QUIET_PUSH_LOCK: another remote and lock, for trying the script out.
remote="${QUIET_PUSH_REMOTE:-origin}"; lock="${QUIET_PUSH_LOCK:-/tmp/quiet-md-push.lock}"
self="$(cd "$(dirname "$0")" && pwd)/$(basename "$0")"
cd "$(git rev-parse --show-toplevel)" || exit 2
say() { printf 'push-main: %s\n' "$*" >&2; }
[ -z "$(git status --porcelain --untracked-files=no)" ] || { say "有未提交的改动，先提交（或放进临时提交）再推。"; exit 2; }
[ -d "$(git rev-parse --git-path rebase-merge)" ] || [ -d "$(git rev-parse --git-path rebase-apply)" ] && { say "这个 worktree 里有没做完的 rebase，先处理掉。"; exit 2; }
# fetch and rebase onto origin/main; a conflict aborts the rebase and lists the files
sync() {
  git fetch -q "$remote" main || { say "fetch 失败"; return 2; }
  git merge-base --is-ancestor "$remote/main" HEAD && return 0
  # A branch that already merged main (a long-lived one) takes main by merging again: a rebase would replay its history.
  if [ -n "$(git rev-list --merges -n 1 "$remote/main..HEAD")" ]; then
    if ! git merge -q --no-edit "$remote/main" >/dev/null 2>&1; then
      files="$(git diff --name-only --diff-filter=U | tr '\n' ' ')"; git merge --abort
      say "合并 $(git rev-parse --short "$remote/main") 有冲突：$files— 已还原，手动解决后再跑。"; return 2
    fi
    say "已合并 $(git rev-parse --short "$remote/main")"; return 0
  fi
  if ! git rebase -q "$remote/main" >/dev/null 2>&1; then
    files="$(git diff --name-only --diff-filter=U | tr '\n' ' ')"; git rebase --abort
    say "rebase 到 $(git rev-parse --short "$remote/main") 有冲突：$files— 已还原，手动解决后再跑。"; return 2
  fi
  say "已 rebase 到 $(git rev-parse --short "$remote/main")"
}
hook="$(git rev-parse --git-path hooks/pre-push)"
if [ -z "${QUIET_PUSH_LOCKED:-}" ]; then
  sync || exit $?
  [ "$(git rev-list --count "$remote/main..HEAD")" -gt 0 ] || { say "没有要推的提交。"; exit 0; }
  if [ -x "$hook" ]; then
    say "先检查 $(git rev-parse --short HEAD)（不占推送队列）…"
    printf 'HEAD %s refs/heads/main %s\n' "$(git rev-parse HEAD)" "$(git rev-parse "$remote/main")" |
      QUIET_PUSH_LOCKED=1 QUIET_PRECHECK=1 "$hook" "$remote" "$(git remote get-url "$remote")" || { say "检查没过，没推。"; exit 1; }
  fi
  say "排队等推送锁…"
  QUIET_PUSH_LOCKED=1 exec lockf -k "$lock" "$self" "$@"
fi
# Inside the lock (the hook sees QUIET_PUSH_LOCKED and doesn't queue again).
n=0
while :; do
  n=$((n + 1))
  sync || exit $?
  [ "$(git rev-list --count "$remote/main..HEAD")" -gt 0 ] || { say "没有要推的提交。"; exit 0; }
  seen="$(git rev-parse "$remote/main")"
  if git push -q "$remote" HEAD:main; then say "已推 main：$(git rev-parse HEAD)（第 $n 次）"; exit 0; fi
  git fetch -q "$remote" main
  if [ "$(git rev-parse "$remote/main")" = "$seen" ]; then say "推送失败，main 没动：是检查没过或别的原因，见上面的输出。"; exit 1; fi
  [ $n -lt 20 ] || { say "试了 $n 次 main 都在动，停下。"; exit 2; }
  say "main 前进了（锁外的推送），再 rebase 再推…"
done
