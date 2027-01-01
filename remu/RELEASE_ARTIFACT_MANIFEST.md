## Phase 13R–14 verification

The engine-only q14r artifacts supersede qual12 and the withdrawn q14 recording build. No new Cargo dependency. `target/q14r/gates.log` and per-gate logs cover both configurations. Each extracted tree matched its manifest of 69 hashed files plus manifest.json and SHA256SUMS. Only the engine, allowlisted guides, licenses, dependency inventory and host-report script ship. Provide SDK tools, guest and accelerated backend separately.

| Artifact | Bytes | SHA-256 |
|---|---:|---|
| target/release/remu.exe and target/q14r/sw.exe | 2088448 | 30E839B20414FDA5EC71F2E75F061D9553954DC6E61685269158800343D10CA6 |
| target/q14r/gfx.exe | 2442752 | 36A7E992DF9D171A83023E7EF95ECDB7EE6E9876C89C5EBB396264DE421AC0A7 |
| dist/remu-sw-q14r.zip | 1077702 | 0C8855F16510082FA87FA746D9B22B33D2F20990B5FE702B36DC128E03C4F1F3 |
| dist/remu-gfx-q14r.zip | 1229182 | A86FA1B0BCF46AE36B0D6E0E898848D848F0B5BCAD455130F09CD862303A4AD7 |

Extracted boots used separate REMU_HOME and instance disks. Verify hashes before use. Repackage with a fresh leaf name each time. See DEVELOPER_PLATFORM_FINAL_REPORT.md for exact scope.

---

# REMU Release Artifact Manifest (Phase 11A–12A)

## Verified Release Binaries (`target/p16b/` — Phase 16B, `636/0/10`)

| Artifact | Size (bytes) | SHA-256 | Variant |
|---|---:|---|---|
| `target/release/remu.exe` & `target/p16b/sw.exe` | 2,094,080 | `D591684C07F1B1BABE4927133C7CFF9960FF8DF9E8D293F6D0F0A3A85892BEDD` | Default (`software-2d`, flush opt + adaptive profile) |
| `target/p16b/gfx.exe` | 2,447,872 | `37A6AC1C79ECC936E19D8B76CE493F3486EE7575EA546273473804816B248118` | Optional (`--features gfxstream`) |
| `dist/remu-sw-p16b.zip` | 1,049,198 | `CAD095910F8B4F3FFA50AA16AEFB8F94AEF7E5550EFFEE9C2A8C884F4DB2A8A2` | Portable engine-only ZIP (sw, no guest images/keys) |
| `dist/remu-gfx-p16b.zip` | 1,196,407 | `6CFC0B88BCFF7C41A2F2C37DA077E851C9D0EB09FD00DB901D287B8E7A54F290` | Portable engine-only ZIP (gfx, no guest images/keys) |

## Previous Baseline (`target/p15f/` — Phase 15F, `634/0/10`)

| Artifact | Size (bytes) | SHA-256 | Variant |
|---|---:|---|---|
| `target/release/remu.exe` & `target/p15f/sw.exe` | 2,092,544 | `F3A5E822B9818AFBB5CDA1B5F5629F86FA2508DFE70B3A56FCF2FD42C159D929` | Default (`software-2d`, includes 2.15× flush opt) |
| `target/p15f/gfx.exe` | 2,446,336 | `A62ABF6D967A23E60C40651A560B725678993AAE44624ED832326451181F89BF` | Optional (`--features gfxstream`) |
| `dist/remu-sw-p15f.zip` | 1,049,099 | `3CB9C7618F3D60A2525A33FCAA98D27FC16D66D214DC738CCD6A5FD26D448A11` | Portable engine-only ZIP (sw, no guest images/keys) |
| `dist/remu-gfx-p15f.zip` | 1,196,054 | `99ACA484D4B585C5041F891A0CD3D823FF1A2CB2AE8F6A3F5C93721112560841` | Portable engine-only ZIP (gfx, no guest images/keys) |

## Previous Baseline (`target/qual12/` — Historical)

| Artifact | Size (bytes) | SHA-256 | Variant |
|---|---:|---|---|
| `target/release/remu.exe` & `target/qual12/sw.exe` | 2,012,672 | `5FE9D3FF12D65B85D204B72E249CF0C820FFCB7C9176AFA44BB46F9CDBC9E9E4` | Default (`software-2d`) |
| `target/qual12/gfx.exe` | 2,366,976 | `F2D3F2173354521B18B738CCA9AA4495FED1C234AF9422DD8195AD44007E2502` | Optional (`--features gfxstream`) |
| `dist/remu-sw-qual12.zip` | 1,012,708 | `7F34602780C83BE93DD1D6576DAF93BF38C925F9AFE9D6612A1898C6E09B0BB0` | Portable engine-only ZIP (71 files, no guest images/keys) |

## Separate Optional / External Artifacts

| Component | Approx. Size | Redistribution Status |
|---|---:|---|
| Engine executable (`remu.exe`) | ~1.92 MiB (2,012,672 B) | First-party engine |
| Engine ZIP (`remu-sw-qual12.zip`) | ~0.97 MiB (1,012,708 B) | Engine + docs + dependency licenses (`manifest.json`, `SHA256SUMS`) |
| Optional `gfxstream_backend.dll` | ~7.45 MiB (7,817,216 B) | Separate optional acceleration package |
| Balloon candidate kernel (`target/balloon-kernel-candidate/bzImage`) | ~15.02 MiB (15,754,240 B) | Opt-in GPL-2.0 Linux 6.12.123 build |
| Writable disks per instance (`userdata.img` + `metadata.img` + `aux_gpt.img`) | ~2.14 GiB logical | Generated/copied per instance; never bundled |
| Android 17 Cuttlefish guest images | Multi-GB | **Not bundled** — supply separately via `REMU_HOME` |
