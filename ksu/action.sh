#!/system/bin/sh
# KernelSU / APatch Action script: toggle CORE_TYPE between honk-box and sing-box
# using live `atpd reload` when running, or `atpd_service.sh start` when stopped.
#
# Core layout (per-core config contract):
#   bin/honk-box   honk-box binary (legacy name bin/honk-core still recognized,
#                  with a warning; honk-box wins when both exist)
#   bin/sing-box   sing-box binary
#   honk.json      honk-box config: shared body + honk-box fragment
#   sing-box.json  sing-box config: same shared body + sing-box fragment
#   config.json    legacy shared config: compat-read with a visible
#                  migration warning only when the active core's own file
#                  is absent; never renamed/deleted by these scripts
#   config.dae     legacy honk config: cannot be read (JSON only), fails
#                  with migration steps; never deleted (rollback/backup)
#
# CORE_TYPE values: "honk-box" (canonical), "honk" (legacy alias), "sing-box",
# "auto". This script always writes back the canonical value.
#
# Auto rule (must match Rust compute_auto_core):
#   1. CORE_BIN override basename: *honk* -> honk-box, *sing-box* -> sing-box
#   2. CORE_CONFIG override basename: honk.json -> honk-box,
#      sing-box.json -> sing-box, *.dae -> honk-box (migration warning);
#      legacy config.json / custom names carry no signal
#   3. Binaries: both installed -> honk-box (priority kept); only honk
#      (bin/honk-box or bin/honk-core) -> honk-box; only sing-box -> sing-box
#   4. No binary: honk.json probed before sing-box.json (honk-box first,
#      like binaries); then legacy config.dae -> honk-box
#   5. Otherwise sing-box fallback, always announced, never silent.
# Pin CORE_TYPE="sing-box" to force sing-box.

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
HONK_CONF="$ATP_DIR/honk.json"
SINGBOX_CONF="$ATP_DIR/sing-box.json"
LEGACY_SHARED_CONF="$ATP_DIR/config.json"
LEGACY_DAE_CONF="$ATP_DIR/config.dae"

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

# Auto probe (see header; mirrors Rust compute_auto_core). Echoes honk-box
# or sing-box; fallbacks and legacy layouts are announced on stderr.
probe_auto_core() {
    # 1. CORE_BIN override name.
    if [ -n "$CORE_BIN_OVERRIDE" ]; then
        case "${CORE_BIN_OVERRIDE##*/}" in
            *honk*|*HONK*)
                case "${CORE_BIN_OVERRIDE##*/}" in
                    *honk-core*) warn "CORE_TYPE=auto: CORE_BIN uses legacy name honk-core; rename it to honk-box." ;;
                esac
                echo "honk-box"; return ;;
            *sing-box*|*SING-BOX*)
                echo "sing-box"; return ;;
        esac
    fi
    # 2. CORE_CONFIG override name.
    if [ -n "$CORE_CONFIG_OVERRIDE" ]; then
        case "${CORE_CONFIG_OVERRIDE##*/}" in
            honk.json) echo "honk-box"; return ;;
            sing-box.json) echo "sing-box"; return ;;
            *.dae|*.DAE)
                warn "CORE_TYPE=auto: CORE_CONFIG=$CORE_CONFIG_OVERRIDE is a legacy .dae config; migrate it to honk.json."
                echo "honk-box"; return ;;
        esac
    fi
    # 3. Binaries: both installed -> honk-box priority.
    honk_present=0
    sing_present=0
    { [ -e "$ATP_DIR/bin/honk-box" ] || [ -e "$ATP_DIR/bin/honk-core" ]; } && honk_present=1
    [ -e "$ATP_DIR/bin/sing-box" ] && sing_present=1
    if [ "$honk_present" = "1" ]; then
        if [ ! -e "$ATP_DIR/bin/honk-box" ]; then
            warn "CORE_TYPE=auto: only legacy bin/honk-core installed; rename it to bin/honk-box."
        fi
        echo "honk-box"; return
    fi
    if [ "$sing_present" = "1" ]; then
        echo "sing-box"; return
    fi
    # 4. No binary: config files decide, honk.json before sing-box.json.
    if [ -e "$HONK_CONF" ]; then
        warn "CORE_TYPE=auto: no core binary installed but honk.json found (probed before sing-box.json); install bin/honk-box."
        echo "honk-box"; return
    fi
    if [ -e "$SINGBOX_CONF" ]; then
        warn "CORE_TYPE=auto: no core binary installed but sing-box.json found; install bin/sing-box."
        echo "sing-box"; return
    fi
    if [ -e "$LEGACY_DAE_CONF" ] && [ ! -e "$LEGACY_SHARED_CONF" ]; then
        warn "CORE_TYPE=auto: legacy config.dae found but no core binary; install bin/honk-box and migrate config.dae to honk.json (config.dae is left untouched)."
        echo "honk-box"; return
    fi
    # 5. Fallback.
    if [ -e "$LEGACY_SHARED_CONF" ]; then
        warn "CORE_TYPE=auto: no core binary found and only legacy shared config.json present, which names no core; falling back to sing-box. Split config.json into honk.json + sing-box.json and install a core binary."
    else
        warn "CORE_TYPE=auto: no core binary found; falling back to sing-box."
    fi
    echo "sing-box"
}

# effective_conf_for <core>: echo the config file that core will read:
# CORE_CONFIG override, else its per-core file, else legacy shared
# config.json (compat read, warned). Echoes the per-core path when
# nothing exists so the caller can name the missing file.
effective_conf_for() {
    if [ "$1" = "honk-box" ]; then
        per_core="$HONK_CONF"; per_name="honk.json"; other_name="sing-box.json"
    else
        per_core="$SINGBOX_CONF"; per_name="sing-box.json"; other_name="honk.json"
    fi
    if [ -n "$CORE_CONFIG_OVERRIDE" ]; then
        override="$(resolve_path "$CORE_CONFIG_OVERRIDE")"
        case "${override##*/}" in
            config.json)
                warn "CORE_CONFIG=$override uses the legacy shared config name; it is read for compat, but migrate by splitting it into honk.json + sing-box.json and unsetting CORE_CONFIG (old file left untouched)." ;;
            "$other_name")
                warn "CORE_CONFIG=$override names the other core's config file; it is used as-is for $1 (unset CORE_CONFIG to use per-core honk.json / sing-box.json)." ;;
        esac
        echo "$override"
    elif [ -r "$per_core" ]; then
        if [ -e "$LEGACY_SHARED_CONF" ]; then
            warn "legacy shared config.json also exists but $per_name takes precedence; config.json is no longer read and is left untouched."
        fi
        echo "$per_core"
    elif [ -r "$LEGACY_SHARED_CONF" ]; then
        warn "$per_name not found; compat-reading legacy shared config.json for $1 instead. Migrate by splitting config.json into honk.json + sing-box.json (shared body in both, core fragment in each); old file left untouched, never renamed or deleted."
        echo "$LEGACY_SHARED_CONF"
    else
        echo "$per_core"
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
    conf="$(effective_conf_for "$target")"
    if [ "$target" = "honk-box" ]; then
        per_name="honk.json"; other_name="sing-box.json"; other_conf="$SINGBOX_CONF"
    else
        per_name="sing-box.json"; other_name="honk.json"; other_conf="$HONK_CONF"
    fi
    case "$conf" in
        *.dae|*.DAE)
            fail "CORE_CONFIG points at legacy $conf: config.dae cannot be read (honk-box reads JSON only: honk.json, or legacy config.json under compat read). Convert config.dae to sing-box-style JSON as $HONK_CONF (shared body + honk-box fragment), update or unset CORE_CONFIG, and keep the .dae file as backup (left untouched)."
            ;;
    esac
    if [ ! -r "$conf" ]; then
        if [ "$target" = "honk-box" ] && [ -e "$LEGACY_DAE_CONF" ]; then
            fail "missing honk-box config: $conf. Legacy config.dae cannot be read: convert it to sing-box-style JSON as $HONK_CONF (shared body + honk-box fragment), then retry; config.dae is left untouched as backup."
        elif [ -e "$other_conf" ]; then
            fail "missing $target config: $conf. $other_name exists but is the other core's file and is not read by $target; create $per_name (shared body + $target fragment)."
        else
            fail "missing readable $target config: $conf (create $per_name in $ATP_DIR: shared body + $target fragment; legacy config.json is compat-read only when $per_name is absent)"
        fi
    fi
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
        echo "Validating sing-box config ($conf)..."
        "$bin" check -c "$conf" -D "$ATP_DIR" || fail "sing-box config check failed"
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
        if [ "$HONK_BIN_LEGACY" = "1" ]; then
            warn "using legacy binary name $HONK_BIN; rename/replace it with bin/honk-box. Skipping 'check' for the legacy CLI, running --version only."
            "$HONK_BIN" --version || fail "honk-core binary check failed"
        else
            echo "Validating honk-box config ($conf)..."
            "$HONK_BIN" check -c "$conf" -D "$ATP_DIR" || fail "honk-box config check failed"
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

# Fail-closed: verify target binary and its per-core configuration before modifying config or switching.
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
