#!/usr/bin/env bash
# proxytui 冒烟验收：CLI、三内核配置、备份/导出、下载测速
# 用法：./scripts/smoke.sh [path-to-proxytui]
set -uo pipefail

BIN="${1:-$HOME/proxytui}"
DB="${PROXYTUI_DB:-$HOME/.local/share/proxytui/proxytui.db}"
TMP="$(mktemp -d)"
FAIL=0

ok()  { printf '[ok]   %s\n' "$*"; }
bad() { printf '[FAIL] %s\n' "$*"; FAIL=1; }
warn(){ printf '[warn] %s\n' "$*"; }

pick() {
  python3 - "$DB" "$1" <<'PY'
import json, sqlite3, sys
db, kind = sys.argv[1], sys.argv[2]
c = sqlite3.connect(db)
for (data,) in c.execute("select data from nodes"):
    n = json.loads(data)
    if n.get("info"):
        continue
    if kind == "xray" and n.get("protocol") not in ("vless", "vmess", "trojan", "shadowsocks"):
        continue
    print(n["id"])
    break
PY
}

echo "== binary =="
[ -x "$BIN" ] && ok "$BIN" || { bad "binary not executable: $BIN"; exit 1; }
"$BIN" doctor > "$TMP/doctor.txt" 2>&1 && ok "doctor runs" || bad "doctor failed"
grep -q '\[miss\]' "$TMP/doctor.txt" && bad "missing core:\n$(cat "$TMP/doctor.txt")" || ok "three cores detected"

# Xray 需要 geo 数据目录（与数据目录同级缓存）
if [ -n "${PROXYTUI_DATA_DIR:-}" ]; then
  GEO_DIR="$PROXYTUI_DATA_DIR/cache/geo"
else
  GEO_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/proxytui/geo"
fi
export XRAY_LOCATION_ASSET="${XRAY_LOCATION_ASSET:-$GEO_DIR}"

echo "== config generation =="
SB="$(pick any)"
XR="$(pick xray)"
MH="$(pick any)"
[ -n "$SB" ] && ok "pick sing-box node" || bad "no node in db"
[ -n "$XR" ] && ok "pick xray node" || bad "no xray-compatible node"

if [ -n "$SB" ]; then
  "$BIN" render --node "$SB" > "$TMP/sb.json" 2>"$TMP/sb.err" \
    && sing-box check -c "$TMP/sb.json" >/dev/null 2>&1 \
    && ok "sing-box check" || bad "sing-box check: $(tail -1 "$TMP/sb.err" 2>/dev/null)"
fi
if [ -n "$XR" ]; then
  "$BIN" render --core xray --node "$XR" > "$TMP/x.json" 2>"$TMP/x.err" \
    && xray -test -config "$TMP/x.json" >/dev/null 2>&1 \
    && ok "xray check" || bad "xray check: $(tail -1 "$TMP/x.err" 2>/dev/null)"
fi
if [ -n "$MH" ]; then
  "$BIN" render --core mihomo --node "$MH" > "$TMP/m.yaml" 2>"$TMP/m.err" \
    && mihomo -t -f "$TMP/m.yaml" >/dev/null 2>&1 \
    && ok "mihomo check" || bad "mihomo check: $(tail -1 "$TMP/m.err" 2>/dev/null)"
fi

echo "== data =="
"$BIN" backup "$TMP/backup.db" >/dev/null 2>&1 && [ -s "$TMP/backup.db" ] \
  && ok "backup" || bad "backup"
LINKS="$("$BIN" export 2>/dev/null | grep -cE '^[a-z0-9+]+://')"
[ "$LINKS" -gt 0 ] && ok "export $LINKS links" || bad "export produced no links"

echo "== gnome proxy (optional) =="
if command -v dbus-run-session >/dev/null && gsettings list-keys org.gnome.system.proxy >/dev/null 2>&1; then
  if dbus-run-session -- "$BIN" selftest proxy 2>/dev/null | grep -q 'PROXY SELFTEST PASS'; then
    ok "gnome proxy enable/restore"
  else
    bad "gnome proxy selftest"
  fi
else
  warn "gsettings schema unavailable, skip proxy selftest"
fi

echo "== speed (optional) =="
if [ -n "$SB" ]; then
  if "$BIN" speed "$SB" 2>/dev/null | grep -q 'MB/s'; then
    ok "download speed"
  else
    warn "download speed failed (node/network may be down)"
  fi
fi

echo
if [ "$FAIL" -eq 0 ]; then
  echo "SMOKE PASS"
else
  echo "SMOKE FAIL"
fi
rm -rf "$TMP"
exit "$FAIL"
