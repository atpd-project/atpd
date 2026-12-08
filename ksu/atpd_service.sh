#!/system/bin/sh
# ATPd dual-core (sing-box + honk) boot/control entry for KernelSU, Magisk, and APatch.

ATP_ROOT="${ATP_ROOT:-/data/adb/atp}"
ATPD="${ATP_ROOT}/atpd"
SING_BOX="${ATP_ROOT}/bin/sing-box"
HONK_CORE="${ATP_ROOT}/bin/honk-core"
ATP_CONF="${ATP_ROOT}/atp.conf"
SING_BOX_CONF="${ATP_ROOT}/config.json"
HONK_CONF="${ATP_ROOT}/config.dae"
RUN_DIR="${ATP_ROOT}/run"
ATPD_PID_FILE="${RUN_DIR}/atpd.pid"
SING_BOX_PID_FILE="${RUN_DIR}/sing-box.pid"
HONK_PID_FILE="${RUN_DIR}/honk.pid"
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

load_conf() {
    if [ -r "${ATP_CONF}" ]; then
        . "${ATP_CONF}"
    fi
}

resolve_core() {
    load_conf
    case "${CORE_TYPE:-auto}" in
        honk|HONK)
            ACTIVE_CORE="honk"
            ;;
        sing-box|SING-BOX)
            ACTIVE_CORE="sing-box"
            ;;
        auto|AUTO|'')
            if [ -x "${HONK_CORE}" ] && [ -r "${HONK_CONF}" ] && { [ ! -x "${SING_BOX}" ] || [ ! -r "${SING_BOX_CONF}" ]; }; then
                ACTIVE_CORE="honk"
            else
                ACTIVE_CORE="sing-box"
            fi
            ;;
        *)
            fail "invalid CORE_TYPE: ${CORE_TYPE}"
            return 1
            ;;
    esac

    if [ "${ACTIVE_CORE}" = "honk" ]; then
        CORE_BIN="${HONK_CORE}"
        CORE_CONF="${HONK_CONF}"
        CORE_PID_FILE="${HONK_PID_FILE}"
        CORE_PROC="honk-core"
    else
        CORE_BIN="${SING_BOX}"
        CORE_CONF="${SING_BOX_CONF}"
        CORE_PID_FILE="${SING_BOX_PID_FILE}"
        CORE_PROC="sing-box"
    fi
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

pid_matches() {
    pid_file="$1"
    expected_name="$2"
    pid_alive "${pid_file}" || return 1
    IFS= read -r pid < "${pid_file}"
    [ -r "/proc/${pid}/comm" ] || return 1
    IFS= read -r process_name < "/proc/${pid}/comm"
    [ "${process_name}" = "${expected_name}" ]
}

check_atpd_layout() {
    [ "$(id -u)" = "0" ] || { fail "must run as root"; return 1; }
    [ -x "${ATPD}" ] || { fail "missing executable: ${ATPD}"; return 1; }
    [ -r "${ATP_CONF}" ] || { fail "missing configuration: ${ATP_CONF}"; return 1; }
}

check_layout() {
    check_atpd_layout || return 1
    resolve_core || return 1
    [ -x "${CORE_BIN}" ] || { fail "missing executable: ${CORE_BIN}"; return 1; }
    [ -r "${CORE_CONF}" ] || { fail "missing configuration: ${CORE_CONF}"; return 1; }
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
        "${SING_BOX}" check -c "${SING_BOX_CONF}" -D "${ATP_ROOT}" || return 1
    fi
    "${ATPD}" version
    if [ "${ACTIVE_CORE}" = "sing-box" ]; then
        "${SING_BOX}" version
    else
        "${HONK_CORE}" --version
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
       pid_matches "${CORE_PID_FILE}" "${CORE_PROC}"; then
        write_log "already running (${ACTIVE_CORE})"
        return 0
    fi

    if pid_matches "${ATPD_PID_FILE}" atpd; then
        fail "atpd is running but ${CORE_PROC} is not ready"
        return 1
    fi

    if command -v pidof >/dev/null 2>&1 && pidof "${CORE_PROC}" >/dev/null 2>&1; then
        fail "another ${CORE_PROC} is running; stop it first"
        return 1
    fi

    write_log "starting atpd (${ACTIVE_CORE})"
    "${ATPD}" -c "${ATP_CONF}" start >> "${BOOT_LOG}" 2>&1 || return 1

    waited=0
    while [ "${waited}" -lt "${START_WAIT}" ]; do
        if pid_matches "${ATPD_PID_FILE}" atpd &&
           pid_matches "${CORE_PID_FILE}" "${CORE_PROC}"; then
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
    elif pid_matches "${CORE_PID_FILE}" "${CORE_PROC}"; then
        fail "orphaned ${CORE_PROC} is still running; inspect it before cleanup"
        return 1
    else
        rm -f "${ATPD_PID_FILE}" "${SING_BOX_PID_FILE}" "${HONK_PID_FILE}"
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
