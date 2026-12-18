#!/usr/bin/env bash
# Each phase has its own branch (docs/BRANCHES.md). Once phase N is closed (annotated tag
# fN-closed), branch fN takes no more work: it goes to f(N+1). A deliberate fix to a closed phase
# is allowed only with a "Phase-fix: <reason>" trailer in the commit message. Once fN-closed
# exists, branch f(N+1) must carry the closed phase's documents, docs/phases/FN.md and FN.es.md
# (checked in CI mode only, so the commit that adds them is not refused by its own hook).
#
#   phase-branch.sh --message FILE   commit-msg hook: checks the commit being made
#   phase-branch.sh                  CI or by hand: checks every commit after fN-closed on fN
#   phase-branch.sh --self-test      runs both modes against a throwaway repository
set -euo pipefail

has_fix_trailer() { grep -v '^#' | grep -Eq '^Phase-fix: *[^ ]'; }

branch_name() {
  # Pull requests check out a merge ref; the branch is the head one.
  if [ -n "${GITHUB_HEAD_REF:-}" ]; then echo "$GITHUB_HEAD_REF"
  elif [ -n "${GITHUB_REF_NAME:-}" ]; then echo "$GITHUB_REF_NAME"
  else git symbolic-ref --short -q HEAD || true; fi
}

refuse() {
  local n=$1
  echo "Phase F$n is closed (tag f$n-closed): commit on branch f$((n + 1)) instead." >&2
  echo "For a deliberate fix to F$n, add a trailer: Phase-fix: <reason>  (docs/BRANCHES.md)" >&2
  exit 1
}

# On f(N+1), the closed phase N must be documented in both languages.
check_docs() {
  local n=$1 p f missing=0
  p=$((n - 1))
  [ "$p" -ge 0 ] || return 0
  git rev-parse -q --verify "refs/tags/f$p-closed" >/dev/null || return 0
  for f in "docs/phases/F$p.md" "docs/phases/F$p.es.md"; do
    if ! git cat-file -e "HEAD:$f" 2>/dev/null; then
      echo "Phase F$p is closed but $f is missing (docs/BRANCHES.md)" >&2
      missing=1
    fi
  done
  [ "$missing" -eq 0 ]
}

check() {
  local branch n tag
  branch=$(branch_name)
  [[ $branch =~ ^f([0-9]+)$ ]] || return 0
  if [ "${1:-}" != --message ]; then check_docs "${BASH_REMATCH[1]}" || exit 1; fi
  n=${BASH_REMATCH[1]} tag="f${BASH_REMATCH[1]}-closed"
  git rev-parse -q --verify "refs/tags/$tag" >/dev/null || return 0
  if [ "${1:-}" = --message ]; then
    has_fix_trailer <"$2" || refuse "$n"
    return 0
  fi
  local c bad=0
  while read -r c; do
    if ! git log -1 --format=%B "$c" | has_fix_trailer; then
      echo "commit $(git log -1 --format='%h %s' "$c") is on closed branch $branch" >&2
      bad=1
    fi
  done < <(git rev-list --no-merges "$tag..HEAD")
  [ "$bad" -eq 0 ] || refuse "$n"
}

self_test() {
  local dir script
  script=$(realpath "$0")
  dir=$(mktemp -d)
  trap 'rm -rf "$dir"' RETURN
  (
    set -e
    cd "$dir"
    unset GITHUB_HEAD_REF GITHUB_REF_NAME
    # A throwaway identity: CI machines have none, and tags need one.
    export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com
    export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com
    git init -q -b f2 .
    git commit -q --allow-empty -m one
    msg=$dir/.msg
    printf 'work\n' >"$msg"
    bash "$script" --message "$msg" || { echo "open phase refused" >&2; exit 1; }
    git tag -a f2-closed -m closed
    bash "$script" || { echo "closed phase with no new commits refused" >&2; exit 1; }
    ! bash "$script" --message "$msg" 2>/dev/null || { echo "closed phase accepted a commit" >&2; exit 1; }
    printf 'fix\n\nPhase-fix: wrong total in production\n' >"$msg"
    bash "$script" --message "$msg" || { echo "Phase-fix trailer refused" >&2; exit 1; }
    printf 'fix\n# Phase-fix: in a comment\n' >"$msg"
    ! bash "$script" --message "$msg" 2>/dev/null || { echo "commented trailer accepted" >&2; exit 1; }
    git commit -q --allow-empty -m "fix" -m "Phase-fix: why"
    bash "$script" || { echo "CI refused a Phase-fix commit" >&2; exit 1; }
    git commit -q --allow-empty -m "more work"
    ! bash "$script" 2>/dev/null || { echo "CI accepted work on a closed phase" >&2; exit 1; }
    git switch -q -c f3
    ! bash "$script" 2>/dev/null || { echo "f3 accepted without F2 docs" >&2; exit 1; }
    mkdir -p docs/phases
    printf 'F2\n' >docs/phases/F2.md
    git add docs && git commit -q -m "F2 docs, English only"
    bash "$script" --message "$msg" || { echo "hook refused while docs incomplete" >&2; exit 1; }
    ! bash "$script" 2>/dev/null || { echo "f3 accepted without F2.es.md" >&2; exit 1; }
    printf 'F2\n' >docs/phases/F2.es.md
    git add docs && git commit -q -m "F2 docs, Spanish"
    bash "$script" || { echo "f3 refused with both F2 docs" >&2; exit 1; }
    bash "$script" --message "$msg" 2>/dev/null || true
    printf 'work\n' >"$msg"
    bash "$script" --message "$msg" || { echo "f3 refused" >&2; exit 1; }
    git switch -q -c main
    bash "$script" --message "$msg" || { echo "main refused" >&2; exit 1; }
  )
  echo "phase-branch self-test: ok"
}

case "${1:-}" in
  --self-test) self_test ;;
  --message) [ $# -eq 2 ] || { echo "usage: $0 --message FILE" >&2; exit 2; }; check --message "$2" ;;
  "") check ;;
  *) echo "usage: $0 [--message FILE | --self-test]" >&2; exit 2 ;;
esac
