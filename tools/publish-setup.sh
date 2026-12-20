#!/usr/bin/env bash
# What publishing needs, for the next steps of a GitHub Actions job:
# oras (on PATH), logged in to ghcr.io, and REGISTRIES, the addresses to
# publish at (tools/publish.sh, tools/index.sh); with SIGNING_KEY_ARMORED, also the
# XeeonOS update key imported in its own GNUPGHOME, its fingerprint in
# SIGNING_KEY (tools/index.sh).
#
# Usage: tools/publish-setup.sh
# Env: GH_TOKEN, GITHUB_ACTOR, GITHUB_REPOSITORY, RUNNER_TEMP, GITHUB_ENV,
#      GITHUB_PATH; SIGNING_KEY_ARMORED, GHCR_TOKEN (optional).
#
# GHCR_TOKEN (secret XEEONOS_GHCR_TOKEN): a classic token with write:packages
# for both ghcr.io/xeeonos (the organization, where xctl looks first) and
# ghcr.io/ivansollazzo (the old address, still read by the versions released
# before the move): everything is published at both. Without it, only at the
# address of this repository's owner, with the workflow's token.
set -euo pipefail
curl -sSL https://github.com/oras-project/oras/releases/download/v1.3.0/oras_1.3.0_linux_amd64.tar.gz |
    tar -xz -C "$RUNNER_TEMP" oras
echo "$RUNNER_TEMP" >> "$GITHUB_PATH"
name=${GITHUB_REPOSITORY#*/}
if [[ -n ${GHCR_TOKEN:-} ]]; then
    "$RUNNER_TEMP/oras" login ghcr.io --username "$GITHUB_ACTOR" --password-stdin <<< "$GHCR_TOKEN"
    echo "REGISTRIES=ghcr.io/xeeonos/${name,,} ghcr.io/ivansollazzo/${name,,}" >> "$GITHUB_ENV"
else
    echo "::warning::XEEONOS_GHCR_TOKEN is not set: published only on ghcr.io/${GITHUB_REPOSITORY,,}"
    "$RUNNER_TEMP/oras" login ghcr.io --username "$GITHUB_ACTOR" --password-stdin <<< "${GH_TOKEN:?GH_TOKEN missing}"
    echo "REGISTRIES=ghcr.io/${GITHUB_REPOSITORY,,}" >> "$GITHUB_ENV"
fi

if [[ -n ${SIGNING_KEY_ARMORED:-} ]]; then
    export GNUPGHOME=$RUNNER_TEMP/release-gnupg
    mkdir -m 700 -p "$GNUPGHOME"
    gpg --batch --import <<< "$SIGNING_KEY_ARMORED"
    key=$(gpg --list-secret-keys --with-colons | awk -F: '/^fpr/ { print $10; exit }')
    echo "GNUPGHOME=$GNUPGHOME" >> "$GITHUB_ENV"
    echo "SIGNING_KEY=$key" >> "$GITHUB_ENV"
fi
