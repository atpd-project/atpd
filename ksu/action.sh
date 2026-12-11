#!/system/bin/sh
# KernelSU / APatch Action script: toggle CORE_TYPE between honk and sing-box
# using live `atpd reload` when running, or `atpd_service.sh start` when stopped.

MODDIR="${0%/*}"
ATP_DIR="${ATP_DIR:-/data/adb/atp}"
ATP_CONF="$ATP_DIR/atp.conf"
ATPD="$ATP_DIR/atpd"
SVC="$ATP_DIR/atpd_service.sh"
PROP="$MODDIR/module.prop"

fail() {
    echo "ERROR: $*" >&2
    exit 1
}

[ "$(id -u)" = "0" ] || fail "must run as root"
[ -x "$ATPD" ] || fail "missing executable: $ATPD"
[ -x "$SVC" ] || fail "missing executable: $SVC"
[ -r "$ATP_CONF" ] || fail "missing readable config: $ATP_CONF"

CORE_TYPE=""
RUN_DIR=""
PID_FILE=""
. "$ATP_CONF"

resolve_path() {
    p="$1"
    case "$p" in
        /*) echo "$p" ;;
        *) echo "$ATP_DIR/$p" ;;
    esac
}

EFF_RUN_DIR="$(resolve_path "${RUN_DIR:-run}")"
EFF_PID_FILE="$(resolve_path "${PID_FILE:-${RUN_DIR:-run}/atpd.pid}")"

atpd_is_alive() {
    [ -r "$EFF_PID_FILE" ] || return 1
    IFS= read -r pid < "$EFF_PID_FILE"
    case "$pid" in
        ''|*[!0-9]*) return 1 ;;
    esac
    kill -0 "$pid" 2>/dev/null
}

resolve_current_core() {
    case "${CORE_TYPE:-auto}" in
        honk|HONK)
            echo "honk"
            ;;
        sing-box|SING-BOX)
            echo "sing-box"
            ;;
        auto|AUTO|'')
            if [ -r "$EFF_RUN_DIR/honk.pid" ] && kill -0 "$(cat "$EFF_RUN_DIR/honk.pid" 2>/dev/null)" 2>/dev/null; then
                echo "honk"
            elif [ -x "$ATP_DIR/bin/honk-core" ] && [ -r "$ATP_DIR/config.dae" ] && { [ ! -x "$ATP_DIR/bin/sing-box" ] || [ ! -r "$ATP_DIR/config.json" ]; }; then
                echo "honk"
            else
                echo "sing-box"
            fi
            ;;
        *)
            fail "invalid CORE_TYPE in $ATP_CONF: $CORE_TYPE"
            ;;
    esac
}

validate_target() {
    target="$1"
    if [ "$target" = "sing-box" ]; then
        [ -x "$ATP_DIR/bin/sing-box" ] || fail "missing executable: $ATP_DIR/bin/sing-box"
        [ -r "$ATP_DIR/config.json" ] || fail "missing readable config: $ATP_DIR/config.json"
        echo "Validating sing-box config..."
        "$ATP_DIR/bin/sing-box" check -c "$ATP_DIR/config.json" -D "$ATP_DIR" || fail "sing-box config check failed"
    else
        [ -x "$ATP_DIR/bin/honk-core" ] || fail "missing executable: $ATP_DIR/bin/honk-core"
        [ -r "$ATP_DIR/config.dae" ] || fail "missing readable config: $ATP_DIR/config.dae"
        "$ATP_DIR/bin/honk-core" --version || fail "honk-core binary check failed"
    fi
}

set_core_type() {
    new_core="$1"
    tmp="${ATP_CONF}.tmp.$$"
    if grep -q '^[[:space:]]*CORE_TYPE=' "$ATP_CONF" 2>/dev/null; then
        sed "s/^[[:space:]]*CORE_TYPE=.*/CORE_TYPE=\"${new_core}\"/" "$ATP_CONF" > "$tmp" || { rm -f "$tmp"; return 1; }
    else
        { cat "$ATP_CONF"; printf '\nCORE_TYPE="%s"\n' "$new_core"; } > "$tmp" || { rm -f "$tmp"; return 1; }
    fi
    cat "$tmp" > "$ATP_CONF" || { rm -f "$tmp"; return 1; }
    rm -f "$tmp"
}

update_prop_desc() {
    active_core="$1"
    [ -f "$PROP" ] || return 0
    status_out="$("$ATPD" -c "$ATP_CONF" -n status 2>/dev/null || true)"
    mem="$(printf '%s\n' "$status_out" | sed -n 's/.*Memory[[:space:]]\{1,\}\([0-9.]*[[:space:]]*[A-Za-z]*\).*/\1/p' | head -n 1)"
    mode="$(printf '%s\n' "$status_out" | sed -n 's/.*Clash Mode[[:space:]]\{1,\}\(.*\)/\1/p' | head -n 1)"
    summary="🟢 ${active_core} (healthy)"
    [ -n "$mem" ] && summary="${summary} | ${mem}"
    [ -n "$mode" ] && [ "$mode" != "N/A" ] && summary="${summary} | ${mode}"
    desc="description=${summary} — open WebUI or tap Action to switch"
    tmp="${PROP}.tmp.$$"
    { grep -v '^description=' "$PROP" 2>/dev/null || true; printf '%s\n' "$desc"; } > "$tmp" || { rm -f "$tmp"; return 0; }
    cat "$tmp" > "$PROP" || true
    rm -f "$tmp"
}

wait_for_active_core() {
    target="$1"
    i=0
    while [ "$i" -lt 25 ]; do
        status_out="$("$ATPD" -c "$ATP_CONF" -n status 2>/dev/null || true)"
        if printf '%s\n' "$status_out" | grep -q "RUNNING / healthy"; then
            if [ "$target" = "honk" ]; then
                if printf '%s\n' "$status_out" | grep -q "Honk Native API" || \
                   printf '%s\n' "$status_out" | grep -q "Clash API"; then
                    return 0
                fi
            else
                if printf '%s\n' "$status_out" | grep -q "Native API" && \
                   ! printf '%s\n' "$status_out" | grep -q "Honk Native API"; then
                    return 0
                fi
            fi
        fi
        sleep 1
        i=$((i + 1))
    done
    return 1
}

CURRENT_CORE="$(resolve_current_core)"
if [ "$CURRENT_CORE" = "honk" ]; then
    TARGET_CORE="sing-box"
else
    TARGET_CORE="honk"
fi

echo "Current core: $CURRENT_CORE"
echo "Target core:  $TARGET_CORE"

# Fail-closed: verify target binary and configuration before modifying config or switching.
validate_target "$TARGET_CORE"

if atpd_is_alive; then
    echo "Updating $ATP_CONF -> CORE_TYPE=\"$TARGET_CORE\"..."
    set_core_type "$TARGET_CORE" || fail "failed writing $ATP_CONF"

    echo "Live-switching via atpd reload..."
    if ! "$ATPD" -c "$ATP_CONF" reload; then
        echo "ERROR: atpd reload failed (auto-rollback disabled; $ATP_CONF kept at CORE_TYPE=\"$TARGET_CORE\")" >&2
        "$ATPD" -c "$ATP_CONF" -n status || true
        exit 1
    fi
    if ! wait_for_active_core "$TARGET_CORE"; then
        echo "ERROR: timed out waiting for $TARGET_CORE to report healthy (auto-rollback disabled; $ATP_CONF kept at CORE_TYPE=\"$TARGET_CORE\")" >&2
        "$ATPD" -c "$ATP_CONF" -n status || true
        exit 1
    fi
else
    echo "atpd is not running; starting $TARGET_CORE..."
    set_core_type "$TARGET_CORE" || fail "failed writing $ATP_CONF"
    if ! "$SVC" start; then
        echo "ERROR: $TARGET_CORE failed to start (auto-rollback disabled; $ATP_CONF kept at CORE_TYPE=\"$TARGET_CORE\")" >&2
        exit 1
    fi
fi

update_prop_desc "$TARGET_CORE"
"$ATPD" -c "$ATP_CONF" -n status || true
echo "Done: active core is now $TARGET_CORE."
