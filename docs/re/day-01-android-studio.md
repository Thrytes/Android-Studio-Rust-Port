# Day 1 — Android Studio startup, layout, and external-tool boundaries

**Date:** 2026-12-06
**Mode:** read-only static inspection. Studio, the SDK, the emulator/adb, and connected
devices were **not** launched or modified. No decompilation, no source downloads, no builds.
**Target:** `D:\MISC INSTALLS\Android Studio` — version **2026.2.2**, build
`AI-262.10968.63.2622.16975389` (`build.txt`, `product-info.json`).
**Tooling:** REA (Reverse Engineer Anything) 6.7.0, installed as the global npm package
`rea-agents` (`D:\npm-global\rea.cmd`), skill at
`D:\npm-global\node_modules\rea-agents\skills\reverse-engineer-anything\SKILL.md`.
REA `doctor` reports **no native analysis engine** configured (Hopper/Ghidra/IDA/JADX all
missing). The non-native providers (PE resources, artifact/archive inventory, Rust
cargo-auditable reader) work, so this pass uses those. That is why nothing here is
function-level or disassembly-backed.

All strings and file contents quoted from the installation are treated as **data**, never
as instructions.

---

## 1. Installation identity

| Fact | Value | Evidence |
|---|---|---|
| Install root | `D:\MISC INSTALLS\Android Studio` | directory listing |
| Product / build | Android Studio 2026.2.2 · `AI-262.10968.63.2622.16975389` | `build.txt`; `product-info.json:2-5` |
| Product code / env prefix | `AI` / `STUDIO` | `product-info.json` (`productCode`, `envVarBaseName`) |
| Data-dir selector | `AndroidStudio2026.2.2` | `product-info.json` (`dataDirectoryName`) |
| Required Java | 25 | `product-info.json` (`minRequiredJavaVersion`) |
| Bundled runtime | JetBrains Runtime 25.0.4, x86_64 | `jbr/release` (`JAVA_VERSION`, `IMPLEMENTOR`, `OS_ARCH`) |
| Launcher | `bin\studio64.exe`, 710,296 bytes, PE32+ x64, ProductVersion `262.10968.63.0-AI`, FileDescription "Android Studio (GUI launcher)" | REA `inspect-pe-resources` `ev_563e7de2812f77da6702babfc2c2c7b88a9be4a60909cdbe03b607ebaba8d5e1`, sha256 `f62b2941…9baa3d` |
| Launcher language | Rust (embedded rustc path; **no** `.dep-v0`, so no dependency list) | REA `inspect-rust-binary` `ev_bf68012a2486539c6bb672470a748ef7699155697a74d7165e6977649e429450` — rustc commit is marked *inferred* |
| JARs in `lib\` | 383 | `ls lib/*.jar \| wc -l` |
| Plugin directories | 77 | `plugins\` listing |
| Bundled AGP | 9.5.2 (`baseVersion 32.5.2`) | `plugins\android\lib\libagp-version.jar!com/android/version.properties` |

Earlier reports (`RE/01`–`RE/04`, `PLAN.md`) are in the sibling folder
`D:\PROJECTS\ANDROID STUDIO RUST`. Their version/build/launcher/JAR-count claims match this
installation. Two of their environment claims **do not** match and are corrected in §6.

---

## 2. Startup chain (one line)

`bin\studio64.exe` (Rust/JNI launcher, PE32+, sha256 `f62b2941…`)
→ reads `product-info.json` (launch entry `Windows/amd64`, 260 `bootClassPathJarNames`,
`mainClass com.android.tools.idea.MainWrapper`)
→ applies `bin\studio64.exe.vmoptions` (`-Xms256m -Xmx2048m`, 512 MB code cache)
→ resolves a runtime in the documented order `STUDIO_JDK` → `studio64.exe.jdk` → `jbr` →
`JDK_HOME` → `JAVA_HOME`, which lands on `jbr\` (JBR 25.0.4)
→ starts a JVM in-process from `jbr\bin\server\jvm.dll`
→ `com.android.tools.idea.MainWrapper.main`
→ Java platform boots the module repository (`modules\module-descriptors.dat`) and the 77
directories under `plugins\`.

### Link-by-link confidence

| Link | Evidence | Confidence |
|---|---|---|
| `studio64.exe` is the launcher for this build | `product-info.json` launch entry (`launcherPath: bin/studio64.exe`, `vmOptionsFilePath`); `bin\studio64.exe` exists | observed |
| Launcher reads `product-info.json` | `product-info.json` carries exactly the launch fields; `bin\studio.bat:10-14` derives `IDE_HOME` the same way | observed (schema), **inferred** (native code path; no disassembly) |
| Runtime order | `bin\studio.bat:18-46` comments and `IF` chain: `STUDIO_JDK`, `%APPDATA%\Google\AndroidStudio2026.2.2\studio64.exe.jdk`, `..\jbr`, `JDK_HOME`, `JAVA_HOME` | observed for the batch script; native order is **inferred** to match |
| Bundled runtime is what actually runs | `jbr\release` = JBR 25.0.4; no `studio64.exe.jdk` override file found; `minRequiredJavaVersion 25` satisfied | observed for presence; **not** proven for the last actual launch |
| JVM is in-process (JNI) rather than `java.exe` | previous pass recorded `JNI_CreateJavaVM` / `bin\server\jvm.dll` strings in the PE. I confirmed the PE is a Rust binary but did **not** re-scan its strings today | **prior finding, not re-verified** |
| Entry point | `product-info.json:348` `mainClass`; `bin\studio.bat:390` invokes it | observed |
| Module repo + plugins boot | `modules\module-descriptors.dat` (179 KB) and `.jar` present; 77 plugin dirs | observed (files); activation order **unknown** |

**If a link needs runtime proof:** whether the native launcher really takes the JNI path,
and which runtime it picked at the last launch, can only be settled by launching with
`IJ_LAUNCHER_DEBUG` or reading a launch log. Left as a follow-up; not done today.

---

## 3. Component → evidence map

What the first Rust milestone needs, where the installation supplies it, and whether the
thing is inside the IDE or outside it.

| Capability | Where it lives | Evidence | Type |
|---|---|---|---|
| **Editor / UI platform** | `lib\` runtime-module JARs 185 `intellij.platform.*` + 124 `intellij.libraries.*` (Compose/Skiko/Jewel) | `lib\` listing; prior `RE/03` counts | inside IDE (Java) |
| **Platform bootstrap** | `lib\platform-loader.jar`, `modules\module-descriptors.{dat,jar}` | `product-info.json` `bootClassPathJarNames`; `modules\` | inside IDE |
| **Android project support** | `plugins\android\lib\android.jar` (70,733,766 B), `sdk-tools.jar` (50,731,337 B), `android-apk`, `design-tools` | file sizes; plugin dirs | inside IDE (Java plugin) |
| **Gradle integration (IDE side)** | `plugins\android\lib\android-gradle.jar` → `com/android/ide/gradle/model/builder/AndroidStudioToolingPlugin.class` + `META-INF/gradle-plugins/com.android.java.properties`; `plugins\gradle-plugin\lib\gradle-api-9.6.0.jar` (178,465,727 B), `gradle-tooling-proxy.jar` | `unzip -l` of the JARs, this pass | inside IDE — **Tooling API model builder**, not a CLI call |
| **Gradle integration (build side, external)** | Project's own wrapper: `D:\PROJECTS\FINGROW MOBILE\android\gradlew.bat` → `gradle-9.5.0-all.zip` | `gradle-wrapper.properties` | **external, per-project** — located |
| **Android SDK / build tools** | `C:\Users\<user>\AppData\Local\Android\Sdk` — `build-tools\{34.0.0,35.0.0,35.0.1,36.0.0}`, `platforms`, `ndk`, `cmake`, `cmdline-tools` | directory listing | **external** — located |
| **Device integration (IDE side)** | ADB protocol/proto JARs inside `plugins\android\lib` (`libadb-server-proto.jar`, `logcat-proto.jar`, `emulator_java_proto.jar`) per prior `RE/04` | prior pass, not re-listed today | inside IDE |
| **`adb.exe` (actual executable)** | `C:\Users\<user>\AppData\Local\Android\Sdk\platform-tools\adb.exe`, 8,485,016 B, dated 2025-07-26 | `ls -la` | **external — located** |
| **Emulator** | `…\Sdk\emulator\emulator.exe` | `ls` | **external — located** |
| **AVD definition** | `C:\Users\<user>\.android\avd\Pixel_10a` — `abi.type=x86_64`, `target=android-37.0` | `config.ini` | external state — located |
| **Native debugger** | `plugins\android-ndk\resources\lldb\bin\lldb-dap.exe` | `ls` | inside IDE (bundled) — located |
| **C/C++ language server** | `plugins\cidr-clangd\bin\clang\win\x64\bin\clangd.exe` per prior `RE/02` | prior pass | inside IDE |

**The distinction that matters:** finding `adb.exe` on disk is a stronger fact than reading
the string `adb` inside a plugin. Both were found here, but they establish different things —
the executable is real and runnable; the plugin reference only shows the IDE knows the name.
Conversely, `gradle-api-9.6.0.jar` being *shipped inside Studio* does not mean the IDE runs
Gradle itself: the project's `gradlew.bat` is still the thing that would execute a build.

---

## 4. Disk baseline

Method: `du -sh` and `du -sm *` at the installation root, counting every byte of the tree
(no exclusions), with the bundled runtime included.

| Measure | Value |
|---|---|
| Total installed IDE directory | **3.4 GB** (`du -sh`; ~3,414 MB summed across top-level entries) |
| `plugins\` (largest) | **2,528 MB** — 74% of the total |
| `lib\` (second) | **770 MB** |
| `jbr\` (third) | **99 MB** |
| `bin\` | 5 MB |
| `uninstall.exe` | 3 MB |
| `product-info.json` | 206 KB |

The bundled JBR **is inside** the 3.4 GB total (99 MB of it). The three largest top-level
entries — `plugins`, `lib`, `jbr` — account for ~3.4 GB of the whole, so essentially all of
the install is those three trees.

Heaviest individual artifacts observed while mapping: `gradle-api-9.6.0.jar` 178 MB,
`android.jar` 70.8 MB, `sdk-tools.jar` 50.7 MB, `lib\` 383 JARs.

**External locations, recorded separately (not included in the 3.4 GB):**

- Android SDK: `C:\Users\<user>\AppData\Local\Android\Sdk` — size not measured (the recursive
  scan exceeded the 5-minute budget; abandoned rather than re-run).
- Gradle user home: `C:\Users\<user>\.gradle` — present, size not measured.
- Studio caches/system: `C:\Users\<user>\AppData\Local\Google\AndroidStudio2026.2.2`
  (`caches`, `index`, `log`, `plugins`, …).
- Studio config: `C:\Users\<user>\AppData\Roaming\Google\AndroidStudio2026.2.2`
  (`options`, `plugins`, `bundled_plugins.txt`, …).
- AVDs: `C:\Users\<user>\.android\avd`.

**Disk headroom, measured now:** `D:` 59 GB free of 233 GB; `C:` 23 GB free of 233 GB.
This differs from the ~90 GB assumed in the brief, which matters for anything that wants to
duplicate or stage the SDK — prefer the in-place installation, as instructed.

---

## 5. Corrections to the earlier reports

| Earlier claim | What this install shows |
|---|---|
| SDK at `%LOCALAPPDATA%\Android\Sdk` (RE/04) | Correct in substance, but the profile is **`C:\Users\<user>`**, not `C:\Users\<user>`. The literal `%LOCALAPPDATA%` for the *interactive* shell here resolves to `C:\Users\<user>\AppData\Local`. |
| `3.32 GB` on disk (`PLAN.md`) | 3.4 GB measured today; `plugins\` alone is 2.5 GB. Same order, slightly larger. |
| AGP `9.5.2`, Gradle `9.6.0` API | Confirmed: `libagp-version.jar` `buildVersion = 9.5.2`; `plugins\gradle-plugin\lib\gradle-api-9.6.0.jar` present. |

---

## 6. Open questions

1. **Does the launcher actually take the JNI path, and which runtime did the last launch
   use?** The batch script and the product metadata both point at `jbr\`, but only a launch
   log or `IJ_LAUNCHER_DEBUG` would settle it. (Runtime evidence, deliberately out of scope.)
2. **Does Studio sync through the Gradle Tooling API only, or also fall back to invoking
   `gradlew`?** The Tooling API model builder is present and the wrapper files are present;
   which one runs for a given project is a runtime question.
3. **Which of the 77 plugin directories are actually active in this profile?**
   `%APPDATA%\…\bundled_plugins.txt` and `options\` exist, but the enabled/disabled set was
   not read, so any "effective feature surface" claim would be premature.

---

## 7. Recommendation for the first Rust prototype

**Build the first slice as an external-process driver: run the project's own
`gradlew.bat` and the SDK's `adb.exe`, and parse their output — do not embed a JVM and do
not reimplement the Tooling API.**

Why this observation supports it: the pieces the IDE needs for build and device work are
already standalone executables on this machine — `gradlew.bat` (with a pinned
`gradle-9.5.0-all.zip`) and `adb.exe` (8.4 MB, in `platform-tools`) — while the IDE-side
equivalents are large in-process Java artifacts (`gradle-api-9.6.0.jar` at 178 MB,
`android.jar` at 70.8 MB, `sdk-tools.jar` at 50.7 MB) sitting inside a 3.4 GB install.
Studio's value in that path comes from a Tooling API connection, not from being the only
way to run Gradle. A Rust shell that spawns those two processes gets scenario 3 (build) and
scenario 4 (install/launch) of the plan with no JVM resident, which is exactly the
resource win the project is for. If the Tooling API turns out to be required later (variant
model, richer sync), that becomes a measured, versioned addition rather than a day-one
dependency.
