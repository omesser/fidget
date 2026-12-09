#!/usr/bin/env bash
# Test diagnose_no_frames() in verify-overlay.sh against recorded logs: the
# Keychain hint appears when overlays were reported but no frames were traced.

set -euo pipefail
cd "$(dirname "$0")/.." || exit 1

TEMP_DIR=$(mktemp -d)
trap 'rm -rf "$TEMP_DIR"' EXIT

extract_function() {
  sed -n '/^diagnose_no_frames()/,/^}/p' scripts/verify-overlay.sh > "$TEMP_DIR/function.sh"
  # shellcheck disable=SC1091
  . "$TEMP_DIR/function.sh"
}

test_no_frames_with_overlays() {
  echo "Test: diagnose_no_frames with overlays present"

  cat > "$TEMP_DIR/app.log" << 'EOF'
character: Timber Wolf from .../target/debug/characters/timber-wolf
dock: true bounds via CoreDock, 1529x98 at 195,982
overlay: overlay-0 covers 1920x1080 at (0,0)
overlay: overlay-1 covers 1728x1117 at (1920,0)
overlay: 2 display(s); sprite 176x160; Timber Wolf as bmo
updater: Could not fetch a valid release JSON from the remote
EOF

  extract_function

  output=$(diagnose_no_frames "$TEMP_DIR/app.log" 2>&1)

  if ! grep -q "Likely cause.*Keychain" <<< "$output"; then
    echo "  FAIL: Expected Keychain hint in diagnostic output"
    echo "  Got: $output"
    return 1
  fi

  if ! grep -q "FIDGET_DIRECTOR_API_KEY" <<< "$output"; then
    echo "  FAIL: Expected FIDGET_DIRECTOR_API_KEY mention in diagnostic output"
    echo "  Got: $output"
    return 1
  fi

  echo "  PASS"
}

test_no_frames_no_overlays() {
  echo "Test: diagnose_no_frames without overlays"

  cat > "$TEMP_DIR/app-no-overlay.log" << 'EOF'
some startup message
another line
EOF

  extract_function

  output=$(diagnose_no_frames "$TEMP_DIR/app-no-overlay.log" 2>&1)

  if grep -q "Keychain" <<< "$output"; then
    echo "  FAIL: Should not mention Keychain when no overlays were reported"
    echo "  Got: $output"
    return 1
  fi

  echo "  PASS"
}

echo "Running diagnostic function tests..."
test_no_frames_with_overlays
test_no_frames_no_overlays
echo ""
echo "All diagnostic tests passed."
