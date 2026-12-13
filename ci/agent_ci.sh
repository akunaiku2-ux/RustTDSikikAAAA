#!/bin/bash
# Commit, push, then wait for the run that belongs to THIS commit.
#
# Two failures this script exists to prevent:
#  1. `git add -A` staging a file that still has a conflict marker → the workflow
#     file does not parse, GitHub creates *no* run, and the push looks fine.
#  2. Reporting "the newest run on the branch" as the result of a push. A stale
#     green run was mistaken for the new one three times.
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1
BRANCH=arena/02f794b7-rusttdsikikaaaa
REPO=akunaiku2-ux/RustTDSikikAAAA
MSG="${1:-update}"

if [ -d .git/rebase-merge ] || [ -d .git/rebase-apply ]; then
  echo "ABORT: a rebase is in progress; finish or --abort it first" >&2
  exit 3
fi

git add -A
bad=""
while IFS= read -r f; do
  [ -f "$f" ] || continue
  if grep -q "^<<<<<<< \|^>>>>>>> " "$f" 2>/dev/null; then bad="$bad
  $f"; fi
done < <(git diff --cached --name-only)
if [ -n "$bad" ]; then
  echo "ABORT: conflict markers in staged files:$bad" >&2
  exit 4
fi

git -c user.name="agent" -c user.email="agent@users.noreply.github.com" commit -q -m "$MSG" 2>/dev/null
if ! git pull -q --rebase origin "$BRANCH" 2>/dev/null; then
  # A rebase that fails here leaves the tree half-applied. Stop and say so.
  echo "ABORT: pull --rebase failed; resolve it before pushing" >&2
  exit 5
fi
git push -q origin HEAD:refs/heads/"$BRANCH" 2>&1 | grep -vE "^hint" | tail -2

SHA=$(git rev-parse HEAD)
echo "pushed HEAD=${SHA:0:7} :: $MSG"

RUN=""
for _ in $(seq 1 30); do
  RUN=$(gh run list --repo "$REPO" --branch "$BRANCH" --limit 12 \
        --json databaseId,event,headSha --jq "[.[] | select(.headSha==\"$SHA\" and .event==\"push\")] | .[0].databaseId // empty")
  [ -n "$RUN" ] && { echo "run=$RUN (matched HEAD)"; break; }
  sleep 10
done
if [ -z "$RUN" ]; then echo "NO RUN FOR ${SHA:0:7} — push did not trigger CI"; exit 2; fi

gh run watch "$RUN" --repo "$REPO" --interval 30 --exit-status >/tmp/watch.log 2>&1
echo "watch_exit=$?"
gh api "repos/$REPO/actions/runs/$RUN/jobs" --jq '.jobs[] | "\(.name) => \(.conclusion)"'
git fetch -q origin 'refs/heads/ci-feedback:refs/remotes/origin/ci-feedback'
if git cat-file -e "origin/ci-feedback:reports/$RUN.md" 2>/dev/null; then
  git show "origin/ci-feedback:reports/$RUN.md" | sed 's/\x1b\[[0-9;]*m//g' > /tmp/report.md
  echo "report=$RUN.md"
else
  echo "report=missing"
fi
