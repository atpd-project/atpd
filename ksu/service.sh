#!/system/bin/sh
# Boot entry: /data/adb/atp/atpd_service.sh waits for sys.boot_completed=1
# and exits cleanly if atpd + active core are already running.
ATP_DIR=/data/adb/atp
[ -x "$ATP_DIR/atpd_service.sh" ] || exit 0
exec "$ATP_DIR/atpd_service.sh" start
