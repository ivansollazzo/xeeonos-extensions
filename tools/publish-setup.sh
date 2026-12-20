#!/usr/bin/env bash
# What publishing needs, for the next steps of a GitHub Actions job:
# oras (on PATH), logged in to ghcr.io; with SIGNING_KEY_ARMORED, also the
# XeeonOS update key imported in its own GNUPGHOME, its fingerprint in
# SIGNING_KEY (tools/index.sh).
#
# Usage: tools/publish-setup.sh
# Env: GH_TOKEN, GITHUB_ACTOR, RUNNER_TEMP, GITHUB_ENV, GITHUB_PATH;
#      SIGNING_KEY_ARMORED (optional).
set -euo pipefail
curl -sSL https://github.com/oras-project/oras/releases/download/v1.3.0/oras_1.3.0_linux_amd64.tar.gz |
    tar -xz -C "$RUNNER_TEMP" oras
echo "$RUNNER_TEMP" >> "$GITHUB_PATH"
"$RUNNER_TEMP/oras" login ghcr.io --username "$GITHUB_ACTOR" --password-stdin <<< "$GH_TOKEN"

if [[ -n ${SIGNING_KEY_ARMORED:-} ]]; then
    export GNUPGHOME=$RUNNER_TEMP/release-gnupg
    mkdir -m 700 -p "$GNUPGHOME"
    gpg --batch --import <<< "$SIGNING_KEY_ARMORED"
    key=$(gpg --list-secret-keys --with-colons | awk -F: '/^fpr/ { print $10; exit }')
    echo "GNUPGHOME=$GNUPGHOME" >> "$GITHUB_ENV"
    echo "SIGNING_KEY=$key" >> "$GITHUB_ENV"
fi
