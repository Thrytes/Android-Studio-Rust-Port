#!/usr/bin/env python3
"""Build the REMU work disk images from the extracted Cuttlefish Android 17 image.

Outputs (under guest/android/images/cuttlefish-17174557/work/):
  super_gpt.img    GPT disk with one "super" partition (8 GiB) expanded from sparse super.img
  metadata.img     64 MiB GPT disk with one "metadata" partition (blank, formattable)
  aux_gpt.img      81 MiB GPT disk: misc, vbmeta*_a, boot_a, init_boot_a, frp
  userdata.img     2 GiB GPT disk with one "userdata" partition (blank, formattable)

The script only reads the extracted stock images and writes local ignored
artifacts. It never modifies the extracted inputs.
"""
import struct
import sys
import uuid
import zlib
from pathlib import Path

SECTOR = 512
BASIC_DATA_GUID = uuid.UUID("EBD0A0A2-B9E5-4433-87C0-68B6B72699C7")
SPARSE_MAGIC = 0xED26FF3A
CHUNK_RAW = 0xCAC1
CHUNK_FILL = 0xCAC2
CHUNK_DONT_CARE = 0xCAC3
CHUNK_CRC32 = 0xCAC4


def build_gpt_image(path, total_bytes, partitions, guid_seed):
    """Create a GPT disk image.

    partitions: list of dicts with name, first_lba, last_lba and either
    "zeros" or "source" (path) plus optional "source_offset" and "sparse".
    """
    if total_bytes % SECTOR:
        raise SystemExit(f"{path}: size is not sector aligned")
    total_sectors = total_bytes // SECTOR
    disk_guid = uuid.uuid5(uuid.NAMESPACE_URL, f"remu-disk-{guid_seed}")
    entries = bytearray(128 * 128)
    for index, part in enumerate(partitions):
        name = part["name"]
        name_utf16 = name.encode("utf-16-le")
        if len(name_utf16) > 72:
            raise SystemExit(f"partition name too long: {name}")
        unique = uuid.uuid5(uuid.NAMESPACE_URL, f"remu-part-{guid_seed}-{name}")
        first = part["first_lba"]
        last = part["last_lba"]
        if last < first or last >= total_sectors - 34:
            raise SystemExit(f"{name}: bad LBA range {first}..{last}")
        struct.pack_into(
            "<16s16sQQQ72s",
            entries,
            index * 128,
            BASIC_DATA_GUID.bytes_le,
            unique.bytes_le,
            first,
            last,
            0,
            name_utf16.ljust(72, b"\0"),
        )
    entries_crc = zlib.crc32(bytes(entries)) & 0xFFFFFFFF

    def header(current, backup, entry_lba):
        hdr = bytearray(92)
        struct.pack_into("<8sIIIIQQQQ16sQIII", hdr, 0,
                         b"EFI PART", 0x00010000, 92, 0, 0,
                         current, backup, 34, total_sectors - 34,
                         disk_guid.bytes_le, entry_lba, 128, 128, entries_crc)
        crc = zlib.crc32(bytes(hdr)) & 0xFFFFFFFF
        struct.pack_into("<I", hdr, 16, crc)
        return bytes(hdr)

    mbr = bytearray(SECTOR)
    struct.pack_into("<B3sB3sII", mbr, 446, 0x00, b"\x00\x02\x00", 0xEE, b"\xff\xff\xff",
                     1, min(total_sectors - 1, 0xFFFFFFFF))
    mbr[510] = 0x55
    mbr[511] = 0xAA

    with open(path, "wb") as out:
        out.truncate(total_bytes)
        out.seek(0)
        out.write(bytes(mbr))
        out.seek(1 * SECTOR)
        out.write(header(1, total_sectors - 1, 2))
        out.seek(2 * SECTOR)
        out.write(bytes(entries))
        backup_entries_lba = total_sectors - 33
        out.seek(backup_entries_lba * SECTOR)
        out.write(bytes(entries))
        out.seek((total_sectors - 1) * SECTOR)
        out.write(header(total_sectors - 1, 1, backup_entries_lba))

        for part in partitions:
            dest = part["first_lba"] * SECTOR
            if part.get("sparse"):
                expand_sparse_into(Path(part["source"]), out, dest)
            elif part.get("source"):
                data = Path(part["source"]).read_bytes()
                expected = (part["last_lba"] - part["first_lba"] + 1) * SECTOR
                if len(data) > expected:
                    raise SystemExit(f"{part['name']}: source larger than partition")
                out.seek(dest)
                out.write(data)
            # "zeros" needs no write: truncate already made the hole.


def expand_sparse_into(sparse_path, out, dest_offset):
    """Expand an Android sparse image directly into out at dest_offset."""
    with open(sparse_path, "rb") as src:
        head = src.read(28)
        magic, _major, _minor, file_hdr, chunk_hdr, blk, total_blks, total_chunks, _crc = \
            struct.unpack("<IHHHHIIII", head)
        if magic != SPARSE_MAGIC or file_hdr != 28 or chunk_hdr != 12:
            raise SystemExit(f"{sparse_path}: not an Android sparse image")
        raw_size = total_blks * blk
        for _ in range(total_chunks):
            chead = src.read(12)
            if len(chead) != 12:
                raise SystemExit(f"{sparse_path}: truncated chunk header")
            ctype, _res, chunk_blocks, total_size = struct.unpack("<HHII", chead)
            data_bytes = total_size - 12
            if ctype == CHUNK_RAW:
                remaining = data_bytes
                out.seek(dest_offset)
                while remaining:
                    piece = src.read(min(remaining, 4 * 1024 * 1024))
                    if not piece:
                        raise SystemExit(f"{sparse_path}: truncated RAW chunk")
                    out.write(piece)
                    dest_offset += len(piece)
                    remaining -= len(piece)
            elif ctype == CHUNK_FILL:
                fill = src.read(4)
                length = chunk_blocks * blk
                # Zero fill: leave the hole instead of writing.
                if fill != b"\0\0\0\0":
                    pattern = fill * (min(length, 4 * 1024 * 1024) // 4)
                    remaining = length
                    out.seek(dest_offset)
                    while remaining:
                        piece = pattern[:min(remaining, len(pattern))]
                        out.write(piece)
                        dest_offset += len(piece)
                        remaining -= len(piece)
                else:
                    dest_offset += length
            elif ctype == CHUNK_DONT_CARE:
                dest_offset += chunk_blocks * blk
            elif ctype == CHUNK_CRC32:
                src.seek(4, 1)
            else:
                raise SystemExit(f"{sparse_path}: unsupported sparse chunk {ctype:#x}")
        if dest_offset > out.seek(0, 2):
            raise SystemExit(f"{sparse_path}: expanded past image end")


def main():
    base = Path(__file__).resolve().parents[1] / "images" / "cuttlefish-17174557"
    extracted = base / "extracted"
    work = base / "work"
    work.mkdir(parents=True, exist_ok=True)
    required = ["super.img", "boot.img", "init_boot.img", "vbmeta.img",
                "vbmeta_system.img", "vbmeta_system_dlkm.img",
                "vbmeta_vendor_dlkm.img", "cuttlefish_example_custom.img"]
    for name in required:
        if not (extracted / name).is_file():
            raise SystemExit(f"missing extracted image: {extracted / name}")

    print("building super_gpt.img (8 GiB + GPT)")
    build_gpt_image(
        work / "super_gpt.img",
        2048 * SECTOR + 8 * 1024**3 + 2048 * SECTOR,
        [{"name": "super", "first_lba": 2048, "last_lba": 2048 + 16777216 - 1,
          "source": str(extracted / "super.img"), "sparse": True}],
        "super",
    )
    print("building metadata.img (64 MiB)")
    build_gpt_image(
        work / "metadata.img",
        64 * 1024**2,
        [{"name": "metadata", "first_lba": 2048, "last_lba": 131072 - 2048 - 1, "zeros": True}],
        "metadata",
    )
    print("building userdata.img (2 GiB)")
    build_gpt_image(
        work / "userdata.img",
        2 * 1024**3,
        [{"name": "userdata", "first_lba": 2048, "last_lba": 4194304 - 2048 - 1, "zeros": True}],
        "userdata",
    )
    print("building aux_gpt.img (81 MiB)")
    build_gpt_image(
        work / "aux_gpt.img",
        165888 * SECTOR,
        [
            {"name": "misc", "first_lba": 2048, "last_lba": 4095,
             "source": str(extracted / "cuttlefish_example_custom.img")},
            {"name": "vbmeta_a", "first_lba": 4096, "last_lba": 4096 + 24 - 1,
             "source": str(extracted / "vbmeta.img")},
            {"name": "vbmeta_system_a", "first_lba": 6144, "last_lba": 6144 + 8 - 1,
             "source": str(extracted / "vbmeta_system.img")},
            {"name": "vbmeta_system_dlkm_a", "first_lba": 8192, "last_lba": 8192 + 8 - 1,
             "source": str(extracted / "vbmeta_system_dlkm.img")},
            {"name": "vbmeta_vendor_dlkm_a", "first_lba": 10240, "last_lba": 10240 + 8 - 1,
             "source": str(extracted / "vbmeta_vendor_dlkm.img")},
            {"name": "boot_a", "first_lba": 12288, "last_lba": 12288 + 131072 - 1,
             "source": str(extracted / "boot.img")},
            {"name": "init_boot_a", "first_lba": 143360, "last_lba": 143360 + 16384 - 1,
             "source": str(extracted / "init_boot.img")},
            {"name": "frp", "first_lba": 159744, "last_lba": 161791, "zeros": True},
        ],
        "aux",
    )
    for name in ("super_gpt.img", "metadata.img", "userdata.img", "aux_gpt.img"):
        print(name, (work / name).stat().st_size)


if __name__ == "__main__":
    sys.exit(main())
