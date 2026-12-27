"""Require adbd authentication on the prepared 17174557 userdebug ramdisk."""
from pathlib import Path
from assemble_ramdisk import parse_cpio, cpio_entry


def main():
    work = Path(__file__).resolve().parents[1] / "images/cuttlefish-17174557/work"
    entries = parse_cpio((work / "ramdisk-cutf.cpio").read_bytes())
    props = [e for e in entries if e["name"] == "adb_debug.prop"]
    if len(props) != 1 or entries[-1]["name"] != "TRAILER!!!":
        raise SystemExit("Expected the prepared REMU userdebug CPIO")
    if b"ro.adb.secure" in props[0]["data"]:
        raise SystemExit("Check existing ADB policy before preparing the image")
    props[0]["data"] += b"\nro.adb.secure=1\n"
    path = work / "ramdisk-adb.cpio"
    with path.open("wb") as output:
        for ino, entry in enumerate(entries, 1):
            entry.pop("nlink")
            output.write(cpio_entry(ino=ino, **entry))
    print(path)


if __name__ == "__main__":
    main()
