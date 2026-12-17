#!/bin/bash
# atpd + honk-box lifecycle integration test (CORE_TYPE=auto detection, Clash API).
# honk-box is built without the `ebpf` feature, so it runs its datapath in mock mode.
# Both cores share one config.json: when a sing-box binary is passed as $3, the
# exact same file must also pass `sing-box check` (and `honk-box check` always runs).
# Usage: sudo -E bash test_honk_box_lifecycle.sh <atpd> <honk-box> [sing-box]
set -euo pipefail

ATPD_SRC="${1:?usage: $0 <atpd> <honk-box> [sing-box]}"
HONK_BOX_SRC="${2:?usage: $0 <atpd> <honk-box> [sing-box]}"
SINGBOX_SRC="${3:-}"
TEST_DIR="${TMPDIR:-/tmp}/atp_honk_box_test"
API_PORT=9091
SECRET="atpd-honk-box-ci-secret"

pass() { echo "[PASS] $*"; }
fail() { echo "[FAIL] $*" >&2; dump_logs; exit 1; }
dump_logs() {
    for f in run/atp.log honk-box.log honk.log; do
        [ -f "${TEST_DIR}/$f" ] && { echo "=== $f ==="; tail -n 100 "${TEST_DIR}/$f"; }
    done
    return 0
}
cleanup() { (cd "${TEST_DIR}" 2>/dev/null && ./atpd stop >/dev/null 2>&1) || true; }
trap cleanup EXIT

rm -rf "${TEST_DIR}"
mkdir -p "${TEST_DIR}/bin" "${TEST_DIR}/run"
install -m 755 "${ATPD_SRC}" "${TEST_DIR}/atpd"
install -m 755 "${HONK_BOX_SRC}" "${TEST_DIR}/bin/honk-box"
# --version (not the `version` subcommand) prints the embedded release version
# that the Clash API also reports, on both pre- and post-rename builds.
EXPECTED_VERSION="$("${TEST_DIR}/bin/honk-box" --version | awk '{print $NF; exit}')"
[ -n "${EXPECTED_VERSION}" ] || fail "cannot read honk-box version"

# No atp.conf and no sing-box binary: atpd must auto-detect honk-box from
# bin/honk-box and take the API endpoint from the shared config.json.
# The file deliberately uses only the intersection of both cores' JSON
# dialects, so the same config.json is valid for sing-box and honk-box.
cat > "${TEST_DIR}/config.json" <<EOJSON
{
  "log": { "level": "info" },
  "inbounds": [
    {
      "type": "ebpf",
      "tag": "ebpf-in",
      "cgroup_enabled": true,
      "cgroup_path": "/sys/fs/cgroup",
      "network": ["tcp", "udp"]
    }
  ],
  "outbounds": [
    { "type": "socks", "tag": "n1", "server": "127.0.0.1", "server_port": 1 },
    { "type": "selector", "tag": "proxy", "outbounds": ["n1"] },
    { "type": "direct", "tag": "direct" }
  ],
  "route": { "final": "direct" },
  "experimental": {
    "clash_api": {
      "external_controller": "127.0.0.1:${API_PORT}",
      "secret": "${SECRET}"
    }
  }
}
EOJSON

cd "${TEST_DIR}"

# Shared-config proof: the identical config.json must pass both cores' check.
./bin/honk-box check -c config.json || fail "honk-box check rejected the shared config.json"
pass "honk-box check accepts the shared config.json"
if [ -n "${SINGBOX_SRC}" ]; then
    "${SINGBOX_SRC}" check -c config.json || fail "sing-box check rejected the shared config.json"
    pass "sing-box check accepts the same config.json"
else
    echo "[SKIP] no sing-box binary passed; dual-core check not run"
fi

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
# Accept the new pid/log names, with the pre-rename names as fallback during
# the transition (atpd's CoreSpec owns the canonical names).
honk_box_pid() {
    for f in run/honk-box.pid run/honk.pid; do
        if [ -f "$f" ]; then tr -d "[:space:]" < "$f"; return 0; fi
    done
    return 0
}
core_log_nonempty() { [ -s honk-box.log ] || [ -s honk.log ]; }
# comm/pgrep: new name, or the pre-rename name if a transitional build sets it.
comm_is_core() { case "$1" in honk-box|honk-core) return 0 ;; *) return 1 ;; esac; }
core_still_running() { pgrep -x honk-box >/dev/null || pgrep -x honk-core >/dev/null; }

./atpd check || fail "atpd check rejected the honk-box setup"
pass "preflight accepts bin/honk-box + shared config.json"

./atpd start
wait_for status_ok Rule || { echo "${STATUS:-}"; fail "honk-box did not become healthy"; }
grep -q "Clash API (Port ${API_PORT})" <<<"${STATUS}" || fail "status does not show Clash API port from config.json"
echo "${STATUS}"
pass "auto-detected honk-box, port/secret from config.json, version ${EXPECTED_VERSION}"

PID="$(honk_box_pid)"
[[ "${PID}" =~ ^[1-9][0-9]*$ ]] && comm_is_core "$(cat "/proc/${PID}/comm")" ||
    fail "core pid file does not point at honk-box"
core_log_nonempty || fail "core log (honk-box.log/honk.log) is empty"
pass "PID file and log in place (PID ${PID}, comm $(cat "/proc/${PID}/comm"))"

# Mode set out-of-band through the API must show up in atpd's snapshot.
API_PATH=/configs api -X PATCH -d '{"mode":"Global"}' >/dev/null
wait_for status_ok Global || fail "mode change not reflected in status"
API_PATH=/configs api -X PATCH -d '{"mode":"Rule"}' >/dev/null
wait_for status_ok Rule || fail "mode restore not reflected in status"
pass "Clash mode round-trip visible through atpd"

kill -9 "${PID}"
recovered() { NEW="$(honk_box_pid)"; [ -n "${NEW}" ] && [ "${NEW}" != "${PID}" ] && status_ok Rule; }
wait_for recovered || fail "supervisor did not restart honk-box after kill -9"
pass "crash recovery: new PID ${NEW}"

./atpd stop
stopped() { plain_status | grep -qE "STOPPED|Daemon stopped"; }
wait_for stopped || fail "atpd did not stop"
[ ! -e run/honk-box.pid ] && [ ! -e run/honk.pid ] || fail "core pid file left behind after stop"
core_still_running && fail "honk-box still running after stop"
pass "clean stop"

echo "honk-box lifecycle: ALL PASSED"
