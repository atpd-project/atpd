#!/system/bin/sh
# Boot entry: start atpd via /data/adb/atp/atpd_service.sh and reflect live status in module.prop.
MODDIR="${0%/*}"
ATP_DIR="${ATP_DIR:-/data/adb/atp}"
ATP_CONF="$ATP_DIR/atp.conf"
ATPD="$ATP_DIR/atpd"
SVC="$ATP_DIR/atpd_service.sh"
PROP="$MODDIR/module.prop"

update_prop_from_status() {
    [ -f "$PROP" ] || return 0
    status_out="$("$ATPD" -c "$ATP_CONF" -n status 2>/dev/null || true)"
    core="unknown"
    # Status tokens: honk-box = "Honk-Box Native API" (new) / "Honk Native
    # API" (old) / "Clash API"; sing-box = plain "Native API". Dual-recognize
    # old/new wording so a Rust-side rename does not break this display.
    if printf '%s\n' "$status_out" | grep -q -e "Honk-Box Native API" -e "Honk Native API" -e "Clash API"; then
        core="honk-box"
    elif printf '%s\n' "$status_out" | grep -q "Native API"; then
        core="sing-box"
    fi
    mem="$(printf '%s\n' "$status_out" | sed -n 's/.*Memory[[:space:]]\{1,\}\([0-9.]*[[:space:]]*[A-Za-z]*\).*/\1/p' | head -n 1)"
    mode="$(printf '%s\n' "$status_out" | sed -n 's/.*Clash Mode[[:space:]]\{1,\}\(.*\)/\1/p' | head -n 1)"
    if printf '%s\n' "$status_out" | grep -q "RUNNING / healthy"; then
        summary="🟢 ${core} (healthy)"
        [ -n "$mem" ] && summary="${summary} | ${mem}"
        [ -n "$mode" ] && [ "$mode" != "N/A" ] && summary="${summary} | ${mode}"
    else
        summary="🟡 ${core} (not healthy)"
    fi
    desc="description=${summary} — open WebUI or tap Action to switch"
    tmp="${PROP}.tmp.$$"
    { grep -v '^description=' "$PROP" 2>/dev/null || true; printf '%s\n' "$desc"; } > "$tmp" || { rm -f "$tmp"; return 0; }
    cat "$tmp" > "$PROP" || true
    rm -f "$tmp"
}

[ -x "$SVC" ] || exit 0
if "$SVC" start; then
    update_prop_from_status
fi
