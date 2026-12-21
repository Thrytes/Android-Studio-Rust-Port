# Day 11 — Android Studio deep inspection: what the installed IDE actually contains

Date: 2026-12-07
Reference install: `D:\MISC INSTALLS\Android Studio`
Build: `AI-262.10968.63.2622.16975389`, product `Android Studio 2026.2.2`
Deliverable: analysis only. No source file of the Rust port was changed by this pass.

This document extends `docs/re/android-studio-rea-report.md` (an earlier local
report, not present in this checkout). That earlier report
described an REA inventory of two artifacts. This pass could not use REA (see
§2) and instead measured the whole installation directly, including the default
keymap, the action registry and selected class signatures. Where the two reports
disagree on scale, the numbers here are the measured ones: 1,096 JARs,
550,600 class entries, 4,876,196 declared methods.

---

## 1. What was asked, and what "every function" can mean

The request was to reverse engineer every function in the installed Android
Studio, write down what was learned, compare it with this Rust port and produce
a plan — without coding.

A complete per-method account is not possible in one session:

- The install declares **4,876,196 methods** across **550,600 class entries**.
  Reading even one line per method is a multi-gigabyte document.
- A large share of those methods is generated code, not behaviour: protobuf
  `parseFrom` (~58k), `mergeFrom` (~51k), `getDefaultInstanceForType` (~34k),
  `newBuilderForType` (~27k), Kotlin `$$$reportNull$$$0` null-check shims
  (~38k), plus `<init>` (~597k), getters/setters and synthetic bridges.
- The IDE is a platform plus **77 plugin modules**; most of its behaviour is
  wired through extension points, not through a single call graph.

So this pass did three things instead, in descending order of confidence:

1. **Complete inventory** of every JAR, class entry, declared method, registered
   action ID and declared key binding in the installation (mechanical, exact).
2. **Signature-level dumps** of the classes that implement the workflows this
   port already ships: project view, search, find/replace, go-to-declaration,
   new project, editor tabs, run/build, logcat, Gradle sync.
3. **Call-surface reconstruction** from those signatures: what a subsystem can
   do, which options it exposes, and which contracts it honours. Method bodies
   were not decompiled, so algorithm-level claims are marked as inferred.

Everything below is evidence from the installed build, not from documentation
or memory of Android Studio.

---

## 2. Tooling, and why REA was not used

REA is installed on this machine (`rea@6.7.0`, `D:\npm-global\rea`), but it was
not usable for this target in this session:

- `rea doctor` reported `healthy: false`, `clients: []`, `providers: []`.
  Ghidra, Hopper, IDA, jadx and Kuna were all unconfigured.
- `rea analyze` on a shipped JAR returned
  `capability_unavailable / unsupported_provider` with the message that it
  imports executable targets, not archive targets.
- No REA MCP tools were registered in this session, so there was no
  `inspect_artifact` / `decompile_jeb_item` path either.

The working replacement was direct inspection, all read-only:

| Tool | Use |
| --- | --- |
| Python `zipfile` | enumerate JAR entries, count classes and methods, parse plugin XML |
| `javap -p` (JDK 21) | class signatures, fields, method names, inheritance |
| `unzip -p` | extract `META-INF/AndroidStudioPlugin.xml` and `keymaps/$default.xml` |
| `grep`/`rg` | action IDs, shortcut entries, package prefixes |

Scripts and dumps left in the temp folder for reproduction:

- `C:\Users\<user>\AppData\Local\Temp\as_re_scan.py` → `as_re.json`, log `/tmp/as_scan.log`
- `C:\Users\<user>\AppData\Local\Temp\as_actions.py` → log `/tmp/as_actions.log`
- `C:\Users\<user>\AppData\Local\Temp\as_classes.py` → `as_classes.txt`
- `C:\Users\<user>\AppData\Local\Temp\as_default_keymap.xml` (extracted keymap)

Confidence legend used throughout:

- **Measured** — counted or read directly from the install.
- **Signature** — method/field names and types from `javap`; behaviour inferred.
- **Inferred** — a conclusion from names/structure; not executed.

---

## 3. Installation identity and shape

Measured from `product-info.json` and the directory tree:

| Property | Value |
| --- | --- |
| Product | Android Studio 2026.2.2 |
| Build | `AI-262.10968.63.2622.16975389` |
| Data directory name | `AndroidStudio2026.2.2` |
| Minimum Java | 25 (bundled JBR is JDK 25) |
| JAR files on disk | **1,098** (1,096 readable and scanned) |
| Class entries | **550,600** |
| Declared methods | **4,876,196** |
| Registered action IDs | **2,816** |
| Default-keymap actions / keystrokes | **425** actions, **447** keystrokes (**319** unique) |
| Plugin modules | **77** |

Largest modules by class / method / action count:

| Module | Classes | Methods | Actions |
| --- | ---: | ---: | ---: |
| `plugins/android/lib/android.jar` | 78,738 | 1,052,897 | 236 |
| `plugins/Kotlin/lib/*` | 90,196 | 736,099 | 43 |
| `plugins/gemini/lib/*` | 57,664 | 579,643 | 66 |
| `plugins/gradle-plugin/lib/*` | 50,861 | 363,930 | 12 |
| `plugins/design-tools/lib/*` | 32,570 | 282,658 | 29 |
| `plugins/java/lib/*` | 20,233 | 161,351 | 165 |
| `lib/intellij.platform.ide.impl.jar` | 14,402 | 100,378 | — |

Top action-ID prefixes show where the IDE's user-visible verbs live:

| Prefix | Actions |
| --- | ---: |
| `CIDR` | 106 |
| `Git` | 105 |
| `Android` | 99 |
| `Vcs` | 90 |
| `Console` | 81 |
| `android` | 60 |
| `Terminal` | 58 |
| `Debugger` | 52 |

**Read this correctly:** method totals are an inventory, not a behaviour count.
`com.android.tools.idea.gradle.project` alone is 1,310 classes, but that package
is mostly model/DTO code. The user-facing surface is better measured by the
2,816 action IDs and the 190 unique key bindings.

### 3.1 Package concentration inside the Android plugin

Measured class counts under `com/android/tools/idea/` in `android.jar`:

| Package | Classes |
| --- | ---: |
| `gradle/project` | 1,310 |
| `gradle/structure` | 1,022 |
| `lint/inspections` | 464 |
| `ui/resourcemanager` | 463 |
| `streaming/emulator` | 395 |
| `device/explorer` | 381 |
| `appinspection/inspectors` | 344 |
| `lang/androidSql` | 338 |
| `run/deployment` | 334 |
| `testartifacts/instrumented` | 310 |
| `streaming/device` | 310 |
| `layoutinspector/pipeline` | 260 |
| `insights/ui` | 254 |
| `gradle/dsl` | 237 |
| `npw/assetstudio` | 158 |
| `adb/wireless` | 152 |
| `logcat/*` (14 subpackages) | ~150 |

`gradle/project/sync` alone contains **546 classes**. This is the real centre of
gravity of the product: the Gradle model is bigger than the editor UI.

---

## 4. The default keymap is a contract, and it is readable

Keymaps ship in `lib/intellij.platform.ide.impl.jar`:

- `keymaps/$default.xml` (46,553 bytes) — the parent keymap.
- `keymaps/Default for XWin.xml` — Windows deltas with `parent="$default"`.
- `keymaps/Default for GNOME.xml`, `Default for KDE.xml` — Linux deltas.
- `idea/DefaultKeymap.xml` is only a history marker; the real data is in
  `keymaps/`.

Measured in `keymaps/$default.xml`: 425 actions and 447 keyboard-shortcut
entries (319 distinct keystrokes), before the Windows delta keymap is applied.
The earlier whole-install scan reported 399 keystroke entries, which is a
subset; the per-keymap count above is the accurate one.

Measured default bindings for the workflows this port implements:

| Action | Default binding |
| --- | --- |
| `SearchEverywhere` | double `Shift` (`keyboard-gesture-shortcut keystroke="shift SHIFT" modifier="dblClick"`) |
| `FindInPath` (find in files) | `Ctrl+Shift+F` |
| `ReplaceInPath` | `Ctrl+Shift+R` |
| `GotoFile` | `Ctrl+Shift+N` |
| `GotoClass` | `Ctrl+N` |
| `GotoSymbol` | `Ctrl+Shift+Alt+N` |
| `GotoDeclaration` | `Ctrl+B` |
| `GotoLine` | `Ctrl+G` |
| `RecentFiles` | `Ctrl+E` |
| `FileStructurePopup` | `Ctrl+F12` |
| `NextEditorTab` | `Alt+Shift+Right` |
| `PreviousEditorTab` | `Alt+Shift+Left` |
| `CloseContent` | `Ctrl+F4` |
| `SaveAll` | `Ctrl+S` |

The port already matches `Ctrl+Shift+N`, `Ctrl+Shift+F`, `Ctrl+F`, `Ctrl+F12`,
`Ctrl+E`, `Ctrl+B`, `Ctrl+W`-as-close (Android Studio uses `Ctrl+F4` for
`CloseContent`, while `Ctrl+W` is editor selection), `Alt+Shift+Arrow` for move
line (Android Studio uses that for tab switching), and `Shift+F10` for Run.

The interesting divergences are therefore **behaviour**, not keys:

- `Ctrl+N`, `Ctrl+Shift+Alt+N`, `Ctrl+G` and double-`Shift` have no port command.
- `Ctrl+F4` does not close a tab in the port; `Ctrl+W` does.
- `Alt+Shift+Up/Down` moves lines in the port; Android Studio uses
  `Ctrl+Shift+Up/Down` (or `Alt+Shift+Up/Down` in some keymaps) and reserves
  `Alt+Shift+Left/Right` for tab traversal.

No product branding decision is changed by this document; the reference is
named only for engineering comparison.

---

## 5. Subsystem findings

### 5.1 Project view: panes, not a tree widget

The project view is a **pane container**. `ProjectViewImpl` (118 members) keeps:

- `Map<String, AbstractProjectViewPane> idToPane`, plus `uninitializedPanes`;
- `currentViewId` / `currentViewSubId` and `savedPaneId` / `savedPaneSubId`;
- one `SelectInTarget` per pane, sorted by weight;
- a persisted `ProjectViewState` and per-pane XML state;
- **20 option objects**, including `abbreviatePackageNames`,
  `autoscrollFromSource`, `autoscrollToSource`, `openDirectoriesWithSingleClick`,
  `openInPreviewTab`, `compactDirectories`, `flattenModules`, `flattenPackages`,
  `foldersAlwaysOnTop`, `showScratchesAndConsoles`, `hideEmptyMiddlePackages`,
  `manualOrder`, `showExcludedFiles`, `showLibraryContents`, `showMembers`,
  `showModules`, `showVisibilityIcons`.

Key methods (signature): `addProjectPane`, `removeProjectPane`, `showPane`,
`loadPanes`, `setupImpl`, `changeView(String[, String])`, `select`,
`selectPsiElement`, `getSelectInTarget`, `loadState` / `getState`.

`AbstractProjectViewPane` defines the contract every view implements:

- identity: `getTitle()`, `getIcon()`, `getId()`, `getSubId()` / `getSubIds()`,
  `getWeight()`, `isInitiallyVisible()`, `isDefaultPane(Project)`;
- content: `createComponent()`, `getTreeStructure()`, `updateFromRoot(boolean)`,
  `select(Object, VirtualFile, boolean)`, `createSelectInTarget()`;
- capabilities as **explicit flags**: `supportsAbbreviatePackageNames`,
  `supportsCompactDirectories`, `supportsFlattenModules`,
  `supportsFoldersAlwaysOnTop`, `supportsHideEmptyMiddlePackages`,
  `supportsShowExcludedFiles`, `supportsShowLibraryContents`,
  `supportsShowModules`, `supportsShowScratchesAndConsoles`,
  `supportsSortByType`, `supportsSortByTime`;
- behaviour: tree state save/restore, DnD, comparator installation, async
  support (`ProjectViewPaneSupport`), `createVisitor` for locating a node.

`ProjectViewImpl` also holds `ANDROID_VIEW_ID`, i.e. the Android view is a
**registered pane**, not a special case in the platform.

The Android pane itself (`AndroidProjectViewPane`, 27 methods) adds only
Android-specific policy:

- `getId()` returns `ID`; `getWeight()` orders it against other panes;
- `isInitiallyVisible()`, `isDefaultPane(Project)` and an overload that consults
  `IdeInfo` and `AndroidProjectViewSettings`;
- `createStructure()` / `createTree()` build the Android tree;
- `isDefaultPane` also honours the `PROJECT_VIEW_KEY` /
  `getDefaultToProjectView()` setting, so the user's preference for the plain
  Project view wins on new projects.

The tree's content is built from **source providers**, not hard-coded folders:
`AndroidViewNodes.getSourceProviders(AndroidFacet)` and
`getGeneratedSourceProviders(SourceProviders)` return
`NamedIdeaSourceProvider` / `IdeaSourceProvider` values, and
`AndroidViewModuleNode` creates module children and submodule nodes from those.
That is why flavors, build types and generated sources appear without the pane
knowing each one.

**Port status:** the port has two views (filesystem `Project` and synced
`Android`) selected by an enum, a flattened `AndroidNode` list built from
`variant.manifests / java_dirs / resource_dirs`, compact package chains, one
collapse set, and an `autoscroll` flag. It has no pane registry, no per-pane
state, no capability flags, no `SelectInTarget`, no sub-views, no library or
scratch views, and none of the 20 options except autoscroll and implicit
package compaction.

### 5.2 Search Everywhere: a contributor framework with a shell

`SearchEverywhereUI` (182 members) is a shell over pluggable contributors:

- constructor takes `List<SearchEverywhereContributor<?>>`;
- tabs are `SETab` objects; `switchToTab(String)` / `switchToTabOrFirst`;
- `setSearchText`, `getSearchText`, `getSearchFieldDocument`;
- `getFoundElementsInfo()`, `findElementsForPattern(String)`,
  `findPsiElementsForPattern(String)` — the search API returns `Future<List>`;
- preview panel, ML re-ranking service, performance tracker, hint helper,
  extended info footer, scope chooser, per-tab search history.

The contributor contract (`SearchEverywhereContributor`) is small and is the
part worth copying conceptually:

```text
getSearchProviderId(), getGroupName(), getFullGroupName()
getSortWeight(), showInFindResults(), isShownInSeparateTab()
getElementPriority(item, pattern), getSupportedCommands()
fetchElements(pattern, ProgressIndicator, Processor)
search(pattern, ProgressIndicator, max)
processSelectedItem(item, modifiers, pattern)
getElementsRenderer(), getItemDescription(item)
isMultiSelectionSupported(), isEmptyPatternSupported()
```

`SearchEverywhereManagerImpl` owns tab shortcuts, previous selections, the
search history list, and `createContributors(...)`. It also has an
"everywhere" toggle and a split-preview mode.

**Port status:** no unified search. The port has four separate dialogs —
Go to File (`Ctrl+Shift+N`), Find in Files (`Ctrl+Shift+F`), File Structure
(`Ctrl+F12`) and Recent Files (`Ctrl+E`) — each with its own filtering code.
There is no action search, class search, symbol search, tabbed results, preview,
ML ranking or search history.

### 5.3 Find and replace: a model with 27 options, a manager, a result record

`FindInProjectManager` is thin; the model carries the semantics:

- `findInProject(DataContext, FindModel)`, `findInPath(FindModel)`,
  `initModel(FindModel, DataContext)`, `startFindInProject(FindModel)`,
  `isWorkInProgress()`, `isEnabled()`;
- execution is a `UsageSearcher` that feeds a `Processor<UsageInfo>` — the same
  pipeline as Find Usages, which is why Replace can reuse it.

`FindModel` fields (measured, `intellij.platform.indexing.jar`):

| Group | Fields |
| --- | --- |
| Text | `stringToFind`, `stringToReplace`, `pattern` |
| Matching | `wholeWordsOnly`, `caseSensitive`, `regularExpressions`, `regExpFlags`, `multiline`, `preserveCase` |
| Scope | `searchContext`, `projectScope`, `multipleFiles`, `moduleName`, `directoryName`, `withSubdirectories`, `fileFilter`, `customScope`, `customScopeId`, `customScopeName`, `searchInProjectFiles` |
| Direction | `fromCursor`, `forward`, `global` |
| Replace | `replaceState`, `promptOnReplace`, `replaceAll` |
| Results | `findAll`, `findAllEnabled`, `searchHighlighters` |

The cross-process result type is `FindInFilesResult` (Kotlin, serializable):

```text
presentation: List<SerializableTextChunk>   // styled line chunks
line: Int
navigationOffset: Int                       // char offset, not column
mergedOffsets: List<Int>                    // several hits on one line
length: Int
fileId: VirtualFileId
presentablePath, shortenPresentablePath
backgroundColor, tooltipText, iconId
fileLength
usageInfos: List<UsageInfo>
```

That record is a design document in itself:

- navigation is by **offset**, not line/column, so edits between search and jump
  cannot land on the wrong character;
- hits on the same line are **merged** and the offsets kept, so one row can show
  `foo(1), foo(9)` without duplicating the line;
- the presentation is a list of styled chunks, not a pre-highlighted string;
- `usageInfos` makes the same result reusable for Replace and Find Usages;
- short path, tooltip, icon and background colour are separate fields so the
  renderer never re-derives them.

**Port status:** `findinfiles.rs` has `Match { line, column, length, preview,
highlight }`, `FileMatches`, `SearchOutcome` and `FindInFilesState`. It supports
plain substring, case sensitivity, a 1,000-match cap, 80 matches per file,
unsaved-buffer preference, generated-directory skipping, binary skipping,
`…`-shortened previews, wrap-around stepping, generation-guarded worker results.
It has **no** whole-word, regex, file mask, include/exclude scope, replace,
preserve case, multiline, context lines, merged same-line hits, stable offsets
or export.

`FindModel` has 27 fields; the port's model has two (`query`,
`case_sensitive`).

### 5.4 Go to declaration: providers plus ambiguity handling

`GotoDeclarationAction` (27 methods) is a thin action over a provider chain:

- `findTargetElement(Project, Editor, offset)` and
  `findAllTargetElements(...)`;
- `findTargetElementsFromProviders(...)`, `findTargetElementsNoVS(...)`;
- `chooseAmbiguousTarget(Editor, offset, processor, title, ...)` — the
  "several declarations, pick one" UI;
- `getCtrlMouseData(Editor, PsiFile, offset)` for Ctrl+click affordance;
- `startFindUsages(...)`, `findElementToShowUsagesOf(...)` — the same target
  resolution feeds Find Usages.

**Port status:** `resources.rs` resolves `R.string.*` from Java/Kotlin and
`@string/...` from XML, scans `res/values*/` declarations, handles qualified
names, and offers a candidate dialog when several values match. That is a
domain-specific resolver, not a general reference engine. It cannot resolve
Java/Kotlin symbols, methods, classes, layouts, drawables, IDs or supertypes.

### 5.5 New Project: a model, a step graph, a renderer and a sync call

`NewProjectModel` (55 methods, Kotlin) is observable state, not UI:

| Property | Type |
| --- | --- |
| `applicationName`, `packageName`, `projectLocation` | `StringValueProperty` |
| `dslLanguage` | `ObjectValueProperty<DslLanguage>` |
| `useVersionCatalog` | `BoolValueProperty` |
| `viewBindingSupport` | `OptionalValueProperty<ViewBindingSupport>` |
| `language` | `OptionalValueProperty<Language>` |
| `agpVersionSelector` | `ObjectValueProperty<AgpVersionSelector>` |
| `additionalMavenRepos` | `ObjectValueProperty<List<URL>>` |
| `templateRendererStrategy` | `OptionalValueProperty<TemplateRendererStrategy<...>>` |
| `imageAttachments`, `userSkillDirectories` | list properties |
| `migrationImportConfig`, `launchFirebaseWizard` | optional/bool |

It also exposes property keys (`PROPERTIES_ANDROID_PACKAGE_KEY`,
`PROPERTIES_KOTLIN_SUPPORT_KEY`, `PROPERTIES_NPW_LANGUAGE_KEY`,
`PROPERTIES_NPW_ASKED_LANGUAGE_KEY`, `PROPERTIES_NPW_DSL_LANGUAGE_KEY`),
domain sanitisation (`sanitizeApplicationName`, `nameToJavaPackage`,
`getInitialDomain`, `getSuggestedProjectPackage`) and
`findNewModuleRecommendedBuildSdk()`.

The wizard is a **step graph**, one class per step. Measured step classes
include:

- `ChooseAndroidProjectStep`, `ConfigureAndroidProjectStep`,
  `ConfigureAndroidSdkStep`;
- `ChooseActivityTypeStep`, `ChooseGalleryItemStep`,
  `ConfigureTemplateParametersStep`, `ChooseFragmentTypeStep`,
  `ChooseCustomFragmentTemplatesStep`;
- `ConfigureModuleStep`, `ConfigureAndroidModuleStep`,
  `ConfigureAndroidNativeModuleStep`, `ConfigureLibraryModuleStep`,
  `ConfigureDynamicModuleStep`, `ConfigureModuleDownloadOptionsStep`;
- `ConfigureBenchmarkModuleStep`, `ConfigureMicroBenchmarkModuleStep`,
  `ConfigureBaselineProfilesModuleStep`,
  `ConfigureKotlinMultiplatformLibraryModuleStep`;
- Asset Studio: `NewVectorAssetStep`, `NewImageAssetStep`,
  `ConfirmGenerateIconsStep`, `ConfirmGenerateImagesStep`.

Rendering is separated: `MultiTemplateRenderer`, `RenderTemplateModel`,
`TemplateRendererStrategy`, `ProjectTemplateDataBuilder`,
`ModuleTemplateDataBuilder`, `TemplateManager`, `TemplateResolver`. Finally,
`ProjectSyncInvoker.syncProject(Project)` is a one-method seam the wizard calls
after generation — the wizard does not run Gradle itself.

**Port status:** one template (`Empty Views Activity`), Java only, two steps
(`Template`, `Configure`), four editable fields (name, package, location,
minSdk), one validation path, an atomic generator, and an embedded Gradle
wrapper (Gradle 9.5.0, AGP 9.3.1, compileSdk 36, minSdk 24 default). No Kotlin,
Compose, other templates, DSL choice, version catalog, view binding, SDK
selection/download, import, module types or asset generation.

### 5.6 Editor tabs: windows, composites, and a removed-tab stack

`EditorWindow` owns an `EditorTabbedContainer` (`JBEditorTabs`) and:

- `getTabCount()`, `setSelectedIndex(int)`, `removeTabAt(int, int)`,
  `insertTab$...`, `setTextAttributes(int, TextAttributes)`,
  `setForegroundAt(int, Color)`;
- `split(int, boolean, VirtualFile, ...)`, `unsplit(boolean)`,
  `unsplitAll()`, `inSplitter()`, `showSplitChooser(...)`;
- `closeAllExcept(VirtualFile)`, `closeFile(...)`, `removeFromSplitter()`;
- `hasClosedTabs$...`, `restoreClosedTab$...`, and a
  `ArrayDeque<RemovedTabInfo> removedTabs`;
- `DRAG_START_PINNED_KEY` (pin state travels with drag);
- `updateTabsVisibility(UISettings)`, `getTabToSelect(...)`.

The platform also has an `openInPreviewTab` project-view option and a
single-click/open-preview distinction; tabs are content, not files, so a file
can have several editors (text, designer, preview) in one tab.

**Port status:** `tabs: Vec<Document>`, one editor per file, `active_tab`,
close/close-others/close-all with save prompts, per-tab undo/caret/scroll,
dirty state and save-conflict handling, `Ctrl+W` close, recent-files ordering.
No pin, split, preview tab, reorder, close-left/right, reopen-closed, tab limit,
multi-select, drag or multiple editors per file.

### 5.7 Run, build, deploy, logcat

`AndroidRunConfigurationBase` shows the shape of the run model:

- `CLEAR_LOGCAT`, `SHOW_LOGCAT_AUTOMATICALLY` are configuration flags;
- `validate(Executor)` returns a list of `ValidationError`;
- `getApplicableDeployTargetProviders()`, `getDeployTarget()`,
  `getApkProvider()`, `getApplicationIdProvider()`, `getAndroidFacet()`;
- `getState(Executor, ExecutionEnvironment)` returns a `RunProfileState`;
- debugger and profiler state are separate collaborators
  (`AndroidDebuggerContext`, `ProfilerState`), not branches in the run method;
- `run/deployment` alone is 334 classes, `run/configuration` 128.

Logcat is a subsystem, not a text pane. Measured subpackages:
`logcat/actions`, `devices`, `files`, `filters`, `filters/parser`,
`filters/parser/impl`, `folding`, `hyperlinks`, `message`, `messages`,
`service`, `settings`, `util`, `gradle`. `LogcatService` exposes:

```text
readLogcat(deviceId, AndroidApiLevel, Duration, int): Flow<List<LogcatMessage>>
clearLogcat(deviceId): Unit
```

i.e. a streaming `Flow` with a device, an API level, a timeout and a buffer
size; messages are typed objects, and filters are parsed by a filter language,
not by substring matching.

**Port status:** `sync.rs` runs Gradle with a generated init script and parses a
JSON schema-v1 model (variants, applicationId, resource/java dirs, manifests,
library modules). `apk.rs` validates a task reference and resolves the APK.
`adb.rs` locates ADB, lists/selects devices, installs, resolves and launches the
launcher activity, and streams logcat with a level enum and a substring filter.
`studio.rs` orchestrates build → APK → install → launch, surfaces problems and
offers device selection. No deploy-target model, debugger, profiler, test
configurations, logcat structured filters/folding/export/clear, emulator
management or wireless ADB pairing.

### 5.8 Gradle sync and structure view

`gradle/project/sync` is 546 classes. `ProjectSyncInvoker` is deliberately a
one-method interface; the heavy model lives behind it. The port's equivalent is
a single `sync_project()` that runs `gradlew` with an init script and parses
JSON — a pragmatic 1% of the surface, and the right first step, but it cannot
answer questions the IDE model answers (source-set ownership, dependency
graph, variant matching, sync phases, partial sync, notifications).

Structure view is provider-based: `FileStructurePopup` lives in
`intellij.platform.structureView.jar` / `...frontend.jar` and builds a
`StructureViewModel` into a filtered, asynchronously updated `Tree`, with
tree-action checkboxes and speed search. It is fed by language structure-view
providers. The port's `structure.rs` is a brace/word
parser with Java/Kotlin/XML heuristics (methods, classes, fields, XML tags),
good enough for an outline but not for inheritance, signatures or navigation
targets beyond a line number.

---

## 6. The Rust port, measured

| Metric | Value |
| --- | --- |
| Source files in `src/` | 16 |
| Total lines | **12,812** |
| Functions (all) | **463** |
| Public functions | **193** |
| Tests (`#[test]`) | **107** |
| `studio.rs` | 4,743 lines, 224 functions |
| `gui.rs` | 3,155 lines, 39 functions |

Feature surface actually present (from source, not docs):

- Welcome screen, recent projects, close project, startup bypass, session
  restore.
- Filesystem project tree with package compaction; synced Android view
  (module → manifests / java packages / res types), collapse state, source
  preference for flavors.
- Tabs with per-tab undo/redo, caret and selection restore, dirty state, save
  conflict handling, close/close-others/close-all.
- Find in file (next/previous, wrap, case), Find in Files dialog (substring,
  case, capped, background), Go to File, File Structure, Recent Files.
- Go to Declaration for Android string resources, with candidate dialog;
  `R.string` and `@string/` support and variant-aware value selection.
- New Project wizard (one template, Java, minSdk, atomic generation, Gradle
  wrapper embedding).
- Gradle sync via init script, variant model, build task validation, APK
  discovery, ADB install/launch, device selector, logcat stream (level +
  substring filter), problems list, build/logcat tabs.
- Line commands, comment toggle, duplicate/delete/move line, Back/Forward
  navigation history, breadcrumbs.
- Run configurations (default + custom task), edit-configurations dialog.

This is a coherent **IDE slice**: roughly 0.26% of the reference method count,
but a much larger fraction of the workflows a user touches in the first hour.

---

## 7. Comparison matrix

Legend: ✅ present and comparable · 🟡 partial / narrower · ❌ absent.

| Area | Android Studio mechanism | Port implementation | Status | Main gap |
| --- | --- | --- | --- | --- |
| Project view | Pane registry, 20 options, per-pane state, select-in targets, async trees | Two-view enum, flat `AndroidNode` list, one collapse set, autoscroll flag | 🟡 | No pane contract, persistence, options, libraries, sub-views |
| Android view | `AndroidProjectViewPane` + source providers + generated sources | Built from `Variant` dirs; manifests/java/res groups | 🟡 | No flavors-as-nodes, generated sources, module deps, test sources |
| Search Everywhere | Contributor framework, tabs, preview, ML, history | Four separate dialogs | ❌ | No unified palette, actions/classes/symbols |
| Go to File | `GotoFile` + index, fuzzy matching | Substring/fuzzy dialog over project walk | 🟡 | No index, no recent weighting, no path syntax |
| Go to Class / Symbol | `Ctrl+N` / `Ctrl+Shift+Alt+N` over PSI index | — | ❌ | No symbol index |
| Go to Line | `Ctrl+G` | Line commands exist, no go-to-line dialog | ❌ | Small gap |
| Find in file | `FindModel` + search context + highlighters | Substring, case, wrap | 🟡 | No regex/whole word, no selection scope |
| Find in files | `FindInProjectManager` + `FindModel` (27 fields) + `FindInFilesResult` | Substring, case, cap, worker | 🟡 | No regex, mask, scope, replace, merged hits, offsets |
| Replace in files | Same pipeline, preview + prompt | — | ❌ | Absent |
| Go to Declaration | Provider chain + ambiguity chooser + usages | Resource-only resolver + candidates | 🟡 | No PSI/symbol references |
| File Structure | `FileStructurePopup` + language providers | Brace/word outline, XML tags | 🟡 | No inheritance/signature model |
| Recent Files | `Ctrl+E`, preview, deleted-file handling | `Ctrl+E` dialog, per-project list | 🟡 | No preview, no pin, no delete cleanup |
| Tabs | `EditorWindow` + composites + split + pin + restore closed | Vec of documents, one editor per file | 🟡 | No split/pin/reorder/reopen |
| New Project | 55-method model, ~20 step classes, template engine, sync seam | One template, two steps, atomic generator | 🟡 | Java only; no Kotlin/Compose/catalog/DSL/import |
| Gradle sync | 546-class model, phases, notifications, source sets | Init-script JSON, schema v1 | 🟡 | No dependency graph, sync phases, partial sync |
| Build / Run | Run configurations, deploy targets, APK provider, debugger, profilers | Task validation → APK → install → launch | 🟡 | No deploy targets, debug, tests, profilers |
| Logcat | Typed stream, filter parser, folding, hyperlinks, files | Line stream, level + substring | 🟡 | No structured filters, folding, export, clear |
| Devices | Device explorer, emulator, wireless ADB | ADB list/select, install, launch | 🟡 | No AVD management, pairing UI, mirroring |
| Inspections / Lint | 464 inspection classes + quick fixes | Build-time Gradle output only | ❌ | No editor inspections |
| Debugger / profiler | Full JDWP + Android profilers | — | ❌ | Out of current scope |
| Design tools | Layout inspector, Compose preview, resource manager (463 classes) | — | ❌ | Deliberately out of scope |
| VCS / terminal / AI | Git 105 actions, terminal 58, Gemini 66 | — | ❌ | Out of scope |
| Architecture | Platform + 77 plugins + extension points | Single binary, direct calls | 🟡 | No plugin seam; fine until feature count grows |

### 7.1 Quantitative context

- Reference: 550,600 classes, 4.87M methods, 2,816 actions, 1,096 JARs.
- Port: 12,812 lines, 463 functions, 107 tests, 16 modules.
- The port's whole function count fits **inside one** mid-sized Android Studio
  class (e.g. `SearchEverywhereUI` has 182 members; `ProjectViewImpl` 118).
- The port's test count (107) is a strength the reference comparison cannot
  measure: it is the only executable specification of this product's behaviour.

This is not a criticism of the port. It says the port is a **vertical slice**,
and the next gains come from matching contracts (pane, search model, result
record), not from adding one-off features.

---

## 8. What the reference does that the port should copy conceptually

No code is proposed here, only contracts and ordering.

1. **Pane contract over view enum.** A `ViewPane` with id/title/weight/
   visibility/capabilities/tree-provider/select-in-target lets Project,
   Android, Packages and future views coexist without `match` arms spreading.
   The reference proves the shape: identity + content + capability flags +
   persisted state, one object per view.
2. **Search model, not search dialogs.** One query model with matching flags
   (word/regex/case), scope (project/module/dir/file mask), direction, and a
   result record carrying stable offsets, merged same-line hits, styled chunks
   and usage info. Every dialog then renders the same results.
3. **Offsets, not line/column, for navigation.** `FindInFilesResult` uses
   `navigationOffset` and `mergedOffsets`; the port stores `line, column`.
   Line/column is human-readable but drifts when the buffer changes between
   search and jump. Keep both: display line/column, navigate by offset.
4. **Contributor registries for verbs.** Search Everywhere's contributor
   interface is ~15 methods and gives tabs, ranking, preview and commands for
   free. A small internal registry for "sources of results" is cheaper than four
   bespoke filters.
5. **Model/view separation for the wizard.** Observable fields + a step graph +
   a renderer + a one-method sync seam. The port's wizard mixes fields,
   validation and generation in one module; splitting the template catalogue
   from the generator is what makes Kotlin/Compose templates additive.
6. **Capabilities are explicit.** `supportsCompactDirectories()` etc. prevent
   the UI from offering options a pane cannot honour. The port currently offers
   only options it always honours, which is safe but will not scale.
7. **Typed streams for devices/logcat.** `Flow<List<LogcatMessage>>` with
   device, API level, timeout and buffer size. The port's line buffer is fine
   for v1; typed messages are what enable filters, folding and hyperlinks.
8. **One sync seam.** `ProjectSyncInvoker.syncProject(Project)` hides whether
   sync is Gradle, Bazel or a fake. The port's `start_sync()` is already a seam;
   formalising it protects the UI from model growth.

---

## 9. Plan (no code in this task)

Ordering principle: **contracts first, then user-visible parity, then depth.**
Each item lists the smallest deliverable, its acceptance check, and a rough
effort in focused days (one engineer, existing codebase, tests included).

### P0 — next two weeks: the search and view contracts

**P0.1 Unified search palette (Search Everywhere).**
Deliverable: one modal opened by double-`Shift` (and a toolbar entry) with tabs
`All / Files / Classes / Symbols / Actions`, fuzzy scoring, recent-query
history, keyboard-only operation, `Enter` opens, `Tab` switches tab.
Reuse: Go to File, Find in Files, File Structure, the action list, the recent
files list. No new index in this step; classes/symbols come from a bounded
project scan.
Acceptance: on the fixture project, typing a file name, a class name and an
action name each finds the target in ≤100 ms after the first scan; `Esc`
restores the editor; a query with no hits shows a single empty state; 10k-file
synthetic project stays under 300 ms with the existing worker.
Effort: 3–5 days. Risk: fuzzy ranking quality; mitigate with a substring-first
score and a stable tiebreak (path, recency).

**P0.2 Find/Replace model upgrade.**
Deliverable: a `FindQuery` value type with `text`, `case_sensitive`,
`whole_word`, `regex`, `file_mask`, `scope` (project/module/directory),
`include_generated`; a result type with `path`, `line`, `column`, `offset`,
`length`, `merged_offsets`, `preview_chunks`; replace-in-files with preview and
per-file confirmation; preserve-case option.
Acceptance: parity table for the six flags; regex invalid pattern shows an
inline error and never starts a worker; replace writes only after the preview
is confirmed; undo of a multi-file replace is either atomic or the UI states it
is not; existing 1,000-match cap and generation guard still hold.
Effort: 3–4 days. Risk: regex performance on large files; mitigate with the
existing per-file cap and a per-file byte limit.

**P0.3 Project-view pane contract.**
Deliverable: a `ViewPane` trait/struct with `id`, `title`, `weight`,
`initially_visible`, capability flags, `nodes()`, `select_in_target()`,
`state()`/`restore_state()`; move the filesystem and Android views onto it; add
a `Packages` view (flattened packages) as the first proof; persist the selected
pane, collapse state and autoscroll per project.
Acceptance: three panes switch without rebuilding the world; each pane restores
its own collapse/scroll state after restart; capability flags hide unsupported
options; Android view still opens real files and still prefers flavor sources.
Effort: 4–6 days. Risk: the flat `AndroidNode` list is cheap but cannot express
lazy subtrees; keep it for now and define the interface around `Vec<Node>`.

**P0.4 Release gate for P0.**
Deliverable: the 107 existing tests still pass; new tests for search ranking,
regex/word matching, replace preview, pane state; a manual checklist on the
fixture project.
Acceptance: `cargo test` green, no new warnings, fixture flows unchanged.
Effort: 1–2 days (inside the items above).

### P1 — next month: navigation and editor parity

**P1.1 Symbol index (classes, methods, fields, XML ids).**
Deliverable: a bounded in-memory index built from the project scan; Go to Class
(`Ctrl+N`), Go to Symbol (`Ctrl+Shift+Alt+N`), Go to Line (`Ctrl+G`); results
reuse the search palette.
Acceptance: class by simple name and by camel-hump (`SAUI` → `SearchEverywhereUI`)
resolve; duplicate simple names show the qualified path; index refresh on
save/create/delete is incremental.
Effort: 5–8 days. Risk: Java/Kotlin parsing without a compiler front end;
mitigate with the existing `structure.rs` parser and explicit "best effort"
wording.

**P1.2 Tab model parity.**
Deliverable: pin, split (horizontal/vertical), close-left/right, reopen closed
(`Ctrl+Shift+T`), tab limit, drag reorder, preview tab for single-click.
Acceptance: every action is keyboard-reachable; pinned tabs survive close-all;
split survives restart; closing a dirty split asks once.
Effort: 2–3 days.

**P1.3 Logcat and device depth.**
Deliverable: typed log message (time, pid, tid, level, tag, message), filters
for tag/pid/package/level with a small expression parser, fold repeated lines,
clear, export to file, hyperlink `file:line` to the editor.
Acceptance: a 50k-line stream stays interactive; filters compose; clear only
clears the view, not the device buffer; export matches the view.
Effort: 3–4 days.

**P1.4 Run configurations and deploy targets.**
Deliverable: named configurations (module, variant, task, deploy target,
launch activity, clear-logcat flag), validation errors surfaced before run,
multi-device selection, "always install" vs "launch" separation.
Acceptance: invalid task blocks Run with a specific message; choosing a device
without the app installs then launches; run history shows the exact command.
Effort: 3–5 days.

### P2 — next quarter: depth that compounds

**P2.1 Kotlin and Compose templates.**
Deliverable: template catalogue with `Empty Views Activity`, `Empty Compose
Activity`, `Basic Views Activity`; Kotlin option; version catalog option; DSL
choice (Groovy/Kotlin) only if generation is proven for both; SDK selection
with installed-platform detection.
Acceptance: each template generates a project that syncs and builds on the
fixture toolchain; generated files contain no unused template placeholders;
the wizard never offers a combination the generator cannot honour.
Effort: 5–8 days.

**P2.2 Gradle model depth.**
Deliverable: parse source sets, dependencies, module graph and variant
matching from a richer init-script model (or Tooling API if startup cost is
acceptable); show external libraries; sync phases and notifications.
Acceptance: a two-module fixture shows the dependency edge and the correct
source sets; a flavor-specific dependency appears only for that variant.
Effort: 10–15 days.

**P2.3 Reference resolution beyond resources.**
Deliverable: resolve Java/Kotlin type and member references using the index;
Ctrl+click and `Ctrl+B`; find usages (read-only) for the selected symbol.
Acceptance: jump from a field type to its class; ambiguous overloads show a
chooser; unresolved references report a single clear message.
Effort: 15–25 days. Risk: this is the first item that needs a real parser;
consider a tree-sitter grammar before hand-rolling.

**P2.4 Plugin seam.**
Deliverable: internal extension points for panes, search contributors, run
configurations and templates; no dynamic loading required.
Acceptance: adding a dummy pane/contributor requires no edit to `gui.rs`.
Effort: 10–15 days. Do this only when P2.1/P2.2 show the `match` growth.

### Deliberately not planned

Debugger, profilers, layout inspector, Compose preview, design tools, VCS,
terminal, AI assistant, emulator streaming, wireless ADB, lint inspections.
These are product-sized subsystems (hundreds of classes each in the
reference), not sprint items. Adding a shallow version would weaken the
"truthful slice" position the port currently holds.

### Sequencing rationale

- Search and find share a model; doing them together avoids two ranking
  implementations.
- Pane contract before symbol index: the index's results will be rendered by
  the same palette and selected through the same select-in target.
- Kotlin templates after the wizard is split; otherwise the generator becomes
  a second `match` tree.
- Gradle depth after the pane contract, because external libraries and source
  sets are pane content.
- Reference resolution last, because it is the only item that requires a new
  parsing technology.

### Stop condition

Stop P0 when the palette, the find model and three panes are shipped with tests
and the fixture checklist passes. Do not start P1.1 until the P0 search model
has been used for a week; ranking and scope bugs are cheaper to fix before a
symbol index depends on them.

---

## 10. Open questions and limits of this pass

- No method bodies were decompiled. Claims about algorithms (fuzzy scoring,
  Gradle sync phases, logcat filter grammar) are inferred from names and
  signatures.
- The default keymap was read, but user overrides in the data directory were
  not; a user's live keymap can differ.
- No Android Studio GUI was launched for this pass, so no side-by-side visual
  comparison was made. Earlier days' screenshots remain the visual evidence.
- The 4.87M method count includes generated protobuf/Kotlin code; it is an
  inventory, not a complexity metric.
- The older `android-studio-rea-report.md` (not present in this checkout)
  describes a different tool path and
  smaller sample. This document supersedes its scale numbers, not its
  historical record.
- No code was written or changed. The only artifact is this file.
