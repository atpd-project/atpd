#!/bin/sh
set -eu

if [ "$#" -lt 1 ] || [ "$#" -gt 3 ]; then
    echo "Usage: $0 <atpd-bionic-arm64-binary> [version] [out-zip]" >&2
    exit 2
fi

ATPD_BIN="$1"
SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"
VERSION="${2:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$REPO_ROOT/Cargo.toml" | head -n 1)}"
VERSION="${VERSION#v}"
VERSION_CODE="${VERSION_CODE:-$(git -C "$REPO_ROOT" rev-list --count HEAD 2>/dev/null || echo 1)}"
case "$VERSION_CODE" in
    ''|*[!0-9]*) VERSION_CODE=1 ;;
esac
OUT_ZIP="${3:-$REPO_ROOT/dist/atpd-${VERSION}-ksu-arm64.zip}"

[ -f "$ATPD_BIN" ] || {
    echo "ERROR: atpd binary not found: $ATPD_BIN" >&2
    exit 1
}

for f in module.prop customize.sh service.sh action.sh atpd_service.sh; do
    [ -f "$REPO_ROOT/ksu/$f" ] || {
        echo "ERROR: missing ksu/$f" >&2
        exit 1
    }
done

sh -n "$REPO_ROOT/ksu/customize.sh" "$REPO_ROOT/ksu/service.sh" "$REPO_ROOT/ksu/action.sh" "$REPO_ROOT/ksu/atpd_service.sh"

python3 - "$REPO_ROOT" "$ATPD_BIN" "$VERSION" "$VERSION_CODE" "$OUT_ZIP" <<'PY'
import os, stat, sys, zipfile
from pathlib import Path

repo = Path(sys.argv[1])
atpd_bin = Path(sys.argv[2])
version = sys.argv[3]
version_code = sys.argv[4]
out_zip = Path(sys.argv[5])

prop_lines = []
for line in (repo / "ksu" / "module.prop").read_text(encoding="utf-8").splitlines():
    if line.startswith("version="):
        prop_lines.append(f"version=v{version}")
    elif line.startswith("versionCode="):
        prop_lines.append(f"versionCode={version_code}")
    else:
        prop_lines.append(line)
module_prop = ("\n".join(prop_lines) + "\n").encode("utf-8")

def add_entry(zf: zipfile.ZipFile, arcname: str, data: bytes, executable: bool) -> None:
    zi = zipfile.ZipInfo(arcname, date_time=(2026, 1, 1, 0, 0, 0))
    zi.compress_type = zipfile.ZIP_DEFLATED
    mode = 0o755 if executable else 0o644
    zi.external_attr = (stat.S_IFREG | mode) << 16
    zf.writestr(zi, data)

out_zip.parent.mkdir(parents=True, exist_ok=True)
with zipfile.ZipFile(out_zip, "w", compression=zipfile.ZIP_DEFLATED) as zf:
    update_binary = (
        "#!/sbin/sh\n"
        "umask 022\n"
        "ui_print() { echo \"$1\"; }\n"
        "require_new_magisk() { ui_print \"Please install via KernelSU / Magisk Manager\"; exit 1; }\n"
        "OUTFD=$2\nZIPFILE=$3\n"
        "mount /data 2>/dev/null\n"
        "[ -f /data/adb/magisk/util_functions.sh ] || require_new_magisk\n"
        ". /data/adb/magisk/util_functions.sh\n"
        "[ $MAGISK_VER_CODE -lt 20400 ] && require_new_magisk\n"
        "install_module\n"
        "exit 0\n"
    ).encode("utf-8")
    add_entry(zf, "META-INF/com/google/android/update-binary", update_binary, executable=True)
    add_entry(zf, "META-INF/com/google/android/updater-script", b"#MAGISK\n", executable=False)
    add_entry(zf, "module.prop", module_prop, executable=False)
    add_entry(zf, "customize.sh", (repo / "ksu" / "customize.sh").read_bytes(), executable=True)
    add_entry(zf, "service.sh", (repo / "ksu" / "service.sh").read_bytes(), executable=True)
    add_entry(zf, "action.sh", (repo / "ksu" / "action.sh").read_bytes(), executable=True)
    add_entry(zf, "payload/atpd", atpd_bin.read_bytes(), executable=True)
    add_entry(zf, "payload/atpd_service.sh", (repo / "ksu" / "atpd_service.sh").read_bytes(), executable=True)
    example_conf = repo / "examples" / "atp.conf.example"
    if example_conf.is_file():
        add_entry(zf, "payload/atp.conf.example", example_conf.read_bytes(), executable=False)
    webroot = repo / "ksu" / "webroot"
    if webroot.is_dir():
        for item in sorted(webroot.rglob("*")):
            if item.is_file():
                rel = item.relative_to(repo / "ksu").as_posix()
                add_entry(zf, rel, item.read_bytes(), executable=False)

print(f"Built {out_zip} ({out_zip.stat().st_size} bytes)")
PY
