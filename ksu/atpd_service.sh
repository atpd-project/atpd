#!/system/bin/sh
# ATPd dual-core (sing-box + honk-box) boot/control entry for KernelSU, Magisk, and APatch.
#
# Core layout (shared-config contract):
#   bin/honk-box   honk-box binary (legacy name bin/honk-core still recognized,
#                  with a warning; honk-box wins when both exist)
#   bin/sing-box   sing-box binary
#   config.json    ONE sing-box-style config shared by both cores
#   config.dae     legacy honk config: no longer read, migration hint only;
#                  never deleted by these scripts (rollback/backup)
#   run/honk-box.pid / run/honk.pid   honk-box pid file (new / legacy name,
#                  both recognized; comm honk-box and honk-core both accepted)
#
# CORE_TYPE values: "honk-box" (canonical), "honk" (legacy alias), "sing-box",
# "auto".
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
# under auto is always logged (boot.log + stderr), never silent.

ATP_ROOT="${ATP_ROOT:-/data/adb/atp}"
ATPD="${ATP_ROOT}/atpd"
SING_BOX="${ATP_ROOT}/bin/sing-box"
HONK_BOX="${ATP_ROOT}/bin/honk-box"
HONK_CORE_LEGACY="${ATP_ROOT}/bin/honk-core"
ATP_CONF="${ATP_ROOT}/atp.conf"
SHARED_CONF="${ATP_ROOT}/config.json"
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
            honk_present=0
            if [ -n "${CORE_BIN_OVERRIDE}" ]; then
                case "${CORE_BIN_OVERRIDE##*/}" in
                    *honk*|*HONK*) honk_present=1 ;;
                esac
            elif [ -e "${HONK_BOX}" ] || [ -e "${HONK_CORE_LEGACY}" ]; then
                honk_present=1
            fi
            if [ "${honk_present}" = "1" ]; then
                ACTIVE_CORE="honk-box"
                write_log "CORE_TYPE=auto resolved to honk-box (honk binary present)"
            else
                ACTIVE_CORE="sing-box"
                if [ -n "${CORE_BIN_OVERRIDE}" ]; then
                    warn "CORE_TYPE=auto: CORE_BIN override (${CORE_BIN_OVERRIDE}) does not name a honk binary; falling back to sing-box."
                elif [ -e "${LEGACY_DAE_CONF}" ]; then
                    warn "CORE_TYPE=auto: legacy config.dae found but no honk-box/honk-core binary; falling back to sing-box. Migrate config.dae to the shared config.json and place the core at bin/honk-box (config.dae is left untouched)."
                else
                    warn "CORE_TYPE=auto: no honk-box/honk-core binary found; falling back to sing-box."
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

    EFF_CORE_CONF="$(resolve_path "${CORE_CONFIG_OVERRIDE:-config.json}")"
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
            fail "CORE_CONFIG points at legacy ${EFF_CORE_CONF}: config.dae is no longer read. Migrate it to the shared sing-box-style config.json (both cores read it), update CORE_CONFIG, and keep the .dae file as backup."
            return 1
            ;;
    esac
    if [ ! -r "${EFF_CORE_CONF}" ]; then
        if [ -e "${LEGACY_DAE_CONF}" ]; then
            fail "missing shared config: ${EFF_CORE_CONF}. Legacy config.dae is no longer read: migrate it to sing-box-style config.json (shared by honk-box and sing-box); config.dae is left untouched as backup."
        else
            fail "missing configuration: ${EFF_CORE_CONF}"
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
