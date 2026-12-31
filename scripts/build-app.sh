#!/usr/bin/env bash
# Builds the .app signed with the same identity every time, so that macOS keeps
# the microphone and audio capture permissions between builds.
set -euo pipefail

if [[ -z "${APPLE_SIGNING_IDENTITY:-}" ]]; then
	echo "APPLE_SIGNING_IDENTITY is not set. List identities with: security find-identity -v -p codesigning" >&2
	exit 2
fi

exec pnpm tauri build --bundles app
