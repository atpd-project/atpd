#!/system/bin/sh
# KernelSU / APatch Action script: toggle CORE_TYPE between honk-box and sing-box
# using live `atpd reload` when running, or `atpd_service.sh start` when stopped.
#
# Core layout (shared-config contract):
#   bin/honk-box   honk-box binary (legacy name bin/honk-core still recognized,
#                  with a warning; honk-box wins when both exist)
#   bin/sing-box   sing-box binary
#   config.json    ONE sing-box-style config shared by both cores
#   config.dae     legacy honk config: no longer read, migration hint only;
#                  never deleted by these scripts (rollback/backup)
#
# CORE_TYPE values: "honk-box" (canonical), "honk" (legacy alias), "sing-box",
# "auto". This script always writes back the canonical value.
#
# Auto rule (must match Rust compute_auto_core; detection is by binary only,
# because both cores share config.json):
#   honk present  = bin/honk-box or bin/honk-core exists
#                   (CORE_BIN override, when set, replaces the bin/ probe and
#                   is judged by basename: *honk* counts as honk-box)
#   auto          = honk-box if honk present, else sing-box
# i.e. with both binaries installed auto picks honk-box (the Rust priority;
# the old shell rule picked sing-box in that case and waited on the wrong
# PID). Pin CORE_TYPE="sing-box" to force sing-box. Falling back to sing-box
# under auto is always announced on stderr, never silent.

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

warn() {
    echo "WARNING: $*" >&2
}

[ "$(id -u)" = "0" ] || fail "must run as root"
[ -x "$ATPD" ] || fail "missing executable: $ATPD"
[ -x "$SVC" ] || fail "missing executable: $SVC"
[ -r "$ATP_CONF" ] || fail "missing readable config: $ATP_CONF"

CORE_TYPE=""
RUN_DIR=""
PID_FILE=""
CORE_BIN=""
CORE_CONFIG=""
. "$ATP_CONF"
CORE_BIN_OVERRIDE="${CORE_BIN:-}"
CORE_CONFIG_OVERRIDE="${CORE_CONFIG:-}"

resolve_path() {
    p="$1"
    case "$p" in
        /*) echo "$p" ;;
        *) echo "$ATP_DIR/$p" ;;
    esac
}

EFF_RUN_DIR="$(resolve_path "${RUN_DIR:-run}")"
EFF_PID_FILE="$(resolve_path "${PID_FILE:-${RUN_DIR:-run}/atpd.pid}")"
SHARED_CONF="$(resolve_path "${CORE_CONFIG_OVERRIDE:-config.json}")"

# pid_file_matches <pid-file> <comm-name>... : pid alive and /proc comm is one
# of the given names (dual-recognizes honk-box / honk-core).
pid_file_matches() {
    pf="$1"
    shift
    [ -r "$pf" ] || return 1
    IFS= read -r pid < "$pf"
    case "$pid" in
        ''|*[!0-9]*) return 1 ;;
    esac
    kill -0 "$pid" 2>/dev/null || return 1
    [ -r "/proc/$pid/comm" ] || return 1
    IFS= read -r comm < "/proc/$pid/comm"
    for name in "$@"; do
        [ "$comm" = "$name" ] && return 0
    done
    return 1
}

atpd_is_alive() {
    [ -r "$EFF_PID_FILE" ] || return 1
    IFS= read -r pid < "$EFF_PID_FILE"
    case "$pid" in
        ''|*[!0-9]*) return 1 ;;
    esac
    kill -0 "$pid" 2>/dev/null
}

# Sets HONK_BIN / HONK_BIN_LEGACY for the honk-box side: CORE_BIN override if
# set, else bin/honk-box preferred, else legacy bin/honk-core.
select_honk_bin() {
    HONK_BIN_LEGACY=0
    if [ -n "$CORE_BIN_OVERRIDE" ]; then
        HONK_BIN="$(resolve_path "$CORE_BIN_OVERRIDE")"
    elif [ -e "$ATP_DIR/bin/honk-box" ]; then
        HONK_BIN="$ATP_DIR/bin/honk-box"
    elif [ -e "$ATP_DIR/bin/honk-core" ]; then
        HONK_BIN="$ATP_DIR/bin/honk-core"
    else
        HONK_BIN="$ATP_DIR/bin/honk-box"
    fi
    case "${HONK_BIN##*/}" in
        honk-core|*honk-core*) HONK_BIN_LEGACY=1 ;;
    esac
}

# Auto probe by binary only (see header). Echoes honk-box or sing-box;
# fallback to sing-box is announced on stderr.
probe_auto_core() {
    honk_present=0
    if [ -n "$CORE_BIN_OVERRIDE" ]; then
        case "${CORE_BIN_OVERRIDE##*/}" in
            *honk*|*HONK*) honk_present=1 ;;
        esac
    elif [ -e "$ATP_DIR/bin/honk-box" ] || [ -e "$ATP_DIR/bin/honk-core" ]; then
        honk_present=1
    fi
    if [ "$honk_present" = "1" ]; then
        echo "honk-box"
    else
        if [ -n "$CORE_BIN_OVERRIDE" ]; then
            warn "CORE_TYPE=auto: CORE_BIN override ($CORE_BIN_OVERRIDE) does not name a honk binary; falling back to sing-box."
        elif [ -e "$ATP_DIR/config.dae" ]; then
            warn "CORE_TYPE=auto: legacy config.dae found but no honk-box/honk-core binary; falling back to sing-box. Migrate config.dae to the shared config.json and place the core at bin/honk-box (config.dae is left untouched)."
        else
            warn "CORE_TYPE=auto: no honk-box/honk-core binary found; falling back to sing-box."
        fi
        echo "sing-box"
    fi
}

resolve_current_core() {
    case "${CORE_TYPE:-auto}" in
        honk-box|HONK-BOX|honk|HONK)
            echo "honk-box"
            ;;
        sing-box|SING-BOX)
            echo "sing-box"
            ;;
        auto|AUTO|'')
            # A live core pid (either pid-file name, either comm) wins over
            # the binary probe: it says what is actually running.
            if pid_file_matches "$EFF_RUN_DIR/honk-box.pid" honk-box honk-core || \
               pid_file_matches "$EFF_RUN_DIR/honk.pid" honk-box honk-core; then
                echo "honk-box"
            elif pid_file_matches "$EFF_RUN_DIR/sing-box.pid" sing-box; then
                echo "sing-box"
            else
                probe_auto_core
            fi
            ;;
        *)
            fail "invalid CORE_TYPE in $ATP_CONF: $CORE_TYPE (expected auto, sing-box, honk-box, or legacy alias honk)"
            ;;
    esac
}

validate_target() {
    target="$1"
    case "$SHARED_CONF" in
        *.dae|*.DAE)
            fail "CORE_CONFIG points at legacy $SHARED_CONF: config.dae is no longer read. Migrate it to the shared sing-box-style config.json (both cores read it), update CORE_CONFIG, and keep the .dae file as backup."
            ;;
    esac
    if [ "$target" = "sing-box" ]; then
        if [ -n "$CORE_BIN_OVERRIDE" ]; then
            bin="$(resolve_path "$CORE_BIN_OVERRIDE")"
            case "${bin##*/}" in
                *honk*) warn "CORE_BIN override ($bin) names a honk binary but target core is sing-box; atpd will run the override binary as-is." ;;
            esac
        else
            bin="$ATP_DIR/bin/sing-box"
        fi
        [ -x "$bin" ] || fail "missing executable: $bin"
        [ -r "$SHARED_CONF" ] || fail "missing readable shared config: $SHARED_CONF"
        echo "Validating sing-box config..."
        "$bin" check -c "$SHARED_CONF" -D "$ATP_DIR" || fail "sing-box config check failed"
    else
        select_honk_bin
        case "${HONK_BIN##*/}" in
            *sing-box*) warn "CORE_BIN override ($HONK_BIN) names a sing-box binary but target core is honk-box; atpd will run the override binary as-is." ;;
        esac
        if [ ! -x "$HONK_BIN" ]; then
            if [ -n "$CORE_BIN_OVERRIDE" ]; then
                fail "missing executable: $HONK_BIN (CORE_BIN override)"
            else
                fail "missing executable: $ATP_DIR/bin/honk-box (legacy name bin/honk-core also recognized)"
            fi
        fi
        if [ ! -r "$SHARED_CONF" ]; then
            if [ -e "$ATP_DIR/config.dae" ]; then
                fail "missing shared config: $SHARED_CONF. Legacy config.dae is no longer read: migrate it to sing-box-style config.json (shared by honk-box and sing-box); config.dae is left untouched as backup."
            else
                fail "missing readable shared config: $SHARED_CONF"
            fi
        fi
        if [ "$HONK_BIN_LEGACY" = "1" ]; then
            warn "using legacy binary name $HONK_BIN; rename/replace it with bin/honk-box. Skipping 'check' for the legacy CLI, running --version only."
            "$HONK_BIN" --version || fail "honk-core binary check failed"
        else
            echo "Validating honk-box config..."
            "$HONK_BIN" check -c "$SHARED_CONF" -D "$ATP_DIR" || fail "honk-box config check failed"
        fi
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

# Status-token contract: honk-box reports "Honk-Box Native API" (new) or
# "Honk Native API" (old) or "Clash API"; sing-box reports plain
# "Native API". Dual-recognize old/new so a Rust-side wording change does
# not silently break switching.
status_is_honk_box() {
    printf '%s\n' "$1" | grep -q -e "Honk-Box Native API" -e "Honk Native API" -e "Clash API"
}

wait_for_active_core() {
    target="$1"
    i=0
    while [ "$i" -lt 25 ]; do
        status_out="$("$ATPD" -c "$ATP_CONF" -n status 2>/dev/null || true)"
        if printf '%s\n' "$status_out" | grep -q "RUNNING / healthy"; then
            if [ "$target" = "honk-box" ]; then
                if status_is_honk_box "$status_out"; then
                    return 0
                fi
            else
                if printf '%s\n' "$status_out" | grep -q "Native API" && \
                   ! status_is_honk_box "$status_out"; then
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
if [ "$CURRENT_CORE" = "honk-box" ]; then
    TARGET_CORE="sing-box"
else
    TARGET_CORE="honk-box"
fi

echo "Current core: $CURRENT_CORE"
echo "Target core:  $TARGET_CORE"

# Fail-closed: verify target binary and shared configuration before modifying config or switching.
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
