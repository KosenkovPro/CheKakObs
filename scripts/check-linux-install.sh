#!/usr/bin/env bash
# Only for disposable CI containers with the checked distribution mounted read-only.
set -euo pipefail
test -f /.dockerenv && test -d /packages && test -d /lab || exit 2
case "$1" in
  ubuntu)
    export DEBIAN_FRONTEND=noninteractive
    apt-get update
    apt-get install -y --no-install-recommends /packages/*.deb python3 nodejs xvfb xauth x11-xserver-utils mesa-vulkan-drivers fonts-dejavu-core
    dpkg-query -W chekakobs
    ;;
  arch)
    pacman -Syu --noconfirm --needed python nodejs xorg-server-xvfb xorg-xauth xorg-xrandr vulkan-swrast ttf-dejavu
    pacman -U --noconfirm /packages/*.pkg.tar.zst
    pacman -Q chekakobs
    ;;
  *) exit 2 ;;
esac
useradd -m tester
for exe in CheKakObs ckobs chekakobs-mcp; do
  test "$(readlink -f "/usr/bin/$exe")" = "/opt/chekakobs/bin/$exe"
  test -x "/usr/bin/$exe"
done
runuser -u tester -- bash -ec '
  cd "$HOME"
  cp -r /lab/. .
  export XDG_RUNTIME_DIR="$HOME/runtime" CK_SECOND=1 CK_SYNTHETIC_CI=1 CK_TEST_CANDIDATE=/opt/chekakobs
  mkdir -m 700 "$XDG_RUNTIME_DIR"
  python3 /opt/chekakobs/linux-desktop.py doctor
  xvfb-run -a -s "-noreset -screen 0 1920x1080x24 -screen 1 1920x1080x24" bash -ec "
    xrandr --output screen --primary
    xrandr --listmonitors
    node scripts/check-desktop-mcp.mjs
  "
'
