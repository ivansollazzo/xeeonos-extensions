#!/usr/bin/env bash
# The newest XeeonOS version published on ghcr.io for a channel:
#   testing        27.1-2T3      (YY.MM-<build code>; before: 26.12-testing.<n>)
#   stable         27.1.1-1S25   (YY.MM.S-<build code>; before: 26.12.7)
# Names with a build code are newer than the names without one, also in
# the same month (27.1-2T3 is newer than 27.1-testing.520).
# What pull requests and merges here build against (a new XeeonOS build
# brings its own version instead).
#
# Usage: tools/latest-version.sh <channel>
set -euo pipefail
channel=${1:?usage: latest-version.sh <channel>}
case $channel in
    testing)
        coded='^[0-9]{2}\.[0-9]{1,2}-[0-9]+T[0-9]+$'
        pattern="^[0-9]{2}\.[0-9]{1,2}-$channel\.[0-9]+$" ;;
    stable)
        coded='^[0-9]{2}\.[0-9]{1,2}\.[0-9]+-[0-9]+S[0-9]+$'
        pattern='^[0-9]{2}\.[0-9]{1,2}\.[0-9]+$' ;;
    *) echo "unknown channel: $channel" >&2; exit 2 ;;
esac
tags() {
    local repo=${XEEONOS_REPOSITORY:-xeeonos/core} token
    token=$(curl -sSf "https://ghcr.io/token?scope=repository:$repo:pull" | jq -r .token)
    curl -sSfL -H "Authorization: Bearer $token" "https://ghcr.io/v2/$repo/tags/list?n=10000" |
        jq -r '.tags[]?'
}
all=$(tags)
latest=$(grep -E "$coded" <<<"$all" | sort -V | tail -n 1 || true)
[[ -n $latest ]] || latest=$(grep -E "$pattern" <<<"$all" | sort -V | tail -n 1 || true)
if [[ -z $latest ]]; then
    echo "no XeeonOS version published for $channel" >&2
    exit 1
fi
echo "$latest"
