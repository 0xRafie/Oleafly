#!/usr/bin/env bash
# Puts the source of one fork release in the working tree.
#   prepare-source.sh tag <upstream-tag>   upstream release + the feature commits on top
#   prepare-source.sh ref <fork-branch>    a fork branch as it is
# Prints the app version on the last line.
set -euo pipefail
# The feature branch is never force-pushed: when it stops applying to a new upstream
# release, port it to a new branch named after that release and point this at it.
mode=$1 target=$2 feature=feat/open-in-new-window-v0.4.14
git config user.name "fork-release"
git config user.email "fork-release@users.noreply.github.com"
git remote get-url upstream >/dev/null 2>&1 || git remote add upstream https://github.com/Oleafly/Oleafly.git
git fetch -q --force --tags upstream main
git fetch -q --force origin "$feature:refs/remotes/origin/$feature"
if [ "$mode" = ref ]; then
  git fetch -q --force origin "$target:refs/remotes/origin/$target"
  git switch -q --detach "origin/$target"
else
  base=$(git merge-base "origin/$feature" upstream/main)
  git switch -q --detach "$target"
  git cherry-pick $(git rev-list --reverse "$base..origin/$feature") >&2
fi
jq -r .version src-tauri/tauri.conf.json
