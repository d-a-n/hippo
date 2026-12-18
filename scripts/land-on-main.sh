#!/usr/bin/env bash
# Push the current commit to main (release / Homebrew formula bumps).
#
# Fails loudly if the push is rejected — do not fall back to opening a PR.
# The main-branch ruleset must allow GitHub Actions to push (no required-PR
# rule for this token), and the workflow needs contents:write.
set -euo pipefail

git pull --rebase origin main || true
git push origin HEAD:main
