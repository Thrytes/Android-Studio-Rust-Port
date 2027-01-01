# Gradle integration — progress

## State: shared Gradle helpers complete; plugin crate green

- **build script analysis** — `gradleparser` + `gradlestructure`: Groovy
  and Kotlin DSL assignments, namespace/compileSdk/applicationId, product
  flavors × build types variant matrix. Tests: groovy + kotlin DSL fixtures,
  variant matrix, settings file.
- **module/task discovery** — `gradletasks`: parses `gradlew tasks --all`
  output (heading + rule + `name - description` lines), case-insensitive
  `matching` filter. Tests: heading/task parsing, filter.
- **JDK resolution** — `gradlejdk`: precedence `org.gradle.java.home` →
  `JAVA_HOME` → wrapper pin (`javaHome`/`java.home`) → `PATH`. Tests: all three
  precedence levels.
- **toolchain selection** — `toolchain` (from `src/toolchain.rs`):
  `jvmToolchain(17)` / `JavaLanguageVersion.of(17)` declarations, `chosen`,
  `differs`, `describe`, `report`. Tests: kotlin jvmToolchain parse, java
  declarations, comments, dedupe.
- **offline invocations** — `gradleflags`: `--offline` first, extra flags
  before tasks, blank-task drop, offline-failure detection, missing
  cached artifacts, offline hint. Tests: offline flag order, failure
  detection.
- **Gradle home** — `gradlehome`: CLI > env > `gradle.user.home` > default,
  empty-value fall-through, `wrapper_dir`, `command`, `reported_home`. Tests:
  precedence, validation, `--gradle-user-home` default.
- **DSL completion** — `gradledsl`: `complete`, `context`, `word_prefix`,
  `is_build_script` with caching of suggestions. Tests: prefix filtering,
  plugin/dependencies context, sorting/dedupe.
- **build output** — `buildoutput`: Gradle task output → `Diagnostic`s
  (file/line/message), selection, summary, grouping. Tests: uri/plain/windows
  paths, severity parsing, sorting.
- Plugin crate (`rstudio-gradle-plugin`) builds and its 11 integration tests
  pass over the bundled fixtures.
- **Known gaps** — wrapper detection (`gradlew` presence + wrapper version)
  is exercised through `gradlehome` + `gradlejdk::wrapper_version` but the
  plugin does not spawn Gradle itself; build/sync integration, progress and
  cancellation remain host-side concerns. Diagnostics parsing covers the
  Gradle ``e:``` / `warning:` forms; other reporters are not modeled.

## Files

- `src/gradleparser.rs`, `src/gradlestructure.rs`, `src/gradledsl.rs`,
  `src/gradletasks.rs`, `src/gradlejdk.rs`, `src/toolchain.rs`,
  `src/gradleflags.rs`, `src/gradlehome.rs`, `src/buildoutput.rs`
  — canonical implementation (self-contained, no `crate::` refs)
- `native-toolchains/gradle/` — plugin crate (facade + fixtures + tests)
