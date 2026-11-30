#!/usr/bin/env bash
set -euo pipefail

# Use the pull request head to stamp artifacts only when it represents the
# entire integration tree that GitHub set aside for the pull request check.
source_commit="${PR_SOURCE:-}"
checkout_tree="$(git rev-parse --verify 'HEAD^{tree}')"
if [[ -n "$source_commit" ]]; then
    source_tree="$(git rev-parse --verify "$source_commit^{tree}")"
    if [[ "$checkout_tree" == "$source_tree" ]]; then
        git switch --detach "$source_commit"
    fi
fi
printf 'Package source %s (tree %s)\n' "$(git rev-parse --verify HEAD)" "$checkout_tree"
