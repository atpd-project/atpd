#!/system/bin/sh
# ATPd dual-core (sing-box + honk-box) boot/control entry for KernelSU, Magisk, and APatch.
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
#   run/honk-box.pid / run/honk.pid   honk-box pid file (new / legacy name,
#                  both recognized; comm honk-box and honk-core both accepted)
#
# CORE_TYPE values: "honk-box" (canonical), "honk" (legacy alias), "sing-box",
# "auto".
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
#   5. Otherwise sing-box fallback, always logged (boot.log + stderr).
# Pin CORE_TYPE="sing-box" to force sing-box.

ATP_ROOT="${ATP_ROOT:-/data/adb/atp}"
ATPD="${ATP_ROOT}/atpd"
SING_BOX="${ATP_ROOT}/bin/sing-box"
HONK_BOX="${ATP_ROOT}/bin/honk-box"
HONK_CORE_LEGACY="${ATP_ROOT}/bin/honk-core"
ATP_CONF="${ATP_ROOT}/atp.conf"
HONK_CONF="${ATP_ROOT}/honk.json"
SINGBOX_CONF="${ATP_ROOT}/sing-box.json"
LEGACY_SHARED_CONF="${ATP_ROOT}/config.json"
LEGACY_DAE_CONF="${ATP_ROOT}/config.dae"
RUN_DIR="${ATP_ROOT}/run"
ATPD_PID_FILE="${RUN_DIR}/atpd.pid"
SING_BOX_PID_FILE="${RUN_DIR}/sing-box.pid"
HONK_BOX_PID_FILE="${RUN_DIR}/honk-box.pid"
HONK_PID_FILE_LEGACY="${RUN_DIR}/honk.pid"
BOOT_LOG="${RUN_DIR}/boot.log"
BOOT_WAIT="${BOOT_WAIT:-180}"
START_WAIT="${START_WAIT:-45}"

mkdir -p "${RUN_DIR}" 2>/dev/null

write_log() {
    message="$(date '+%Y-%m-%d %H:%M:%S') $*"
    printf '%s\n' "${message}" >> "${BOOT_LOG}" 2>/dev/null
    if command -v log >/dev/null 2>&1; then
        log -p i -t ATPD "${message}" 2>/dev/null
    fi
}

fail() {
    write_log "ERROR: $*"
    printf 'ATPD: %s\n' "$*" >&2
    return 1
}

warn() {
    write_log "WARNING: $*"
    printf 'ATPD: WARNING: %s\n' "$*" >&2
}

load_conf() {
    CORE_TYPE=""
    CORE_BIN=""
    CORE_CONFIG=""
    VPN_AUTO_MODE=""
    if [ -r "${ATP_CONF}" ]; then
        . "${ATP_CONF}"
    fi
    CORE_BIN_OVERRIDE="${CORE_BIN:-}"
    CORE_CONFIG_OVERRIDE="${CORE_CONFIG:-}"
}

resolve_path() {
    case "$1" in
        /*) printf '%s\n' "$1" ;;
        *) printf '%s/%s\n' "${ATP_ROOT}" "$1" ;;
    esac
}

# comm name for a binary path: basename truncated to the kernel's 15 chars.
comm_name_of() {
    printf '%.15s\n' "${1##*/}"
}

resolve_core() {
    load_conf
    case "${CORE_TYPE:-auto}" in
        honk-box|HONK-BOX|honk|HONK)
            ACTIVE_CORE="honk-box"
            ;;
        sing-box|SING-BOX)
            ACTIVE_CORE="sing-box"
            ;;
        auto|AUTO|'')
            ACTIVE_CORE=""
            # 1. CORE_BIN override name.
            if [ -n "${CORE_BIN_OVERRIDE}" ]; then
                case "${CORE_BIN_OVERRIDE##*/}" in
                    *honk*|*HONK*)
                        ACTIVE_CORE="honk-box"
                        case "${CORE_BIN_OVERRIDE##*/}" in
                            *honk-core*) warn "CORE_TYPE=auto: CORE_BIN uses legacy name honk-core; rename it to honk-box." ;;
                        esac
                        ;;
                    *sing-box*|*SING-BOX*)
                        ACTIVE_CORE="sing-box"
                        ;;
                esac
            fi
            # 2. CORE_CONFIG override name.
            if [ -z "${ACTIVE_CORE}" ] && [ -n "${CORE_CONFIG_OVERRIDE}" ]; then
                case "${CORE_CONFIG_OVERRIDE##*/}" in
                    honk.json) ACTIVE_CORE="honk-box" ;;
                    sing-box.json) ACTIVE_CORE="sing-box" ;;
                    *.dae|*.DAE)
                        ACTIVE_CORE="honk-box"
                        warn "CORE_TYPE=auto: CORE_CONFIG=${CORE_CONFIG_OVERRIDE} is a legacy .dae config; migrate it to honk.json."
                        ;;
                esac
            fi
            # 3. Binaries: both installed -> honk-box priority.
            if [ -z "${ACTIVE_CORE}" ]; then
                if [ -e "${HONK_BOX}" ] || [ -e "${HONK_CORE_LEGACY}" ]; then
                    ACTIVE_CORE="honk-box"
                    if [ -e "${SING_BOX}" ]; then
                        write_log "CORE_TYPE=auto resolved to honk-box (both binaries installed; honk-box priority)"
                    else
                        write_log "CORE_TYPE=auto resolved to honk-box (honk binary present)"
                    fi
                elif [ -e "${SING_BOX}" ]; then
                    ACTIVE_CORE="sing-box"
                    write_log "CORE_TYPE=auto resolved to sing-box (only bin/sing-box installed)"
                fi
            fi
            # 4. No binary: config files decide, honk.json first.
            if [ -z "${ACTIVE_CORE}" ]; then
                if [ -e "${HONK_CONF}" ]; then
                    ACTIVE_CORE="honk-box"
                    warn "CORE_TYPE=auto: no core binary installed but honk.json found (probed before sing-box.json); install bin/honk-box."
                elif [ -e "${SINGBOX_CONF}" ]; then
                    ACTIVE_CORE="sing-box"
                    warn "CORE_TYPE=auto: no core binary installed but sing-box.json found; install bin/sing-box."
                elif [ -e "${LEGACY_DAE_CONF}" ] && [ ! -e "${LEGACY_SHARED_CONF}" ]; then
                    ACTIVE_CORE="honk-box"
                    warn "CORE_TYPE=auto: legacy config.dae found but no core binary; install bin/honk-box and migrate config.dae to honk.json (config.dae is left untouched)."
                fi
            fi
            # 5. Fallback, never silent.
            if [ -z "${ACTIVE_CORE}" ]; then
                ACTIVE_CORE="sing-box"
                if [ -e "${LEGACY_SHARED_CONF}" ]; then
                    warn "CORE_TYPE=auto: no core binary found and only legacy shared config.json present, which names no core; falling back to sing-box. Split config.json into honk.json + sing-box.json and install a core binary."
                else
                    warn "CORE_TYPE=auto: no core binary found; falling back to sing-box."
                fi
            fi
            ;;
        *)
            fail "invalid CORE_TYPE: ${CORE_TYPE} (expected auto, sing-box, honk-box, or legacy alias honk)"
            return 1
            ;;
    esac

    # Effective binary: CORE_BIN override wins as-is (mirrors atpd); else the
    # per-core default, honk-box preferred over legacy honk-core.
    HONK_BIN_LEGACY=0
    if [ -n "${CORE_BIN_OVERRIDE}" ]; then
        EFF_CORE_BIN="$(resolve_path "${CORE_BIN_OVERRIDE}")"
    elif [ "${ACTIVE_CORE}" = "honk-box" ]; then
        if [ -e "${HONK_BOX}" ]; then
            EFF_CORE_BIN="${HONK_BOX}"
        elif [ -e "${HONK_CORE_LEGACY}" ]; then
            EFF_CORE_BIN="${HONK_CORE_LEGACY}"
        else
            EFF_CORE_BIN="${HONK_BOX}"
        fi
    else
        EFF_CORE_BIN="${SING_BOX}"
    fi
    case "${EFF_CORE_BIN##*/}" in
        honk-core|*honk-core*) HONK_BIN_LEGACY=1 ;;
    esac
    if [ -n "${CORE_BIN_OVERRIDE}" ]; then
        case "${ACTIVE_CORE}:${EFF_CORE_BIN##*/}" in
            honk-box:*sing-box*|sing-box:*honk*)
                warn "CORE_BIN override (${EFF_CORE_BIN}) names the other core's binary but CORE_TYPE resolves to ${ACTIVE_CORE}; atpd will run the override binary as-is."
                ;;
        esac
    fi
    if [ "${ACTIVE_CORE}" = "honk-box" ] && [ "${HONK_BIN_LEGACY}" = "1" ]; then
        warn "using legacy binary name ${EFF_CORE_BIN}; rename/replace it with bin/honk-box (old file is left untouched)."
    fi

    # Effective config: CORE_CONFIG override, else the active core's own
    # file, else legacy shared config.json (compat read, warned). When
    # nothing exists the per-core path is kept so errors name it.
    if [ "${ACTIVE_CORE}" = "honk-box" ]; then
        per_core_conf="${HONK_CONF}"; per_core_name="honk.json"; other_name="sing-box.json"
    else
        per_core_conf="${SINGBOX_CONF}"; per_core_name="sing-box.json"; other_name="honk.json"
    fi
    if [ -n "${CORE_CONFIG_OVERRIDE}" ]; then
        EFF_CORE_CONF="$(resolve_path "${CORE_CONFIG_OVERRIDE}")"
        case "${EFF_CORE_CONF##*/}" in
            config.json)
                warn "CORE_CONFIG=${EFF_CORE_CONF} uses the legacy shared config name; it is read for compat, but migrate by splitting it into honk.json + sing-box.json and unsetting CORE_CONFIG (old file left untouched)." ;;
            "${other_name}")
                warn "CORE_CONFIG=${EFF_CORE_CONF} names the other core's config file; it is used as-is for ${ACTIVE_CORE} (unset CORE_CONFIG to use per-core honk.json / sing-box.json)." ;;
        esac
    elif [ -r "${per_core_conf}" ]; then
        EFF_CORE_CONF="${per_core_conf}"
        if [ -e "${LEGACY_SHARED_CONF}" ]; then
            warn "legacy shared config.json also exists but ${per_core_name} takes precedence; config.json is no longer read and is left untouched."
        fi
    elif [ -r "${LEGACY_SHARED_CONF}" ]; then
        EFF_CORE_CONF="${LEGACY_SHARED_CONF}"
        warn "${per_core_name} not found; compat-reading legacy shared config.json for ${ACTIVE_CORE} instead. Migrate by splitting config.json into honk.json + sing-box.json (shared body in both, core fragment in each); old file left untouched, never renamed or deleted."
    else
        EFF_CORE_CONF="${per_core_conf}"
    fi
    CORE_PROC="${ACTIVE_CORE}"
}

pid_alive() {
    pid_file="$1"
    [ -r "${pid_file}" ] || return 1
    IFS= read -r pid < "${pid_file}"
    case "${pid}" in
        ''|*[!0-9]*) return 1 ;;
    esac
    kill -0 "${pid}" 2>/dev/null
}

# pid_matches <pid-file> <comm-name>...
pid_matches() {
    pid_file="$1"
    shift
    pid_alive "${pid_file}" || return 1
    IFS= read -r pid < "${pid_file}"
    [ -r "/proc/${pid}/comm" ] || return 1
    IFS= read -r process_name < "/proc/${pid}/comm"
    for expected_name in "$@"; do
        [ "${process_name}" = "${expected_name}" ] && return 0
    done
    return 1
}

# Is the resolved core running? Dual-recognizes pid-file names
# (honk-box.pid / honk.pid) and comm names (honk-box / honk-core), plus a
# CORE_BIN override's basename.
core_pid_matches() {
    override_comm=""
    [ -n "${CORE_BIN_OVERRIDE:-}" ] && override_comm="$(comm_name_of "${EFF_CORE_BIN}")"
    if [ "${ACTIVE_CORE}" = "honk-box" ]; then
        pid_matches "${HONK_BOX_PID_FILE}" honk-box honk-core ${override_comm} ||
        pid_matches "${HONK_PID_FILE_LEGACY}" honk-box honk-core ${override_comm}
    else
        pid_matches "${SING_BOX_PID_FILE}" sing-box ${override_comm}
    fi
}

check_atpd_layout() {
    [ "$(id -u)" = "0" ] || { fail "must run as root"; return 1; }
    [ -x "${ATPD}" ] || { fail "missing executable: ${ATPD}"; return 1; }
    [ -r "${ATP_CONF}" ] || { fail "missing configuration: ${ATP_CONF}"; return 1; }
}

check_layout() {
    check_atpd_layout || return 1
    resolve_core || return 1
    if [ ! -x "${EFF_CORE_BIN}" ]; then
        if [ "${ACTIVE_CORE}" = "honk-box" ] && [ -z "${CORE_BIN_OVERRIDE}" ]; then
            fail "missing executable: ${HONK_BOX} (legacy name bin/honk-core also recognized)"
        else
            fail "missing executable: ${EFF_CORE_BIN}"
        fi
        return 1
    fi
    case "${EFF_CORE_CONF}" in
        *.dae|*.DAE)
            fail "CORE_CONFIG points at legacy ${EFF_CORE_CONF}: config.dae cannot be read (honk-box reads JSON only: honk.json, or legacy config.json under compat read). Convert config.dae to sing-box-style JSON as ${HONK_CONF} (shared body + honk-box fragment), update or unset CORE_CONFIG, and keep the .dae file as backup (left untouched)."
            return 1
            ;;
    esac
    if [ ! -r "${EFF_CORE_CONF}" ]; then
        if [ "${ACTIVE_CORE}" = "honk-box" ]; then
            per_core_name="honk.json"; other_name="sing-box.json"; other_conf="${SINGBOX_CONF}"
        else
            per_core_name="sing-box.json"; other_name="honk.json"; other_conf="${HONK_CONF}"
        fi
        if [ "${ACTIVE_CORE}" = "honk-box" ] && [ -e "${LEGACY_DAE_CONF}" ]; then
            fail "missing honk-box config: ${EFF_CORE_CONF}. Legacy config.dae cannot be read: convert it to sing-box-style JSON as ${HONK_CONF} (shared body + honk-box fragment), then retry; config.dae is left untouched as backup."
        elif [ -e "${other_conf}" ]; then
            fail "missing ${ACTIVE_CORE} config: ${EFF_CORE_CONF}. ${other_name} exists but is the other core's file and is not read by ${ACTIVE_CORE}; create ${per_core_name} (shared body + ${ACTIVE_CORE} fragment)."
        else
            fail "missing configuration: ${EFF_CORE_CONF} (create ${per_core_name} in ${ATP_ROOT}: shared body + ${ACTIVE_CORE} fragment; legacy config.json is compat-read only when ${per_core_name} is absent)"
        fi
        return 1
    fi
}

wait_for_boot() {
    command -v getprop >/dev/null 2>&1 || return 0
    waited=0
    while [ "$(getprop sys.boot_completed 2>/dev/null)" != "1" ]; do
        if [ "${waited}" -ge "${BOOT_WAIT}" ]; then
            fail "Android boot did not complete"
            return 1
        fi
        sleep 2
        waited=$((waited + 2))
    done
}

check_config() {
    check_layout || return 1
    "${ATPD}" -c "${ATP_CONF}" check || return 1
    if [ "${ACTIVE_CORE}" = "sing-box" ]; then
        "${EFF_CORE_BIN}" check -c "${EFF_CORE_CONF}" -D "${ATP_ROOT}" || return 1
    elif [ "${HONK_BIN_LEGACY}" = "1" ]; then
        warn "skipping 'check' for legacy honk-core CLI; running --version only. Rename/replace the binary with bin/honk-box for full config validation."
    else
        "${EFF_CORE_BIN}" check -c "${EFF_CORE_CONF}" -D "${ATP_ROOT}" || return 1
    fi
    "${ATPD}" version
    if [ -n "${CORE_BIN_OVERRIDE}" ]; then
        case "${ACTIVE_CORE}:${EFF_CORE_BIN##*/}" in
            honk-box:*sing-box*|sing-box:*honk*)
                warn "CORE_BIN override (${EFF_CORE_BIN}) names the other core's binary but CORE_TYPE resolves to ${ACTIVE_CORE}; atpd will run the override binary as-is."
                ;;
        esac
    fi
    if [ "${ACTIVE_CORE}" = "honk-box" ] && [ "${HONK_BIN_LEGACY}" = "1" ]; then
        "${EFF_CORE_BIN}" --version
    else
        "${EFF_CORE_BIN}" version
    fi
}

start_daemon() {
    check_layout || return 1
    wait_for_boot || return 1

    if [ "${VPN_AUTO_MODE:-0}" = "1" ]; then
        ip rule del pref 12500 2>/dev/null
        ip rule add lookup main pref 12500 2>/dev/null
        while ip rule del pref 12400 2>/dev/null; do :; done
        ip rule add to 100.64.0.0/10 lookup wlan0 pref 12400 2>/dev/null
        ip rule add to 192.168.88.0/24 lookup wlan0 pref 12400 2>/dev/null
        ip rule add to 8.8.8.8 lookup wlan0 pref 12400 2>/dev/null
        ip rule add to 8.8.4.4 lookup wlan0 pref 12400 2>/dev/null
        while ip -6 rule del pref 12400 2>/dev/null; do :; done
        ip -6 rule add to fd7a:115c:a1e0::/48 lookup wlan0 pref 12400 2>/dev/null
        ip -6 rule add to 2001:4860:4860::8888 lookup wlan0 pref 12400 2>/dev/null
        ip -6 rule add to 2001:4860:4860::8844 lookup wlan0 pref 12400 2>/dev/null
    fi

    if pid_matches "${ATPD_PID_FILE}" atpd &&
       core_pid_matches; then
        write_log "already running (${ACTIVE_CORE})"
        return 0
    fi

    if pid_matches "${ATPD_PID_FILE}" atpd; then
        fail "atpd is running but ${CORE_PROC} is not ready"
        return 1
    fi

    if command -v pidof >/dev/null 2>&1; then
        if [ "${ACTIVE_CORE}" = "honk-box" ]; then
            if pidof honk-box >/dev/null 2>&1 || pidof honk-core >/dev/null 2>&1; then
                fail "another honk-box/honk-core is running; stop it first"
                return 1
            fi
        elif pidof sing-box >/dev/null 2>&1; then
            fail "another sing-box is running; stop it first"
            return 1
        fi
    fi

    write_log "starting atpd (${ACTIVE_CORE})"
    "${ATPD}" -c "${ATP_CONF}" start >> "${BOOT_LOG}" 2>&1 || return 1

    waited=0
    while [ "${waited}" -lt "${START_WAIT}" ]; do
        if pid_matches "${ATPD_PID_FILE}" atpd &&
           core_pid_matches; then
            "${ATPD}" -c "${ATP_CONF}" -n status > "${RUN_DIR}/startup-status.log" 2>&1
            if grep -q "API Engine" "${RUN_DIR}/startup-status.log" &&
               grep -q "RUNNING / healthy" "${RUN_DIR}/startup-status.log"; then
                write_log "ready (${ACTIVE_CORE})"
                return 0
            fi
        fi
        sleep 1
        waited=$((waited + 1))
    done

    "${ATPD}" -c "${ATP_CONF}" -n status >> "${BOOT_LOG}" 2>&1
    "${ATPD}" -c "${ATP_CONF}" stop >> "${BOOT_LOG}" 2>&1
    fail "startup timed out after ${START_WAIT}s (${ACTIVE_CORE})"
}

stop_daemon() {
    check_atpd_layout || return 1
    resolve_core || return 1

    if [ "${VPN_AUTO_MODE:-0}" = "1" ]; then
        while ip rule del pref 12400 2>/dev/null; do :; done
        while ip -6 rule del pref 12400 2>/dev/null; do :; done
    fi

    if pid_matches "${ATPD_PID_FILE}" atpd; then
        "${ATPD}" -c "${ATP_CONF}" stop
    elif core_pid_matches; then
        fail "orphaned ${CORE_PROC} is still running; inspect it before cleanup"
        return 1
    else
        rm -f "${ATPD_PID_FILE}" "${SING_BOX_PID_FILE}" "${HONK_BOX_PID_FILE}" "${HONK_PID_FILE_LEGACY}"
        write_log "already stopped"
    fi
}

case "${1:-start}" in
    start)   start_daemon ;;
    stop)    stop_daemon ;;
    restart) stop_daemon && start_daemon ;;
    status)  check_atpd_layout && "${ATPD}" -c "${ATP_CONF}" -n status ;;
    check)   check_config ;;
    *)
        echo "Usage: $0 {start|stop|restart|status|check}" >&2
        exit 2
        ;;
esac
