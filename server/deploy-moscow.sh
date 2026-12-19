#!/usr/bin/env bash
# Builds mayday-server for linux/amd64 and deploys it to vpn/moscow.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
HOST="${MAYDAY_DEPLOY_HOST:-root@217.149.25.99}"

mkdir -p "${HERE}/dist"
docker build \
  --platform linux/amd64 \
  --build-context "ecosystem=${HERE}/../../ecosystem" \
  --target artifact \
  --output "type=local,dest=${HERE}/dist" \
  "${HERE}"

scp "${HERE}/dist/mayday-server" "${HOST}:/usr/local/bin/mayday-server.new"
ssh "${HOST}" 'install -m 0755 /usr/local/bin/mayday-server.new /usr/local/bin/mayday-server && rm -f /usr/local/bin/mayday-server.new && systemctl restart mayday.service && systemctl status --no-pager mayday.service'
