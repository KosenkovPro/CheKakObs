#!/usr/bin/env bash
# Final S15 only. Never use an existing mount or a user-supplied path.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p target/checks
id=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
[[ $id =~ ^[0-9a-f]{32}$ ]]
run="$(cd target/checks && pwd -P)/$id"
mkdir -m 700 "$run"
volume="$run/volume"
mkdir "$volume"
export CK_PRESSURE_ID="$id" CK_PRESSURE_VOLUME="$volume"
run_cases() {
    for base in "$run" "$volume"; do
        mkdir "$base/profile"
        LOCALAPPDATA="$base/profile" cargo test --locked --release -p vault --test quota storage_pressure -- --ignored --exact --nocapture
    done
}
case "$(uname -s)" in
  Linux)
    # A private mount namespace disappears even on abrupt process exit.
    export run volume
    export -f run_cases
    exec unshare --user --map-root-user --mount --propagation private bash -eu -c '
      mount -t tmpfs -o size=64m,mode=700 tmpfs "$CK_PRESSURE_VOLUME"
      run_cases
    ' ;;
  Darwin)
    hdiutil create -size 64m -fs HFS+ -volname "CK-$id" "$run/quota.dmg"
    hdiutil attach -nobrowse -mountpoint "$volume" "$run/quota.dmg"
    trap 'hdiutil detach "$volume" && rm -f "$run/quota.dmg"' EXIT ;;
  *) exit 2 ;;
esac
run_cases
