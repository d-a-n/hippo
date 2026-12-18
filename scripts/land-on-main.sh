#!/usr/bin/env bash
# Land the current commit on main.
#
# Direct push is preferred. The default-branch ruleset may require a pull
# request; in that case open one and squash-merge it. Reviews are not required.
# After a squash-merge, HEAD is the commit that actually landed on main so the
# caller can tag that SHA.
#
# Requires GH_TOKEN (or GITHUB_TOKEN) with contents:write and pull-requests:write,
# and the repo setting "Allow GitHub Actions to create and approve pull requests".
set -euo pipefail

title="${1:?commit title}"

git pull --rebase origin main || true

if git push origin HEAD:main; then
  exit 0
fi

echo "Direct push to main was rejected; opening a pull request" >&2
branch="automation/$(date -u +%Y%m%d%H%M%S)-$(git rev-parse --short HEAD)"
git push origin "HEAD:refs/heads/${branch}"

pr_url="$(gh pr create --base main --head "$branch" --title "$title" --body "$title")"
echo "Opened ${pr_url}" >&2
gh pr merge "$pr_url" --squash --delete-branch --subject "$title" --body "$title"

git fetch origin main
git checkout --detach origin/main
