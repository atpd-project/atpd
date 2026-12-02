#!/bin/bash
# atpd + honk-core lifecycle integration test (CORE_TYPE=auto detection, Clash API).
# honk-core is built without the `ebpf` feature, so it runs its datapath in mock mode.
# Usage: sudo -E bash test_honk_lifecycle.sh <atpd> <honk-core>
set -euo pipefail

ATPD_SRC="${1:?usage: $0 <atpd> <honk-core>}"
HONK_SRC="${2:?usage: $0 <atpd> <honk-core>}"
TEST_DIR="${TMPDIR:-/tmp}/atp_honk_test"
API_PORT=9091
SECRET="ci-secret"

pass() { echo "[PASS] $*"; }
fail() { echo "[FAIL] $*" >&2; dump_logs; exit 1; }
dump_logs() {
    for f in run/atp.log honk.log; do
        [ -f "${TEST_DIR}/$f" ] && { echo "=== $f ==="; tail -n 100 "${TEST_DIR}/$f"; }
    done
    return 0
}
cleanup() { (cd "${TEST_DIR}" 2>/dev/null && ./atpd stop >/dev/null 2>&1) || true; }
trap cleanup EXIT

rm -rf "${TEST_DIR}"
mkdir -p "${TEST_DIR}/bin" "${TEST_DIR}/run"
install -m 755 "${ATPD_SRC}" "${TEST_DIR}/atpd"
install -m 755 "${HONK_SRC}" "${TEST_DIR}/bin/honk-core"
EXPECTED_VERSION="$("${TEST_DIR}/bin/honk-core" --version | awk '{print $NF; exit}')"
[ -n "${EXPECTED_VERSION}" ] || fail "cannot read honk-core version"

# No atp.conf and no sing-box: atpd must auto-detect honk and take the API from config.dae.
cat > "${TEST_DIR}/config.dae" <<EODAE
global {
    wan_interface: lo
    log_level: info
    nfqueue_enable: false
}
node {
    n1: 'socks5://127.0.0.1:1'
}
group {
    proxy {
        policy: fixed(0)
    }
}
routing {
    fallback: direct
}
experimental {
    clash_api {
        external_controller: 127.0.0.1:${API_PORT}
        secret: '${SECRET}'
    }
}
EODAE

cd "${TEST_DIR}"
api() { curl -fsS -H "Authorization: Bearer ${SECRET}" "$@" "http://127.0.0.1:${API_PORT}${API_PATH}"; }
plain_status() { ./atpd -n status 2>&1 | sed -r 's/\x1b\[[0-9;]*m//g'; }
field() { awk -v k="$1" '$0 ~ k {print $NF; exit}'; }
status_ok() {
    STATUS="$(plain_status)"
    grep -q "RUNNING / healthy" <<<"${STATUS}" &&
        [ "$(field "─ Version" <<<"${STATUS}")" = "${EXPECTED_VERSION}" ] &&
        [ "$(field 'Clash Mode' <<<"${STATUS}")" = "$1" ]
}
wait_for() { for _ in $(seq 1 60); do "$@" && return 0; sleep 0.5; done; return 1; }
honk_pid() { tr -d "[:space:]" 2>/dev/null < run/honk.pid; }

./atpd check || fail "atpd check rejected the honk setup"
pass "preflight accepts bin/honk-core + config.dae"

./atpd start
wait_for status_ok Rule || { echo "${STATUS:-}"; fail "honk did not become healthy"; }
grep -q "Clash API (Port ${API_PORT})" <<<"${STATUS}" || fail "status does not show Clash API port from config.dae"
echo "${STATUS}"
pass "auto-detected honk, port/secret from config.dae, version ${EXPECTED_VERSION}"

PID="$(honk_pid)"
[[ "${PID}" =~ ^[1-9][0-9]*$ ]] && [ "$(cat "/proc/${PID}/comm")" = "honk-core" ] ||
    fail "run/honk.pid does not point at honk-core"
[ -s honk.log ] || fail "honk.log is empty"
pass "PID file and log in place (PID ${PID})"

# Mode set out-of-band through the API must show up in atpd's snapshot.
API_PATH=/configs api -X PATCH -d '{"mode":"Global"}' >/dev/null
wait_for status_ok Global || fail "mode change not reflected in status"
API_PATH=/configs api -X PATCH -d '{"mode":"Rule"}' >/dev/null
wait_for status_ok Rule || fail "mode restore not reflected in status"
pass "Clash mode round-trip visible through atpd"

kill -9 "${PID}"
recovered() { NEW="$(honk_pid)"; [ -n "${NEW}" ] && [ "${NEW}" != "${PID}" ] && status_ok Rule; }
wait_for recovered || fail "supervisor did not restart honk-core after kill -9"
pass "crash recovery: new PID ${NEW}"

./atpd stop
stopped() { plain_status | grep -qE "STOPPED|Daemon stopped"; }
wait_for stopped || fail "atpd did not stop"
[ ! -e run/honk.pid ] || fail "run/honk.pid left behind after stop"
pgrep -x honk-core >/dev/null && fail "honk-core still running after stop"
pass "clean stop"

echo "honk lifecycle: ALL PASSED"
