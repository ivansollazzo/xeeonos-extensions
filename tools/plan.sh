#!/usr/bin/env bash
# What a CI run builds: the XeeonOS version, its channel, and which
# extensions. Prints, for $GITHUB_OUTPUT:
#   version=<XeeonOS version>  channel=<channel>  names=<JSON list>
#
# Usage: tools/plan.sh <channel> <version or ""> <names or ""> [<diff base> <diff head>]
#   version ""     the newest one published for the channel
#   names ""       with a diff: the extensions it changes (all of them if it
#                  changes anything else, such as tools/ or the workflows);
#                  without: all of them
# Env: SKIP_PUBLISHED=yes leaves out the extensions already published for
#      the version (a stable release: the XeeonOS repository publishes them
#      itself, with the system).
set -euo pipefail
cd "$(dirname "$0")/.."
channel=${1:?usage: plan.sh <channel> <version> <names> [<base> <head>]}
version=${2:-}
names=${3:-}
base=${4:-}
head=${5:-}

all() { for c in extensions/*/extension.conf; do basename "$(dirname "$c")"; done; }

if [[ -z $version ]]; then
    version=$(tools/latest-version.sh "$channel")
fi
if [[ -z $names ]]; then
    if [[ -n $base && ! $base =~ ^0+$ ]] && git cat-file -e "$base^{commit}" 2>/dev/null; then
        names=$(git diff --name-only "$base" "$head" | while read -r file; do
            case $file in
                extensions/*/*) n=${file#extensions/}; n=${n%%/*}
                                [[ -e extensions/$n/extension.conf ]] && echo "$n" ;;
                docs/* | *.md) ;;
                # The wizard's own workflow tests only the xapp tool.
                .github/workflows/xapp-wizard.yml) echo xapp ;;
                # The plan itself: it runs (and is checked) on every run.
                tools/plan.sh) ;;
                *) all ;;
            esac
        done | sort -u)
    else
        names=$(all)
    fi
fi
for n in $names; do
    [[ -e extensions/$n/extension.conf ]] || { echo "no extension $n" >&2; exit 1; }
done
if [[ ${SKIP_PUBLISHED:-} == yes ]]; then
    repo=${GITHUB_REPOSITORY:-ivansollazzo/xeeonos-extensions}
    repo=${repo,,}
    token=$(curl -sSf "https://ghcr.io/token?scope=repository:$repo:pull" | jq -r .token)
    published=$(curl -sSfL -H "Authorization: Bearer $token" "https://ghcr.io/v2/$repo/tags/list?n=10000" |
        jq -r '.tags[]?' || true)
    kept=
    for n in $names; do
        if grep -qxF "$version.$n" <<< "$published"; then
            echo "$n: already published for $version" >&2
        else
            kept+=" $n"
        fi
    done
    names=$kept
fi
echo "version=$version"
echo "channel=$channel"
echo "names=$(printf '%s\n' $names | jq -R . | jq -sc 'map(select(. != ""))')"
