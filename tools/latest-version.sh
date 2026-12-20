#!/usr/bin/env bash
# The newest XeeonOS version published on ghcr.io for a channel:
#   testing        26.11-testing.<n>
#   stable         26.11.2 (releases)
# What pull requests and merges here build against (a new XeeonOS build
# brings its own version instead).
#
# Usage: tools/latest-version.sh <channel>
set -euo pipefail
channel=${1:?usage: latest-version.sh <channel>}
case $channel in
    testing) pattern="^[0-9]{2}\.[0-9]{1,2}-$channel\.[0-9]+$" ;;
    stable) pattern='^[0-9]{2}\.[0-9]{1,2}\.[0-9]+$' ;;
    *) echo "unknown channel: $channel" >&2; exit 2 ;;
esac
# The tags at the organization's address (since December 2026) and at the
# old one, together.
tags() {
    local repo token
    for repo in ${XEEONOS_REPOSITORY:-xeeonos/xeeonos ivansollazzo/xeeonos}; do
        token=$(curl -sSf "https://ghcr.io/token?scope=repository:$repo:pull" 2>/dev/null | jq -r .token) || continue
        curl -sSfL -H "Authorization: Bearer $token" "https://ghcr.io/v2/$repo/tags/list?n=10000" |
            jq -r '.tags[]?' || true
    done
}
latest=$(tags | grep -E "$pattern" | sort -V | tail -n 1 || true)
if [[ -z $latest ]]; then
    echo "no XeeonOS version published for $channel" >&2
    exit 1
fi
echo "$latest"
