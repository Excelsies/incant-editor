#!/usr/bin/env bash
# Runs cargo in the build container at low priority, offline: the workspace has no third-party crates.
# INCANT_CORPUS names a folder mounted read-only at /corpus for the corpus example.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
image=incant-build
docker image inspect "$image" >/dev/null 2>&1 || docker build -q -t "$image" -f "$root/tools/build.Dockerfile" "$root/tools" >/dev/null
mounts=(-v "$root:/src")
if [[ -n "${INCANT_CORPUS:-}" ]]; then mounts+=(-v "$INCANT_CORPUS:/corpus:ro"); fi
exec docker run --rm --network none "${mounts[@]}" -w /src "$image" nice -n 19 cargo "$@"
