#!/bin/sh
# Offline demonstration of ref semantics, not a production publisher.
set -eu
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_ALLOW_PROTOCOL=file
export GIT_AUTHOR_NAME=Grove GIT_AUTHOR_EMAIL=grove@example.invalid
export GIT_COMMITTER_NAME=$GIT_AUTHOR_NAME GIT_COMMITTER_EMAIL=$GIT_AUTHOR_EMAIL
public="$root/public.git"
git init -q --bare -b main "$public"
git init -q -b main "$root/source"
cd "$root/source"
commit() { git commit -q --allow-empty -m "$1"; }
tip() { git --git-dir="$public" rev-parse refs/heads/main; }
publish() {
    test "$(tip)" = "$1" || return 1
    git merge-base --is-ancestor "$1" "$2" || return 1
    git merge-base --is-ancestor "$2" main || return 1
    git -c push.followTags=false push -q "$public" "$2:refs/heads/main" || return 1
    test "$(tip)" = "$2"
}
commit baseline
git push -q "$public" main
base=$(tip)
commit first
commit second
week1=$(git rev-parse HEAD)
git tag -a internal -m private
git branch private
commit pending
publish "$base" "$week1"
test "$(tip)" = "$week1"
test "$(git --git-dir="$public" rev-list --count main)" = 3
test "$(git --git-dir="$public" for-each-ref --format='%(refname)')" = refs/heads/main
publish "$week1" "$week1"
if publish "$week1" "$base"; then exit 1; fi
commit fourth
week2=$(git rev-parse HEAD)
publish "$week1" "$week2"
test "$(tip)" = "$week2"
git clone -q "$public" "$root/other"
git -C "$root/other" commit -q --allow-empty -m external
git -C "$root/other" push -q origin main
external=$(tip)
commit local
if publish "$week2" "$(git rev-parse HEAD)"; then exit 1; fi
# Simulate a writer racing the preflight read.
if git push -q "$public" HEAD:refs/heads/main 2>"$root/rejection"; then exit 1; fi
test "$(tip)" = "$external"
echo 'PASS: pinned tip, history, private refs, retry, rollback refusal, second week, divergence'
