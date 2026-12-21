# Feature gap: Tools & UI (Android Studio vs Rust Studio)

Reverse-engineering note for the tool-window, editor-UI and platform-service surface of Android Studio, compared against what Rust Studio already has.

Snapshot from the 2026-12 Android Studio inspection: the status column records the Rust Studio tree at that time, not the current product state. Current status lives in `FEATURES.md`, `HANDOFF.md` and `docs/WIRING-QUEUE.md`.

- **Android Studio inspected:** `G:\Android Studio` (found via `studio64.exe`), product `Android Studio`, build `AI-262.10968.63.2623.17128235` (`product-info.json`), 76 bundled plugins under `plugins/`.
- **Rust Studio inspected:** `D:\PROJECTS\ANDROID STUDIO RUST PORT` - `src/` module doc comments and exports, `src/lib.rs`, `src/studio.rs`, `src/gui.rs`, `FEATURES.md`.
- **Method:** read-only listing and inspection of the installed IDE's plugin directories, module descriptors and JAR entries (PowerShell + `System.IO.Compression`). No git commands were run and no existing file was modified; this note is the only new file.
- **Status legend:** `implemented` = a Rust module covers the feature end-to-end; `partial` = a module covers part of it (named in the cell); `missing` = no Rust module or UI evidence.

| Feature | Evidence | Rust Studio status (implemented / partial / missing) | Priority |
|---|---|---|---|
| Project & window · Welcome screen with open/new/import actions | `lib/intellij.platform.welcomeScreen.impl.jar` (`ProjectDetector`, `WelcomeScreenSettingsKt`); `plugins/android/lib/android.jar` → `com/android/tools/idea/welcome/` (124 classes) | implemented - `src/startup.rs` routes to a dedicated welcome screen in `src/gui.rs` | P0 |
| Project & window · New Project wizard with a template gallery | `plugins/android/resources/templates/android-project-templates.zip`; `android.jar` → `com/android/tools/idea/welcome/`; `plugins/Kotlin` → `intellij.kotlin.projectWizard.compose` | partial - `src/newproject.rs` generates one empty-activity app; no full template gallery | P0 |
| Project & window · Open an existing project | `lib/intellij.platform.welcomeScreen.impl.jar`; `plugins/gradle-plugin` (39 jars) | implemented - `Studio::request_project` / `load_project` in `src/studio.rs` | P0 |
| Project & window · Import project (Gradle, APK, Eclipse/legacy) | `plugins/gradle-plugin`; `android.jar` → `com/android/tools/idea/welcome/config/`; `plugins/android-apk` | missing - only plain project open is wired | P1 |
| Project & window · Sync project through the Gradle wrapper | `plugins/gradle-plugin`; `lib/intellij.platform.externalSystem.jar`; modules → `intellij.gradle.toolingExtension` | implemented - `src/sync.rs` + `src/build.rs`; documented in README | P0 |
| Project & window · Project tree pane | `artwork/toolWindowProject_AS.png`; `lib/intellij.platform.ide.favoritesTreeView.jar`; `android.jar` → `com/android/tools/idea/projectsystem` | implemented - project pane in `src/gui.rs`, tree scanning in `src/studio.rs` | P0 |
| Project & window · Multi-module project tree | `plugins/android/lib/android-project-system-gradle-models.jar`; modules → `intellij.gradle` | partial - `src/sync.rs` discovers modules; no cross-module dependency graph | P1 |
| Project & window · Build-variant discovery | `android.jar` → `com/android/tools/idea/gradle/structure/configurables/android/buildvariants/`; `plugins/android/lib/android-gradle.jar` | implemented - `src/sync.rs` variants, exercised by `fixtures/variants-app` | P0 |
| Project & window · Project Structure / settings dialog | `android.jar` → `.../configurables/BuildVariantsPerspectiveConfigurable`; `lib/intellij.platform.settings.local.jar` | missing - only editor settings and keymap dialogs exist | P2 |
| Project & window · Window layout with tool-window rail | `lib/intellij.platform.projectFrame.jar`; `lib/resources.jar` → `idea/ToolWindowManager.xml`; `artwork/toolWindowProject_AS.png` | implemented - Android-Studio-style toolbar/rail/panes in `src/gui.rs` | P0 |
| Project & window · Close project | `lib/intellij.platform.projectFrame.jar`; welcome-screen jars | implemented - `Studio::request_close_project` | P2 |
| Project & window · Recent-projects list on the welcome screen | `lib/intellij.platform.recentFiles.*.jar`; `intellij.platform.welcomeScreen.impl.jar` | missing - recent *files* exist (`src/recent_locations.rs`), no recent-projects list | P2 |
| Tool windows · Project tool window | `android.jar` → `com/android/tools/idea/projectsystem`; `intellij.platform.ide.favoritesTreeView.jar` | implemented - project pane + Android view tree with jump-to-declaration | P0 |
| Tool windows · Structure tool window | `plugins/platform-structureView-plugin` (5 jars); modules → `intellij.platform.structureView` | implemented - `src/structure.rs` and `src/jsonoutline.rs` | P0 |
| Tool windows · Build output tool window | `lib/intellij.platform.buildView.{backend,frontend}.jar` | implemented - build console in `src/gui.rs`, streaming in `src/build.rs` | P0 |
| Tool windows · Logcat tool window | `plugins/android/lib/logcat-proto.jar`; `android.jar` → `com/android/tools/idea/run/ShowLogcatListener` | implemented - `src/logcatfilter.rs` + logcat panel | P0 |
| Tool windows · Terminal tool window | `plugins/terminal` (8 jars); `lib/intellij.libraries.jediterm.ui.jar`; `lib/intellij.libraries.pty4j.jar` | partial - `src/terminal.rs` runs a shell; no multiple terminal tabs | P1 |
| Tool windows · Gradle tool window | `plugins/gradle-plugin` (39 jars); modules → `intellij.gradle` | partial - `src/gradletasks.rs` parses tasks; tasks shown in a dialog | P1 |
| Tool windows · Bookmarks tool window | `plugins/platform-bookmarks-plugin` (3 jars); modules → `intellij.platform.bookmarks` | partial - `src/numberedbookmarks.rs` + bookmarks dialog; no searchable panel | P2 |
| Tool windows · TODO tool window | `plugins/platform-todo-plugin` (4 jars); modules → `intellij.platform.todo` | partial - `Studio::scan_todos` and `todo_items_in`; no dedicated panel | P2 |
| Tool windows · Version Control tool window | `plugins/vcs-git` (8 jars); `lib/intellij.platform.vcs.log.impl.jar` | partial - `src/gitparse.rs` parses status for a VCS pane | P1 |
| Tool windows · Problems view | `lib/intellij.platform.problemsView.{backend,frontend,shared}.jar` | partial - build output + `src/stacktrace.rs`; no aggregated problems tree | P1 |
| Tool windows · Run tool window | `plugins/platform-execution-serviceView-plugin` (8 jars); `lib/intellij.platform.execution.*.jar` | partial - run configuration and Run button exist; no results tool window | P1 |
| Tool windows · Debug tool window | `lib/intellij.platform.debugger.*.jar`; `plugins/java` java debugger modules | partial - JDWP session model in `src/debugger.rs` / `src/jdwp.rs`; no full frames/variables UI | P1 |
| Tool windows · Device Explorer tool window | `android.jar` → `com/android/tools/idea/ddms`; `plugins/android/lib/libadblib-tools-proto.jar` | implemented - `src/adbfiles.rs` + device file pane | P1 |
| Tool windows · Database Inspector | `plugins/android/resources/app-inspection/database-inspector.jar`; `plugins/android/lib/database_inspector_java_proto.jar` | implemented - read-only SQLite parser `src/sqlitefile.rs` + inspector dialog | P2 |
| Tool windows · Profiler tool window | `android.jar` → `com/android/tools/idea/profilers` (221 classes); `plugins/android/lib/android-profilers.jar`; `perfetto-protos.jar` | partial - `src/profilerdata.rs` parses dumpsys output; no profiler UI | P1 |
| Tool windows · Event Log / Notifications tool window | `lib/intellij.platform.ide.impl.jar` → `com/intellij/ide/*Notification*` | missing | P2 |
| Tool windows · Favorites tool window | `lib/intellij.platform.ide.favoritesTreeView.jar` | missing | P3 |
| Tool windows · Search Everywhere | `lib/intellij.platform.searchEverywhere.{backend,frontend}.jar` | partial - command palette + Find in Files, not a unified search | P2 |
| Editor tabs & splits · Tabbed editor | `lib/intellij.platform.editor.*.jar`; `lib/intellij.platform.projectFrame.jar` | implemented - tab strip and per-tab documents in `src/gui.rs` / `src/studio.rs` | P0 |
| Editor tabs & splits · Close tab, close others, close all | platform editor actions (`intellij.platform.editor.ex.jar`) | implemented - `close_other_tabs`, `close_all_tabs`, `request_close_tab` | P1 |
| Editor tabs & splits · Reopen closed tab | platform recent editors; `plugins/platform-recentFiles-plugin` (4 jars) | implemented - `src/reopen.rs` + `reopen_closed_tab` | P1 |
| Editor tabs & splits · Recent-files switcher | `lib/intellij.platform.recentFiles.jar`; `plugins/platform-recentFiles-plugin` | partial - recent-files dialog exists; no Ctrl+Tab wheel with previews | P2 |
| Editor tabs & splits · Split editor (horizontal/vertical) | `lib/intellij.platform.ide.impl.jar` → `com/intellij/ide/actions/InteractiveSplitAction*`; `intellij.platform.editor.ex.jar` | missing | P2 |
| Editor tabs & splits · Pinned tabs | `lib/intellij.platform.editor.frontend.jar` | missing | P3 |
| Editor tabs & splits · Tab groups / move tab between groups | `lib/intellij.platform.editor.frontend.jar` | missing | P3 |
| Editor tabs & splits · Breadcrumbs / navigation bar | `plugins/platform-navbar-plugin` (5 jars); modules → `intellij.platform.navbar` | missing | P3 |
| Editor tabs & splits · Editor gutter (lines, folds, colors, blame) | `lib/intellij.platform.editor.frontend.jar` | implemented - gutter in `src/gui.rs` fed by `src/foldregions.rs`, `src/colormarker.rs`, `src/gitblame.rs` | P1 |
| Editor tabs & splits · Code folding | `lib/intellij.platform.editor.jar` | implemented - `src/foldregions.rs` | P2 |
| Editor tabs & splits · Bracket matching | `lib/intellij.platform.editor.jar` | implemented - `src/bracketmatch.rs` | P2 |
| Editor tabs & splits · Occurrence highlighting | `lib/intellij.platform.editor.jar` | implemented - `src/selectionhighlight.rs` | P2 |
| Editor tabs & splits · Multi-cursor editing | `lib/intellij.platform.editor.jar` | missing - listed as new in `FEATURES.md` 1.10 | P2 |
| Editor tabs & splits · Inlay hints | `lib/intellij.platform.editor.frontend.jar` | missing | P3 |
| Editor tabs & splits · Diff / compare view | `lib/intellij.platform.diff.{impl}.jar`; `lib/intellij.platform.util.diff.jar` | partial - `src/diff.rs` computes a line diff; no merge viewer | P1 |
| Editor tabs & splits · Markdown preview | `plugins/markdown` (16 jars); `intellij.markdown.*.jar` | implemented - `src/markdown.rs` + `src/markdownexport.rs` | P2 |
| Editor tabs & splits · Zen / distraction-free mode | `lib/intellij.platform.ide.impl.jar` | missing | P3 |
| Editor tabs & splits · Editor font size and zoom | `lib/intellij.platform.settings.local.jar`; editor jars | partial - font/preferences in `src/editorsettings.rs`; no zoom gesture | P2 |
| Terminals · Integrated terminal | `plugins/terminal` (8 jars); `jediterm` + `pty4j` libraries | partial - `src/terminal.rs` single shell process | P1 |
| Terminals · Multiple terminal tabs | `intellij.terminal.frontend.jar` | missing | P2 |
| Terminals · Split terminal pane | `intellij.terminal.frontend.jar` | missing | P3 |
| Terminals · Terminal command history | terminal frontend/backend jars | implemented - `src/terminalhistory.rs` | P2 |
| Terminals · Shell presets (PowerShell, CMD, Bash, WSL, ADB) | `intellij.terminal.backend.jar` → `WslProjectShellsDetector`; `plugins/sh-plugin` (7 jars) | partial - shell is spawned by `src/terminal.rs`; no preset picker | P2 |
| Terminals · Terminal theme and font settings | `intellij.terminal.frontend.jar` | missing | P3 |
| Terminals · Terminal completion and hyperlinks | `org/jetbrains/terminal/completion/*`; `.../backend/hyperlinks/*` | missing | P3 |
| Terminals · Gradle task runner UI | `plugins/gradle-plugin` | partial - `src/gradletasks.rs` parses tasks; dialog only | P1 |
| Terminals · Build-configuration presets | `lib/intellij.platform.execution.jar` | missing | P2 |
| Terminals · ADB shell command runner | `plugins/android/resources/android-cli/bin/android.exe`; `android.jar` → `com/android/tools/idea/ddms` | partial - `src/adb.rs` wraps adb; no command console/history | P2 |
| VCS · Git status and changed files | `plugins/vcs-git` (8 jars) | partial - `src/gitparse.rs` + `refresh_git_status` | P1 |
| VCS · Git blame annotations | `plugins/vcs-git`; git4idea annotation actions | implemented - `src/gitblame.rs` | P2 |
| VCS · Commit dialog | `plugins/vcs-git-commit-modal` (1 jar); `intellij.git.commit.modal` | missing | P1 |
| VCS · Stage / unstage hunks | `plugins/vcs-git` | missing | P1 |
| VCS · Branch manager | `plugins/vcs-git` | missing | P1 |
| VCS · Git log / history graph | `lib/intellij.platform.vcs.log.graph*.jar`; `intellij.platform.vcs.log.impl.jar` | partial - log/status parsing only | P1 |
| VCS · Stash management | `plugins/vcs-git` | missing | P2 |
| VCS · Merge conflict resolver | `plugins/vcs-git`; `lib/intellij.platform.vcs.dvcs.impl.jar` | missing | P2 |
| VCS · Rebase assistant | `plugins/vcs-git` → `git4idea/editor/GitRebaseEditorApp.class` | missing | P3 |
| VCS · Cherry-pick | `plugins/vcs-git` | missing | P3 |
| VCS · Push / pull / update | `plugins/vcs-git`; `.../frontend/UpdatePushQuickAction` | missing | P1 |
| VCS · Share project on GitHub | `plugins/vcs-github` → `com/intellij/vcs/github/git/share/GHShareProjectUtil` | missing | P3 |
| VCS · GitHub pull requests and issues | `plugins/vcs-github` → `graphql/fragment/pullRequest*.graphql`; `intellij.vcs.github.tracker.jar` | missing | P3 |
| VCS · GitLab and Mercurial integrations | `plugins/vcs-gitlab` (3 jars); `plugins/vcs-hg` (1 jar) | missing | P3 |
| VCS · Local History | `lib/intellij.platform.vcs.impl.jar`; `plugins/vcs-git` → `intellij.vcs.git.localHistory.xml` | missing - per-document undo only (`src/history.rs`) | P2 |
| Settings & keymaps · Settings dialog | `lib/intellij.platform.settings.local.jar` | partial - editor settings + keymap dialogs only | P1 |
| Settings & keymaps · Editor settings | `lib/intellij.platform.editor.jar` | implemented - `src/editorsettings.rs` | P1 |
| Settings & keymaps · Keymap editor | keymap jars under `plugins/keymap-*`; platform settings | implemented - `src/keymap.rs` + custom keymap dialog | P1 |
| Settings & keymaps · Preset keymaps (Eclipse, NetBeans, Visual Studio) | `plugins/keymap-eclipse`, `keymap-netbeans`, `keymap-visualStudio`; modules → `intellij.keymap.*` | missing | P3 |
| Settings & keymaps · Keymap import / export | `lib/intellij.platform.settings.local.jar` | partial - editable keymap model; no import/export evidence | P3 |
| Settings & keymaps · Gradle, JVM and proxy settings | `plugins/gradle-plugin`; `lib/intellij.platform.settings.local.jar` | missing | P2 |
| Settings & keymaps · Plugin settings pages | `lib/intellij.platform.pluginManager.*.jar` | missing | P3 |
| Settings & keymaps · Settings sync | `lib/intellij.settingsSync.core.jar` | missing | P3 |
| Settings & keymaps · Appearance settings | `lib/intellij.platform.ide.impl.jar` → `com/intellij/ide/ui/UITheme*` | partial - fixed dark theme; no appearance picker | P2 |
| Settings & keymaps · File encoding settings | `intellij.platform.editor.jar`; `plugins/editorconfig-plugin` | implemented - `src/encoding.rs` + status bar | P2 |
| Themes · Dark UI theme | `lib/intellij.platform.ide.impl.jar` → `UITheme`; `lib/resources.jar` | implemented - fixed dark visuals in `gui.rs::apply_theme` | P1 |
| Themes · Light UI theme | `.../UITheme`, `UIThemeBean` | missing | P2 |
| Themes · Editor color-scheme customization | editor jars; `resources.jar` color schemes | missing | P2 |
| Themes · UI theme bundles / theme plugins | `.../UIThemeBean`; plugin manager jars | missing | P3 |
| Themes · Android app theme editor | `android.jar` → `com/android/tools/idea/editors/theme/ThemeResolver` | missing | P2 |
| Themes · Night-mode layout preview | `android.jar` → `.../editors/theme/ResolutionUtils` | missing | P3 |
| Themes · High-contrast theme | `.../UITheme`; accessibility state collector | missing | P2 |
| Resource manager · Resource Manager tool window | `android.jar` → `com/android/tools/idea/ui/resourcemanager/` (487 classes) | missing | P2 |
| Resource manager · Resource creation wizard | `android.jar` → `ui/resourcemanager`; `templates/android-project-templates.zip` | partial - New File dialog templates in `src/filetemplate.rs` | P2 |
| Resource manager · String resources editor | `android.jar` → `com/android/tools/idea/editors/strings/StringResourceEditor` (107 classes) | partial - strings edited as plain XML | P2 |
| Resource manager · Vector drawable preview | `plugins/compose-ide-plugin` → `resources/vectorDrawable/preview/`; `plugins/design-tools` | missing | P3 |
| Resource manager · Image asset / launcher-icon wizard | `android.jar` → `ui/resourcemanager`; `plugins/android/lib/artwork.jar` | missing | P3 |
| Resource manager · Resource shrinker / optimizer | `plugins/android/lib/r8.jar`; `plugins/android/lib/android-gradle.jar` | missing | P3 |
| Resource manager · Resource merge viewer | `plugins/android/lib/libbinary-resources.jar`; `plugins/android/lib/manifest-merger.jar` | missing | P3 |
| Resource manager · Resource reference navigation | `android.jar` → `ui/resourcemanager`; `src/studio.rs` → `open_resource_reference` | implemented - jump to resource declaration | P1 |
| Resource manager · Variant-aware resource resolution | `plugins/android/lib/android-gradle.jar`; `ui/resourcemanager` | implemented - `src/resources.rs` | P1 |
| Theme editor · Theme / style editor UI | `android.jar` → `com/android/tools/idea/editors/theme/` (6 classes) | missing | P2 |
| Theme editor · Color resource picker | `android.jar` → theme editor; `plugins/android/lib/artwork.jar` | partial - gutter color markers in `src/colormarker.rs` | P3 |
| Theme editor · Style hierarchy preview | `android.jar` → `editors/theme/ThemeResolver` | missing | P3 |
| Theme editor · Theme attribute completion | `lib/intellij.xml.*.jar`; theme classes | missing | P3 |
| Layout editor · XML layout source editing | `lib/intellij.xml.*.jar`; `intellij.xml.emmet.jar` | implemented - XML editing + `src/xmlformat.rs` | P0 |
| Layout editor · Static layout preview | `plugins/design-tools` (`layoutlib.jar`, `design-tools.jar`) | partial - `src/layout_preview.rs` flattens an XML subset into boxes | P1 |
| Layout editor · Design canvas with drag-and-drop | `plugins/design-tools` → `com/android/tools/idea/uibuilder` | missing | P2 |
| Layout editor · Component palette | `plugins/design-tools` → `uibuilder` | missing | P2 |
| Layout editor · Constraint editor | `plugins/design-tools` → `handlers/constraint/ConstraintPlaceholder` | missing | P2 |
| Layout editor · Attributes panel | `plugins/design-tools` → `uibuilder` | partial - `src/layout_props.rs` | P2 |
| Layout editor · Selection model across source/design/blueprint | `android.jar` → `com/android/tools/idea/ui/designer/EditorDesignSurface` | implemented - `src/layout_editor.rs` | P2 |
| Layout editor · Zoom, pan and grid snapping | `plugins/design-tools` → `uibuilder` | missing | P3 |
| Layout editor · Multi-device / multi-screen preview | `plugins/design-tools`; `device-art-resources` | missing | P3 |
| Layout editor · Theme preview toggle | `plugins/design-tools` → `uibuilder` | missing | P3 |
| Layout editor · Accessibility preview | `android.jar` → `lint/inspections/AndroidLintAccessibility*` | missing | P2 |
| Layout editor · Animation preview | `plugins/android/lib/ui-animation-tooling-internal.jar` | missing | P3 |
| Layout editor · Lint overlay on design surface | `plugins/android/lib/lint-ide.jar` | missing | P3 |
| Layout editor · Resource linking in layouts | `android.jar` → `ui/resourcemanager`; `src/resources.rs` | partial - resource resolution exists, attribute linking is limited | P2 |
| Compose preview · Compose preview rendering | `plugins/design-tools` → `com/android/tools/idea/compose/ComposePreviewElementsModel`; `plugins/compose-ide-plugin` | missing - no Compose module; `layout_preview.rs` is XML only | P2 |
| Compose preview · Preview annotation picker / gutter icon | `plugins/android-compose-ide-plugin` → `ComposeCreatePreviewActionK2`; `intentions/.../ComposeCreatePreviewAction*` | missing | P2 |
| Compose preview · Interactive preview | `plugins/design-tools` compose preview classes | missing | P3 |
| Compose preview · Multi-preview grid | `plugins/design-tools` compose preview classes | missing | P3 |
| Compose preview · Navigate from preview to source | `plugins/design-tools` → `compose/preview/navigation/ComposePreviewNavigationHandler` | missing | P3 |
| Compose preview · Compose vector/resource preview | `plugins/compose-ide-plugin` → `resources/vectorDrawable/preview/` | missing | P3 |
| Navigation editor · Navigation graph editor | `plugins/design-tools` → `com/android/tools/idea/naveditor/` | missing | P3 |
| Navigation editor · Safe Args generation | `plugins/design-tools` → `naveditor/` | missing | P3 |
| Navigation editor · Deep-link extraction | `plugins/app-link-assistant-ai`; `android.jar` → nav editor | partial - `src/applinks.rs` extracts deep links from the manifest | P2 |
| Navigation editor · Nav graph XML validation | `plugins/design-tools` → `naveditor/`; XML tools | missing | P3 |
| Navigation editor · Destination preview | `plugins/design-tools` → `naveditor/` | missing | P3 |
| Translation editor · Translation editor table | `plugins/java-i18n`; `android.jar` → `editors/strings/` | missing | P3 |
| Translation editor · Missing / extra translation detection | `android.jar` → `AndroidLintMissingTranslationInspection`, `AndroidLintExtraTranslationInspection` | missing | P3 |
| Translation editor · i18n lint | `android.jar` → `AndroidLintSetTextI18nInspection`; `intellij.kotlin.i18n` | missing | P3 |
| Translation editor · Hardcoded string extraction | `plugins/java-i18n` → `com/intellij/codeInspection/i18n/AbstractI18nizeQuickFix` | missing | P3 |
| Translation editor · Locale file management | `plugins/java-i18n`; `android.jar` → `ui/resourcemanager` | partial - `src/resources.rs` resolves locale resource dirs | P3 |
| Manifest editor · Manifest text editing | `lib/intellij.xml.*.jar` | implemented - XML editor with `src/xmlformat.rs` | P0 |
| Manifest editor · Structured manifest editor | `android.jar` → `com/android/tools/idea/manifest/ManifestClassToken` | partial - `src/manifesteditor.rs` | P2 |
| Manifest editor · Merged-manifest viewer | `plugins/android/lib/manifest-merger.jar` | missing | P2 |
| Manifest editor · Permission picker and completion | `android.jar` → assistant `RecipeUtils.parseManifestForPermissions` | missing | P2 |
| Manifest editor · Deep-link assistant | `plugins/app-link-assistant-ai`; `src/applinks.rs` | partial - deep links parsed and edited as XML | P2 |
| Manifest editor · Manifest-merger error navigation | `manifest-merger.jar`; build view jars | missing | P2 |
| APK analyzer · APK entry listing | `android.jar` → `com/android/tools/idea/apk/viewer/` (114 classes) | implemented - `src/apkentries.rs` reads the ZIP central directory | P1 |
| APK analyzer · APK manifest viewer | `android.jar` → `apk/viewer/AndroidApplicationInfoProvider` | partial - `src/applinks.rs` parses manifest XML | P1 |
| APK analyzer · DEX class/method browser | `plugins/smali` → `smali-dexlib2`; `plugins/java-decompiler` | missing | P2 |
| APK analyzer · Resource table viewer | `android.jar` → `apk/viewer`; `plugins/android/lib/libbinary-resources.jar` | missing | P2 |
| APK analyzer · APK size and comparison analysis | `android.jar` → `apk/viewer` | missing | P3 |
| APK analyzer · Share / install APK | `android.jar` → `apk/viewer` + ddms; `src/apkshare.rs` | implemented - LAN share plus adb install | P2 |
| APK analyzer · Build and assemble APK | `plugins/gradle-plugin`; `plugins/android/lib/r8.jar` | implemented - `src/build.rs`, `src/apk.rs`, `rstudio run` | P0 |
| APK analyzer · APK signing | `plugins/gradle-plugin`; SDK build tools | missing - relies on Gradle debug signing | P3 |
| Dependency analysis · Gradle dependency tree | `plugins/gradle-plugin`; `plugins/gradle-java-plugin` (10 jars) | implemented - `src/depsanalyzer.rs` parses `gradlew :app:dependencies` | P1 |
| Dependency analysis · Version-conflict detection | `android.jar` → `GradleDependencyCompatibilityAnalyzer` | implemented - `src/depsanalyzer.rs` finds conflicts | P1 |
| Dependency analysis · Dependency graph visualization | `plugins/gradle-plugin`; modules → `intellij.gradle` | missing | P2 |
| Dependency analysis · One-click conflict fix | `android.jar` → `GradleDependencyCompatibilityAnalyzer` | partial - conflicts are detected, not fixed | P2 |
| Dependency analysis · Repository artifact search | `plugins/repository-search` (5 jars); `plugins/java-aetherDependencyResolver-plugin` (17 jars) | missing | P3 |
| Build variants · Variant discovery | `android.jar` → `.../configurables/android/buildvariants/` | implemented - `src/sync.rs` | P0 |
| Build variants · Variant selector UI | `android.jar` → `BuildVariantsPerspectiveConfigurable` | partial - active variant exposed in the toolbar | P1 |
| Build variants · Per-variant resource resolution | `plugins/android/lib/android-gradle.jar` | implemented - `src/resources.rs` | P1 |
| Build variants · Build-type / flavor matrix editor | `android.jar` → gradle structure configurables | missing | P2 |
| Build variants · Clickable build-output errors | `lib/intellij.platform.buildView.*.jar` | partial - build output is shown; Gradle error links are not parsed | P1 |
| Device manager · Device list | `android.jar` → `com/android/tools/idea/devicemanagerv2/` (236 classes) | implemented - `src/devices.rs`, `src/adb.rs` | P0 |
| Device manager · Emulator launch | `android.jar` → `com/android/tools/idea/avdmanager/` (124 classes); `emulator_java_proto.jar` | implemented - `src/emulator.rs` | P1 |
| Device manager · AVD definition parsing | `android.jar` → `avdmanager/` | implemented - `src/avd.rs` (config.ini, hardware profiles) | P1 |
| Device manager · AVD creation wizard | `android.jar` → `avd/AddDeviceWizard` | implemented - `Studio::open_avd_wizard` / `create_avd` + `src/avd.rs` | P2 |
| Device manager · AVD snapshot management | `android.jar` → `avdmanager/` | missing | P3 |
| Device manager · Logcat streaming and filtering | `plugins/android/lib/logcat-proto.jar` | implemented - `src/logcatfilter.rs` | P0 |
| Device manager · Device file explorer | `android.jar` → ddms; `libadblib-tools-proto.jar` | implemented - `src/adbfiles.rs` | P1 |
| Device manager · Push / pull files | `android.jar` → ddms/adblib | implemented - `src/adbfiles.rs` path handling + adb push/pull | P1 |
| Device manager · Screenshot capture | `android.jar` → `com/android/tools/idea/ui/screenrecording/EmulatorConsoleRecordingProvider` | implemented - `src/capture.rs` | P1 |
| Device manager · Screen recording | same screen-recording classes | implemented - `src/capture.rs` | P2 |
| Device manager · Live device mirror | `plugins/android/resources/screen-sharing-agent/`; ffmpeg jars in `plugins/android/lib` | implemented - `src/device_stream.rs`, `src/video_decode.rs`, `src/mirror.rs` | P1 |
| Device manager · Touch / keyboard forwarding | `android.jar` → adb input classes | implemented - `src/device_input.rs` | P1 |
| Device manager · Wireless debugging pairing | `android.jar` → `com/android/tools/idea/adb/wireless/` (453 matches) | implemented - `src/wireless.rs`, `src/connect.rs`, QR pairing in `studio.rs` | P1 |
| Device manager · Multi-device deploy | `plugins/android/lib/deploy_java_proto.jar`; run classes | missing | P2 |
| Device manager · Device quick actions | `android.jar` → `devicemanagerv2/ActionButtonsPanel` | partial - run, screenshot, files, mirror exist as separate actions | P2 |
| Device manager · ADB shell runner | `resources/android-cli/bin/android.exe`; ddms | partial - `src/adb.rs` command wrapper only | P2 |
| Device manager · Run app on device | `android.jar` → `com/android/tools/idea/run/` (768 classes) | implemented - `src/main.rs` build → install → launch | P0 |
| Device manager · Debug app on device | `intellij.platform.debugger.*.jar`; `src/jdwp_transport.rs` | partial - JDWP transport and session model; limited UI | P1 |
| Device manager · Deploy APK | `deploy_java_proto.jar`; `run/` | implemented - `src/adb.rs` + `src/apk.rs` | P0 |
| Device manager · On-device profiler | `plugins/android/lib/android-profilers.jar`; `perfetto-protos.jar` | partial - `src/profilerdata.rs` parses dumpsys only | P1 |
| Firebase / Google services · Firebase Assistant | `plugins/firebase` (7 jars) → `com/google/services/firebase/FirebaseLoginFeature` | missing | P3 |
| Firebase / Google services · google-services.json editor | `plugins/firebase` → `FirebaseProjectClient`, `FirebaseProject` | missing | P3 |
| Firebase / Google services · Crashlytics integration | `plugins/firebase` → `com/google/firebase/crashlytics/v1main/*` | missing | P3 |
| Firebase / Google services · App Distribution | `plugins/firebase` | missing | P3 |
| Firebase / Google services · Play services dependency helper | `plugins/firebase`; `plugins/gradle-plugin` | missing | P3 |
| Firebase / Google services · Google Cloud / Cloud Code tools | `plugins/gemini`; Google API client jars in `plugins/android/lib` | missing | P3 |
| AI assistants · Gemini code completion | `plugins/gemini` (32 jars) → `com/android/studio/ml/GeminiInStudio` | missing | P2 |
| AI assistants · AI chat assistant panel | `plugins/gemini` → `com/google/android/studio/jetski/modelapi/ChatMessage` | missing | P2 |
| AI assistants · Agent mode | `plugins/gemini` → `andromeda/AgentLog`, `antigravity/localharness/SubagentsConfig` | missing | P3 |
| AI assistants · AI quick fixes and code actions | `plugins/gemini` → `com/google/gca/aicode/SuggestionInteraction` | missing | P3 |
| AI assistants · AI commit messages | `plugins/gemini`; vcs-git-commit-modal | missing | P3 |
| AI assistants · AI test generation | `plugins/gemini`; test runner jars | missing | P3 |
| AI assistants · AI documentation | `plugins/gemini`; `plugins/grazie` (8 jars) | missing | P3 |
| AI assistants · Grazie grammar and spelling | `plugins/grazie` → `intellij.grazie.core.jar` | missing | P3 |
| AI assistants · ML completion ranking | `plugins/completionMlRanking` (1 jar); modules → `com.intellij.completion.ml.ranking` | missing | P3 |
| AI assistants · Language-server code completion (baseline) | `plugins/Kotlin` (82 jars); `lib/intellij.platform.lsp.jar` | implemented - `src/lsp.rs`, `src/kotlin_lsp.rs` | P0 |
| Plugin system · Plugin manager UI | `lib/intellij.platform.pluginManager.{backend,frontend,shared}.jar` | missing | P3 |
| Plugin system · Marketplace browse / install | plugin-manager jars; `plugins/` (76 bundled plugins) | missing | P3 |
| Plugin system · Enable / disable plugins | plugin-manager jars; `bin/brokenPlugins.db` | missing | P3 |
| Plugin system · Third-party extension API | plugin-manager jars; `META-INF/*.xml` descriptors in every plugin jar | missing - Rust Studio modules are compiled in | P3 |
| Plugin system · Bundled language plugins | `plugins/Kotlin`, `plugins/json`, `plugins/yaml`, `plugins/toml`, `plugins/markdown`, `plugins/properties`, `plugins/textmate-plugin`, `plugins/mermaid` | partial - built-in highlighting for common formats via `src/highlight.rs` plus Kotlin LSP | P1 |
| Plugin system · Plugin update management | plugin-manager jars | missing | P3 |
| Welcome screen · SDK location setup | `android.jar` → `welcome/install/SdkManagerProgressIndicatorIntegration`; `plugins/android/lib/sdk-tools.jar`; `repository.jar` | missing - `src/sdk.rs` only discovers an existing SDK | P2 |
| Welcome screen · Learn / what's-new links | `plugins/android/lib/whats-new-content.jar`; welcome-screen resources | missing | P3 |
| Welcome screen · Automatic project detection | `intellij.platform.welcomeScreen.impl.jar` → `ProjectDetector` | missing - a directory is opened only on request | P3 |
| Notifications · IDE balloon notifications | `lib/intellij.platform.ide.impl.jar` → `com/intellij/ide/*Notification*` | missing | P2 |
| Notifications · Background task progress | `lib/intellij.platform.progress.backend.jar` | partial - build output streams; no progress UI | P2 |
| Notifications · Event Log | `ide.impl.jar` notification classes; `intellij.platform.statistics.*.jar` | missing | P3 |
| Notifications · Update-available notifications | plugin-manager jars; `intellij.platform.ide.core.jar` | missing | P3 |
| Notifications · Error/problem banners | `lib/intellij.platform.buildView.frontend.jar` | partial - build-failure banner in the editor area | P2 |
| Testing UI · Test runner tool window | `plugins/platform-testRunner-plugin` (3 jars); `intellij.platform.testRunner.jar` | missing | P2 |
| Testing UI · Test results tree with stack traces | test-runner jars; `plugins/java` test framework | missing | P2 |
| Testing UI · Re-run failed tests | test-runner jars | missing | P2 |
| Testing UI · Coverage tool window | `plugins/java-coverage` (6 jars); `intellij.platform.coverage.jar`; `coverage-report.jar` | partial - `src/coverage.rs` parses JaCoCo XML | P1 |
| Testing UI · Unit-test generation | `plugins/java` → `intellij.java.testFramework` | missing | P3 |
| Testing UI · JUnit / TestNG integration | `plugins/junit` (4 jars); `plugins/testng` (4 jars) | missing | P2 |
| Testing UI · Instrumented-test recording | `plugins/test-recorder` (4 jars) → `com/google/gct/testrecorder` | missing | P3 |
| Testing UI · Run Gradle test tasks | `plugins/gradle-plugin` | partial - `src/build.rs` can run any Gradle task | P2 |
| Testing UI · Screenshot testing | `plugins/android/lib/android-screenshot-testing.jar` | missing | P3 |
| Accessibility · Screen-reader / accessibility tree | `lib/intellij.platform.ide.impl.jar` → `com/intellij/accessibility/AccessibilityToolsStateCollector` | missing - no accessibility feature enabled in `eframe` | P1 |
| Accessibility · Keyboard navigation | platform keymap/actions; `plugins/keymap-*` | partial - `src/keymap.rs` covers shortcuts, not focus traversal | P2 |
| Accessibility · High-contrast theme | `.../UITheme`; accessibility collector | missing | P2 |
| Accessibility · UI and font scaling | `.../UIThemeBean`; editor settings | partial - font settings in `src/editorsettings.rs` | P2 |
| Accessibility · Layout accessibility preview | `android.jar` → `lint/inspections/AndroidLintAccessibility*` (40 classes) | missing | P2 |
| Accessibility · Accessibility lint for app code | `android.jar` → `AndroidLintClickableViewAccessibilityInspection` and siblings | missing | P2 |

## Summary

| Area | Rows |
|---|---|
| Project & window management | 12 |
| Tool windows | 18 |
| Editor tabs & splits | 18 |
| Terminals | 10 |
| VCS (Git, GitHub, GitLab, Mercurial) | 15 |
| Settings & keymaps | 10 |
| Themes | 7 |
| Resource manager | 9 |
| Theme editor | 4 |
| Layout editor / designer | 14 |
| Compose preview | 6 |
| Navigation editor | 5 |
| Translation editor | 5 |
| Manifest editor | 6 |
| APK analyzer | 8 |
| Dependency analysis | 5 |
| Build variants | 5 |
| Device manager / AVD / wireless | 20 |
| Firebase / Google services | 6 |
| AI assistants | 10 |
| Plugin system | 6 |
| Welcome screen extras | 3 |
| Notifications | 5 |
| Testing UI | 9 |
| Accessibility | 6 |
| **Total** | **222** |

Status split across all rows: **54 implemented**, **49 partial**, **119 missing** (see the table for the per-feature reasons).

The largest evidenced gaps in the tools/UI surface are the Android design tools (Compose preview, navigation editor, theme/translation editors), the marketplace/plugin infrastructure, Firebase and Gemini assistants, and the test-runner/accessibility UI. The strongest Rust Studio coverage is in device control (20 device rows: mirroring, logcat, files, screenshots, AVD and wireless pairing), project sync/variants, the editor core, and the Gradle build/APK path.
