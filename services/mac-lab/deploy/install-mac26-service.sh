#!/usr/bin/env bash
# Install or restart Tako Switch macOS Release Gate & Test Lab (`tako-mac-lab`) on .26 (chc-mac-mini).
# Runs inside the user's Aqua GUI LaunchAgent domain so Gate 4 sandboxed app launches & screenshots work.
set -euo pipefail

INSTALL_ROOT="${INSTALL_ROOT:-$HOME/opt/tako-mac-lab}"
REPO_DIR="${REPO_DIR:-$INSTALL_ROOT/repo}"
DATA_DIR="${DATA_DIR:-$INSTALL_ROOT/data}"
PATCHER_BIN="${PATCHER_BIN:-$INSTALL_ROOT/bin/tako-switch}"
PORT="${PORT:-18796}"
HQ_URL="${HQ_URL:-http://127.0.0.1:8789}"
TELEMETRY_URL="${TELEMETRY_URL:-http://172.17.66.15:18080}"
EGRESS_PROXY="${EGRESS_PROXY:-http://172.17.66.4:3128}"
LABEL="tech.shiroha.tako-mac-lab"
PLIST_PATH="$HOME/Library/LaunchAgents/${LABEL}.plist"
PYTHON_BIN="${PYTHON_BIN:-$(command -v python3)}"

mkdir -p "$INSTALL_ROOT/bin" "$DATA_DIR/logs" "$HOME/Library/LaunchAgents"

SERVER_SCRIPT="$REPO_DIR/services/mac-lab/server.py"
if [[ ! -f "$SERVER_SCRIPT" ]]; then
  echo "ERROR: Missing server script: $SERVER_SCRIPT" >&2
  exit 1
fi

cat > "$PLIST_PATH" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>${LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>${PYTHON_BIN}</string>
    <string>${SERVER_SCRIPT}</string>
  </array>
  <key>WorkingDirectory</key>
  <string>${REPO_DIR}/services/mac-lab</string>
  <key>EnvironmentVariables</key>
  <dict>
    <key>PYTHONUNBUFFERED</key>
    <string>1</string>
    <key>PATH</key>
    <string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
    <key>MAC_LAB_HOST</key>
    <string>0.0.0.0</string>
    <key>MAC_LAB_PORT</key>
    <string>${PORT}</string>
    <key>MAC_LAB_REPO_ROOT</key>
    <string>${REPO_DIR}</string>
    <key>MAC_LAB_DATA_DIR</key>
    <string>${DATA_DIR}</string>
    <key>MAC_LAB_PATCHER_BIN</key>
    <string>${PATCHER_BIN}</string>
    <key>MAC_LAB_HQ_URL</key>
    <string>${HQ_URL}</string>
    <key>MAC_LAB_TELEMETRY_URL</key>
    <string>${TELEMETRY_URL}</string>
    <key>MAC_LAB_EGRESS_PROXY</key>
    <string>${EGRESS_PROXY}</string>
    <key>MAC_LAB_OPS_CONSOLE_URL</key>
    <string>http://172.17.66.26:8767/mac-lab</string>
    <key>MAC_LAB_ALLOW_LIVE_SMOKE</key>
    <string>1</string>
    <key>MAC_LAB_AUTO_REPORT_HQ</key>
    <string>1</string>
    <key>MAC_LAB_AUTO_REPORT_TELEMETRY</key>
    <string>1</string>
    <key>MAC_LAB_SCHEDULE_ENABLED</key>
    <string>0</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>LimitLoadToSessionType</key>
  <string>Aqua</string>
  <key>StandardOutPath</key>
  <string>${DATA_DIR}/logs/launchd.stdout.log</string>
  <key>StandardErrorPath</key>
  <string>${DATA_DIR}/logs/launchd.stderr.log</string>
</dict>
</plist>
EOF

UID_NUM="$(id -u)"
launchctl bootout "gui/${UID_NUM}/${LABEL}" 2>/dev/null || true
sleep 1
launchctl bootstrap "gui/${UID_NUM}" "$PLIST_PATH"
launchctl kickstart -k "gui/${UID_NUM}/${LABEL}"

for i in $(seq 1 15); do
  if resp="$(curl -fsS --max-time 3 "http://127.0.0.1:${PORT}/healthz" 2>/dev/null)"; then
    echo "HEALTHY: $resp"
    exit 0
  fi
  sleep 1
done

echo "--- launchd stderr ---"
tail -n 40 "${DATA_DIR}/logs/launchd.stderr.log" || true
echo "--- mac-lab.log ---"
tail -n 40 "${DATA_DIR}/logs/mac-lab.log" || true
echo "ERROR: tako-mac-lab failed health check on port ${PORT}" >&2
exit 1
