# Rust Studio · Android Studio workflow port catalog

**400 individually testable feature targets** across 20 areas: **100 big**, **100 medium**, and **200 small**. Planning edition · 11 December 2026 · Windows.

The product goal is a Rust IDE that can carry an Android developer through a workday. Use Android Studio as the behavioral reference. Rust can own the workspace, Android project model, editor and orchestration while Gradle, Android SDK tools, language servers and debuggers supply their specialist behavior.

## Where to start

| Order | Workflow to prove on an unfamiliar project | Catalog IDs |
|---|---|---|
| 1 | Open a clean checkout, import a remapped library module, switch flavors, and find the generated sources. | RS-001, RS-081, RS-082, RS-089 |
| 2 | Follow a Kotlin call into another module, find its usages, rename it safely and undo the edit. Include an unrelated same-named function. | RS-044, RS-061–064, RS-025 |
| 3 | Run the affected unit test, jump from a failed assertion to source, then rerun only the failure. | RS-221, RS-223, RS-232, RS-238 |
| 4 | Build and launch on an explicitly selected device. Switch flavors and verify the visible resource and installed application ID. | RS-102, RS-161, RS-181, RS-190 |
| 5 | Stop at a breakpoint, inspect a local, step, resume, and open a crash line in source. | RS-189, RS-201–202, RS-211, RS-217 |
| 6 | Profile a slow action or inspect live database state once the edit–test–run loop is reliable. | RS-241, RS-261 |

Use a small flavored fixture for regressions and one ordinary multi-module app for acceptance. Record the exact task that still forces someone to reopen Android Studio. Measure cold time to first edit, time to usable navigation, and total session memory with the same project and JDK. Include the language server, Gradle daemons, ADB and emulator where applicable.

## How to read the catalog

- **B · Big** means a subsystem, runtime integration, or correctness problem spanning multiple project components. **M · Medium** means a bounded integration or substantial extension. **S · Small** means a focused user action **assuming its parent subsystem already exists**. These are planning estimates, not delivery-time promises.
- **Daily / Regular / Specialist** is a proposed build priority for this project, not measured usage telemetry. Pick individual rows according to the team's actual workflow.
- Each ID has one acceptance example. A broad capability and its finer controls can both appear when they require distinct behavior and proof. Avoid estimating a large subsystem by adding its full cost again to every dependent control.
- The reference installation identifies itself as build `AI-262.10968.63.2622.16975389`. The catalog combines Android workflows and shared IntelliJ editor actions. Docs at the end of each section establish the feature family. Labels, plugins, device versions and service availability vary. Confirm version-sensitive details in the installed build before coding.
- **Repo footholds** are filenames observed in the Rust Studio checkout, useful for finding existing work. They do not certify completeness. This inventory was prepared without rerunning implementation tests. For each claimed port, record **implemented**, **verified on a fixture**, or **verified on an ordinary project/device**, with evidence.
- Some targets use proprietary services, optional plugins or hardware-specific data. Equivalent behavior requires supported access and compatible tools. Independently implement the UI and review the license of each library, tool and asset before distribution. This is a bounded workflow catalog; vendor backends and compatibility with every IntelliJ plugin fall outside its 400 items.

## Index

| IDs | Area | Big | Medium | Small | Priority |
|---|---|---:|---:|---:|---|
| RS-001–RS-020 | [Workspace, projects and setup](#area-1) | 4 | 3 | 13 | Daily |
| RS-021–RS-040 | [Text editing and code entry](#area-2) | 4 | 3 | 13 | Daily |
| RS-041–RS-060 | [Search, symbols and navigation](#area-3) | 4 | 4 | 12 | Daily |
| RS-061–RS-080 | [Language intelligence and refactoring](#area-4) | 7 | 7 | 6 | Daily |
| RS-081–RS-100 | [Gradle, dependencies and build output](#area-5) | 6 | 5 | 9 | Daily |
| RS-101–RS-120 | [Resources, translations and manifests](#area-6) | 5 | 4 | 11 | Daily |
| RS-121–RS-140 | [XML layouts and visual design](#area-7) | 4 | 5 | 11 | Regular |
| RS-141–RS-160 | [Jetpack Compose authoring](#area-8) | 5 | 5 | 10 | Regular |
| RS-161–RS-180 | [SDK, devices and emulator controls](#area-9) | 6 | 4 | 10 | Daily |
| RS-181–RS-200 | [Run configurations, deployment and Logcat](#area-10) | 4 | 5 | 11 | Daily |
| RS-201–RS-220 | [Managed debugging](#area-11) | 5 | 5 | 10 | Daily |
| RS-221–RS-240 | [Test execution and results](#area-12) | 5 | 4 | 11 | Daily |
| RS-241–RS-260 | [CPU, memory, energy and trace profiling](#area-13) | 8 | 4 | 8 | Specialist |
| RS-261–RS-280 | [Live app and device inspection](#area-14) | 5 | 5 | 10 | Regular |
| RS-281–RS-300 | [Inspections, Android Lint and code quality](#area-15) | 5 | 6 | 9 | Daily |
| RS-301–RS-320 | [Git, diffs and local history](#area-16) | 5 | 5 | 10 | Daily |
| RS-321–RS-340 | [Packaging, signing and artifact analysis](#area-17) | 5 | 5 | 10 | Regular |
| RS-341–RS-360 | [C/C++, NDK and native debugging](#area-18) | 5 | 8 | 7 | Specialist |
| RS-361–RS-380 | [Android project assistants, navigation and assets](#area-19) | 4 | 7 | 9 | Regular |
| RS-381–RS-400 | [Shared editor tools and team workflows](#area-20) | 4 | 6 | 10 | Regular |

<a id="area-1"></a>

## 1. Workspace, projects and setup

Rust can own project windows, document sessions and settings. Keep Gradle evaluation on a worker and show a new project as usable only when its selected template builds.

**Repo footholds:** `src/startup.rs`, `src/newproject.rs`, `src/reopen.rs`, `src/editorsettings.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-001 | B | Project import | Open an unfamiliar checkout and reach an editable Android module without moving its files. |
| RS-002 | B | Project creation wizard | Generate an installable app with the chosen namespace, minimum SDK and project location. |
| RS-003 | B | Workspace session restoration | Recover the correct tabs, active document and tool-window layout after restarting. |
| RS-004 | B | Integrated terminal | Run a shell in the project directory, stream output and cancel an interactive command. |
| RS-005 | M | Module creation wizard | Add an Android library to an existing build and discover it after sync. |
| RS-006 | M | Keymap customization | Rebind an editor action and detect collisions in the active keymap. |
| RS-007 | M | Editor split groups | Edit two files side by side and change either independently. |
| RS-008 | S | Recent projects | Reopen the last checkout from Welcome. |
| RS-009 | S | Close project | Return to Welcome after resolving dirty documents. |
| RS-010 | S | Open project in another window | Keep two roots and their settings independent. |
| RS-011 | S | Pin an editor tab | Keep a reference file open while closing other tabs. |
| RS-012 | S | Reopen closed tab | Restore the last closed document. |
| RS-013 | S | Close other tabs | Keep the selected tab and prompt for other dirty buffers. |
| RS-014 | S | Move tab to another split | Put a source file alongside its test. |
| RS-015 | S | Hide tool windows | Give the editor the available width and restore the prior panels. |
| RS-016 | S | Resize a tool window | Preserve a chosen Project pane width across launches. |
| RS-017 | S | Switch editor theme | Apply a light or dark scheme to the current session. |
| RS-018 | S | Editor font and zoom | Enlarge code with a shortcut and return to the configured size. |
| RS-019 | S | Project scratch file | Write temporary notes outside version-controlled source. |
| RS-020 | S | Reveal file in Explorer | Open the selected file's actual Windows directory. |

**References:** [Studio workspace](https://developer.android.com/studio/intro/user-interface) · [Studio keyboard actions](https://developer.android.com/studio/intro/keyboard-shortcuts) · [SDK tools](https://developer.android.com/studio/intro/update).

<a id="area-2"></a>

## 2. Text editing and code entry

Keep the document buffer, caret and undo state in Rust. Use an incremental parser for syntax; delegate semantic reformatting by language. Test on unsaved Unicode and Windows line endings.

**Repo footholds:** `src/history.rs`, `src/lineops.rs`, `src/bracketmatch.rs`, `src/livetemplates.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-021 | B | Incremental syntax highlighting | Edit near the top of a large file and update affected tokens without reprocessing the whole project. |
| RS-022 | B | Multi-caret editing | Type and undo one change across independent selections. |
| RS-023 | B | Context-aware formatting | Reformat a selected Java or Kotlin block while preserving surrounding source. |
| RS-024 | B | Live templates | Expand a template, navigate linked placeholders and produce valid code. |
| RS-025 | M | Per-document undo history | Undo a mixture of typing and line commands after switching tabs. |
| RS-026 | M | Safe save and external changes | Resolve a conflicting disk edit without silently losing either version. |
| RS-027 | M | Code folding | Collapse one method or region and retain its fold while editing elsewhere. |
| RS-028 | S | Duplicate line or selection | Duplicate the last line even when it lacks a trailing newline. |
| RS-029 | S | Delete current line | Remove the caret line as one undoable edit. |
| RS-030 | S | Move line up or down | Reorder two adjacent statements without selecting their text. |
| RS-031 | S | Toggle line comments | Comment and uncomment a multiline selection. |
| RS-032 | S | Toggle block comments | Wrap selected code in the language's block delimiters. |
| RS-033 | S | Extend and shrink selection | Expand from a word to its expression and reverse the operation. |
| RS-034 | S | Match enclosing bracket | Jump between paired delimiters in nested code. |
| RS-035 | S | Auto-close quotes and brackets | Insert a pair and type through its closing delimiter. |
| RS-036 | S | Smart indentation | Insert the expected indentation after an opening brace. |
| RS-037 | S | Soft-wrap long lines | Change visual wrapping without changing the file. |
| RS-038 | S | Show invisible whitespace | Distinguish tabs, spaces and line ends in the editor. |
| RS-039 | S | Convert line endings | Save CRLF as LF while preserving text and final-newline behavior. |
| RS-040 | S | Clipboard history | Paste an earlier copied fragment at the caret. |

**References:** [Studio keyboard actions](https://developer.android.com/studio/intro/keyboard-shortcuts) · [Code editing](https://developer.android.com/studio/write).

<a id="area-3"></a>

## 3. Search, symbols and navigation

Use a local file/symbol index for fast lookup. Ask the semantic backend for the identity of a declaration before treating search hits as usages.

**Repo footholds:** `src/findinfiles.rs`, `src/symbolindex.rs`, `src/recent_locations.rs`, `src/commandpalette.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-041 | B | Search Everywhere | Search files, symbols and IDE actions from one keyboard entry point. |
| RS-042 | B | Indexed symbol navigation | Open a declaration by name across a large multi-module project. |
| RS-043 | B | Project-wide Find and Replace | Preview edits across files and apply only checked occurrences. |
| RS-044 | B | Semantic Find Usages | Find references to one symbol while excluding a same-named symbol in another scope. |
| RS-045 | M | Type hierarchy | Walk from a class to its supertypes and subclasses. |
| RS-046 | M | Call hierarchy | Expand callers or callees of the selected method. |
| RS-047 | M | Structure view | Navigate a file's types and members without searching its text. |
| RS-048 | M | Go to implementation | Jump from an interface method to a concrete override. |
| RS-049 | S | Go to file | Open a file by a partial name or path. |
| RS-050 | S | Go to line and column | Land at a specified position in the current document. |
| RS-051 | S | Go to last edit | Return to the place most recently modified. |
| RS-052 | S | Navigate back and forward | Return to an exact location after a declaration jump. |
| RS-053 | S | Recent files switcher | Switch to a recently used file by keyboard. |
| RS-054 | S | Named or numbered bookmarks | Return to a marked line after working elsewhere. |
| RS-055 | S | Breadcrumb navigation | Jump to the parent of the active file or symbol. |
| RS-056 | S | File-mask filtering | Search Kotlin files while excluding generated files. |
| RS-057 | S | Regex search | Find only matches that satisfy a regular expression. |
| RS-058 | S | Whole-word matching | Find the name without matching longer identifiers. |
| RS-059 | S | Find next occurrence | Cycle through in-file results from the current caret. |
| RS-060 | S | Preview a definition | Read the target declaration without leaving the caller. |

**References:** [IntelliJ source navigation](https://www.jetbrains.com/help/idea/navigating-through-the-source-code.html) · [Studio keyboard actions](https://developer.android.com/studio/intro/keyboard-shortcuts) · [Studio workspace](https://developer.android.com/studio/intro/user-interface).

<a id="area-4"></a>

## 4. Language intelligence and refactoring

Connect a real Kotlin/Java semantic service to the active variant. Cross-language results, generated types and workspace edits need independent proof on a mixed project. A fake LSP response proves protocol handling only.

**Repo footholds:** `src/lsp.rs`, `src/kotlin_lsp.rs`, `src/imports.rs`, `src/structure.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-061 | B | Variant-aware Kotlin analysis | Resolve a Kotlin call using the active Android source set and classpath. |
| RS-062 | B | Java–Kotlin cross-language navigation | Follow a Java caller into Kotlin and a Kotlin caller back into Java. |
| RS-063 | B | Typed code completion | Rank members available on the actual receiver and insert the chosen completion. |
| RS-064 | B | Cross-module rename | Rename a symbol and its callers while preserving unrelated names and dirty buffers. |
| RS-065 | B | Change method signature | Add or reorder a parameter and preview affected call sites. |
| RS-066 | B | Extract method | Turn a selected block into a callable method with the required inputs and return value. |
| RS-067 | B | Move class or package | Move a type between packages and repair imports and references. |
| RS-068 | M | Safe delete | Show remaining usages before removing an apparently unused declaration. |
| RS-069 | M | Inline variable | Substitute its value at safe use sites and remove the declaration. |
| RS-070 | M | Introduce variable | Extract a repeated expression and preserve its evaluation order. |
| RS-071 | M | Implement interface methods | Generate stubs for missing abstract members. |
| RS-072 | M | Generate overrides | Choose inherited members and insert correctly typed overrides. |
| RS-073 | M | Optimize imports | Remove unused imports without breaking ambiguous references. |
| RS-074 | M | Type-aware quick fixes | Apply an appropriate correction to a compiler diagnostic. |
| RS-075 | S | Parameter information | Show the active argument and method signature while typing. |
| RS-076 | S | Quick documentation | Display a symbol's documentation at the caret. |
| RS-077 | S | Auto-import prompt | Choose among types with the same short name. |
| RS-078 | S | Generate getters and setters | Generate accessors for selected Java fields. |
| RS-079 | S | Surround with try/catch | Wrap the selected statements using the applicable exception type. |
| RS-080 | S | Highlight usages in file | Mark occurrences of the selected symbol within the active document. |

**References:** [IntelliJ refactorings](https://www.jetbrains.com/help/idea/refactoring-source-code.html) · [IntelliJ source navigation](https://www.jetbrains.com/help/idea/navigating-through-the-source-code.html) · [Code editing](https://developer.android.com/studio/write).

<a id="area-5"></a>

## 5. Gradle, dependencies and build output

Let Gradle and AGP calculate the model. Store a versioned snapshot in Rust shared by navigation, tests and Run. Advanced Gradle builds need more than parsing scripts or task names.

**Repo footholds:** `src/sync.rs`, `src/build.rs`, `src/gradletasks.rs`, `src/dependencytree.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-081 | B | Android Gradle project sync | Import real module locations, source sets, variants and dependencies from a Gradle build. |
| RS-082 | B | Variant switching | Change the active variant and update navigation, build tasks and artifact selection together. |
| RS-083 | B | Gradle task execution | Run a selected task through the project's wrapper with streamed output and cancellation. |
| RS-084 | B | Dependency graph inspection | Explain which direct and transitive dependencies enter a variant. |
| RS-085 | B | Build Analyzer | Identify tasks or plugins dominating a real build from recorded build data. |
| RS-086 | B | AGP Upgrade Assistant | Preview supported build-file migrations, apply selected changes and resync. |
| RS-087 | M | Version catalog navigation | Resolve a libs alias to its actual version and module declaration. |
| RS-088 | M | Composite build import | Discover included builds whose paths and names differ from the main build. |
| RS-089 | M | Generated source roots | Make generated classes navigable after the generating task runs. |
| RS-090 | M | Build script editor support | Offer context-aware completion for supported Gradle DSL constructs. |
| RS-091 | M | Add a library dependency | Update the right module and configuration and confirm a successful sync. |
| RS-092 | S | Gradle JDK selector | Show which Java installation will run the wrapper. |
| RS-093 | S | Offline Gradle mode | Request an offline build and surface missing cached artifacts. |
| RS-094 | S | Resync action | Refresh the model after editing a build file. |
| RS-095 | S | Rebuild project | Rebuild the selected workspace and surface task failures. |
| RS-096 | S | Cancel an active build | Stop the requested build without terminating unrelated builds. |
| RS-097 | S | Click a build error | Open the reported file and line from compiler output. |
| RS-098 | S | Expand a task's output | Inspect the log of a failed task independently of other tasks. |
| RS-099 | S | Copy build output | Copy selected diagnostic lines including their paths. |
| RS-100 | S | Locate built artifact | Reveal the APK identified by the selected variant's build metadata. |

**References:** [Android build model](https://developer.android.com/build) · [Build variants](https://developer.android.com/build/build-variants) · [AGP Upgrade Assistant](https://developer.android.com/build/agp-upgrade-assistant) · [Build Analyzer](https://developer.android.com/build/build-analyzer).

<a id="area-6"></a>

## 6. Resources, translations and manifests

Resolve active resources using the variant model. Compare overlay winners with packaged values from aapt2. A complete rename also covers XML, code, aliases and qualifying folders.

**Repo footholds:** `src/resources.rs`, `src/manifestinfo.rs`, `src/resname.rs`, `src/styleparser.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-101 | B | Android resource browser | Group resources by type and qualifier and open the active source file. |
| RS-102 | B | Resource reference resolution | Resolve the same resource to the correct flavor or build-type overlay. |
| RS-103 | B | Resource rename | Update XML and supported code references across modules and source sets. |
| RS-104 | B | Merged manifest inspection | Display the variant's final manifest and trace each merged attribute to its origin. |
| RS-105 | B | Translations editor | Edit locale columns for a shared string key and save the correct values files. |
| RS-106 | M | Vector Asset Studio | Import supported artwork and generate a usable vector drawable. |
| RS-107 | M | Adaptive launcher icon generation | Generate foreground, background and density-specific launcher resources. |
| RS-108 | M | Extract string resource | Replace hardcoded text with a named resource and update its declaration. |
| RS-109 | M | Resource qualifier creation | Create a correctly qualified resource for night mode or another configuration. |
| RS-110 | S | New resource file | Put a named XML file in the selected resource directory. |
| RS-111 | S | New values resource | Add a named dimension, color or string to an existing values file. |
| RS-112 | S | Resource name validation | Explain an invalid resource filename before writing it. |
| RS-113 | S | Color gutter swatch | Show the resolved color alongside its declaration. |
| RS-114 | S | Edit color with picker | Write the selected ARGB value back to the source. |
| RS-115 | S | Preview a drawable | Inspect an image or drawable directly from the resource list. |
| RS-116 | S | Filter translations by locale | Display one target language alongside the default strings. |
| RS-117 | S | Flag missing translations | Identify untranslated keys for a selected locale. |
| RS-118 | S | Mark string non-translatable | Persist the flag on the correct string entry. |
| RS-119 | S | Inspect manifest permissions | Locate the permission introduced by a library in the merged result. |
| RS-120 | S | Jump from manifest to component | Open the activity or service class named in the manifest. |

**References:** [Resource Manager](https://developer.android.com/studio/write/resource-manager) · [Manifest merging](https://developer.android.com/build/manage-manifests) · [Translations Editor](https://developer.android.com/studio/write/translations-editor).

<a id="area-7"></a>

## 7. XML layouts and visual design

Keep source edits and selection mapping in Rust. Use an appropriate renderer for Android measurement and themes. The current box preview is a structural approximation.

**Repo footholds:** `src/layout_preview.rs`, `src/layout_editor.rs`, `src/layout_props.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-121 | B | Android layout rendering | Render a Views layout with its resources, theme, measurement rules and selected device configuration. |
| RS-122 | B | Layout design surface | Place or move a supported widget on a canvas and persist valid XML. |
| RS-123 | B | ConstraintLayout editing | Create anchors between views and verify their resulting positions. |
| RS-124 | B | Layout validation grid | Compare a layout across several screen configurations and expose clipping. |
| RS-125 | M | Bidirectional component tree | Select a nested view from the hierarchy or canvas and focus the corresponding XML. |
| RS-126 | M | Attribute inspector | Edit typed properties with resource-aware choices and undo the source change. |
| RS-127 | M | Blueprint view | Show layout bounds and constraints without the normal rendered skin. |
| RS-128 | M | Constraint chains | Create and change a horizontal or vertical chain and verify spacing. |
| RS-129 | M | Guidelines and barriers | Place a helper and constrain real child views to it. |
| RS-130 | S | Code, Split and Design modes | Keep the same document and selection while switching modes. |
| RS-131 | S | Widget palette search | Filter palette entries by widget name. |
| RS-132 | S | Assign a view ID | Generate a valid ID and write it to the selected element. |
| RS-133 | S | Adjust a margin | Change one side without overriding other margins. |
| RS-134 | S | Set wrap or match dimensions | Apply the chosen width or height setting to the correct view. |
| RS-135 | S | Preview screen orientation | Rotate the preview without modifying the layout source. |
| RS-136 | S | Select preview device | Change the available screen bounds to the chosen profile. |
| RS-137 | S | Select preview theme | Re-render using another project theme. |
| RS-138 | S | Zoom to fit layout | Fit the rendered device inside the available canvas. |
| RS-139 | S | Show sample design-time text | Display tools-namespace sample data without shipping it as runtime text. |
| RS-140 | S | Surface render failures | Link a failed layout inflation to its resource or class. |

**References:** [Layout Editor](https://developer.android.com/studio/views/layout-editor) · [Resource Manager](https://developer.android.com/studio/write/resource-manager).

<a id="area-8"></a>

## 8. Jetpack Compose authoring

Compile project code on demand using compatible Kotlin, Compose and rendering tooling. Start with a pinned toolchain. Interactivity and Live Edit need additional runtime cooperation.

**Repo footholds:** `src/kotlin_lsp.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-141 | B | Compiled Compose Preview | Render a project's compiled preview function with its resources on the host. |
| RS-142 | B | Interactive Compose Preview | Interact with a stateful composable and reset the preview state. |
| RS-143 | B | Compose animation inspection | Inspect a supported animation and scrub its timeline. |
| RS-144 | B | Live Edit on a device | Apply a supported composable edit to an already running debug app. |
| RS-145 | B | Compose UI Check | Report applicable accessibility or layout issues for a rendered preview. |
| RS-146 | M | Multipreview annotations | Expand custom or predefined multipreview annotations to the expected configurations. |
| RS-147 | M | Preview parameter providers | Render the preview for each supplied sample value. |
| RS-148 | M | Run Preview on device | Deploy a selected composable preview independently of the normal app entry point. |
| RS-149 | M | Compose preview screenshot tests | Render a configured preview and compare it to an approved reference image. |
| RS-150 | M | Compose inspection of recomposition | Attribute recompositions and skips to composables in the live tree. |
| RS-151 | S | Discover preview functions | List eligible annotations in the current Kotlin source file. |
| RS-152 | S | Preview display name | Label a card using its declared preview name. |
| RS-153 | S | Preview groups | Filter the visible previews by their declared group. |
| RS-154 | S | Preview dark mode | Respect a night-mode override and show a different themed result. |
| RS-155 | S | Preview locale | Resolve text using the locale supplied to the annotation. |
| RS-156 | S | Preview font scale | Show how long text wraps at an enlarged font scale. |
| RS-157 | S | Preview dimensions | Apply explicit width and height in dp. |
| RS-158 | S | Preview background | Honor the preview background color and visibility. |
| RS-159 | S | Preview system UI | Include system bars when the preview requests them. |
| RS-160 | S | Refresh after compilation errors | Show a compiler error and refresh successfully after the source is repaired. |

**References:** [Compose Preview](https://developer.android.com/develop/ui/compose/tooling/previews) · [Compose debugging](https://developer.android.com/develop/ui/compose/tooling/debug) · [Preview screenshot tests](https://developer.android.com/studio/preview/compose-screenshot-testing).

<a id="area-9"></a>

## 9. SDK, devices and emulator controls

Drive SDK binaries with a fixed device serial and cancellable process ownership. Validate boot and stop on a real AVD. Remote streaming additionally needs a supported provider, account and usage budget.

**Repo footholds:** `src/devices.rs`, `src/avd.rs`, `src/emulator.rs`, `src/wireless.rs`, `src/sdk.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-161 | B | SDK package manager | Install or update a requested platform or system image with license and disk-space handling. |
| RS-162 | B | AVD creation wizard | Create a named virtual device from a compatible hardware profile and installed image. |
| RS-163 | B | Emulator lifecycle management | Start a stopped AVD, wait for boot, expose failures and stop the correct instance. |
| RS-164 | B | Wireless device pairing | Pair and reconnect a physical phone through supported ADB discovery and pairing. |
| RS-165 | B | Interactive device mirroring | Display an authorized phone and route touch and key events to the selected serial. |
| RS-166 | B | Remote device streaming | Reserve and release a hosted device through a supported provider and account. |
| RS-167 | M | Emulator snapshot management | Save and restore a named device snapshot with a visible result. |
| RS-168 | M | Emulator location routes | Replay a stored path and observe location changes in the guest. |
| RS-169 | M | Foldable emulator postures | Change the hinge posture on a supported profile and observe the new configuration. |
| RS-170 | M | Device file explorer | Browse accessible files for the chosen device and transfer a selected file. |
| RS-171 | S | Refresh connected devices | Show a newly attached device without changing an explicit selection. |
| RS-172 | S | Explain unauthorized status | Identify the serial awaiting approval on its screen. |
| RS-173 | S | Select an AVD system image | Filter available images by API and ABI in the creation flow. |
| RS-174 | S | Cold boot an AVD | Launch once without loading the existing quick-boot snapshot. |
| RS-175 | S | Wipe AVD user data | Confirm the chosen disposable device and return it to factory state. |
| RS-176 | S | Rename an AVD | Persist the new display name and retain its data. |
| RS-177 | S | Rotate emulator screen | Change guest orientation from the device controls. |
| RS-178 | S | Capture a device screenshot | Save the selected display as a valid PNG. |
| RS-179 | S | Record a device session | Start, stop and save a playable video from the selected device. |
| RS-180 | S | Simulate low battery | Change the reported charge level in the emulator and restore it afterward. |

**References:** [Device Manager](https://developer.android.com/studio/run/managing-avds) · [Emulator controls](https://developer.android.com/studio/run/emulator-extended-controls) · [SDK tools](https://developer.android.com/studio/intro/update) · [Hosted devices](https://developer.android.com/studio/run/android-device-streaming).

<a id="area-10"></a>

## 10. Run configurations, deployment and Logcat

Reuse the project's wrapper and SDK installer. Match the selected module, variant, artifact and device throughout each run. Apply Changes is a separate runtime integration.

**Repo footholds:** `src/apk.rs`, `src/adb.rs`, `src/logcatfilter.rs`, `src/studio.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-181 | B | Variant-correct deployment | Build the chosen variant, resolve its artifact, install it and confirm the expected activity. |
| RS-182 | B | Apply Changes | Apply supported changes to a running app and explain when a full rerun is required. |
| RS-183 | B | Multiple-device execution | Deploy a compatible build to selected devices and show per-device outcomes. |
| RS-184 | B | Logcat tool window | Stream structured logs for the selected device with bounded memory and navigation. |
| RS-185 | M | Named run configurations | Persist module, activity, launch flags and target preferences per configuration. |
| RS-186 | M | Before-launch tasks | Execute a chosen prelaunch task and block deployment when it fails. |
| RS-187 | M | Split APK installation | Select a compatible split set and install it as one operation. |
| RS-188 | M | Logcat query language | Combine process, tag, severity and message conditions in a reusable filter. |
| RS-189 | M | Crash-to-source navigation | Open the correct application stack frame from a crash log. |
| RS-190 | S | Choose deployment device | Keep the chosen serial across refresh and refuse silent target changes. |
| RS-191 | S | Launch a specified activity | Resolve and launch the explicitly configured component. |
| RS-192 | S | Run a deep link | Deliver a configured URI and verify which activity handles it. |
| RS-193 | S | Deploy without launching | Install the artifact while leaving the app stopped. |
| RS-194 | S | Stop the running app | Stop the target app on its selected device. |
| RS-195 | S | Rerun last configuration | Repeat the prior run using its recorded module and variant. |
| RS-196 | S | Pause log display | Freeze the view long enough to inspect a message. |
| RS-197 | S | Scroll Logcat to end | Resume following incoming messages. |
| RS-198 | S | Clear Logcat view | Clear the selected Logcat buffer and continue receiving fresh output. |
| RS-199 | S | Filter to current package | Hide unrelated device logs during an app run. |
| RS-200 | S | Open another Logcat tab | Keep two device or filter views available simultaneously. |

**References:** [Build and run](https://developer.android.com/studio/run) · [Logcat](https://developer.android.com/studio/debug/logcat).

<a id="area-11"></a>

## 11. Managed debugging

Use JDWP or a compatible adapter for the managed runtime. Prove source mapping, suspension and cleanup on ART. Kotlin coroutine inspection needs extra runtime knowledge.

**Repo footholds:** `src/debugger.rs`, `src/debugger_client.rs`, `src/jdwp_transport.rs`, `src/debug_values.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-201 | B | Java/Kotlin debug attach | Bind to the intended debuggable process and relate its runtime locations to project source. |
| RS-202 | B | Source breakpoint binding | Resolve executable lines including classes loaded after the breakpoint is set. |
| RS-203 | B | Expression evaluation | Evaluate a supported expression in the selected suspended stack frame. |
| RS-204 | B | Exception breakpoints | Suspend on a selected exception type under the chosen caught/uncaught policy. |
| RS-205 | B | Watchpoints | Suspend on a supported field access or modification. |
| RS-206 | M | Conditional breakpoint | Stop on a line only when its expression evaluates true. |
| RS-207 | M | Non-suspending logpoint | Emit a value on a breakpoint hit while the app continues. |
| RS-208 | M | Kotlin coroutine debugging | Inspect supported suspended coroutines and their call stacks. |
| RS-209 | M | Smart Step Into | Select the particular call on a line containing multiple calls. |
| RS-210 | M | Evaluate watches | Refresh a named collection of expressions when execution pauses. |
| RS-211 | S | Step over | Advance to the next source line in the current frame. |
| RS-212 | S | Step into | Enter a called method when source and debug information are available. |
| RS-213 | S | Step out | Continue until control returns to the caller. |
| RS-214 | S | Run to cursor | Resume and stop at a temporary location in the active source. |
| RS-215 | S | Resume or pause execution | Return control to the app or suspend the current session. |
| RS-216 | S | Mute all breakpoints | Temporarily suppress stops while preserving each breakpoint. |
| RS-217 | S | Switch stack frame | Show locals for the selected caller. |
| RS-218 | S | Switch suspended thread | Show that thread's stack and current location. |
| RS-219 | S | Expand an object in Variables | Read supported fields without eagerly expanding its entire graph. |
| RS-220 | S | Detach debugger | Release the debugging session and resume a suspended app. |

**References:** [Debugger](https://developer.android.com/studio/debug) · [IntelliJ source navigation](https://www.jetbrains.com/help/idea/navigating-through-the-source-code.html).

<a id="area-12"></a>

## 12. Test execution and results

Ask Gradle or the instrumentation runner which tests actually ran. Attribute results to one invocation and device. Keep prior XML reports out of a failed or cancelled run.

**Repo footholds:** `src/testscope.rs`, `src/testreport.rs`, `src/instrumentation.rs`, `src/coverage.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-221 | B | Local JVM test runner | Execute one test class or method under the correct module and variant. |
| RS-222 | B | Instrumented test runner | Run Android tests on a selected serial and attribute results to that device. |
| RS-223 | B | Test results tree | Show class and method outcomes, assertion details and the relevant source frame. |
| RS-224 | B | Coverage visualization | Load real execution data and highlight covered and missed lines in the matching source revision. |
| RS-225 | B | Managed device test matrix | Run supported tests on configured Gradle-managed device profiles and compare results. |
| RS-226 | M | Debug a single test | Start the chosen test under the debugger and stop inside its body. |
| RS-227 | M | Parameterized test reporting | Keep distinct display names and results for repeated cases of one method. |
| RS-228 | M | Test recording with Espresso | Where available in the reference build, turn recorded UI actions into editable test code. |
| RS-229 | M | Test result import | Reopen an exported run and inspect failures without executing tests again. |
| RS-230 | S | Run from gutter | Infer the test method or class from the clicked marker. |
| RS-231 | S | Run all tests in package | Restrict discovery to the chosen package. |
| RS-232 | S | Rerun failed tests | Execute only identities that failed in the chosen run. |
| RS-233 | S | Stop a test run | Mark remaining work as interrupted and unblock the next run. |
| RS-234 | S | Show ignored tests | Distinguish skipped cases from passes and failures. |
| RS-235 | S | Sort tests by duration | Identify the slowest cases in a completed run. |
| RS-236 | S | Hide passing tests | Keep failures and their context visible in a large suite. |
| RS-237 | S | Open test declaration | Navigate from the result node to its test method. |
| RS-238 | S | Show assertion difference | Compare expected and actual multiline strings. |
| RS-239 | S | Show per-test console output | Attribute output to the test when the runner supplies identity. |
| RS-240 | S | Export results | Save a test report that can be opened outside the current session. |

**References:** [Android Studio testing](https://developer.android.com/studio/test/test-in-android-studio) · [Build and run](https://developer.android.com/studio/run).

<a id="area-13"></a>

## 13. CPU, memory, energy and trace profiling

Start with a Perfetto trace and a named main-thread event. JVM, native allocation, frames and power are different data sources with device/API-specific prerequisites.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-241 | B | System trace capture | Capture a bounded Perfetto trace from a selected device and open it independently. |
| RS-242 | B | CPU call-stack sampling | Attribute sampled stacks to methods in the selected process. |
| RS-243 | B | Java/Kotlin method tracing | Record instrumented method entries and exits on a compatible runtime. |
| RS-244 | B | Heap dump inspection | Open an HPROF dump and browse classes, instances and retained relationships. |
| RS-245 | B | Managed allocation recording | Identify allocation sites and compare object counts over a workload. |
| RS-246 | B | Native allocation profiling | Attribute sampled native allocations to symbolized stacks. |
| RS-247 | B | Power profiling | Display available power-rail measurements for a supported device and workload. |
| RS-248 | B | Frame timing analysis | Correlate delayed frames with work on application or render threads. |
| RS-249 | M | CPU flame chart | Aggregate call stacks and drill down from a hot frame to its callers. |
| RS-250 | M | Top-down and bottom-up views | Show the same recording grouped by calling path and by expensive callee. |
| RS-251 | M | Heap reference paths | Trace an object's references toward a GC root. |
| RS-252 | M | Native symbol resolution | Map addresses in a capture to the matching build's function names. |
| RS-253 | S | Choose profiling process | Confirm package, PID and device before capturing. |
| RS-254 | S | Select trace time range | Restrict summary statistics to a highlighted interval. |
| RS-255 | S | Zoom to trace event | Expand the chosen span to inspect neighboring work. |
| RS-256 | S | Expand a thread track | Expose scheduling and event slices for one named thread. |
| RS-257 | S | Inspect event duration | Read the recorded timestamps for a custom trace section. |
| RS-258 | S | Import saved capture | Open a supported recording without reconnecting the device. |
| RS-259 | S | Export system trace | Produce a file that a separate Perfetto viewer can open. |
| RS-260 | S | Trigger garbage collection | Request GC on a supported profiled process and observe the resulting sample. |

**References:** [Android profilers](https://developer.android.com/studio/profile) · [Perfetto](https://perfetto.dev/docs/).

<a id="area-14"></a>

## 14. Live app and device inspection

Inspect only an authorized, eligible process. Live app inspection may require instrumentation inside the app. For SQLite snapshots verify committed WAL data; for cloud quality data use an authorized service.

**Repo footholds:** `src/dbmodel.rs`, `src/dbsnapshot.rs`, `src/adbfiles.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-261 | B | Database Inspector | Query an app's system SQLite data while it runs and verify visibility of committed WAL rows. |
| RS-262 | B | Network Inspector | Capture supported network requests for a debuggable process and correlate request/response details. |
| RS-263 | B | Live Layout Inspector | Select a rendered view on a device and locate it in the live hierarchy. |
| RS-264 | B | Background Task Inspector | Observe WorkManager jobs and dependent chains in a running app. |
| RS-265 | B | App Quality Insights | With authorized Crashlytics or Android Vitals access, map real issues to corresponding source revisions. |
| RS-266 | M | Database cell editing | Commit an approved value change to the running app's database and verify the app observes it. |
| RS-267 | M | Network response rules | Apply a supported debug-session rule and verify the app receives the altered response. |
| RS-268 | M | 3D layout snapshot | Inspect overlapping layers of a captured view hierarchy. |
| RS-269 | M | Layout reference overlay | Overlay a reference image on an inspected layout and adjust opacity to spot misalignment. |
| RS-270 | M | Room DAO query shortcuts | Run a supported DAO query against the selected debug database. |
| RS-271 | S | Browse database schema | Expand tables, columns and indexes in the selected database. |
| RS-272 | S | Export database query results | Save the selected result set in a supported interchange format. |
| RS-273 | S | Toggle live table updates | Show newly committed rows while a table view stays open. |
| RS-274 | S | Inspect HTTP headers | View request and response headers for the selected network event. |
| RS-275 | S | Inspect response body | View a supported payload and its MIME type. |
| RS-276 | S | Inspect view bounds | Read measured dimensions for one selected live view. |
| RS-277 | S | Search view attributes | Filter the properties of the selected hierarchy node. |
| RS-278 | S | Capture a layout snapshot | Freeze UI state for inspection after disconnecting the phone. |
| RS-279 | S | Inspect a worker's state | Show its current status, run attempts and scheduling details. |
| RS-280 | S | Filter crash issues by release | Restrict issues to the app version associated with the current source. |

**References:** [Layout Inspector](https://developer.android.com/studio/debug/layout-inspector) · [Database Inspector](https://developer.android.com/studio/inspect/database) · [Network Inspector](https://developer.android.com/studio/debug/network-profiler) · [Background Task Inspector](https://developer.android.com/studio/inspect/task) · [App Quality Insights](https://developer.android.com/studio/debug/app-quality-insights).

<a id="area-15"></a>

## 15. Inspections, Android Lint and code quality

Integrate the Android Lint engine and language diagnostics. Preserve issue IDs, variant, source ranges and suppressions across both CLI and editor reports.

**Repo footholds:** `src/lsp.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-281 | B | Android Lint execution | Analyze the selected project or variant and collect Android-specific issue locations and IDs. |
| RS-282 | B | On-the-fly editor inspections | Update diagnostics against the open buffer as code changes. |
| RS-283 | B | Project inspection runner | Run a configurable inspection profile across a chosen scope and group findings. |
| RS-284 | B | Batch quick fixes | Preview a supported fix across files and apply the approved set with undo or rollback. |
| RS-285 | B | Lint baseline management | Preserve known findings while surfacing newly introduced regressions. |
| RS-286 | M | Inspection profile configuration | Enable rules and set severity separately at project and IDE level. |
| RS-287 | M | Suppression insertion | Add the narrowest supported annotation, XML attribute or configuration entry. |
| RS-288 | M | Data-flow nullability analysis | Warn where a possibly null value is dereferenced with a concrete code path. |
| RS-289 | M | Unused resource detection | List unreferenced Android resources with variant-aware reachability. |
| RS-290 | M | API compatibility inspection | Flag calls requiring a newer platform than the consuming module's minimum SDK. |
| RS-291 | M | Accessibility lint | Identify a supported missing label or touch-target issue at its source. |
| RS-292 | S | Open next problem | Jump between diagnostics by severity from the editor. |
| RS-293 | S | Show issue explanation | Display an Android lint issue's ID, rationale and remediation. |
| RS-294 | S | Filter Problems by severity | Hide informational findings while retaining errors. |
| RS-295 | S | Inspect just the current file | Show a scoped report for one selected document. |
| RS-296 | S | Set a rule severity | Reclassify one lint check for the project. |
| RS-297 | S | Show available intentions | Open context actions for the caret location. |
| RS-298 | S | Preview quick-fix changes | Compare affected lines before accepting the edit. |
| RS-299 | S | Navigate to a related location | Open the secondary source span supplied by an inspection. |
| RS-300 | S | Export inspection results | Write a machine-readable report preserving paths, IDs and severity. |

**References:** [Android Lint](https://developer.android.com/studio/write/lint) · [Code editing](https://developer.android.com/studio/write) · [IntelliJ refactorings](https://www.jetbrains.com/help/idea/refactoring-source-code.html).

<a id="area-16"></a>

## 16. Git, diffs and local history

Use Git for repository transitions and Rust for review UI. Exercise partial staging and conflicts in disposable repositories. Local History remains a separate local recovery mechanism.

**Repo footholds:** `src/gitparse.rs`, `src/gitblame.rs`, `src/gitlog.rs`, `src/diff.rs`, `src/history.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-301 | B | Commit workflow | Review changes, select the intended content and create a local commit. |
| RS-302 | B | Three-way merge editor | Resolve conflicting edits with base, left and right panes and verify the merged file. |
| RS-303 | B | Interactive rebase | Reorder, squash or reword local commits with recovery for conflicts. |
| RS-304 | B | History browser | Filter commits by path, author or branch and inspect a selected change. |
| RS-305 | B | Local History restoration | Recover a previous local file revision even before the first Git commit. |
| RS-306 | M | Partial hunk staging | Stage selected lines while leaving neighboring edits in the worktree. |
| RS-307 | M | Shelf and unshelve changes | Save a named local change set and restore it later. |
| RS-308 | M | Cherry-pick a commit | Apply a chosen commit and report conflicts without losing local work. |
| RS-309 | M | Compare revisions | Show changes to one file between any two selected revisions. |
| RS-310 | M | Git log graph | Show branch topology and parent relationships across merges. |
| RS-311 | S | New branch from current revision | Create a named local branch at the selected commit. |
| RS-312 | S | Switch branches | Change branches and surface conflicts with working edits. |
| RS-313 | S | Fetch remotes | Update remote-tracking refs without touching working files. |
| RS-314 | S | Push preview | Show the outgoing branch and commits before pushing. |
| RS-315 | S | Annotate with blame | Show the last changing commit per source line. |
| RS-316 | S | Show file history | List revisions affecting a selected project file. |
| RS-317 | S | Copy commit hash | Copy the full identifier of a selected commit. |
| RS-318 | S | Revert a working-tree hunk | Restore selected lines and leave other hunks intact. |
| RS-319 | S | Add to ignore rules | Write an appropriate ignore pattern for the selected untracked path. |
| RS-320 | S | Show whitespace in diff | Make whitespace-only changes visible or ignorable. |

**References:** [IntelliJ Git integration](https://www.jetbrains.com/help/idea/using-git-integration.html) · [Studio workspace](https://developer.android.com/studio/intro/user-interface).

<a id="area-17"></a>

## 17. Packaging, signing and artifact analysis

Use the Android build tools for signing, decoding and bundle handling. Match mappings and symbols to the exact artifact. Use throwaway development keys for acceptance tests.

**Repo footholds:** `src/apk.rs`, `src/apkentries.rs`, `src/manifestinfo.rs`, `src/proguardparse.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-321 | B | Signed release artifact wizard | Produce a verified signed artifact using an explicitly selected signing configuration. |
| RS-322 | B | Android App Bundle generation | Build the chosen release variant as an AAB and find the exact output. |
| RS-323 | B | APK Analyzer | Open a packaged APK and attribute its size to files and components. |
| RS-324 | B | Compare two APKs | Explain size changes between builds by matching corresponding entries. |
| RS-325 | B | DEX code inspection | Browse packaged classes, methods and references including supported deobfuscation data. |
| RS-326 | M | Decode packaged resources | Inspect an APK's resource table, IDs and configuration-specific values. |
| RS-327 | M | Inspect binary AndroidManifest | Decode the manifest actually shipped in the selected APK. |
| RS-328 | M | Debug a prebuilt APK | Attach source and symbols to a debuggable packaged app and stop at a mapped line. |
| RS-329 | M | Keystore creation | Create a keystore and alias with user-supplied credentials and validity settings. |
| RS-330 | M | Bundle-based deployment | Install device-compatible APK splits generated from the selected bundle. |
| RS-331 | S | Select signing alias | List aliases available in the chosen keystore. |
| RS-332 | S | Choose signing schemes | Expose schemes supported by the selected wizard/tool version. |
| RS-333 | S | Show compressed versus raw size | Explain why an entry's APK contribution differs from its uncompressed size. |
| RS-334 | S | Inspect DEX method count | Display defined or referenced method totals for a selected DEX. |
| RS-335 | S | Filter DEX packages | Narrow the class tree to an application namespace. |
| RS-336 | S | Load R8 mapping | Restore readable names for matching obfuscated code. |
| RS-337 | S | Inspect final SDK declarations | Read minimum and target SDK from the packaged manifest. |
| RS-338 | S | Extract an APK entry | Save a selected file's bytes unchanged to a user-chosen location. |
| RS-339 | S | Preview packaged XML | Inspect a compiled layout entry in readable form. |
| RS-340 | S | Show estimated download size | Label the tool's estimate distinctly from exact on-disk APK bytes. |

**References:** [APK Analyzer](https://developer.android.com/studio/debug/apk-analyzer) · [App signing](https://developer.android.com/studio/publish/app-signing) · [Android build model](https://developer.android.com/build) · [Manifest merging](https://developer.android.com/build/manage-manifests).

<a id="area-18"></a>

## 18. C/C++, NDK and native debugging

Use NDK/CMake metadata, a C/C++ language service and LLDB for the supported ABI. Prove managed/native attach together on a debuggable NDK fixture.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-341 | B | CMake Android project import | Resolve CMake targets, ABIs and build configurations through the Android model. |
| RS-342 | B | Native code intelligence | Provide C/C++ completion and definitions using the actual target's compilation flags. |
| RS-343 | B | Native debugger integration | Stop in Android C++ code and inspect stack frames with LLDB and matching symbols. |
| RS-344 | B | Java/native dual debugging | Follow a JNI transition with managed and native debugger sessions attached to the same process. |
| RS-345 | B | Native crash symbolization | Resolve tombstone addresses to source using build-matched unstripped libraries. |
| RS-346 | M | ndk-build project support | Import an Android.mk/Application.mk project and expose its targets. |
| RS-347 | M | Native build variant selection | Update compile commands after changing ABI or build type. |
| RS-348 | M | JNI declaration navigation | Move between a managed native declaration and its C/C++ implementation. |
| RS-349 | M | Native dependency configuration | Link an imported or Prefab dependency and resolve its headers for editing. |
| RS-350 | M | Native memory watches | Inspect memory at an address and refresh it while stepping. |
| RS-351 | M | LLDB data breakpoints | Stop when a supported memory location is written. |
| RS-352 | M | Disassembly view | Inspect instructions around the current program counter when source is unavailable. |
| RS-353 | S | Add C++ source file | Create the native source and attach it to the correct target. |
| RS-354 | M | New native app template | Generate a starter JNI project using an installed NDK and CMake. |
| RS-355 | S | Select NDK version | Resolve the project's pinned side-by-side NDK installation. |
| RS-356 | S | Set native debugger type | Choose native-only or dual attach for an Android run configuration. |
| RS-357 | S | Add symbol directory | Resolve a native frame using user-provided matching debug symbols. |
| RS-358 | S | Inspect CPU registers | Display registers of the stopped native thread. |
| RS-359 | S | Execute LLDB console command | Send a user-entered debugger command and show its output. |
| RS-360 | S | Navigate to a header | Open the header that the selected target's include path actually resolves. |

**References:** [Native Android projects](https://developer.android.com/studio/projects/add-native-code) · [Debugger](https://developer.android.com/studio/debug) · [Android build model](https://developer.android.com/build).

<a id="area-19"></a>

## 19. Android project assistants, navigation and assets

Implement the file/model change behind each assistant and verify it with Android tooling. Some assistants depend on service accounts, website ownership, or a specific project type.

**Repo footholds:** `src/manifestinfo.rs`, `src/artifactcoords.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-361 | B | App Links Assistant | Connect a web domain and activity, generate the association data and test a verified link. |
| RS-362 | B | Target SDK Upgrade Assistant | Identify behavior changes across API levels and record completed migration steps. |
| RS-363 | B | Navigation graph editor | Create destinations and actions and write a valid Jetpack Navigation XML graph. |
| RS-364 | B | Firebase project integration | With an authorized account, connect a selected app and apply the chosen SDK configuration. |
| RS-365 | M | Nested navigation graphs | Move destinations into a graph with an explicit entry destination. |
| RS-366 | M | Navigation arguments | Define typed arguments and verify values delivered to a destination. |
| RS-367 | M | Navigation deep links | Associate a path pattern with a destination and verify matching parameters. |
| RS-368 | M | Navigation action animations | Set transition resources on an action and verify the generated XML. |
| RS-369 | M | Image Asset Studio notification icons | Generate density variants from one suitable input and inspect their silhouettes. |
| RS-370 | M | WebP conversion with preview | Convert eligible images, preview the result and compare sizes before replacing files. |
| RS-371 | M | Digital Asset Links generation | Produce association JSON using the intended application ID and signing fingerprint. |
| RS-372 | S | Choose graph start destination | Change the first screen for a newly opened graph. |
| RS-373 | S | Add a global navigation action | Make an action addressable from multiple destinations. |
| RS-374 | S | Configure pop-up behavior | Set the navigation target popped from the back stack and its inclusive flag. |
| RS-375 | S | Set a destination's label | Edit the graph label without changing the destination class. |
| RS-376 | S | Set a destination preview layout | Choose a design-time layout for a fragment destination. |
| RS-377 | S | Inspect navigation graph XML | Switch from design view to the corresponding graph source. |
| RS-378 | S | Inspect WebP quality changes | Compare source and compressed preview at a selected quality. |
| RS-379 | S | Add URL host and path | Persist a matching intent filter in the correct manifest. |
| RS-380 | S | Check a domain association | Report verification state on the selected device and domain. |

**References:** [App Links Assistant](https://developer.android.com/studio/write/app-link-indexing) · [SDK Upgrade Assistant](https://developer.android.com/build/sdk-upgrade-assistant) · [Navigation Editor](https://developer.android.com/guide/navigation/design/editor) · [Firebase Android setup](https://firebase.google.com/docs/android/setup) · [WebP conversion](https://developer.android.com/studio/write/convert-webp).

<a id="area-20"></a>

## 20. Shared editor tools and team workflows

Reuse open tools and documented APIs where appropriate. Team and AI integrations depend on account access. Plugin management here means managing compatible Rust extensions; running IntelliJ binary plugins would be a separate platform project.

**Repo footholds:** `src/markdown.rs`, `src/jsonoutline.rs`, `src/gitlog.rs`, `src/terminal.rs`.

| ID | Size | Feature | Example acceptance check |
|---|:---:|---|---|
| RS-381 | B | Structural search and replace | Match a source construct with typed placeholders and preview the transformed matches. |
| RS-382 | B | Pull request review | With an authorized host account, view a review's diff and discuss a line at the right revision. |
| RS-383 | B | Plugin lifecycle management | Discover compatible Rust Studio extensions, install, disable and update them through a versioned native API. |
| RS-384 | B | AI-assisted code editing | With an authorized model provider, preview multi-file edits and let the developer accept selected changes. |
| RS-385 | M | Java bytecode decompiler view | Open a dependency class without sources and navigate its reconstructed members. |
| RS-386 | M | Markdown preview | Render headings, code and local links alongside the current unsaved document. |
| RS-387 | M | JSON schema assistance | Use a selected schema for property completion and validation. |
| RS-388 | M | EditorConfig support | Apply nested project formatting settings to the correct source files. |
| RS-389 | M | Patch file application | Preview a unified patch and report hunks that cannot apply. |
| RS-390 | M | External file-change detection | Notice file creation, deletion or renaming while the project is open. |
| RS-391 | S | Attach library sources | Associate a dependency with its sources so navigation opens readable code. |
| RS-392 | S | Copy qualified reference | Copy a symbol name suitable for sharing with another developer. |
| RS-393 | S | Toggle read-only file state | Display whether a file can be edited and react to permission changes. |
| RS-394 | S | Choose file encoding | Reopen or convert text in a chosen encoding with a preview of the effect. |
| RS-395 | S | Toggle editor line numbers | Apply the visibility preference while retaining caret navigation. |
| RS-396 | S | Show execution gutter markers | Identify runnable classes or entry points in a source file. |
| RS-397 | S | Speed search in project tree | Select a matching tree entry by typing its name. |
| RS-398 | S | View TODO comments | List supported comment markers and open the source line. |
| RS-399 | S | Compare a file with clipboard | Open a diff between the active document and clipboard text without modifying either. |
| RS-400 | S | Terminal command history | Recall a prior command in the current terminal session. |

**References:** [Code editing](https://developer.android.com/studio/write) · [Studio keyboard actions](https://developer.android.com/studio/intro/keyboard-shortcuts) · [Structural search](https://www.jetbrains.com/help/idea/structural-search-and-replace.html) · [IntelliJ Git integration](https://www.jetbrains.com/help/idea/using-git-integration.html) · [IntelliJ plugin management](https://www.jetbrains.com/help/idea/managing-plugins.html) · [AI in Android Studio](https://developer.android.com/studio/gemini/overview).

## What counts as progress

For a new ticket, record the ID, reference build, supported project types, required tool versions, repeatable acceptance steps and evidence. A screenshot can demonstrate presentation; a cross-module rename needs a correct diff, a rebuild and a passing test. For a deployment feature, record the application ID and device serial. For a profiler, compare exported data against an independent viewer. Keep unverified cases visible instead of publishing a percentage based on the number of buttons.
Always take some time to use the Reverse engineer anything and docs of the android studio before implementing its feature to ensure that the features are just alike android studio utself
