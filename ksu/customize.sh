#!/system/bin/sh
# Keep existing /data/adb/atp core binaries and configs intact; update atpd + wrapper scripts.
# Migration policy: detect the old layout (bin/honk-core, config.dae) and
# print guidance, but NEVER delete or rewrite old core/config files here --
# they are the rollback/backup until the new layout is verified running.

ATP_DIR="${ATP_DIR:-/data/adb/atp}"
mkdir -p "$ATP_DIR/bin" "$ATP_DIR/run"

if [ -f "$MODPATH/payload/atpd" ]; then
    cp -f "$MODPATH/payload/atpd" "$ATP_DIR/atpd.new"
    chmod 0755 "$ATP_DIR/atpd.new"
    mv -f "$ATP_DIR/atpd.new" "$ATP_DIR/atpd"
    ui_print "- Installed $ATP_DIR/atpd"
fi

if [ -f "$MODPATH/payload/atpd_service.sh" ]; then
    cp -f "$MODPATH/payload/atpd_service.sh" "$ATP_DIR/atpd_service.sh"
    chmod 0755 "$ATP_DIR/atpd_service.sh"
    ui_print "- Installed $ATP_DIR/atpd_service.sh"
fi

if [ ! -f "$ATP_DIR/atp.conf" ] && [ -f "$MODPATH/payload/atp.conf.example" ]; then
    cp "$MODPATH/payload/atp.conf.example" "$ATP_DIR/atp.conf"
    chmod 0600 "$ATP_DIR/atp.conf"
    ui_print "- Created default $ATP_DIR/atp.conf"
fi

rm -rf "$MODPATH/payload"
chmod 0755 "$MODPATH/service.sh" "$MODPATH/action.sh"

# --- Core layout detection: shared config.json + per-core binaries ---------
# New layout: bin/honk-box and/or bin/sing-box, ONE shared sing-box-style
# config.json read by both cores. Old layout: bin/honk-core + config.dae.
# Detection only prints guidance; nothing below removes or edits old files.

if [ -x "$ATP_DIR/bin/sing-box" ]; then
    ui_print "- Found sing-box: $ATP_DIR/bin/sing-box"
else
    ui_print "! Note: place sing-box at $ATP_DIR/bin/sing-box if using sing-box"
fi

if [ -x "$ATP_DIR/bin/honk-box" ]; then
    ui_print "- Found honk-box: $ATP_DIR/bin/honk-box"
    if [ -e "$ATP_DIR/bin/honk-core" ]; then
        ui_print "! Note: legacy $ATP_DIR/bin/honk-core also exists; honk-box takes priority. Old binary left untouched (remove it yourself once honk-box is verified)."
    fi
elif [ -x "$ATP_DIR/bin/honk-core" ]; then
    ui_print "! Legacy layout: only $ATP_DIR/bin/honk-core found. It is still recognized (with a warning), but please rename/replace it with bin/honk-box; keep the old file until honk-box is verified running."
else
    ui_print "! Note: place honk-box at $ATP_DIR/bin/honk-box if using honk-box"
fi

if [ -r "$ATP_DIR/config.json" ]; then
    ui_print "- Found shared config: $ATP_DIR/config.json (read by both honk-box and sing-box)"
    if [ -e "$ATP_DIR/config.dae" ]; then
        ui_print "! Note: legacy $ATP_DIR/config.dae also exists and is no longer read; left untouched as backup/rollback."
    fi
elif [ -e "$ATP_DIR/config.dae" ]; then
    ui_print "! Migration needed: only legacy $ATP_DIR/config.dae found, no config.json."
    ui_print "!   honk-box and sing-box now share ONE sing-box-style config.json; config.dae is no longer read."
    ui_print "!   Convert your config.dae settings into $ATP_DIR/config.json (nodes/groups/rules/DNS/API),"
    ui_print "!   then verify with: atpd_service.sh check"
    ui_print "!   config.dae is left untouched as backup/rollback; delete it yourself only after config.json works."
else
    ui_print "! Note: place the shared sing-box-style config at $ATP_DIR/config.json (read by both honk-box and sing-box)"
fi

if [ -e /data/adb/service.d/atpd_service.sh ]; then
    ui_print "! Note: /data/adb/service.d/atpd_service.sh exists; remove it to avoid duplicate boot hook"
fi

if [ -r "$ATP_DIR/atp.conf" ]; then
    CORE_TYPE=""
    . "$ATP_DIR/atp.conf"
    case "${CORE_TYPE:-auto}" in
        honk-box|HONK-BOX) label="honk-box" ;;
        honk|HONK)
            label="honk-box"
            ui_print "! Note: CORE_TYPE=\"honk\" is a legacy alias for \"honk-box\" and still works; consider updating atp.conf to CORE_TYPE=\"honk-box\"."
            ;;
        sing-box|SING-BOX) label="sing-box" ;;
        auto|AUTO|'') label="auto" ;;
        *)
            label="auto"
            ui_print "! Warning: invalid CORE_TYPE in $ATP_DIR/atp.conf (expected auto, sing-box, honk-box, or legacy alias honk); fix it before starting."
            ;;
    esac
    desc="description=ATP dual-core service ($ATP_DIR) [configured: ${label}] - tap Action to switch"
    tmp="$MODPATH/module.prop.tmp"
    sed "s|^description=.*|${desc}|" "$MODPATH/module.prop" > "$tmp" && cat "$tmp" > "$MODPATH/module.prop"
    rm -f "$tmp"
fi

ui_print "- ATP Proxy KSU module installed (configs/cores stay in $ATP_DIR)"
