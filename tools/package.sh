#!/usr/bin/env bash
# package.sh <folder>: builds the program of the checkout it is started in, runs the tests, those of the engine with that
# very program, and packs it with its license and notices. `TAG`, when it is set, is the version tag the checkout has to
# be of.
set -euo pipefail
licenses=$(cd "$(dirname "$0")/../licenses" && pwd)
out=${1:?the folder for the package}
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)
if [ -n "${TAG:-}" ] && [ "$TAG" != "v$version" ]; then
  echo "The tag $TAG is not of version $version" >&2
  exit 1
fi
target=$(rustc -vV | sed -n 's/^host: //p')
suffix=
[[ $target != *windows* ]] || suffix=.exe

cargo build --release --locked -p incant-engine
built=${CARGO_TARGET_DIR:-$PWD/target}/release
INCANT_ENGINE=$built/incant-engine$suffix cargo test --workspace --locked

# The build says so in there when a notice is not to be had.
notices=$(cat "$built/THIRD-PARTY-NOTICES")
case $notices in
  *"MISSING HERE"* | *"NOT HERE"*) echo "The notices are not complete" >&2; exit 1 ;;
esac
left_out=$(sed -n 's/^ *The notices of this compiler LEAVE OUT \(.*\)\.$/\1/p' <<< "$notices" | tr -d ,)
if [[ $notices == *"LEAVE OUT"* ]] && [ -z "$left_out" ]; then
  echo "The notices leave something out, and it is not clear what" >&2
  exit 1
fi
name=incant-engine-v$version-$target
folder=$(mktemp -d)
mkdir -p "$folder/$name" "$out"
cp "$built/incant-engine$suffix" "$built/THIRD-PARTY-NOTICES" LICENSE "$folder/$name"
# Those that the compiler leaves out are named in there; without their text here, nothing is packed.
for name_of_crate in $left_out; do
  printf '\n%s\n%s, which the notices above leave out\n\n' "$(printf '%.0s-' {1..80})" "$name_of_crate"
  cat "$licenses/$name_of_crate.txt"
done >> "$folder/$name/THIRD-PARTY-NOTICES"
cd "$folder"
if [ -n "$suffix" ]; then
  7z a -bd "$out/$name.zip" "$name"
else
  tar -czf "$out/$name.tar.gz" "$name"
fi
ls -l "$out"
