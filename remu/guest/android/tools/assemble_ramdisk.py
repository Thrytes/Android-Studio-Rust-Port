#!/usr/bin/env python3
"""Repack an Android emulator ramdisk for the REMU virtual platform.

Supports merging multiple uncompressed newc cpio ramdisk fragments (for example
``init_boot`` + ``vendor_boot``), configurable hardware identifiers and fstab
filenames/locations, extra partition-mapping entries, Android userspace debug
properties (``/adb_debug.prop``), and Linux/Android ``bootconfig`` trailers
(``#BOOTCONFIG\\n``).

When ``--hardware`` and ``--fstab-name`` are omitted, legacy Ranchu/AOSP fstab
filenames are emitted so existing API 34 and API 37 workflows keep working
unchanged.

It is image-preparation tooling: it never modifies source ramdisks, and outputs
are local artifacts that are not distributed.

License: MIT, like the rest of this project.
"""
import argparse
import os
import re
import struct
import sys

LEGACY_FSTAB_NAMES = (
    "fstab.ranchu",
    "fstab.goldfish",
    "fstab.qemu",
    "fstab.generic_x86_64",
    "fstab",
)

BOOTCONFIG_MAGIC = b"#BOOTCONFIG\n"
BOOTCONFIG_ALIGN = 4
MAX_BOOTCONFIG_SIZE = 32 * 1024
_KEY_RE = re.compile(r"^[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*$")


def parse_cpio(data: bytes):
    """Parse a newc cpio archive into a list of entry dictionaries."""
    entries = []
    pos = 0
    while pos + 110 <= len(data):
        if data[pos:pos + 6] != b"070701":
            break
        fields = [int(data[pos + 6 + 8 * i:pos + 14 + 8 * i], 16) for i in range(13)]
        (_, mode, uid, gid, nlink, _, filesize, _, _, rdevmajor, rdevminor,
         namesize, _) = fields
        name = data[pos + 110:pos + 110 + namesize - 1].decode()
        pos += 110 + namesize
        pos += -pos % 4
        body = data[pos:pos + filesize]
        pos += filesize
        pos += -pos % 4
        entries.append(dict(name=name, mode=mode, uid=uid, gid=gid, nlink=nlink,
                            rdevmajor=rdevmajor, rdevminor=rdevminor, data=body))
        if name == "TRAILER!!!":
            break
    return entries


def cpio_entry(name: str, data: bytes, mode: int, ino: int, uid: int = 0, gid: int = 0,
               rdevmajor: int = 0, rdevminor: int = 0) -> bytes:
    """Encode one newc cpio entry."""
    name_bytes = name.encode() + b"\0"
    header = b"070701" + b"".join(
        f"{value:08x}".encode()
        for value in (
            ino, mode, uid, gid, 1, 0, len(data), 0, 0, rdevmajor, rdevminor,
            len(name_bytes), 0,
        )
    )
    out = header + name_bytes
    out += b"\0" * (-len(out) % 4)
    out += data
    out += b"\0" * (-len(data) % 4)
    return out


def merge_entries(archives):
    """Merge multiple parsed cpio entry lists deterministically (last wins)."""
    merged = {}
    order = []
    for entries in archives:
        for entry in entries:
            name = entry["name"]
            if name == "TRAILER!!!":
                continue
            if name not in merged:
                order.append(name)
            merged[name] = entry
    return [merged[name] for name in order]


def resolve_fstab_names(hardware: str | None, explicit_names: list[str]) -> list[str]:
    """Resolve destination fstab filenames without assuming Ranchu when configured."""
    if explicit_names:
        return list(dict.fromkeys(explicit_names))
    if hardware:
        return [f"fstab.{hardware}", "fstab"]
    return list(LEGACY_FSTAB_NAMES)


def _strip_comment(line: str) -> str:
    in_quotes = False
    escaped = False
    for idx, ch in enumerate(line):
        if escaped:
            escaped = False
            continue
        if ch == "\\" and in_quotes:
            escaped = True
        elif ch == '"':
            in_quotes = not in_quotes
        elif ch == "#" and not in_quotes:
            return line[:idx]
    return line


def _parse_bootconfig_value(raw: str, line_no: int) -> str:
    if raw.startswith('"'):
        out = []
        escaped = False
        closed = False
        for ch in raw[1:]:
            if escaped:
                if ch not in ('\\', '"'):
                    raise ValueError(f"bootconfig line {line_no}: unsupported escape \\{ch}")
                out.append(ch)
                escaped = False
                continue
            if ch == "\\":
                escaped = True
            elif ch == '"':
                closed = True
                break
            else:
                out.append(ch)
        if not closed:
            raise ValueError(f"bootconfig line {line_no}: unterminated quoted string")
        value = "".join(out)
        expected = '"' + value.replace("\\", "\\\\").replace('"', '\\"') + '"'
        if raw != expected:
            raise ValueError(f"bootconfig line {line_no}: trailing characters after quote")
        return value
    if '"' in raw:
        raise ValueError(f"bootconfig line {line_no}: unexpected quote in bare value")
    return raw


def parse_bootconfig_props(base_text: str, extra_props: list[str]) -> dict[str, str]:
    """Parse and validate bootconfig entries, rejecting duplicates/conflicts."""
    entries: dict[str, str] = {}

    def add(key: str, value: str, source: str):
        if not _KEY_RE.match(key):
            raise ValueError(f"{source}: invalid bootconfig key {key!r}")
        if any(c in value for c in ("\0", "\r", "\n")):
            raise ValueError(f"{source}: control character in value for {key!r}")
        if key in entries:
            raise ValueError(
                f"{source}: duplicate bootconfig key {key!r} "
                f"(existing {entries[key]!r}, new {value!r})"
            )
        entries[key] = value

    if "\0" in base_text:
        raise ValueError("bootconfig text contains embedded NUL")
    for line_no, raw_line in enumerate(base_text.splitlines(), 1):
        line = _strip_comment(raw_line).strip()
        if not line:
            continue
        if "=" not in line:
            raise ValueError(f"bootconfig line {line_no}: expected key = value")
        key, raw_value = line.split("=", 1)
        add(key.strip(), _parse_bootconfig_value(raw_value.strip(), line_no), f"line {line_no}")

    for item in extra_props:
        if "=" not in item:
            raise ValueError(f"--bootconfig-prop expects key=value, got {item!r}")
        key, value = item.split("=", 1)
        add(key.strip(), value, "--bootconfig-prop")

    return entries


def encode_bootconfig_trailer(entries: dict[str, str]) -> bytes:
    """Encode entries as a 4-byte-aligned Linux bootconfig payload + trailer."""
    if not entries:
        raise ValueError("bootconfig is empty")
    lines = []
    for key in sorted(entries):
        escaped = entries[key].replace("\\", "\\\\").replace('"', '\\"')
        lines.append(f'{key} = "{escaped}"\n')
    raw = "".join(lines).encode("utf-8")
    padded_len = ((len(raw) + 1 + (BOOTCONFIG_ALIGN - 1)) // BOOTCONFIG_ALIGN) * BOOTCONFIG_ALIGN
    if padded_len == 0 or padded_len > MAX_BOOTCONFIG_SIZE:
        raise ValueError(
            f"encoded bootconfig size {padded_len} exceeds limit {MAX_BOOTCONFIG_SIZE}"
        )
    payload = raw + b"\0" * (padded_len - len(raw))
    csum = sum(payload) & 0xFFFFFFFF
    return payload + struct.pack("<II", padded_len, csum) + BOOTCONFIG_MAGIC


def build_ramdisk(entries, fstab: bytes, wrapper: bytes | None,
                  props: list[str] | None = None,
                  fstab_names: list[str] | None = None,
                  first_stage_dir: str = "first_stage_ramdisk") -> bytes:
    """Return a newc archive with the configured fstabs (and optional /init wrapper)."""
    names = fstab_names if fstab_names is not None else list(LEGACY_FSTAB_NAMES)
    existing_dirs = {e["name"].rstrip("/") for e in entries}
    archive = b""
    ino = 1
    for entry in entries:
        if entry["name"] == "TRAILER!!!":
            continue
        if wrapper is not None and entry["name"] == "init":
            archive += cpio_entry("init.real", entry["data"], 0o100755, ino)
            ino += 1
            archive += cpio_entry("init", wrapper, 0o100755, ino)
            ino += 1
            continue
        if entry["name"] == "init":
            archive += cpio_entry(entry["name"], entry["data"], entry["mode"], ino,
                                  entry["uid"], entry["gid"], entry["rdevmajor"],
                                  entry["rdevminor"])
            ino += 1
            archive += cpio_entry("init.real", entry["data"], 0o100755, ino)
            ino += 1
            continue
        archive += cpio_entry(entry["name"], entry["data"], entry["mode"], ino,
                              entry["uid"], entry["gid"], entry["rdevmajor"],
                              entry["rdevminor"])
        ino += 1

    if first_stage_dir and first_stage_dir not in existing_dirs:
        archive += cpio_entry(first_stage_dir, b"", 0o040755, ino)
        ino += 1
    for name in names:
        archive += cpio_entry(name, fstab, 0o100644, ino)
        ino += 1
        if first_stage_dir:
            archive += cpio_entry(f"{first_stage_dir}/{name}", fstab, 0o100644, ino)
            ino += 1
    if props:
        # init loads /adb_debug.prop into the property area when
        # /force_debuggable exists (userdebug builds).
        archive += cpio_entry("force_debuggable", b"", 0o100644, ino)
        ino += 1
        prop_data = ("\n".join(props) + "\n").encode("utf-8")
        archive += cpio_entry("adb_debug.prop", prop_data, 0o100644, ino)
        ino += 1
    archive += cpio_entry("TRAILER!!!", b"", 0, ino)
    return archive


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--ramdisk-in", required=True,
                        help="primary uncompressed newc cpio ramdisk to repack")
    parser.add_argument("--ramdisk-fragment", action="append", default=[],
                        help="additional uncompressed newc cpio fragment to merge (repeatable)")
    parser.add_argument("--fstab", required=True, help="base fstab file to embed")
    parser.add_argument("--fstab-entry", action="append", default=[],
                        help="extra partition mapping line appended to the fstab (repeatable)")
    parser.add_argument("--hardware", default=None,
                        help="target hardware id (sets fstab.<hardware> and fstab; "
                             "omit to keep legacy Ranchu/AOSP names)")
    parser.add_argument("--fstab-name", action="append", default=[],
                        help="explicit fstab filename to install (repeatable)")
    parser.add_argument("--boot-devices", default=None,
                        help="optional virtio boot_devices sysfs path added as "
                             "androidboot.boot_devices in --append-bootconfig")
    parser.add_argument("--ramdisk-out", required=True, help="output newc cpio ramdisk")
    parser.add_argument("--init-wrapper", default=None,
                        help="optional static binary installed as /init "
                             "(the original init is kept as /init.real)")
    parser.add_argument("--userdata-out", default=None,
                        help="optional blank userdata image to create")
    parser.add_argument("--userdata-size-mib", type=int, default=1024,
                        help="size of the created userdata image (default 1024)")
    parser.add_argument("--prop", action="append", default=[],
                        help="Android debug property for /adb_debug.prop (repeatable)")
    parser.add_argument("--bootconfig-in", default=None,
                        help="optional Linux/Android bootconfig text file")
    parser.add_argument("--bootconfig-prop", action="append", default=[],
                        help="bootconfig key=value entry (repeatable)")
    parser.add_argument("--append-bootconfig", action="store_true",
                        help="append validated #BOOTCONFIG trailer directly to --ramdisk-out")
    parser.add_argument("--exclude-prefix", action="append", default=[],
                        help="exclude cpio entries whose path starts with this prefix (repeatable), "
                             "e.g. lib/modules/ when using a built-in kernel")
    args = parser.parse_args()

    archives = []
    for path in [args.ramdisk_in, *args.ramdisk_fragment]:
        with open(path, "rb") as src:
            archives.append(parse_cpio(src.read()))
    entries = merge_entries(archives)
    if args.exclude_prefix:
        entries = [
            e for e in entries
            if not any(e["name"].startswith(p) for p in args.exclude_prefix)
        ]
    if not any(entry["name"] == "init" for entry in entries):
        print(f"error: merged ramdisk has no /init entry", file=sys.stderr)
        return 1

    with open(args.fstab, "rb") as src:
        fstab = src.read()
    if args.fstab_entry:
        if fstab and not fstab.endswith(b"\n"):
            fstab += b"\n"
        fstab += ("\n".join(args.fstab_entry) + "\n").encode("utf-8")

    wrapper = None
    if args.init_wrapper:
        with open(args.init_wrapper, "rb") as src:
            wrapper = src.read()

    fstab_names = resolve_fstab_names(args.hardware, args.fstab_name)
    archive = build_ramdisk(entries, fstab, wrapper, args.prop, fstab_names=fstab_names)

    bc_props = list(args.bootconfig_prop)
    if args.boot_devices:
        bc_props.append(f"androidboot.boot_devices={args.boot_devices}")
    if args.hardware and args.append_bootconfig and not any(
        p.split("=", 1)[0].strip() == "androidboot.hardware" for p in bc_props
    ):
        bc_props.append(f"androidboot.hardware={args.hardware}")

    if args.append_bootconfig or args.bootconfig_in or bc_props:
        base_text = ""
        if args.bootconfig_in:
            with open(args.bootconfig_in, "r", encoding="utf-8") as src:
                base_text = src.read()
        bc_entries = parse_bootconfig_props(base_text, bc_props)
        if args.append_bootconfig:
            archive += encode_bootconfig_trailer(bc_entries)

    os.makedirs(os.path.dirname(os.path.abspath(args.ramdisk_out)), exist_ok=True)
    with open(args.ramdisk_out, "wb") as out:
        out.write(archive)
    print(f"ramdisk: {args.ramdisk_out} ({len(archive)} bytes, fstabs={','.join(fstab_names)})")

    if args.userdata_out:
        if not os.path.exists(args.userdata_out):
            with open(args.userdata_out, "wb") as out:
                out.truncate(args.userdata_size_mib * 1024 * 1024)
        print(f"userdata: {args.userdata_out} ({os.path.getsize(args.userdata_out)} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
