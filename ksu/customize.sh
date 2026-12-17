#!/system/bin/sh
# Keep existing /data/adb/atp core binaries and configs intact; update atpd + wrapper scripts.
# Migration policy: detect old layouts (bin/honk-core, legacy shared
# config.json, config.dae) and print guidance, but NEVER delete, rename,
# or rewrite old core/config files here -- they are the rollback/backup
# until the new layout is verified running. Legacy config.json is
# compat-read with a warning when the per-core file is absent;
# config.dae cannot be read and needs manual conversion to honk.json.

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

# --- Core layout detection: per-core configs + per-core binaries ----------
# New layout: bin/honk-box + honk.json and/or bin/sing-box + sing-box.json
# (shared body in both files, core-specific fragment in each). Old
# layouts: one shared config.json, or bin/honk-core + config.dae.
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

found_honk_json=0
found_singbox_json=0
[ -r "$ATP_DIR/honk.json" ] && found_honk_json=1
[ -r "$ATP_DIR/sing-box.json" ] && found_singbox_json=1
if [ "$found_honk_json" = "1" ]; then
    ui_print "- Found honk-box config: $ATP_DIR/honk.json"
fi
if [ "$found_singbox_json" = "1" ]; then
    ui_print "- Found sing-box config: $ATP_DIR/sing-box.json"
fi
if [ "$found_honk_json" = "1" ] || [ "$found_singbox_json" = "1" ]; then
    if [ "$found_honk_json" = "0" ]; then
        ui_print "! Note: no $ATP_DIR/honk.json; honk-box needs its own file (shared body + honk-box fragment) before switching to it."
    fi
    if [ "$found_singbox_json" = "0" ]; then
        ui_print "! Note: no $ATP_DIR/sing-box.json; sing-box needs its own file (shared body + sing-box fragment) before switching to it."
    fi
    if [ -e "$ATP_DIR/config.json" ]; then
        ui_print "! Note: legacy shared $ATP_DIR/config.json also exists; per-core files take precedence and config.json is no longer read for a core that has its own file. Left untouched; delete it yourself once both per-core files are verified."
    fi
    if [ -e "$ATP_DIR/config.dae" ]; then
        ui_print "! Note: legacy $ATP_DIR/config.dae also exists and cannot be read; left untouched as backup/rollback."
    fi
elif [ -r "$ATP_DIR/config.json" ]; then
    ui_print "! Migration needed: only legacy shared $ATP_DIR/config.json found, no honk.json / sing-box.json."
    ui_print "!   It is compat-read with a warning for now, but split it into $ATP_DIR/honk.json (honk-box)"
    ui_print "!   and $ATP_DIR/sing-box.json (sing-box): shared body in both, core-specific fragment in each"
    ui_print "!   (API endpoint form and eBPF inbound dialect differ per core), then verify with: atpd_service.sh check"
    ui_print "!   config.json is left untouched, never renamed or deleted for you; remove it yourself only after both per-core files work."
    if [ -e "$ATP_DIR/config.dae" ]; then
        ui_print "! Note: legacy $ATP_DIR/config.dae also exists and cannot be read; left untouched as backup/rollback."
    fi
elif [ -e "$ATP_DIR/config.dae" ]; then
    ui_print "! Migration needed: only legacy $ATP_DIR/config.dae found, no honk.json."
    ui_print "!   config.dae cannot be read (honk-box reads JSON only). Convert its settings to sing-box-style"
    ui_print "!   JSON as $ATP_DIR/honk.json (nodes/groups/rules/DNS/API; shared body + honk-box fragment),"
    ui_print "!   and create $ATP_DIR/sing-box.json likewise if you also use sing-box, then verify with: atpd_service.sh check"
    ui_print "!   config.dae is left untouched as backup/rollback; delete it yourself only after honk.json works."
else
    ui_print "! Note: place per-core configs at $ATP_DIR/honk.json (honk-box) and/or $ATP_DIR/sing-box.json (sing-box): shared body in both, core-specific fragment in each"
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
