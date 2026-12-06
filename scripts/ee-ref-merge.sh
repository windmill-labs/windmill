#!/usr/bin/env sh
# Merge driver for backend/ee-repo-ref.txt, a one-line windmill-ee-private commit SHA.
#
# It auto-resolves ONLY a plain forward bump: when one side's SHA is an ancestor of the
# other in a local windmill-ee-private checkout, it keeps the newer (descendant) commit.
# When the two pins have genuinely diverged (an [ee] PR's companion pin vs main's bump),
# or no checkout is available to compare, it leaves a normal conflict (exit 1) for a human
# to resolve: that conflict is the only signal that the EE side needs attention.
#
# A merge driver runs only when both sides changed the file, so a branch that never touched
# the ref still takes main's bump as a trivial no-conflict merge; this only affects branches
# that set their own pin. Works the same under rebase and merge, in either direction.
#
# Registered by scripts/worktree-common.sh as:
#   git config merge.ee-ref.driver 'sh scripts/ee-ref-merge.sh %O %A %B'
# Args: %O base (unused), %A ours (also the output file), %B theirs. Git runs it from the
# top of the working tree.

set -u

out=$2
ours=$(tr -d '[:space:]' < "$2" 2>/dev/null || true)
theirs=$(tr -d '[:space:]' < "$3" 2>/dev/null || true)

# Identical pins: nothing to resolve.
[ "$ours" = "$theirs" ] && exit 0

# Locate a windmill-ee-private checkout, mirroring wm_find_ee_repo / write_latest_ee_ref.sh.
branch=$(git rev-parse --abbrev-ref HEAD 2>/dev/null || true)
main_root=$(cd "$(git rev-parse --git-common-dir 2>/dev/null)/.." 2>/dev/null && pwd || true)
ee=
for c in \
  "${HOME}/windmill-ee-private__worktrees/${branch}" \
  "../windmill-ee-private" \
  "${main_root}/../windmill-ee-private" \
  "${HOME}/windmill-ee-private" \
  "${HOME}/projects/windmill-ee-private"; do
  [ -n "$c" ] || continue
  if git -C "$c" rev-parse --git-dir >/dev/null 2>&1; then ee=$c; break; fi
done
# No checkout to compare against: leave the conflict (same as an unregistered driver).
[ -n "$ee" ] || exit 1

# A freshly bumped SHA may not be fetched yet; best-effort, bounded, non-fatal.
if ! git -C "$ee" cat-file -e "${ours}^{commit}" 2>/dev/null \
   || ! git -C "$ee" cat-file -e "${theirs}^{commit}" 2>/dev/null; then
  if command -v timeout >/dev/null 2>&1; then
    timeout 15 git -C "$ee" fetch -q --no-tags origin main 2>/dev/null || true
  else
    git -C "$ee" fetch -q --no-tags origin main 2>/dev/null || true
  fi
fi

# One side an ancestor of the other = a plain forward bump: keep the newer (descendant).
if git -C "$ee" merge-base --is-ancestor "$ours" "$theirs" 2>/dev/null; then
  printf '%s' "$theirs" > "$out"
  exit 0
fi
if git -C "$ee" merge-base --is-ancestor "$theirs" "$ours" 2>/dev/null; then
  exit 0  # ours is already the descendant; leave %A as written
fi

# Diverged or indeterminate: a real decision, so hand it to a human.
exit 1
