#!/bin/sh
# Builds and installs the qshare service. Run it again after an update.
set -e
cd "$(dirname "$0")/service"
for tool in cargo protoc make; do
    command -v "$tool" > /dev/null || { echo "Missing: $tool. Install rust, protobuf and make first." >&2; exit 1; }
done
make build
make install
systemctl --user daemon-reload 2> /dev/null || true
systemctl --user try-restart qshare 2> /dev/null || true
echo "Installed qshare. Now turn on Quick Share in your shell."
