#!/system/bin/sh
# Keep existing /data/adb/atp core binaries and configs intact; update atpd + wrapper scripts.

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

[ -x "$ATP_DIR/bin/sing-box" ] || ui_print "! Note: place sing-box at $ATP_DIR/bin/sing-box if using sing-box"
[ -x "$ATP_DIR/bin/honk-core" ] || ui_print "! Note: place honk-core at $ATP_DIR/bin/honk-core if using honk"

if [ -e /data/adb/service.d/atpd_service.sh ]; then
    ui_print "! Note: /data/adb/service.d/atpd_service.sh exists; remove it to avoid duplicate boot hook"
fi

if [ -r "$ATP_DIR/atp.conf" ]; then
    CORE_TYPE=""
    . "$ATP_DIR/atp.conf"
    case "${CORE_TYPE:-auto}" in
        honk|HONK) label="honk" ;;
        sing-box|SING-BOX) label="sing-box" ;;
        *) label="auto" ;;
    esac
    desc="description=ATP dual-core service ($ATP_DIR) [configured: ${label}] - tap Action to switch"
    tmp="$MODPATH/module.prop.tmp"
    sed "s|^description=.*|${desc}|" "$MODPATH/module.prop" > "$tmp" && cat "$tmp" > "$MODPATH/module.prop"
    rm -f "$tmp"
fi

ui_print "- ATP Proxy KSU module installed (configs/cores stay in $ATP_DIR)"
