# Rust Studio · Android Studio workflow port catalog, volume 2

**400 additional Windows IDE roadmap targets, RS-401 through RS-800.** This volume continues the [first 400 targets](Rust-Studio-400-Feature-Port-Catalog.md). The two volumes together contain 800 numbered targets. Each row has an observable acceptance check. The size mix in this volume is **103 big, 122 medium and 175 small**.

## What the 800 cover

The goal is to let an Android developer open their own project, work in Kotlin or Java, build, debug, test and ship from a native Rust IDE. This volume fills in work behind familiar actions. For example, RS-084 in volume 1 shows the dependency graph. RS-501 here explains **why Gradle selected a particular version** when two libraries disagree. Both can be tested independently.

Treat 800 as a planning boundary. Exact parity depends on the Android Studio build, bundled plugins, SDK packages, device API and hardware. The references establish feature families. Some rows propose a Rust interface for a documented toolchain operation. Verify the exact interaction against the chosen reference build before describing it as ported. An item earns completion when its check succeeds through Rust Studio on a representative project.

## Five workflows to try first

| Use case | What success looks like | New targets |
|---|---|---|
| First launch on Windows | A clean profile shows the welcome window. After opening a real project, Android view groups the module correctly and can follow the active source file. | RS-420, RS-401, RS-408 |
| A dependency upgrade breaks a flavor | Explain the version Gradle chose, diagnose a missing variant attribute and find the change in the lockfile. | RS-501, RS-505, RS-502 |
| Refactor a library API | Extract an interface, update field callers through accessors and identify a conflicting member move before changing files. | RS-461, RS-468, RS-480 |
| Reproduce a flaky Android test | Isolate instrumentation runs, pass a reproduction argument, and inspect the screenshot produced by the failing case. | RS-623, RS-632, RS-640 |
| Investigate a slow release build of an app | Collect a startup benchmark, trace a delayed thread across a Binder call and compare the result after a fix. | RS-621, RS-642, RS-643, RS-629 |

## Index

| Targets | Feature area | Priority |
|---|---|---|
| RS-401–RS-420 | [Project views and workspace organization](#area-21) | Daily |
| RS-421–RS-440 | [Everyday text editing](#area-22) | Daily |
| RS-441–RS-460 | [Finding code, templates and documentation](#area-23) | Daily |
| RS-461–RS-480 | [Structural refactoring](#area-24) | Daily |
| RS-481–RS-500 | [Kotlin and Java authoring](#area-25) | Daily |
| RS-501–RS-520 | [Gradle configuration and dependency maintenance](#area-26) | Daily |
| RS-521–RS-540 | [Android resources, images and XML](#area-27) | Regular |
| RS-541–RS-560 | [Android app architecture and delivery modules](#area-28) | Regular |
| RS-561–RS-580 | [Emulator hardware and environment controls](#area-29) | Regular |
| RS-581–RS-600 | [Device maintenance and ADB utilities](#area-30) | Regular |
| RS-601–RS-620 | [Debugger controls and postmortem analysis](#area-31) | Daily |
| RS-621–RS-640 | [Testing infrastructure and benchmarks](#area-32) | Regular |
| RS-641–RS-660 | [Trace analysis, jank and memory diagnostics](#area-33) | Specialist |
| RS-661–RS-680 | [Git repository and branch operations](#area-34) | Regular |
| RS-681–RS-700 | [Changes, patches and collaboration](#area-35) | Regular |
| RS-701–RS-720 | [Release artifacts and distribution diagnostics](#area-36) | Specialist |
| RS-721–RS-740 | [CMake, C++ and native development](#area-37) | Specialist |
| RS-741–RS-760 | [Wear OS, TV and Android for Cars](#area-38) | Specialist |
| RS-761–RS-780 | [Accessibility, settings and Windows integration](#area-39) | Daily |
| RS-781–RS-800 | [Motion Editor and runtime inspectors](#area-40) | Regular |

**Size** estimates the work assuming prerequisite systems exist. **B** covers a subsystem or a difficult correctness problem. **M** covers a bounded integration or substantial action. **S** covers a focused action. Priority reflects this project’s intended Windows audience. Device- or service-dependent checks require the named target, provider or capability.

<a id="area-21"></a>

## 21. Project views and workspace organization

Shared IDE and Android project workflows.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-401 | B | Android project view | Switch from the disk hierarchy to Android view and see a flavor’s resources grouped under its module. |
| RS-402 | B | Custom named scopes | Define production Kotlin files excluding generated code and reuse the scope in two tools. |
| RS-403 | B | Working sets in the project tree | Build a view containing two unrelated packages and reopen that view after restart. |
| RS-404 | B | Module unloading | Unload a sample module and confirm its files leave the index while its Gradle files remain on disk. |
| RS-405 | M | File nesting rules | Nest related files by a user-defined suffix and show the same files as peers when the rule is disabled. |
| RS-406 | M | Compact intermediate packages | Collapse three single-child package levels and expand them when a sibling package appears. |
| RS-407 | M | Flatten package hierarchy | Show two deep packages as siblings while preserving each fully qualified name. |
| RS-408 | M | Always select the open file | Navigate by symbol and watch the tree reveal the new editor file. |
| RS-409 | M | Autoscroll from tree to editor | Select a source file using arrow keys and see the editor follow the selection. |
| RS-410 | M | Project tree file-type visibility | Hide compiled files in the tree while keeping Kotlin sources visible. |
| RS-411 | S | Open files by drag and drop | Drop two files from Windows Explorer into an editor group and open both without changing the project root. |
| RS-412 | S | Copy project-relative path | Copy a nested file path and resolve it from the repository root. |
| RS-413 | S | Copy path from content root | In a nested module, copy a path beginning at that module’s configured root. |
| RS-414 | S | Create package hierarchy | Enter a dotted package name and verify the matching directory chain on disk. |
| RS-415 | S | Create sibling directory | Add a directory beside the selected folder and keep the tree selection on the result. |
| RS-416 | S | Mark folder excluded | Exclude a generated dump folder and verify its unique file disappears from file search. |
| RS-417 | S | Show excluded nodes | Reveal an excluded folder in the tree while it stays outside the search index. |
| RS-418 | S | Open folder in terminal | Open a terminal on a nested module and confirm its initial working directory. |
| RS-419 | S | Expand tree one level | Expand a parent with the keyboard while leaving grandchildren collapsed. |
| RS-420 | S | Welcome screen on empty startup | Start with a clean Windows profile and verify the welcome window appears before any editor, even when no project has ever been opened. |

Feature family references · [Android project views](https://developer.android.com/studio/intro) · [IntelliJ Project tool window](https://www.jetbrains.com/help/idea/project-tool-window.html)

<a id="area-22"></a>

## 22. Everyday text editing

Shared editor workflows.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-421 | B | Language injections | Edit an SQL fragment inside a Kotlin string and resolve SQL tokens without changing the host string. |
| RS-422 | B | Column selection and rectangular paste | Paste three unequal lines into a rectangular selection and verify the resulting columns. |
| RS-423 | B | Editor macro recording and replay | Record two edits and a cursor movement and replay the sequence in a second file. |
| RS-424 | B | Postfix expression templates | Expand a boolean expression with a postfix condition and preserve its parentheses. |
| RS-425 | B | Syntax-aware statement movement | Move an entire nested statement above its sibling with comments and braces intact. |
| RS-426 | M | Join lines by language rules | Join two Java string literals and verify that the result compiles to the same value. |
| RS-427 | M | Complete current statement | Finish a partially typed Java conditional and place the caret inside its generated body. |
| RS-428 | M | Smart Enter in string literals | Split a Java string and preserve both the value and escaped characters. |
| RS-429 | M | Paste from another language context | Paste multiline text into a Java literal and verify the decoded value matches the clipboard. |
| RS-430 | M | Rearrange declarations by rule | Group fields before constructors while keeping the configured member order within each group. |
| RS-431 | S | Transpose adjacent characters | Swap the letters around the caret in the middle of a word. |
| RS-432 | S | Toggle case of selection | Change a mixed-case selection to uppercase without touching the adjacent word. |
| RS-433 | S | Sort selected lines | Sort only the highlighted import-like text in a scratch buffer. |
| RS-434 | S | Reverse selected lines | Reverse a block containing duplicate lines and retain both copies. |
| RS-435 | S | Remove duplicate lines | Deduplicate a selection and preserve the first occurrence of each line. |
| RS-436 | S | Trim trailing whitespace | Strip spaces from line ends while leaving indentation on populated lines intact. |
| RS-437 | S | Insert line above | From the middle of a statement, open an indented blank line above it. |
| RS-438 | S | Select current line | Select the full logical line even when it wraps onto two display lines. |
| RS-439 | S | Move by word segment | Move through the parts of a camelCase identifier with the configured shortcut. |
| RS-440 | S | Toggle overwrite mode | Type one character over existing text and verify Insert switches back to insertion. |

Feature family references · [Editing source code](https://www.jetbrains.com/help/idea/working-with-source-code.html)

<a id="area-23"></a>

## 23. Finding code, templates and documentation

Shared IDE navigation and authoring workflows.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-441 | B | Language-aware duplicate code detection | Locate two equivalent code blocks with different local names and show their paired source ranges. |
| RS-442 | B | Dependency structure analysis | Calculate module or package dependencies from source and highlight an actual cycle. |
| RS-443 | B | Backward dependency analysis | Starting at a library package, list production packages that reference it and the source edges. |
| RS-444 | B | Custom file templates | Create a Kotlin file from a user-defined template with prompted fields and the correct package. |
| RS-445 | B | External documentation mappings | Bind a library version to its API documentation and open the matching class page from a symbol. |
| RS-446 | M | Go to related test or production class | From a test class jump to its subject and navigate back to the test. |
| RS-447 | M | Navigate to super declaration | On a method with two interface parents, offer both original declarations. |
| RS-448 | M | Navigate to next method | Move between sibling method declarations while skipping nested lambdas. |
| RS-449 | M | Template expansion contexts | Restrict a user template to Kotlin comments and verify it is offered in a comment but absent in executable code. |
| RS-450 | M | Emmet abbreviation expansion | Expand a nested markup abbreviation into correctly nested XML elements. |
| RS-451 | S | Search selected text in current file | Start a local search from a selection and retain the exact selected phrase. |
| RS-452 | S | Incremental editor search | Extend a query one letter at a time and update the highlight before pressing Enter. |
| RS-453 | S | Search in selection | Replace a word inside a selected block while leaving the same word outside it untouched. |
| RS-454 | S | Preserve case during replacement | Replace three case variants and retain each occurrence’s capitalization pattern. |
| RS-455 | S | Pin a search result tab | Keep the first search visible while running a second query. |
| RS-456 | S | Exclude a match from replacement | Uncheck one matching occurrence and verify it survives Replace All. |
| RS-457 | S | Group usages by access type | Separate reads and writes of the same mutable field. |
| RS-458 | S | Show method separators | Enable separators and verify boundaries appear between two adjacent declarations. |
| RS-459 | S | Copy a Markdown link to a symbol | Copy a source symbol as a Markdown link and resolve its relative destination from a project note. |
| RS-460 | S | Generate documentation stub | Produce parameter and return tags that match a Java method signature. |

Feature family references · [File and editor navigation](https://www.jetbrains.com/help/idea/project-tool-window.html) · [Custom template variables and contexts](https://www.jetbrains.com/help/idea/creating-and-editing-live-templates.html)

<a id="area-24"></a>

## 24. Structural refactoring

Shared JVM refactoring workflows. Include mixed-language callers where the operation supports them.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-461 | B | Extract interface | Select two public methods and generate an interface implemented by the original class. |
| RS-462 | B | Extract superclass | Move selected state and behavior into a new parent and compile the resulting child. |
| RS-463 | B | Extract delegate | Move a coherent group of methods behind a delegate and retain the original class’s public calls. |
| RS-464 | B | Invert boolean contract | Flip a boolean method’s meaning and update its callers so the same tests pass. |
| RS-465 | B | Convert instance method to static | Make an implicit receiver explicit and update calls across files. |
| RS-466 | B | Pull members up | Move common behavior from a child to its existing parent and verify inherited dispatch. |
| RS-467 | B | Push members down | Move a parent method into selected subclasses and surface callers that would become invalid. |
| RS-468 | B | Encapsulate field usages | Turn a public field private and rewrite external reads and writes through accessors. |
| RS-469 | B | Inline method body | Replace a call with its body and preserve single evaluation of arguments with side effects. |
| RS-470 | B | Introduce parameter object | Group related arguments into a type and rewrite multiple callers consistently. |
| RS-471 | M | Introduce named constant | Lift a repeated literal into a constant of the correct type and update selected occurrences. |
| RS-472 | M | Introduce field from expression | Promote a local expression to instance state using the chosen initialization location. |
| RS-473 | M | Move static member | Move one static utility to another existing class and repair imports at call sites. |
| RS-474 | M | Convert local variable to parameter | Pass a formerly local value from all known callers and compile both modules. |
| RS-475 | M | Replace constructor with factory method | Generate a factory and redirect constructor call sites to it. |
| RS-476 | M | Replace inheritance with delegation | Delegate the chosen parent operations and retain the behavior of existing callers. |
| RS-477 | M | Wrap method return value | Introduce a return wrapper and update external consumers to read the wrapped result. |
| RS-478 | M | Convert anonymous class to named class | Lift an anonymous listener to a declaration and preserve captured values. |
| RS-479 | M | Make inner class static | Pass the outer instance explicitly where needed and compile affected constructors. |
| RS-480 | M | Preview refactoring conflicts | Attempt a member move that would hide an inherited method and locate the conflicting declaration before editing. |

Feature family references · [JVM refactoring](https://www.jetbrains.com/help/idea/refactoring-source-code.html)

<a id="area-25"></a>

## 25. Kotlin and Java authoring

Shared JVM language tooling. Specific intentions depend on compiler level.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-481 | B | Java-to-Kotlin file conversion | Convert a Java class used by Kotlin and build its existing test suite. |
| RS-482 | B | Kotlin bytecode inspection | Compile a selected Kotlin file and locate the JVM instructions for a chosen function. |
| RS-483 | B | Java Stream pipeline debugger | Step through a stream and identify the element discarded by a filter. |
| RS-484 | B | Kotlin multiplatform expect/actual navigation | From common code choose the Android actual declaration among multiple platform targets. |
| RS-485 | B | Java exception-flow analysis | Starting at a throw, show the call path to the catch block that handles it. |
| RS-486 | M | Generate equality and hash methods | Choose two of three fields and verify equal objects produce identical hashes. |
| RS-487 | M | Generate forwarding methods | Delegate chosen interface operations to an existing field and compile the result. |
| RS-488 | M | Generate constructor from fields | Select two final fields and generate a constructor that initializes both. |
| RS-489 | M | Kotlin sealed-branch completion | Add missing when branches from a sealed hierarchy and retain existing branch bodies. |
| RS-490 | M | Convert Java class to record | Convert an eligible immutable data carrier and flag callers requiring accessor changes. |
| RS-491 | M | Convert Kotlin property to function | Rewrite property reads as calls and preserve receiver qualification. |
| RS-492 | M | Convert expression body to block | Expand a Kotlin expression function and insert return only where required. |
| RS-493 | M | Add explicit Kotlin type | Materialize the inferred generic type of a public property and compile it. |
| RS-494 | M | Convert string concatenation to template | Convert a Kotlin expression containing a dollar sign and preserve its evaluated string. |
| RS-495 | S | Convert SAM object to lambda | Replace a single-method Java listener implementation and retain its parameter binding. |
| RS-496 | S | Generate toString | Choose visible fields and verify an excluded field never appears in the output. |
| RS-497 | S | Create declaration from usage | Resolve an unknown function call by generating a correctly typed stub in its owner. |
| RS-498 | S | Show inferred type in editor | Ask for the type of a chained generic expression and display its concrete type arguments. |
| RS-499 | S | Show parameter-name inlay hints | Enable hints and identify the meaning of two adjacent boolean literals. |
| RS-500 | S | Toggle fully qualified type spelling | Shorten a qualified type where unambiguous and retain qualification on a name collision. |

Feature family references · [JVM code generation](https://www.jetbrains.com/help/idea/generating-code.html) · [Java Stream debugger](https://www.jetbrains.com/help/idea/analyze-java-stream-operations.html)

<a id="area-26"></a>

## 26. Gradle configuration and dependency maintenance

Gradle and Android Gradle Plugin integrations. Some actions can delegate directly to the wrapper.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-501 | B | Dependency conflict explanation | Select a resolved module and explain which request or constraint selected its version. |
| RS-502 | B | Dependency locking workflow | Generate lock state with the wrapper and show the exact diff after upgrading one library. |
| RS-503 | B | Dependency verification metadata | Generate verification metadata using Gradle and surface a verification failure for a changed local fixture. |
| RS-504 | B | Convention plugin authoring | Navigate from a convention plugin applied in an app module to its implementation in build logic. |
| RS-505 | B | Variant matching diagnostics | Explain why a consumer cannot select a producer variant using the requested and offered attributes. |
| RS-506 | B | Gradle wrapper upgrade | Change the wrapper version through its supported task and report the new version on the next invocation. |
| RS-507 | M | Maven publication to local repository | Publish a fixture library locally and resolve its coordinates from a separate consumer. |
| RS-508 | M | Extract dependency into version catalog | Replace an inline coordinate with an alias and preserve the resolved version. |
| RS-509 | M | Gradle configuration-cache report | Open the report for an incompatible build and locate the task or property causing the failure. |
| RS-510 | M | Gradle Java toolchain discovery | Show the compiler JDK chosen for a task when it differs from the JVM running Gradle. |
| RS-511 | M | Create build type | Add staging derived from debug and build the resulting assemble task. |
| RS-512 | M | Create product flavor dimension | Add a dimension with two flavors and verify that both variants exist. |
| RS-513 | M | Edit manifest placeholders | Change a placeholder for one flavor and inspect its expanded value in the merged manifest. |
| RS-514 | M | Edit build configuration fields | Add a typed build constant and compile a reference to it from the target variant. |
| RS-515 | M | Explain dependency scope | Show whether a declared library reaches a consumer’s compile classpath through api or implementation. |
| RS-516 | M | Inspect outgoing artifacts | List a producer module’s published artifacts and locate the file for a selected variant. |
| RS-517 | S | Run Gradle task dry run | Preview task order and verify that no task actions executed. |
| RS-518 | S | Rerun tasks ignoring up-to-date state | Re-execute a previously up-to-date fixture task and observe a fresh output marker. |
| RS-519 | S | Inspect Gradle deprecation origins | Expand a warning and locate its originating build script or named plugin. |
| RS-520 | S | Choose Gradle user home | Point a fixture at a separate Gradle cache and verify the effective location. |

Feature family references · [Android build variants](https://developer.android.com/build/build-variants) · [Gradle dependency diagnostics](https://docs.gradle.org/current/userguide/viewing_debugging_dependencies.html)

<a id="area-27"></a>

## 27. Android resources, images and XML

Android authoring workflows, including tooling supplied by the SDK.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-521 | B | Nine-patch editor | Mark stretch and content regions and verify an enlarged fixture preserves its corners. |
| RS-522 | B | Theme inheritance explorer | Trace an attribute through a child theme, its parent and the platform default. |
| RS-523 | B | Android data binding expressions | Resolve a variable and adapter inside a layout expression and report a mismatched setter type. |
| RS-524 | B | View binding navigation | Jump from a generated binding field to its exact XML view in the active layout. |
| RS-525 | B | Resource shrinker report inspection | Explain why one apparently unused drawable remains reachable in a release fixture. |
| RS-526 | M | Resource overlay provenance | List competing versions of one resource and identify the winning source for a flavor. |
| RS-527 | M | Create style from XML attributes | Move selected view attributes into a reusable style and verify identical rendering. |
| RS-528 | M | Extract included layout | Turn a selected XML subtree into a reusable layout and compile both consuming layouts. |
| RS-529 | M | Themed launcher icon layer | Add a monochrome layer to an existing adaptive icon and verify a supported launcher can theme it. |
| RS-530 | M | Animated vector timeline preview | Play a vector path animation and pause it at a reproducible intermediate frame. |
| RS-531 | S | Inspect density-specific bitmap dimensions | Show the intended dp size of two density variants of the same bitmap. |
| RS-532 | S | Lint nine-patch stretch seams | Enable bad-patch analysis on a fixture with a deliberately uneven stretch region and locate the marked region. |
| RS-533 | S | Edit bitmap tiling mode | Wrap a bitmap in a repeat-mode drawable and verify its pattern tiles without stretching on a larger surface. |
| RS-534 | S | Convert dp and px for a density | Enter 24 dp at xhdpi and show 48 physical pixels. |
| RS-535 | S | Insert a plural quantity | Add a locale-specific quantity entry while preserving the required other entry. |
| RS-536 | S | Reorder string-array items | Move one array item and verify the runtime index order. |
| RS-537 | S | Escape Android string literals | Insert a quoted string with an apostrophe and round-trip its value through AAPT2. |
| RS-538 | S | Complete framework XML attributes | Offer only attributes applicable to the selected widget and namespace. |
| RS-539 | S | Declare missing XML namespace | Resolve a prefixed layout attribute by adding one declaration to its root. |
| RS-540 | S | Generate pseudolocalized resources | Enable pseudolocales in a debug fixture and display accented and bidirectional strings without committing translated resource files. |

Feature family references · [Nine-patch editing](https://developer.android.com/studio/write/draw9patch) · [Android data binding](https://developer.android.com/topic/libraries/data-binding)

<a id="area-28"></a>

## 28. Android app architecture and delivery modules

Android project capabilities from Jetpack, AGP and Play delivery tools. Use adapters or generated-source indexes where appropriate.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-541 | B | Dynamic feature delivery modeling | Resolve a base module and its on-demand feature and show which direction their dependencies run. |
| RS-542 | B | Play Asset Delivery pack modeling | Associate a sample asset pack with the application bundle and identify its delivery mode. |
| RS-543 | B | Safe Args generated API support | Navigate from a generated Directions factory to the corresponding action and argument declaration. |
| RS-544 | B | Room schema migration testing | Run an instrumented migration fixture between exported schemas and identify a missing column. |
| RS-545 | B | AIDL authoring support | Resolve a parcelable and interface imported from another source root and build the generated binder. |
| RS-546 | B | Baseline Profile generation workflow | Run a fixture’s profile generator and locate its generated startup rules for the selected variant. |
| RS-547 | B | Hilt generated binding navigation | From a generated component binding trace a dependency to its provider declaration. |
| RS-548 | M | KSP processor diagnostics | Navigate a processor error attached to a source symbol and distinguish diagnostics lacking a source location. |
| RS-549 | M | Android test fixtures consumption | Resolve a shared fixture from a library’s test fixtures while keeping it out of production. |
| RS-550 | M | Compose compiler metrics report | Generate a compiler report for a sample module and locate the stability classification for one type. |
| RS-551 | M | Inspect dynamic delivery conditions | Show the country or device condition declared on a conditional feature. |
| RS-552 | M | Inspect feature fusing setting | Read the manifest fusing flag and show its effective value for a feature. |
| RS-553 | M | Create parcelable AIDL declaration | Add a parcelable declaration under the correct package and import it from an interface. |
| RS-554 | M | Navigate protobuf-generated type to schema | From a generated message open its matching declaration in a proto source file. |
| RS-555 | S | Preview Room schema diff | Compare two exported schema versions and identify a changed index. |
| RS-556 | S | Open Android consumer shrinker rules | From a library module open the rule file passed to consuming apps. |
| RS-557 | S | Locate app startup initializer declaration | From an AndroidX Startup metadata entry open the initializer implementation. |
| RS-558 | S | Inspect FileProvider path mappings | Resolve a provider’s XML metadata and display each declared root and relative path. |
| RS-559 | S | Inspect backup rules by API level | Show which legacy or data extraction rules file applies to each of two API levels. |
| RS-560 | S | Inspect network security configuration | Resolve the manifest’s network security resource and list domain-specific policies for a fixture. |

Feature family references · [Play Feature Delivery](https://developer.android.com/guide/playcore/feature-delivery) · [Baseline Profiles](https://developer.android.com/topic/performance/baselineprofiles/overview)

<a id="area-29"></a>

## 29. Emulator hardware and environment controls

Android Emulator extended controls. Available hardware and operations depend on the system image.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-561 | B | Secondary display simulation | Attach a second virtual display, launch a fixture activity on it and detach it cleanly. |
| RS-562 | B | Virtual scene camera navigation | Move a virtual camera and observe the scene change in a camera preview fixture. |
| RS-563 | B | Automotive vehicle property simulation | Change a supported vehicle property and observe the matching Car API callback. |
| RS-564 | M | Virtual sensor pose control | Tilt the emulated device and observe the expected gravity-vector change. |
| RS-565 | M | Cellular radio simulation | Change the voice service registration state and observe the fixture’s service-state callback. |
| RS-566 | M | Fingerprint event simulation | Authenticate with an enrolled simulated finger and distinguish an unregistered finger. |
| RS-567 | M | Incoming call simulation | Place and end a simulated call and observe both state transitions. |
| RS-568 | M | Incoming SMS simulation | Deliver a test message and verify its contents in the emulator’s messaging application. |
| RS-569 | M | Virtual microphone input | Enable host microphone input on a supported AVD and verify the test audio meter responds. |
| RS-570 | S | Emulator proxy configuration | Route a test request through a local proxy and restore direct networking afterward. |
| RS-571 | S | Set network latency | Select a delay profile and measure increased round-trip time against a local fixture service. |
| RS-572 | S | Set network throughput | Apply a bandwidth profile and observe a slower transfer of the same fixture payload. |
| RS-573 | S | Adjust ambient light | Set two lux values and observe both in a sensor test app. |
| RS-574 | S | Adjust proximity sensor | Trigger near and far events and see the sensor listener transition. |
| RS-575 | S | Adjust ambient temperature | Set a supported temperature and compare it with the reading delivered to the fixture. |
| RS-576 | S | Adjust atmospheric pressure | Set a supported pressure value and observe the corresponding sensor reading. |
| RS-577 | S | Send directional pad input | Move focus on a TV fixture and activate the focused item. |
| RS-578 | S | Set charger connection | Unplug virtual power and receive the power-disconnected broadcast while battery level stays fixed. |
| RS-579 | S | Inject a virtual headset button | Send a supported media key event and observe it in a media-session fixture. |
| RS-580 | S | Emulator multi-touch gestures | Send a two-point pinch gesture to a map fixture and verify that zoom changes around the gesture center. |

Feature family references · [Emulator extended controls](https://developer.android.com/studio/run/emulator-extended-controls)

<a id="area-30"></a>

## 30. Device maintenance and ADB utilities

ADB and Android SDK workflows. These can use command-line tools behind a native interface.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-581 | B | Device bug report collection | Collect a zipped bug report from one selected device and open its report index or text. |
| RS-582 | B | Application backup and restore testing | Exercise a supported Android backup transport on a disposable fixture and verify restored preferences after reinstall. |
| RS-583 | B | ADB port forwarding manager | Forward two host ports to different selected devices and remove just one mapping. |
| RS-584 | M | ADB reverse port mapping | Connect a device app to a host development server through a reverse tunnel and remove the mapping afterward. |
| RS-585 | M | Package enumeration by origin | List installed packages for a selected device user and distinguish disabled, system and third-party packages. |
| RS-586 | M | Device shell session | Run two related shell commands in a persistent session and preserve its working directory between them. |
| RS-587 | M | Runtime permission management | Revoke a supported permission for a debug fixture and verify the app asks again. |
| RS-588 | M | Device configuration override | Change display density for a device and restore the original override state. |
| RS-589 | M | Device state dump viewer | Select an Android system service and inspect its scoped dumpsys output. |
| RS-590 | S | App standby bucket control | Place a sample package in a supported bucket and read back the observed value. |
| RS-591 | S | Clear application data | Reset one selected fixture package and verify its preferences are empty on next launch. |
| RS-592 | S | Uninstall for selected user | Remove a fixture from a secondary user and verify it remains installed for the owner. |
| RS-593 | S | Open application info on device | Open system settings directly to the selected package’s details. |
| RS-594 | S | Inspect installed package version | Compare installed version code and name against known fixture values. |
| RS-595 | S | Locate installed APK paths | Return both base and split paths for a package installed on a selected serial. |
| RS-596 | S | Choose Android device user | List profiles on a test device and scope a subsequent package query to the chosen user. |
| RS-597 | S | Send test broadcast | Deliver a documented custom broadcast to a fixture receiver and observe its logged payload. |
| RS-598 | S | Start a foreground service fixture | Start an eligible fixture service and verify its notification on the target device. |
| RS-599 | S | Show device ABI list | Display the selected device’s supported ABIs in its reported preference order. |
| RS-600 | S | Show available device storage | Read the data partition’s free space and distinguish it from host disk space. |

Feature family references · [ADB device and package commands](https://developer.android.com/tools/adb)

<a id="area-31"></a>

## 31. Debugger controls and postmortem analysis

Shared debugger and Android runtime workflows. Availability varies by backend.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-601 | B | Postmortem JVM thread dump analysis | Import a dump with a monitor cycle and identify both blocked threads and lock owners. |
| RS-602 | B | Drop stack frame | On a supporting JVM reset a frame and observe execution re-enter the method with the documented side effects. |
| RS-603 | B | Method entry and exit breakpoints | Break on a chosen method’s exit and inspect its return path without editing the source. |
| RS-604 | B | Debugger object renderers | Configure a logical display for a custom container and retain access to its raw fields. |
| RS-605 | B | Class prepare breakpoints | Stop when a selected lazily loaded class is prepared, before its first method is invoked. |
| RS-606 | M | Dependent breakpoints | Arm breakpoint B only after A fires and verify that an earlier call to B runs through. |
| RS-607 | M | Thread-only suspension policy | Stop one fixture thread at a breakpoint while another continues incrementing a counter. |
| RS-608 | M | Instance-filtered breakpoints | Bind a breakpoint to one of two live instances and observe only its calls stop. |
| RS-609 | M | Force return from method | Supply a replacement return value on a supported runtime and verify the caller receives it. |
| RS-610 | M | Debugger step filters | Skip a configured library package while still stepping into the fixture’s own helper. |
| RS-611 | M | Temporary breakpoint | Hit a one-shot breakpoint twice and confirm only the first visit suspends. |
| RS-612 | S | Breakpoint hit-count filter | Stop on the third loop iteration without evaluating a user expression. |
| RS-613 | S | Enable breakpoint group | Disable a named subset while a breakpoint outside it still fires. |
| RS-614 | S | Break on a caller filter | Stop in a common helper only when entered from the selected caller. |
| RS-615 | S | Mark object with label | Label a live object and recognize the same instance through another reference. |
| RS-616 | S | Inspect referring objects | From a live JVM object display the immediate objects holding references to it on a supporting VM. |
| RS-617 | S | Copy thread stack | Copy the selected thread’s stack with frame order and source positions intact. |
| RS-618 | S | Show byte array as hexadecimal | Inspect bytes above 127 and verify their two-digit unsigned hex values. |
| RS-619 | S | Pin a field in Variables | Pin one field and find it above unrelated members the next time its type is expanded. |
| RS-620 | S | Jump to current execution point | Browse elsewhere during a stop and return the editor to the suspended instruction. |

Feature family references · [JVM breakpoint policies](https://www.jetbrains.com/help/idea/using-breakpoints.html) · [Android runtime debugging](https://developer.android.com/studio/debug/)

<a id="area-32"></a>

## 32. Testing infrastructure and benchmarks

JUnit, AndroidX Test, Android Gradle Plugin and benchmarking workflows. Check tool and device prerequisites on the fixture.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-621 | B | Macrobenchmark execution | Run a release-like startup benchmark on a supported target and collect its metric JSON and trace. |
| RS-622 | B | Microbenchmark execution | Run an AndroidX library benchmark and report iterations and measurement units. |
| RS-623 | B | Android Test Orchestrator isolation | Run two instrumented tests that would share state and verify isolated instrumentation sessions. |
| RS-624 | B | Instrumentation sharding | Run two shards and merge identities so the full suite appears once. |
| RS-625 | B | Robolectric host test support | Run the same Android behavior test at two configured SDK levels on the host. |
| RS-626 | B | JUnit platform engine selection | Discover Jupiter and Vintage tests in a mixed fixture and execute the selected engine. |
| RS-627 | B | Test impact analysis | Change a uniquely covered helper and identify the tests associated with its prior coverage. |
| RS-628 | M | Instrumented test artifact collection | Retrieve an attachment written to the test output directory and associate it with its run. |
| RS-629 | M | Benchmark result comparison | Compare two runs of the same metric and preserve device identity and measurement units. |
| RS-630 | M | Parallel test worker attribution | Separate interleaved output from two workers and attach each failure to the correct test. |
| RS-631 | M | Filter instrumentation by annotation | Run only cases marked with a fixture annotation and show the selected count. |
| RS-632 | M | Pass instrumentation arguments | Pass a named argument and assert the runner delivered its value. |
| RS-633 | M | Choose instrumentation runner | With two installed runners select one and verify its component in the launch command. |
| RS-634 | S | Choose benchmark compilation mode | Run a startup benchmark with the selected compilation mode recorded in the result. |
| RS-635 | S | Choose startup measurement mode | Run hot and cold startup cases and retain the mode on each measurement. |
| RS-636 | S | Locate baseline profile install failure | Surface the benchmark’s reported profile installation error and its affected package. |
| RS-637 | S | JUnit tag filtering | Include a named JUnit tag and verify that a method with a different tag in the same class stays out of the run. |
| RS-638 | S | Navigate uncovered branch | From a branch coverage marker identify which outcome of a two-way condition never executed. |
| RS-639 | S | Merge coverage sessions | Combine two complementary sessions from the same build and verify combined line coverage. |
| RS-640 | S | Show test attachments inline | Open a failed test’s screenshot in its result entry without manually locating the file. |

Feature family references · [Android benchmarking](https://developer.android.com/topic/performance/benchmarking/benchmarking-overview) · [AndroidJUnitRunner](https://developer.android.com/training/testing/instrumented-tests/androidx-test-libraries/runner) · [JUnit](https://docs.junit.org/current/user-guide/)

<a id="area-33"></a>

## 33. Trace analysis, jank and memory diagnostics

Perfetto, Android profiling and JVM heap workflows. Expose Perfetto integrations explicitly where used.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-641 | B | Perfetto SQL query console | Query slices from a captured trace and match a known instrumented section by name and duration. |
| RS-642 | B | Scheduler latency analysis | For a runnable thread show when it became runnable and when a CPU actually scheduled it. |
| RS-643 | B | Binder transaction correlation | Follow a recorded synchronous call from the caller thread to the server slice and back. |
| RS-644 | B | Frame deadline attribution | In a frame timeline with jank data identify whether the missed deadline belongs to the app or compositor. |
| RS-645 | B | Heap dominator tree | Find the object that dominates a retained fixture graph and verify its retained size exceeds its shallow size. |
| RS-646 | B | Heap dump comparison | Compare class totals between two captures from the same fixture and identify a growing type. |
| RS-647 | M | Trace counter visualization | Plot a custom counter and locate the exact timestamp of a known value transition. |
| RS-648 | M | Track custom async work | Match begin and end events with the same async identifier across two threads. |
| RS-649 | M | Trace capture configuration editing | Save a configuration enabling scheduler and frequency data and verify both appear in a supported capture. |
| RS-650 | M | Trace event flow navigation | Follow a recorded flow edge from its source slice to its destination track. |
| RS-651 | M | Inspect CPU frequency at time | Read a core’s frequency at a selected timestamp in a trace containing frequency events. |
| RS-652 | S | Show thread migration | Follow one thread across two CPU tracks with its identity intact. |
| RS-653 | S | Measure interval between events | Mark boundaries on separate tracks and report their timestamp difference. |
| RS-654 | S | Inspect trace packet loss | Open a deliberately incomplete capture and surface the parser’s loss or truncation diagnostic. |
| RS-655 | S | Inspect per-process memory counters | Read a recorded RSS counter and its unit independently of a managed heap dump. |
| RS-656 | S | Inspect heap class loader | Separate two runtime classes with the same binary name but different loaders. |
| RS-657 | S | Inspect heap instance field values | Read a known primitive field from an offline dump and check its value without connecting a debugger. |
| RS-658 | S | Inspect primitive array contents offline | Open a dumped primitive array and retrieve values from its final page. |
| RS-659 | S | Find duplicate heap strings | Group equal string values in a supported heap capture and list their distinct object IDs. |
| RS-660 | S | Trace event bookmarks | Annotate a selected point in a trace and jump back to it after navigating to a different track. |

Feature family references · [Perfetto trace processing](https://perfetto.dev/docs/analysis/trace-processor) · [Android heap captures](https://developer.android.com/studio/profile/capture-heap-dump)

<a id="area-34"></a>

## 34. Git repository and branch operations

Shared IDE workflows backed by Git.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-661 | B | Git worktree management | Open two linked worktrees on different branches and verify their working files remain independent. |
| RS-662 | B | Git submodule management | Initialize a nested submodule at the recorded revision and show when the parent points elsewhere. |
| RS-663 | B | Git bisect assistant | Mark known good and bad revisions and identify the fixture commit that introduced a failure. |
| RS-664 | B | Multi-root Git operations | Change branches across independent roots and report exactly which roots succeeded. |
| RS-665 | M | Git stash management | Create a native stash with untracked files and recover it through the Git CLI. |
| RS-666 | M | Branch merge workflow | Merge a feature branch and verify both parents of the resulting merge commit when a merge commit is requested. |
| RS-667 | M | Revert published commit | Generate an inverse commit and verify the original stays in branch history. |
| RS-668 | M | Reset branch to revision | On a disposable repository choose mixed reset and verify HEAD, index and working-tree contents separately. |
| RS-669 | M | Annotated tag creation | Create a tag with a message and verify the tag object points to the intended commit. |
| RS-670 | M | Remote configuration editor | Change one remote URL and verify other fetch and push destinations are preserved. |
| RS-671 | S | Set tracking branch | Link a local branch to a differently named remote branch and verify its upstream. |
| RS-672 | S | Rename local branch | Rename the checked-out branch and confirm the working tree stays at the same commit. |
| RS-673 | S | Delete merged local branch | Delete a merged branch and display Git’s refusal for an unmerged branch under the safe-delete option. |
| RS-674 | S | Prune stale remote branches | Remove a deleted remote reference while retaining the local branch. |
| RS-675 | S | Checkout detached revision | Open an old commit and clearly identify the detached HEAD state. |
| RS-676 | S | List commits ahead and behind | Compare diverged local and upstream refs and match Git’s separate counts. |
| RS-677 | S | Create branch from tag | Start a maintenance branch at an annotated tag’s target commit. |
| RS-678 | S | Push a selected tag | Publish one chosen tag to a local test remote while another tag stays local. |
| RS-679 | S | Show remote branch containing commit | Identify which fetched release branches include a known fix. |
| RS-680 | S | Abort an in-progress merge | Restore the pre-merge state of a clean disposable working tree after a conflict. |

Feature family references · [Git command reference](https://git-scm.com/docs)

<a id="area-35"></a>

## 35. Changes, patches and collaboration

Shared IDE and Git review workflows. Hosted checks depend on the repository provider.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-681 | B | Changelist organization | Place uncommitted edits in two named local lists and submit only one list. |
| RS-682 | B | Git patch creation | Export a selected multi-file change and verify the patch applies to a clean sibling checkout. |
| RS-683 | B | Conflict resolution with external merge tool | Launch a configured tool with base, local and incoming inputs and consume its resolved file. |
| RS-684 | B | Hosted review check status | Open a revision’s checks and link the failing job to its provider log. |
| RS-685 | M | Commit signature verification | Distinguish a trusted signature, an unknown signer and an unsigned fixture commit. |
| RS-686 | M | Sign a commit | Use the configured signing provider to create a commit that an independent Git check verifies. |
| RS-687 | M | Edit previous commit | Amend a local tip and verify its parent stays fixed while its tree or message changes. |
| RS-688 | M | Move uncommitted changes between branches | Carry a compatible local edit to another branch and surface a conflicting destination. |
| RS-689 | M | Word-level diff | Change one word on a long line and highlight the exact changed span within that line. |
| RS-690 | S | Compare directory contents | Compare two directory trees and classify files as changed, identical or present on one side. |
| RS-691 | S | Toggle unified diff | Switch a change from side-by-side to a single unified hunk with correct line numbers. |
| RS-692 | S | Collapse unchanged diff context | Collapse a long common region and expand only the context around one change. |
| RS-693 | S | Synchronize diff pane scrolling | Scroll through unequal-length sides and keep corresponding hunks aligned. |
| RS-694 | S | Jump to next changed file | Walk a multi-file diff in change order and open the next file at its first hunk. |
| RS-695 | S | Copy historical file contents | Copy the complete file from an earlier commit including lines deleted locally. |
| RS-696 | S | Show commit parents | From a merge commit open either parent and verify their different trees. |
| RS-697 | S | Add commit sign-off trailer | Add one sign-off line and avoid duplicating an existing matching trailer. |
| RS-698 | S | Edit repository author identity | Set a repository-specific author and verify a second repository keeps its own identity. |
| RS-699 | S | Mark reviewed file as viewed | Persist a file’s review state for the selected pull request and account. |
| RS-700 | S | Open source revision on remote | Open the provider URL for a selected line pinned to its commit rather than a moving branch. |

Feature family references · [Git command reference](https://git-scm.com/docs) · [IntelliJ pull request reviews](https://www.jetbrains.com/help/idea/work-with-github-pull-requests.html)

<a id="area-36"></a>

## 36. Release artifacts and distribution diagnostics

Android SDK, bundletool, R8 and release engineering workflows. Proposed UI actions can wrap a supported upstream command.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-701 | B | R8 stack trace retracing | Recover original method names and line numbers from an obfuscated crash using its matching mapping. |
| RS-702 | B | App Bundle delivery targeting explorer | For two device specs explain the selected language, density and ABI splits. |
| RS-703 | B | APK signature verification | Verify a fixture with apksigner and report a modified signed file as invalid. |
| RS-704 | B | Native page-size compatibility inspection | Check ELF segment alignment and APK library alignment independently on a known pair of fixtures. |
| RS-705 | B | Release shrinking diagnostics | Follow a why-are-you-keeping result from a retained class to the keep rule or entry point. |
| RS-706 | M | Bundle validation | Run bundletool validation on a malformed bundle and present the failing module or manifest entry. |
| RS-707 | M | Device specification capture | Export a connected test device’s bundletool spec and reuse it during offline selection. |
| RS-708 | M | Universal APK generation | Generate a universal APK from a fixture bundle and verify the expected fused feature is present. |
| RS-709 | M | DEX disassembly export | Export one selected class in a textual instruction form and locate a known constant instruction. |
| RS-710 | M | Native debug symbol archive inspection | Match a built library’s build ID against the corresponding release symbol file. |
| RS-711 | S | Inspect signing certificate fingerprints | Display SHA-256 and compare it against the fixture certificate independently. |
| RS-712 | S | Check APK zip alignment | Validate a deliberately misaligned APK and retain the offending alignment diagnostic. |
| RS-713 | S | Show package launcher activities | List launchable components from a built artifact that declares more than one. |
| RS-714 | S | Inspect packaged ABIs | List the actual library directories in the APK and flag a fixture missing its expected ABI. |
| RS-715 | S | Inspect feature module sizes | Attribute bundle bytes to base and feature modules and identify the largest module. |
| RS-716 | S | Inspect packaged asset compression | Identify whether a selected APK asset was stored or deflated. |
| RS-717 | S | Inspect removed code report | Open R8 usage output and find a fixture member removed from the release. |
| RS-718 | S | Navigate mapping by original name | Search an original class name and retrieve all its obfuscated member mappings. |
| RS-719 | S | Compare signing identity across releases | Compare two APK signer certificates and report whether their fingerprints match. |
| RS-720 | S | Show artifact checksum | Compute a selected release artifact’s SHA-256 and match a separate file checksum. |

Feature family references · [bundletool](https://developer.android.com/tools/bundletool) · [apksigner](https://developer.android.com/tools/apksigner) · [R8 optimization](https://developer.android.com/topic/performance/app-optimization/enable-app-optimization)

<a id="area-37"></a>

## 37. CMake, C++ and native development

CMake, Clang and LLDB workflows. Gate operations by target ABI and debugger capability.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-721 | B | CMake target model explorer | Resolve a native library to its defining target, source files and link dependencies from the configured build. |
| RS-722 | B | Native code formatting with clang-format | Apply the repository’s native style file to a selected C++ range and verify surrounding declarations stay unchanged. |
| RS-723 | B | Clang-Tidy integration | Run the project’s native checks using its compile commands and surface a diagnostic with its precise source range. |
| RS-724 | B | C++ implementation generation | Generate an out-of-line definition for a templated or namespaced declaration and compile the result. |
| RS-725 | B | CMake configure preset support | Choose a repository configure preset with inherited cache settings and verify the effective binary directory and option values. |
| RS-726 | B | CMake cache editor | Change a cache option, reconfigure and observe the new definition on the target compiler invocation. |
| RS-727 | M | Preprocessor expansion viewer | Expand a nested macro at its call site and show the actual resulting tokens. |
| RS-728 | M | Include hierarchy explorer | Trace a transitive header dependency from a translation unit through its intermediate headers. |
| RS-729 | M | Native core file debugging | Open a compatible core file with its executable and inspect the stopped thread offline. |
| RS-730 | M | LLDB type formatter integration | Load a fixture formatter and expand a native collection into its logical children. |
| RS-731 | S | Switch header and source counterpart | Toggle between a declaration header and the corresponding implementation file. |
| RS-732 | S | Navigate CMake target definition | From a target reference open the exact add_library or add_executable declaration. |
| RS-733 | S | Show inactive preprocessor regions | Change a compile definition and verify the newly inactive branch is indicated in the editor. |
| RS-734 | S | Inspect compiler include search order | Show which of two same-named headers wins for a selected translation unit. |
| RS-735 | S | Show native shared-library load addresses | Locate a loaded library and verify its base against debugger output. |
| RS-736 | S | Set instruction-address breakpoint | Stop at an exact relocated instruction address in a loaded fixture library. |
| RS-737 | S | Single-step one machine instruction | Step one instruction and compare program counter values with the disassembly. |
| RS-738 | S | Set native debugger launch environment | Set a native fixture environment variable for one supported LLDB launch and verify a second configuration does not inherit it. |
| RS-739 | S | Inspect signal stop reason | Distinguish a fixture signal stop from a user breakpoint and show its signal name. |
| RS-740 | S | Show build ID for ELF binary | Read an ELF note from an unstripped fixture and match it to the toolchain’s reported build ID. |

Feature family references · [CMake File API](https://cmake.org/cmake/help/latest/manual/cmake-file-api.7.html) · [LLDB](https://lldb.llvm.org/use/tutorial.html)

<a id="area-38"></a>

## 38. Wear OS, TV and Android for Cars

Form-factor and companion-tool integrations. Some require special images, licensed services, or hardware.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-741 | B | Wear phone pairing assistant | Pair a compatible Wear emulator with a phone and verify a Data Layer message crosses the pair. |
| RS-742 | B | Wear Tile preview | Render a sample tile at supported screen sizes and surface a resource-version mismatch. |
| RS-743 | B | Wear complication data-source testing | Select a fixture data source on a supported watch face and see its updated value. |
| RS-744 | B | Android Auto Desktop Head Unit integration | Connect the DHU to a test phone and display a sample car app on the host. |
| RS-745 | B | TV launcher workflow | Discover and start the Leanback launcher component in an app with separate phone and TV front doors. |
| RS-746 | M | Watch Face Format resource validation | Validate a deliberately broken watch face package and identify the offending resource. |
| RS-747 | M | Wear Tile run configuration | Install a tile service and open its tile directly on a supported watch image. |
| RS-748 | M | Watch face push installation | Install a compatible Watch Face Format fixture through a supported watch-face installation path and verify it becomes selectable on the watch. |
| RS-749 | M | Car App Library host testing | Launch a templated car app on a compatible test host and expose the host’s template rejection reason. |
| RS-750 | M | Cross-device handoff testing | Launch a fixture action on a paired companion from the originating device and verify receipt on the destination. |
| RS-751 | S | Send rotary crown input | Scroll a Wear list through a reproducible series of rotary events. |
| RS-752 | S | Test watch ambient mode | Enter ambient mode on a supported watch and observe the fixture’s ambient UI. |
| RS-753 | S | Inject watch hardware button input | Send a supported stem key to an eligible Wear image and observe the fixture’s hardware-key callback. |
| RS-754 | S | Inspect watch shape compatibility | Identify the round-screen resource selected by a Wear fixture with a rectangular fallback. |
| RS-755 | S | Preview TV banner asset | Resolve the TV launcher banner from the manifest and show its pixel dimensions and source. |
| RS-756 | S | Check TV touchscreen requirement | Flag a TV fixture that accidentally declares touchscreen hardware as required. |
| RS-757 | S | Send TV remote Back sequence | Return from a nested TV screen and verify focus returns to its originating control. |
| RS-758 | S | Choose DHU display configuration | Launch a saved DHU configuration and verify the requested logical screen dimensions. |
| RS-759 | S | Toggle DHU day and night | Request night mode from the DHU and observe a fixture switch its car theme. |
| RS-760 | S | Inject DHU fuel level | Enable the DHU fuel sensor in its configuration and send two levels that a compatible car fixture can distinguish. |

Feature family references · [Wear pairing](https://developer.android.com/training/wearables/get-started/connect-phone) · [Tile debugging](https://developer.android.com/training/wearables/tiles/debug) · [Watch Face Format](https://developer.android.com/training/wearables/wff) · [Desktop Head Unit](https://developer.android.com/training/cars/testing/dhu)

<a id="area-39"></a>

## 39. Accessibility, settings and Windows integration

Shared accessible IDE workflows and Windows-native equivalents. Verify with Windows Narrator and keyboard-only operation.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-761 | B | Screen-reader accessible code editor | With Narrator, read the current line, selection and syntax diagnostic in a Kotlin file. |
| RS-762 | B | Keyboard-only workbench navigation | From launch, open a project, edit, build and reach the first error using only the keyboard. |
| RS-763 | B | IDE settings export and import | Move selected preferences into a clean Windows profile and verify which settings were transferred. |
| RS-764 | M | Settings search with direct navigation | Search by an option’s wording and land on that control with its current value exposed. |
| RS-765 | M | File type association management | Associate a custom extension with XML, reopen it and obtain XML editing behavior. |
| RS-766 | M | Accessibility announcements for background tasks | With focus in the editor, hear the result of a completed build without losing the caret. |
| RS-767 | M | Per-monitor DPI adaptation | Drag the IDE between two differently scaled monitors and verify the caret and pointer stay aligned. |
| RS-768 | M | High contrast control rendering | Under a Windows contrast theme distinguish selection, focus and errors without relying on hue. |
| RS-769 | M | Power save mode | Suspend documented background analysis while typing and restore diagnostics when the mode ends. |
| RS-770 | S | Distraction-free editing layout | Enter a minimal editor layout and return to the previous arrangement and focus. |
| RS-771 | S | Increase interface text scale | Enlarge menus and tool panels independently of the source editor font. |
| RS-772 | S | Reduce interface motion | Disable interface animations and verify panel transitions respect the setting. |
| RS-773 | S | Use system light or dark preference | Change the Windows appearance setting and see an opted-in IDE follow it. |
| RS-774 | S | Switch active keymap profile | Switch between two saved keymaps and verify the same chord invokes different configured actions. |
| RS-775 | S | Find action by shortcut | Press a chord in settings and list the actions bound to it. |
| RS-776 | S | Restore one action’s default shortcut | Reset a modified action while preserving a neighboring user override. |
| RS-777 | S | Use Windows menu access keys | Invoke a menu item through its indicated keyboard mnemonic and return focus to the editor. |
| RS-778 | S | Expose icon-only action names | Use Windows UI Automation to read distinct names for two adjacent icon-only toolbar actions. |
| RS-779 | S | Restore focus after popup dismissal | Close an editor popup with Escape and resume typing at the original selection. |
| RS-780 | S | Increase caret visibility | Change caret width or blink behavior and verify the setting in both split editors. |

Feature family references · [IDE accessibility](https://www.jetbrains.com/help/idea/accessibility.html)

<a id="area-40"></a>

## 40. Motion Editor and runtime inspectors

Android visual authoring and live inspection. Use apps and device API levels supported by each inspector.

| ID | Size | Feature | Example acceptance check |
|---|---|---|---|
| RS-781 | B | MotionScene transition authoring | Create two constraint sets and a transition in a MotionLayout fixture and play the saved transition on a device. |
| RS-782 | B | Motion keyframe curve editing | Add an intermediate rotation keyframe and verify the midpoint differs from linear interpolation between endpoints. |
| RS-783 | B | Motion gesture binding | Bind a swipe direction and anchor to a transition and complete it by dragging the fixture view. |
| RS-784 | B | Offline database inspection | Preserve an inspectable database snapshot after the app disconnects and run a fresh read query against that snapshot. |
| RS-785 | B | Worker dependency graph | From one item in a WorkManager chain identify its prerequisites and dependents, including the fan-in point. |
| RS-786 | M | Motion path key positions | Move a path key off the straight line and verify the animated view passes through the new location. |
| RS-787 | M | Network call stack attribution | From a recorded request open an initiating application frame in source on a supported network stack. |
| RS-788 | M | Resolve layout attribute source at runtime | Select an inherited view attribute on a supported device and jump to the XML style that supplied its runtime value. |
| RS-789 | M | Inspect Compose semantics at runtime | Select a composable on a device and identify its content description and available action. |
| RS-790 | M | Inspect wake lock lifetime | Identify where an acquired wake lock was released, or that the capture ended while it remained held. |
| RS-791 | S | Jump to motion transition endpoint | Choose the end constraint set and show that state’s geometry while editing. |
| RS-792 | S | Set motion transition duration | Enter a duration, reload the scene and verify the persisted transition time. |
| RS-793 | S | Set motion easing curve | Select a different easing function and observe its intermediate progress in a controlled fixture. |
| RS-794 | S | Add motion click trigger | Bind a click on a named view and verify it advances the transition on device. |
| RS-795 | S | Inspect worker scheduling constraints | Show which network or charging requirement is preventing a queued worker from running. |
| RS-796 | S | Cancel a scheduled worker | Cancel a queued fixture job from the inspector and confirm the WorkManager state transition. |
| RS-797 | S | Inspect scheduled alarms | Identify the interval and trigger type of a repeating alarm on a supported test device. |
| RS-798 | S | Inspect request timing phases | Select a request and distinguish time waiting for a response from time transferring its body. |
| RS-799 | S | Inspect HTTP request payload | Send a known form body and read the submitted fields from the request side of the exchange. |
| RS-800 | S | Run saved SQL query again | Save a parameter-free diagnostic query, reconnect and run it against the newly selected fixture database. |

Feature family references · [Motion Editor](https://developer.android.com/studio/write/motion-editor) · [Background Task Inspector](https://developer.android.com/studio/inspect/task) · [Database Inspector](https://developer.android.com/studio/inspect/database) · [Network Inspector](https://developer.android.com/studio/debug/network-profiler) · [Layout Inspector](https://developer.android.com/studio/debug/layout-inspector)

## How to find gaps after RS-800

Pin a reference Android Studio build and record its enabled plugins. Use a clean Windows profile and repeat the five workflows above on both a small fixture and an unfamiliar multi-module app. For each point where the developer must switch back to Android Studio, record the starting state, the action, and the observable missing outcome. Search both catalogs for that outcome. Extend an existing row when the gap is a failed case of that feature. Allocate a new ID when the workflow needs a distinct capability.

Keep the resource-first acceptance criteria alongside these feature checks. Benchmark cold start, first correct navigation, idle editing, build and deployment. Record elapsed time, CPU, peak memory and disk growth for the entire process tree. Identify reused Gradle daemons, ADB and emulators separately so shared costs stay visible. Compare an on-demand Gradle Tooling API bridge and the candidate Kotlin language server on the same checkout. Verify project model accuracy, recovery after helper exit and Kotlin edits across modules. On the Windows machine with 90 GB available, record both retained and peak temporary disk use before adding another system image. [Gradle Tooling API](https://docs.gradle.org/current/userguide/tooling_api.html) · [Kotlin language server](https://github.com/Kotlin/kotlin-lsp)

Record the upstream project, version, license and notice obligations for every dependency or asset selected for distribution. Record separately which Android SDK tools the developer installs. Keep this inventory attached to the release build so each shipped component can be traced to its source and notices.
