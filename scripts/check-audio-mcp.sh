#!/usr/bin/env bash
# Linux only. Requires bubblewrap, PulseAudio, pactl, the ALSA pulse plugin,
# Xvfb, xrandr, GTK and the same desktop binary/SDK as check-desktop-mcp.mjs.
# Only this temporary server can supply samples. Never open a host microphone.
set -euo pipefail
mkdir -p target/checks
bwrap --unshare-net --die-with-parent --ro-bind / / --dev /dev --proc /proc \
  --bind "$PWD/target/checks" "$PWD/target/checks" --tmpfs /tmp \
  --unsetenv WAYLAND_DISPLAY --unsetenv DISPLAY --unsetenv XAUTHORITY \
  bash -s <<'LAB'
set -eu
test ! -e /dev/snd
mkdir -m 700 /tmp/sound
export HOME=/tmp/sound PULSE_RUNTIME_PATH=/tmp/sound PULSE_SERVER=unix:/tmp/sound/socket
export ALSA_CONFIG_PATH=/tmp/sound/asound.conf
cat > "$ALSA_CONFIG_PATH" <<EOF
pcm.!default {
 type pulse
 server "unix:/tmp/sound/socket"
}
EOF
export XDG_RUNTIME_DIR=/tmp/sound
unset PULSE_SOURCE PULSE_SINK
pulseaudio -n --daemonize=no --use-pid-file=no --exit-idle-time=-1 --disable-shm --load="module-null-sink sink_name=synthetic rate=48000 channels=2" --load="module-native-protocol-unix socket=/tmp/sound/socket auth-anonymous=1" > /tmp/pa.log 2>&1 &
pa=$!
trap 'kill "$pa" 2>/dev/null || true' EXIT
for i in {1..50};do if test -S /tmp/sound/socket; then break;fi;sleep .1;done
test -S /tmp/sound/socket || { cat /tmp/pa.log;exit 1; }
sources=$(pactl list short sources)
echo "$sources"
test "$(echo "$sources"|cut -f2)" = "synthetic.monitor"
test "$(pactl list short sinks|cut -f2)" = "synthetic"

export CK_SYNTHETIC_CI=1 CK_MCP_ONLY=1 CK_NULL_AUDIO=1 CK_SECOND=1
xvfb-run -a -s "-noreset -screen 0 1920x1080x24 -screen 1 1920x1080x24" \
  bash -ec 'xrandr --output screen --primary; timeout -k 5 120 node scripts/check-desktop-mcp.mjs recorderCommands'
LAB
