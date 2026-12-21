# Feature gap: build, run, debug and profile

Comparison of the installed Android Studio against Rust Studio (`D:\PROJECTS\ANDROID STUDIO RUST PORT`), limited to build/run/debug/profile tooling.

Snapshot from the 2026-12 Android Studio inspection: the status column records the Rust Studio tree at that time, not the current product state. Current status lives in `FEATURES.md`, `HANDOFF.md` and `docs/WIRING-QUEUE.md`.

- **Android Studio:** `G:\Android Studio`, build `AI-262.10968.63.2623.17128235` (`build.txt`, `product-info.json`).
- **Evidence method:** the IDE's plugin jars were opened as ZIP archives and their class entries listed. A class name in a row means that class ships in the named jar, which is direct evidence that the feature exists. Jar evidence is likewise listed by file name.
- **Rust Studio source:** `src/*.rs` module documentation and public functions, plus `FEATURES.md`, `README.md` and `HANDOFF.md`. Screens and dialogs referenced below live in `src/gui.rs` and `src/studio.rs`.

**Short jar names used in the Evidence column**

| Short name | Full path |
|---|---|
| `android.jar` | `G:\Android Studio\plugins\android\lib\android.jar` |
| `android-profilers.jar` | `G:\Android Studio\plugins\android\lib\android-profilers.jar` |
| `design-tools.jar` | `G:\Android Studio\plugins\design-tools\lib\design-tools.jar` |
| `ndk.jar` | `G:\Android Studio\plugins\android-ndk\lib\android-ndk.jar` |
| `junit.jar` | `G:\Android Studio\plugins\junit\lib\junit.jar` |
| `gradle-plugin.jar` | `G:\Android Studio\plugins\gradle-plugin\lib\gradle-plugin.jar` |
| `platform-debugger.jar` | `G:\Android Studio\lib\intellij.platform.debugger.jar` |
| `platform-debugger-impl.jar` | `G:\Android Studio\lib\intellij.platform.debugger.impl.jar` |
| `platform-debugger-shared.jar` | `G:\Android Studio\lib\intellij.platform.debugger.impl.shared.jar` |
| `platform-debugger-ui.jar` | `G:\Android Studio\lib\intellij.platform.debugger.impl.ui.jar` |
| `platform-coverage.jar` | `G:\Android Studio\lib\intellij.platform.coverage.jar` |

**Rust Studio status definitions**

- **implemented** - the feature works, backed by a named `src/` module.
- **partial** - some of the feature exists, with a named limit.
- **missing** - nothing in `src/` or `FEATURES.md` covers it.

**Priority:** P0 = core edit/build/run loop, P1 = daily driver depth, P2 = important but occasional, P3 = long tail.

---

## 1. Gradle sync and build tooling

| Feature | Evidence | Rust Studio status (implemented / partial / missing) | Priority |
|---|---|---|---|
| Gradle sync invocation | `android.jar`: `com.android.tools.idea.gradle.project.sync.GradleSyncInvoker` | partial (`sync.rs` runs the wrapper for discovery; no sync UI model) | P0 |
| Sync state and progress reporting | `android.jar`: `com.android.tools.idea.gradle.project.sync.GradleSyncState` | partial (`sync.rs` returns a `ProjectModel`; no progress/state machine) | P0 |
| Auto-sync on Gradle file change | `android.jar`: `com.android.tools.idea.gradle.project.sync.AutoSyncBehavior`, `GradleFileChangeListener` | partial (`filewatch.rs` plus `Studio::sync_is_stale`) | P0 |
| Gradle/AGP project model import | `android.jar`: `com.android.tools.idea.gradle.project.sync.GradleProjectModels` | partial (`sync.rs` builds modules, variants, tasks) | P0 |
| Gradle build invocation | `android.jar`: `com.android.tools.idea.gradle.project.build.invoker.GradleBuildInvoker` | implemented (`build.rs` runs `gradlew` tasks) | P0 |
| Build task discovery | `android.jar`: `com.android.tools.idea.gradle.project.build.invoker.GradleTaskFinder` | implemented (`gradletasks.rs` parses `gradlew tasks --all`) | P0 |
| Task execution and cancellation | `android.jar`: `GradleTasksExecutor`, `TerminateDebuggerChoice` | partial (`build.rs` runs one task; no cancellation tree) | P0 |
| Gradle Tooling API integration | `gradle-plugin/lib/gradle-tooling-extension-api.jar`, `gradle-tooling-proxy.jar` | partial (`build.rs` shells out to the wrapper instead of the Tooling API) | P1 |
| Build issue events (errors/warnings) | `android.jar`: `com.android.tools.idea.gradle.project.build.events.MessageBuildIssueEvent` | partial (Gradle output streamed into the Build tab) | P1 |
| Build attribution (slow-task analysis) | `android.jar`: `com.android.tools.idea.gradle.project.build.attribution.BuildAttributionManager` | missing | P2 |
| AGP version compatibility check and quick fix | `android.jar`: `com.android.tools.idea.gradle.project.sync.errors.AgpVersionNotSupportedIssueChecker`, `AgpUpgradeQuickFix` | missing | P1 |
| Dependency download info console | `android.jar`: `com.android.build.output.DownloadsInfoExecutionConsole` | missing | P3 |
| Gradle DSL model for build files | `android.jar`: `com.android.tools.idea.gradle.dsl.api.android.ProductFlavorModel` | missing (`properties.rs` edits `.properties` only) | P1 |
| Project Structure: modules | `android.jar`: `com.android.tools.idea.gradle.structure.configurables.ModulesPerspectiveConfigurable` | partial (module tree from `sync.rs`; no structure dialog) | P2 |
| Project Structure: dependencies | `android.jar`: `com.android.tools.idea.gradle.structure.configurables.DependenciesPerspectiveConfigurable` | implemented (`depsanalyzer.rs` parses the dependency tree and conflicts) | P1 |
| Project Structure: build variants | `android.jar`: `com.android.tools.idea.gradle.structure.configurables.BuildVariantsPerspectiveConfigurable` | partial (variant dropdown fed by sync) | P1 |
| Sync-due reminder dialog | `android.jar`: `com.android.tools.idea.gradle.project.SyncDueDialog` | missing | P3 |
| Gradle settings (JVM args, offline mode, proxy) | `gradle-plugin/lib/intellij.gradle.settings.jar` | missing | P2 |

## 2. Build variants

| Feature | Evidence | Rust Studio status (implemented / partial / missing) | Priority |
|---|---|---|---|
| Variant model from AGP | `android.jar`: `com.android.tools.idea.gradle.project.sync.idea.impl.MetadataStorageImpl` | partial (`sync.rs` asks the Android Components API for variants) | P0 |
| Variant selection UI | `android.jar`: `com.android.tools.idea.gradle.structure.configurables.BuildVariantsPerspectiveConfigurable` | partial (variant/task dropdown in `gui.rs`) | P0 |
| Product flavors | `android.jar`: `com.android.tools.idea.gradle.dsl.model.android.ProductFlavorModelImpl` | partial (`sync.rs` variant list; no flavor editor) | P1 |
| Build types (debug/release) | `android.jar`: `com.android.tools.idea.gradle.dsl.model.android.BuildTypeModelImpl` | partial (`sync.rs`; no build-type editor) | P1 |
| Variant-aware resource overlays | `android-project-system-gradle-models.jar` (variant-aware Gradle models) | implemented (`resources.rs` resolves flavor/build-type/main overlays) | P1 |
| Merged manifest per variant | `android.jar`: `com.android.tools.idea.model.MergedManifestManager` | partial (`manifesteditor.rs` edits the source manifest; no merged view) | P1 |
| Test-only variants | `android.jar`: `com.android.tools.idea.gradle.dsl.api.android.testOptions.testSuites.TestSuiteModel` | missing | P2 |
| KMP Android target model | `android.jar`: `com.android.tools.idea.gradle.dsl.api.android.KmpAndroidModel` | missing | P3 |
| Declarative/software types | `android.jar`: `com.android.tools.idea.gradle.dsl.api.android.AndroidSoftwareTypesModel` | missing | P3 |

## 3. APK, app bundle and splits

| Feature | Evidence | Rust Studio status (implemented / partial / missing) | Priority |
|---|---|---|---|
| APK Analyzer editor | `android.jar`: `com.android.tools.idea.apk.viewer.ApkEditor` | partial (`apkentries.rs` lists ZIP central-directory entries with sizes) | P1 |
| APK application info | `android.jar`: `com.android.tools.idea.apk.viewer.ApkViewPanel`, `AndroidApplicationInfoProvider` | partial (`apk.rs` resolves app id and APK path from AGP metadata) | P1 |
| APK DEX browsing and source navigation | `android.jar`: `com.android.tools.idea.apk.viewer.dex.NavigateToSourceAction` | missing | P2 |
| APK diff / compare two APKs | `android.jar`: `com.android.tools.idea.apk.viewer.diff.FileByFileProgressDialog` | missing | P3 |
| APK page-alignment check | `android.jar`: `com.android.tools.idea.apk.viewer.pagealign.AlignmentWarningViewer` | missing | P3 |
| Baseline profile inspection inside an APK | `android.jar`: `com.android.tools.idea.apk.viewer.BaselineProfilePrettyPrinter` | missing | P2 |
| Debug an APK without sources | `android.jar`: `com.android.tools.idea.apk.debugging.ApkDebugging` | missing | P2 |
| Generate signed APK / app bundle | `android.jar`: `org.jetbrains.android.actions.GenerateSignedAppBundleOrApkAction` | missing (no signing wizard) | P1 |
| ABI splits | `android.jar`: `com.android.tools.idea.gradle.dsl.api.android.splits.AbiModel` | missing (`apk.rs` explicitly rejects split APKs) | P2 |
| Density splits | `android.jar`: `com.android.tools.idea.gradle.dsl.api.android.splits.DensityModel` | missing (`apk.rs` rejects split APKs) | P2 |
| Language splits | `android.jar`: `com.android.tools.idea.gradle.dsl.api.android.splits.LanguageModel` | missing (`apk.rs` rejects split APKs) | P2 |
| Dynamic feature module parameters | `android.jar`: `com.android.tools.idea.run.editor.DynamicFeaturesParameters` | missing | P2 |

## 4. Run configurations

| Feature | Evidence | Rust Studio status (implemented / partial / missing) | Priority |
|---|---|---|---|
| Android App run configuration type | `android.jar`: `com.android.tools.idea.run.AndroidRunConfigurationType` | partial (run-configuration dropdown built from synced variants) | P0 |
| Run configuration editor | `android.jar`: `com.android.tools.idea.run.editor.AndroidRunConfigurationEditor` | missing | P1 |
| Launch: default activity | `android.jar`: `com.android.tools.idea.run.LaunchOptions` | implemented (`adb.rs` resolves the launcher and starts it) | P0 |
| Launch: specific activity | `android.jar`: `com.android.tools.idea.run.activity.launch.ActivityLaunchOptionState` | missing | P1 |
| Deep-link / URL launch | `android.jar`: `com.android.tools.idea.run.editor.DeepLinkChooserDialog` | missing | P2 |
| Deploy target provider | `android.jar`: `com.android.tools.idea.run.editor.DeployTargetProvider` | partial (single-device selector in `gui.rs`) | P0 |
| Deployment target options | `android.jar`: `com.android.tools.idea.run.editor.DeploymentTargetOptions` | partial (one selected device) | P1 |
| Install options (always / if changed / skip) | `android.jar`: `com.android.tools.idea.run.editor.InstallOption` | missing (`adb install` always) | P1 |
| Debugger selection panel | `android.jar`: `com.android.tools.idea.run.editor.AndroidDebuggerPanel` | partial (fixed Java JDWP debugger) | P1 |
| Profiler selection panel | `android.jar`: `com.android.tools.idea.run.editor.AndroidProfilersPanel` | missing | P2 |
| Profiler state per configuration | `android.jar`: `com.android.tools.idea.run.editor.ProfilerState` | missing | P2 |
| Application run parameters | `android.jar`: `com.android.tools.idea.run.editor.ApplicationRunParameters` | partial (AM start options are minimal) | P1 |
| Test run parameters | `android.jar`: `com.android.tools.idea.run.editor.TestRunParameters` | missing | P2 |
| Test extra parameters | `android.jar`: `com.android.tools.idea.run.editor.AndroidTestExtraParamsTable` | missing | P2 |
| Instrumented test run configuration | `android.jar`: `com.android.tools.idea.testartifacts.instrumented.AndroidTestRunConfiguration` | missing | P2 |
| Baseline profile run configuration | `android.jar`: `com.android.tools.idea.run.configuration.AndroidBaselineProfileRunConfiguration` | missing | P2 |
| Wear watch-face configuration | `android.jar`: `com.android.tools.idea.run.configuration.AndroidWatchFaceConfiguration` | missing | P3 |
| Wear tile configuration | `android.jar`: `com.android.tools.idea.run.configuration.AndroidTileConfiguration` | missing | P3 |
| Run gutter marker | `android.jar`: `com.android.tools.idea.run.AndroidActivityRunLineMarkerContributor` | missing | P2 |
| Program runner | `android.jar`: `com.android.tools.idea.run.DefaultStudioProgramRunner` | partial (`gui.rs` Run action) | P0 |
| Profiler program runner | `android.jar`: `com.android.tools.idea.profilers.ProfilerProgramRunner` | missing | P2 |

## 5. Deployment and launch

| Feature | Evidence | Rust Studio status (implemented / partial / missing) | Priority |
|---|---|---|---|
| APK install to device | `android.jar`: `com.android.tools.idea.execution.common.ApplicationDeployer` | implemented (`adb.rs` `install`) | P0 |
| App launch after install | `android.jar`: `com.android.tools.idea.run.configuration.execution.ApplicationDeployerImpl` | implemented (`adb.rs` `resolve_launcher` + `launch`) | P0 |
| Deploy options (test-only, grant, uninstall, downgrade) | `android.jar`: `com.android.tools.idea.execution.common.DeployOptions` | partial (plain install, no flags) | P1 |
| Deploy error handling | `android.jar`: `com.android.tools.idea.execution.common.deploy.DeployAndHandleErrorKt` | partial (`adb.rs` returns errors; no retry/rollback) | P1 |
| Android process handler | `android.jar`: `com.android.tools.idea.execution.common.processhandler.AndroidProcessHandler` | partial (`studio.rs` tracks child processes) | P1 |
| Process monitor manager | `android.jar`: `com.android.tools.idea.execution.common.processhandler.AndroidProcessMonitorManager` | missing | P2 |
| Wait for debugger before launch | `android.jar`: `com.android.tools.idea.run.AttachOnWaitForDebuggerMonitor` | missing | P1 |
| Apply Changes (Live Edit) | `android.jar`: `com.android.tools.idea.editors.liveedit.LiveEditService` | missing | P1 |
| Live Edit compile and reload | `android.jar`: `com.android.tools.idea.run.deployment.liveedit.LiveEditCompiler` | missing | P1 |
| Compose live edit transform | `android.jar`: `com.android.tools.idea.run.deployment.liveedit.VibeTransformer` | missing | P2 |
| Device + snapshot selector | `android.jar`: `com.android.tools.idea.run.deployment.selector.DeviceAndSnapshotComboBoxAction` | partial (`devices.rs`/`connect.rs` device picker) | P0 |
| Cold boot before launch | `android.jar`: `com.android.tools.idea.run.deployment.selector.ColdBoot`, `BootSnapshot` | implemented (`emulator.rs` `launch_args(..., cold_boot)`) | P1 |
| Multi-device deployment | `android.jar`: `com.android.tools.idea.execution.common.DeployableToDevice` | missing | P2 |
| Native debug on remote device | `android.jar`: `com.android.tools.idea.run.NativeDebugOnRemoteDeviceChecker` | missing | P3 |

## 6. Logcat

| Feature | Evidence | Rust Studio status (implemented / partial / missing) | Priority |
|---|---|---|---|
| Logcat tool window | `android.jar`: `com.android.tools.idea.logcat.LogcatToolWindowFactory` | implemented (`gui.rs` `logcat_view`) | P0 |
| Logcat panel | `android.jar`: `com.android.tools.idea.logcat.LogcatMainPanel` | implemented (`gui.rs` logcat tab) | P0 |
| Presenter / stream model | `android.jar`: `com.android.tools.idea.logcat.LogcatPresenter` | partial (`logcatfilter.rs` parses threadtime; `studio.rs` owns the stream) | P0 |
| Master filter | `android.jar`: `com.android.tools.idea.logcat.filters.LogcatMasterFilter` | partial (query, tag, PID, level fields) | P0 |
| Regex filter | `android.jar`: `com.android.tools.idea.logcat.filters.RegexFilter` | partial (`studio.rs` text matching) | P1 |
| Level filter | `android.jar`: `com.android.tools.idea.logcat.filters.LevelFilter` | implemented (level combo in `gui.rs`) | P0 |
| Project/app filter | `android.jar`: `com.android.tools.idea.logcat.filters.ProjectAppFilter` | partial (PID field, no package picker) | P1 |
| Filter history | `android.jar`: `com.android.tools.idea.logcat.filters.AndroidLogcatFilterHistory` | missing | P2 |
| Clear logcat | `android.jar`: `com.android.tools.idea.logcat.actions.ClearLogcatAction` | implemented (`gui.rs` clear) | P0 |
| Save logcat to file | `android.jar`: `com.android.tools.idea.logcat.actions.SaveLogcatAction` | missing | P1 |
| Import logcat | `android.jar`: `com.android.tools.idea.logcat.actions.ImportLogcatAction` | missing | P2 |
| Pause/resume streaming | `android.jar`: `com.android.tools.idea.logcat.actions.PauseLogcatAction` | missing (start/stop only) | P1 |
| Restart/reload logcat | `android.jar`: `com.android.tools.idea.logcat.actions.RestartOrReloadLogcatAction` | partial (stop then start) | P1 |
| Format presets | `android.jar`: `com.android.tools.idea.logcat.actions.LogcatFormatPresetAction` | missing | P2 |
| Fold lines like this | `android.jar`: `com.android.tools.idea.logcat.actions.LogcatFoldLinesLikeThisAction` | missing | P2 |
| Ignore tag / ignore app | `android.jar`: `com.android.tools.idea.logcat.actions.IgnoreTagAction`, `IgnoreAppAction` | missing | P2 |
| ProGuard/R8 mapping for logcat | `android.jar`: `com.android.tools.idea.logcat.actions.SetProguardMappingAction` | missing | P2 |
| Stack-frame navigation | `android.jar`: `com.android.tools.idea.logcat.LogcatOccurrenceNavigator`, `CollectStackFrameRanges` | partial (`stacktrace.rs` parses frames; no navigation) | P1 |
| Split logcat panels | `android.jar`: `com.android.tools.idea.logcat.actions.LogcatSplitterActions` | missing | P3 |
| Terminate app from logcat | `android.jar`: `com.android.tools.idea.logcat.actions.TerminateAppActions` | missing | P2 |

## 7. Debugger

| Feature | Evidence | Rust Studio status (implemented / partial / missing) | Priority |
|---|---|---|---|
| Breakpoint manager (list, enable, group) | `platform-debugger-ui.jar`: `com.intellij.xdebugger.impl.breakpoints.XBreakpointManagerImpl` | partial (`debugger.rs` breakpoints plus gutter dots; no manager panel) | P0 |
| Line breakpoints | `platform-debugger-ui.jar`: `LineBreakpointState` | implemented (`debugger.rs` `breakpoint_request`) | P0 |
| Toggle breakpoint action | `platform-debugger-ui.jar`: `ToggleLineBreakpointAction` | implemented (`gui.rs` gutter click) | P0 |
| Edit breakpoint / conditions | `platform-debugger-ui.jar`: `EditBreakpointAction`, `XBreakpointPropertiesSubPanel` | missing (no condition support in `debugger.rs`) | P1 |
| Hit-count and temporary breakpoints | `platform-debugger-ui.jar`: `ToggleTemporaryLineBreakpointAction` | missing | P2 |
| Mute / disable breakpoints | `platform-debugger-ui.jar`: `MuteBreakpointAction`, `ToggleBreakpointEnabledAction` | missing | P2 |
| Remove all breakpoints | `platform-debugger-ui.jar`: `RemoveAllBreakpointsAction` | missing | P2 |
| Breakpoints dialog | `platform-debugger-ui.jar`: `BreakpointsDialog` | missing | P2 |
| Watches manager | `platform-debugger-shared.jar`: `XDebuggerWatchesManager` | implemented (`gui.rs` Watches section, `studio.rs` watch methods) | P1 |
| Watch expressions | `platform-debugger-shared.jar`: `XWatch`, `XWatchImpl` | implemented | P1 |
| Inline watches | `platform-debugger-shared.jar`: `InlineWatch`, `XInlineWatchesView` | missing | P2 |
| Evaluate expression | `platform-debugger-impl.jar`: `EvaluateAction` | implemented (`debugger.rs` `evaluate_expression`; `gui.rs` Evaluate) | P1 |
| Evaluate in console | `platform-debugger-ui.jar`: `EvaluateInConsoleAction` | missing | P2 |
| Quick evaluate | `platform-debugger-ui.jar`: `CustomQuickEvaluateActionProvider` | missing | P2 |
| Add to watches | `platform-debugger-ui.jar`: `AddToWatchesAction` | implemented (watch field in `gui.rs`) | P1 |
| Stack frames view | `platform-debugger-impl.jar`: `XStackFrameModel` | implemented (`debugger.rs` `parse_frames`) | P1 |
| Threads list | `platform-debugger-impl.jar`: `ThreadsActionsProvider` | partial (`debugger.rs` `ThreadInfo`; minimal UI) | P1 |
| Freeze/thaw threads | `platform-debugger-impl.jar`: `FreezeActiveThreadAction` | missing | P2 |
| Attach to a running process | `platform-debugger-impl.jar`: `AttachToProcessAction` | implemented (`gui.rs` Attach, JDWP to running app) | P1 |
| Attach process picker | `platform-debugger-impl.jar`: `AttachToProcessDialog` | partial (attaches by app/ADB PID) | P1 |
| Attach hosts (local/WSL) | `platform-debugger-impl.jar`: `LocalAttachHost`, `WslAttachHost` | missing | P2 |
| Smart step into | `platform-debugger-impl.jar`: `XSmartStepTargetModel` | missing | P2 |
| Memory view (instances by class) | `platform-debugger-impl.jar`: `com.intellij.xdebugger.memory.ui.ClassesTable` | partial (`gui.rs` Memory section shows summary counts only) | P2 |
| Instance tracking | `platform-debugger-impl.jar`: `InstancesTracker` | missing | P2 |
| Mixed-mode Java/native debugging | `platform-debugger-impl.jar`: `XMixedModeSuspendContext` | missing | P3 |
| Android Java debugger | `android.jar`: `com.android.tools.idea.execution.common.debug.impl.java.AndroidJavaDebugger` | implemented (`jdwp.rs`, `debugger_client.rs`, `jdwp_transport.rs`) | P0 |
| Debugger settings panel | `android.jar`: `com.android.tools.idea.execution.common.debug.AndroidDebuggerConfigurable` | missing | P2 |
| Coroutine debugger | `android.jar`: `com.android.tools.idea.debuggers.coroutine.CoroutineDebuggerConfigurableProvider` | missing | P3 |
| Bitmap value renderer | `android.jar`: `com.android.tools.idea.debug.BitmapRenderer` | missing | P2 |
| ArrayMap renderer | `android.jar`: `com.android.tools.idea.debug.ArrayMapRenderer` | missing | P3 |
| MeasureSpec renderer | `android.jar`: `com.android.tools.idea.debug.MeasureSpecRenderer` | missing | P3 |
| Dynamic resource-ID resolver | `android.jar`: `com.android.tools.idea.debug.DynamicResourceIdResolver` | missing | P2 |
| Kotlin class renderer | `android.jar`: `com.android.tools.idea.debug.childrenrenderer.AndroidKotlinClassRenderer` | missing | P3 |
| APK debugging | `android.jar`: `com.android.tools.idea.apk.debugging.ApkDebugging` | missing | P2 |
| Native debug process | `ndk.jar`: `com.android.tools.ndk.run.AndroidNativeAppDebugProcess` | missing | P2 |
| LLDB session starter | `ndk.jar`: `com.android.tools.ndk.run.lldb.DebugProcessStarterKt` | missing | P2 |
| JDWP tracer | `android.jar`: `com.android.tools.idea.adb.StudioAdbLibJdwpTracer` | partial (`jdwp_transport.rs` plain TCP through `adb forward`) | P2 |
| Redefine / hot-swap classes | `android.jar`: `com.android.tools.idea.run.util.DebuggerRedefiner` | missing | P2 |

## 8. Profiler

| Feature | Evidence | Rust Studio status (implemented / partial / missing) | Priority |
|---|---|---|---|
| Profiler tool window | `android.jar`: `com.android.tools.idea.profilers.AndroidProfilerToolWindow` | partial (`gui.rs` profiler dialog with tabs) | P0 |
| Profiler program runner (Profile action) | `android.jar`: `com.android.tools.idea.profilers.ProfilerProgramRunner` | missing | P1 |
| CPU stage | `android-profilers.jar`: `com.android.tools.profilers.cpu.CpuProfilerStage` | partial (CPU tab from `dumpsys cpuinfo`) | P0 |
| CPU trace capture | `android-profilers.jar`: `com.android.tools.profilers.cpu.CpuCaptureHandler` | missing | P1 |
| CPU capture details / flame view | `android-profilers.jar`: `com.android.tools.profilers.cpu.CpuCaptureStageView` | missing | P2 |
| System trace capture (Perfetto) | `android-profilers.jar`: `com.android.tools.profilers.cpu.systemtrace.SystemTraceCpuCaptureBuilder` | missing | P2 |
| Frame events on the CPU timeline | `android-profilers.jar`: `com.android.tools.profilers.cpu.AndroidFrameEventTrackRenderer` | partial (Frames tab from `dumpsys gfxinfo` framestats) | P1 |
| Frame-timeline tooltip | `android-profilers.jar`: `com.android.tools.profilers.cpu.AndroidFrameTimelineTooltipView` | missing | P2 |
| Battery-drain track | `android-profilers.jar`: `com.android.tools.profilers.cpu.BatteryDrainTrackRenderer` | missing | P2 |
| RSS memory track | `android-profilers.jar`: `com.android.tools.profilers.cpu.RssMemoryTrackRenderer` | partial (Memory tab shows heap totals) | P1 |
| Memory stage | `android-profilers.jar`: `com.android.tools.profilers.memory.MainMemoryProfilerStageView` | partial (Memory tab from `dumpsys meminfo`) | P1 |
| Heap dump capture | `android.jar`: `com.android.tools.idea.profilers.actions.StartHeapDumpAction` | missing | P1 |
| Heap dump selection | `android.jar`: `com.android.tools.idea.profilers.actions.SelectHeapDumpTaskAction` | missing | P2 |
| Heap analysis (HPROF) | `android.jar` lib: `shark-hprof-2.14.jar` | missing | P2 |
| Allocation tracking | `android-profilers.jar`: `com.android.tools.profilers.memory.AllocationStageView` | missing | P2 |
| Allocation sampling modes | `android-profilers.jar`: `com.android.tools.profilers.memory.AllocationSamplingMenu` | missing | P2 |
| LeakCanary integration | `android-profilers.jar`: `com.android.tools.profilers.taskbased.tabs.task.leakcanary.LeakCanaryTaskView` | missing | P2 |
| Sessions view | `android-profilers.jar`: `com.android.tools.profilers.sessions.SessionsView` | missing | P2 |
| Session import | `android-profilers.jar`: `com.android.tools.profilers.ImportedSessionUtils` | missing | P2 |
| Network inspector | `android.jar`: `com.android.tools.idea.appinspection.inspectors.network.model.NetworkInspectorClient` | partial (Network tab byte counters) | P1 |
| Network data series | `android.jar`: `NetworkInspectorDataSeries` | missing | P2 |
| Energy breakdown track | `android-profilers.jar`: `com.android.tools.sherlock.common.system.perfetto.models.tracks.counters.energy.EnergyBreakdownTrackBuilder` | missing | P2 |
| App startup track | `android-profilers.jar`: `com.android.tools.sherlock.common.system.perfetto.models.tracks.startups.AppStartupsTrack` | missing | P2 |
| Profile debuggable app action | `android.jar`: `com.android.tools.idea.profilers.actions.ProfileDebuggableAction` | missing | P1 |
| Legacy CPU profiling | `android.jar`: `com.android.tools.idea.profilers.LegacyCpuProfilingHandler` | missing | P2 |
| CPU profiling configuration dialog | `android.jar`: `com.android.tools.idea.profilers.profilingconfig.CpuProfilingConfigurationsDialog` | missing | P2 |
| CPU profiler config model | `android.jar`: `com.android.tools.idea.run.profiler.CpuProfilerConfig` | missing | P2 |
| R8 mapping for profiler | `android.jar`: `com.android.tools.idea.profilers.R8MappingSource` | missing | P2 |
| Background-task inspector | `android.jar`: `com.android.tools.idea.appinspection.inspectors.backgroundtask.ide.BackgroundTaskInspectorTabProvider` | missing | P2 |
| Wake-lock entries | `android.jar`: `com.android.tools.idea.appinspection.inspectors.backgroundtask.model.entries.WakeLockEntry` | missing | P2 |

## 9. Layout Inspector and preview

| Feature | Evidence | Rust Studio status (implemented / partial / missing) | Priority |
|---|---|---|---|
| Live Layout Inspector tool window | `android.jar`: `com.android.tools.idea.layoutinspector.LayoutInspectorToolWindowFactory` | missing | P1 |
| Show Layout Inspector action | `android.jar`: `com.android.tools.idea.layoutinspector.ShowLayoutInspectorAction` | missing | P1 |
| Subtree view actions | `android.jar`: `com.android.tools.idea.layoutinspector.common.ShowSubtreeAction`, `HideSubtreeAction`, `ShowOnlyParentsAction` | missing | P3 |
| Select view in tree/canvas/code | `android.jar`: `com.android.tools.idea.layoutinspector.common.SelectViewAction` | partial (`layout_editor.rs` shares one selection across design/tree/code) | P2 |
| Layout Inspector metrics | `android.jar`: `com.android.tools.idea.layoutinspector.metrics.LayoutInspectorMetrics` | missing | P3 |
| Live-mode statistics | `android.jar`: `com.android.tools.idea.layoutinspector.metrics.statistics.LiveModeStatistics` | missing | P3 |
| Compose statistics | `android.jar`: `com.android.tools.idea.layoutinspector.metrics.statistics.ComposeStatistics` | missing | P3 |
| Go-to-declaration statistics | `android.jar`: `com.android.tools.idea.layoutinspector.metrics.statistics.GotoDeclarationStatistics` | missing | P3 |
| Chrome DevTools integration | `android.jar`: `com.android.tools.idea.layoutinspector.devtools.BrowseChromeDevToolsAction` | missing | P3 |
| Debugger detection for inspector | `android.jar`: `com.android.tools.idea.layoutinspector.pipeline.debugger.DebuggerDetection` | missing | P2 |
| Static XML layout preview | `design-tools.jar` + `design-tools/lib/layoutlib.jar` (rendering engine) | implemented (`layout_preview.rs` flattens XML into placed boxes) | P1 |
| Component tree editor | `design-tools.jar` (layout editor) | implemented (`layout_editor.rs`) | P2 |
| Attribute editor | `design-tools.jar` (properties panel) | implemented (`layout_props.rs`) | P2 |
| Compose Preview | `design-tools.jar`: `com.android.tools.idea.compose.ComposePreviewElementsModel` | missing | P2 |
| Fast preview | `design-tools.jar`: `com.android.tools.idea.editors.fast.FastPreviewBundle` | missing | P3 |
| Preview annotation checks | `design-tools.jar`: `com.android.tools.idea.compose.annotator.PreviewAnnotationCheck` | missing | P3 |

## 10. Database Inspector

| Feature | Evidence | Rust Studio status (implemented / partial / missing) | Priority |
|---|---|---|---|
| Database Inspector tool window | `android.jar`: `com.android.tools.idea.sqlite.DatabaseInspectorTabProvider` | implemented (`gui.rs` Database Inspector dialog) | P2 |
| Database Inspector project service | `android.jar`: `com.android.tools.idea.sqlite.DatabaseInspectorProjectService` | partial (`studio.rs` holds inspector state) | P2 |
| Inspector controller | `android.jar`: `com.android.tools.idea.sqlite.controllers.DatabaseInspectorControllerImpl` | partial (`gui.rs` dialog handlers) | P2 |
| Inspector model | `android.jar`: `com.android.tools.idea.sqlite.model.DatabaseInspectorModel` | partial (`sqlitefile.rs` `Database` model) | P2 |
| Live database connection | `android.jar`: `com.android.tools.idea.sqlite.databaseConnection.live.LiveDatabaseConnection` | missing (reads a snapshot through `run-as`) | P2 |
| Lazy live result set | `android.jar`: `com.android.tools.idea.sqlite.databaseConnection.live.LazyLiveSqliteResultSet` | missing | P3 |
| SQL query execution | `android.jar`: `com.android.tools.idea.sqlite.controllers.SqliteEvaluatorController` | missing (`sqlitefile.rs` is a read-only parser) | P2 |
| Table view controller | `android.jar`: `com.android.tools.idea.sqlite.controllers.TableController` | partial (tables and rows are shown) | P2 |
| Export database | `android.jar`: `com.android.tools.idea.sqlite.controllers.ExportToFileController` | missing | P2 |
| Offline mode | `android.jar`: `com.android.tools.idea.sqlite.OfflineModeManager` | missing | P2 |
| File database manager | `android.jar`: `com.android.tools.idea.sqlite.FileDatabaseManager` | partial (`adb.rs` `read_app_file`) | P2 |
| Query parameter binding | `android.jar`: `com.android.tools.idea.sqlite.controllers.ParametersBindingController` | missing | P3 |
| SQLite CLI client | `android.jar`: `com.android.tools.idea.sqlite.cli.SqliteCliClient` | missing | P3 |
| Schema provider | `android.jar`: `com.android.tools.idea.sqlite.SchemaProvider` | partial (schema parsed from the DB file) | P2 |
| Run-statement gutter annotator | `android.jar`: `com.android.tools.idea.sqlite.annotator.RunSqliteStatementAnnotator` | missing | P3 |

## 11. Device Explorer and device streaming

| Feature | Evidence | Rust Studio status (implemented / partial / missing) | Priority |
|---|---|---|---|
| Device Explorer tool window | `android.jar`: `com.android.tools.idea.device.explorer.DeviceExplorerToolWindowFactory` | partial (device panel in `gui.rs`) | P0 |
| Device Explorer controller | `android.jar`: `com.android.tools.idea.device.explorer.DeviceExplorerController` | partial (`devices.rs` device parsing) | P1 |
| Device file manager (list, push, pull) | `android.jar`: `com.android.tools.idea.device.explorer.files.DeviceExplorerFileManager` | partial (`adbfiles.rs` parses `ls`; `adb.rs` pull only, no push) | P1 |
| Device Explorer panel | `android.jar`: `com.android.tools.idea.device.explorer.ui.DeviceExplorerPanel` | implemented (`gui.rs` device panel) | P0 |
| Device Manager v2 actions | `android.jar`: `com.android.tools.idea.devicemanagerv2.StartStopMirroringButton` | partial (device list and entry actions) | P1 |
| Mirroring manager | `android.jar`: `com.android.tools.idea.streaming.MirroringManager` | implemented (`mirror.rs`, `device_stream.rs` embedded mirror) | P1 |
| Mirroring settings/presets | `android.jar`: `com.android.tools.idea.streaming.DeviceMirroringSettings` | partial (`mirror.rs` video presets) | P1 |
| Emulator display panel | `android.jar`: `com.android.tools.idea.streaming.emulator.EmulatorDisplayPanel` | implemented (embedded mirror in `gui.rs`) | P1 |
| Touchpad / touch input | `android.jar`: `com.android.tools.idea.streaming.emulator.EmulatorTouchpadPanel` | implemented (`device_input.rs` tap/swipe/long-press) | P1 |
| Clipboard synchronization | `android.jar`: `com.android.tools.idea.streaming.emulator.EmulatorClipboardSynchronizer` | missing | P2 |
| Hardware key input | `android.jar`: `com.android.tools.idea.streaming.actions.StreamingHardwareInputAction` | partial (`device_input.rs` keyevent builders) | P1 |
| Back/home/recent actions | `android.jar`: `com.android.tools.idea.streaming.actions.StreamingBackButtonAction`, `StreamingHomeButtonAction` | implemented (`device_input.rs` home/back/recent) | P1 |
| Device screenshot | `android.jar`: `com.android.tools.idea.ui.screenshot.ScreenshotAction` | implemented (`capture.rs` PNG capture and storage) | P1 |
| Screen recording | `android.jar`: `com.android.tools.idea.ui.screenrecording.ScreenRecorderAction` | partial (`capture.rs` builds recording args and names files only) | P1 |
| Extended emulator controls | `android.jar`: `com.android.tools.idea.streaming.emulator.actions.EmulatorShowExtendedControlsAction` | missing | P2 |
| Snapshot management dialog | `android.jar`: `com.android.tools.idea.streaming.emulator.dialogs.ManageSnapshotsDialog` | missing | P2 |
| Glasses input panel | `android.jar`: `com.android.tools.idea.streaming.emulator.EmulatorGlassesInputPanel` | missing | P3 |

## 12. Emulator management

| Feature | Evidence | Rust Studio status (implemented / partial / missing) | Priority |
|---|---|---|---|
| AVD manager connection | `android.jar`: `com.android.tools.idea.avdmanager.AvdManagerConnection` | implemented (`avd.rs` reads AVD `.ini`/`config.ini`) | P1 |
| AVD/system-image scanner | `android.jar`: `com.android.tools.idea.avdmanager.AvdScannerService` | implemented (`avd.rs` `system_images`) | P1 |
| Emulator command builder | `android.jar`: `com.android.tools.idea.avdmanager.emulatorcommand.EmulatorCommandBuilder` | implemented (`emulator.rs` `launch_args`) | P1 |
| Emulator runner | `android.jar`: `com.android.tools.idea.avdmanager.EmulatorRunner` | implemented (`studio.rs` `launch_avd`) | P1 |
| Running AVD tracker | `android.jar`: `com.android.tools.idea.avdmanager.RunningAvdTracker` | implemented (`studio.rs` `emulator_running`/`emulator_state`) | P1 |
| Hardware acceleration checks | `android.jar`: `com.android.tools.idea.avdmanager.EmulatorAccelerationChecks` | missing | P2 |
| WHPX acceleration handling | `android.jar`: `com.android.tools.idea.avdmanager.EmulatorWhpxUtil` | missing | P2 |
| Snapshot management dialog | `android.jar`: `com.android.tools.idea.streaming.emulator.dialogs.ManageSnapshotsDialog` | missing | P2 |
| Cold boot action | `android.jar`: `com.android.tools.idea.devicemanagerv2.ColdBootAction` | implemented (`emulator.rs` cold-boot flag) | P1 |
| Emulator streaming controller | `android.jar`: `com.android.tools.idea.streaming.emulator.EmulatorController` | partial (scrcpy-based mirror, not emulator protocol) | P2 |
| Emulator display view | `android.jar`: `com.android.tools.idea.streaming.emulator.EmulatorDisplayView` | implemented (`device_stream.rs` + `gui.rs`) | P2 |
| Emulator tool-window panel | `android.jar`: `com.android.tools.idea.streaming.emulator.EmulatorToolWindowPanel` | partial (device panel hosting the mirror) | P2 |
| Extended controls dialog | `android.jar`: `com.android.tools.idea.streaming.emulator.dialogs.AbstractExtendedControlsDialog` | missing | P2 |
| Glasses input panel | `android.jar`: `com.android.tools.idea.streaming.emulator.EmulatorGlassesInputPanel` | missing | P3 |
| Already-running AVD guard | `android.jar`: `com.android.tools.idea.avdmanager.AvdIsAlreadyRunningException` | implemented (`studio.rs` refuses to launch a running AVD) | P1 |

## 13. Test runners and coverage

| Feature | Evidence | Rust Studio status (implemented / partial / missing) | Priority |
|---|---|---|---|
| JUnit run configuration | `junit.jar`: `com.intellij.execution.junit.JUnitConfiguration` | missing | P1 |
| JUnit configuration type | `junit.jar`: `JUnitConfigurationType` | missing | P1 |
| JUnit producer (gutter/context menu) | `junit.jar`: `JUnitConfigurationProducer` | missing | P2 |
| All-in-package producer | `junit.jar`: `AllInPackageConfigurationProducer` | missing | P2 |
| All-in-directory producer | `junit.jar`: `AbstractAllInDirectoryConfigurationProducer` | missing | P2 |
| JUnit debugger runner | `junit.jar`: `JUnitDebuggerRunner` | missing | P2 |
| Rerun failed tests | `junit.jar`: `com.intellij.execution.junit2.ui.actions.RerunFailedTestsAction` | missing | P2 |
| Test discovery | `junit.jar`: `JUnitTestDiscoveryConfigurationProducer` | missing | P2 |
| Instrumented Android test configuration | `android.jar`: `com.android.tools.idea.testartifacts.instrumented.AndroidTestRunConfiguration` | missing | P1 |
| Test launch task | `android.jar`: `com.android.tools.idea.testartifacts.instrumented.AndroidTestApplicationLaunchTask` | missing | P1 |
| Test results table | `android.jar`: `com.android.tools.idea.testartifacts.instrumented.testsuite.view.AndroidTestResultsTableView` | missing | P1 |
| Failed-tests navigator | `android.jar`: `com.android.tools.idea.testartifacts.instrumented.testsuite.view.FailedTestsNavigator` | missing | P2 |
| UTP result import | `android.jar`: `com.android.tools.idea.testartifacts.instrumented.testsuite.actions.ImportUtpResultAction` | missing | P2 |
| Test-matrix result import | `android.jar`: `com.android.tools.idea.testartifacts.instrumented.testsuite.export.ImportAndroidTestMatrixRunProfile` | missing | P3 |
| Coverage suite model | `platform-coverage.jar`: `com.intellij.coverage.CoverageSuite` | partial (`coverage.rs` parses JaCoCo XML only) | P2 |
| Coverage runner | `platform-coverage.jar`: `com.intellij.coverage.CoverageRunner` | missing | P2 |
| Generate coverage report | `platform-coverage.jar`: `com.intellij.coverage.actions.GenerateCoverageReportAction` | missing | P2 |
| External coverage report import | `platform-coverage.jar`: `com.intellij.coverage.actions.ExternalReportImportAction` | implemented (`gui.rs` loads a JaCoCo XML report) | P2 |
| Test recorder | `plugins/test-recorder/lib/test-recorder.jar` | missing | P3 |

## 14. Benchmarks and baseline profiles

| Feature | Evidence | Rust Studio status (implemented / partial / missing) | Priority |
|---|---|---|---|
| Microbenchmark module | `android.jar`: `com.android.tools.idea.npw.benchmark.ConfigureMicroBenchmarkModuleStep` | missing | P3 |
| Benchmark module | `android.jar`: `com.android.tools.idea.npw.benchmark.ConfigureBenchmarkModuleStep` | missing | P3 |
| Benchmark module type | `android.jar`: `com.android.tools.idea.npw.benchmark.BenchmarkModuleType` | missing | P3 |
| Benchmark module model | `android.jar`: `com.android.tools.idea.npw.benchmark.NewBenchmarkModuleModel` | missing | P3 |
| Baseline profiles module | `android.jar`: `com.android.tools.idea.npw.baselineprofiles.ConfigureBaselineProfilesModuleStep` | missing | P3 |
| Baseline profile benchmark source | `android.jar`: `com.android.tools.idea.npw.module.recipes.baselineProfilesModule.src.BaselineProfileBenchmarksKtKt` | missing | P3 |
| Baseline profiles macrobenchmark common | `android.jar`: `com.android.tools.idea.npw.module.recipes.baselineProfilesModule.BaselineProfilesMacrobenchmarkCommon` | missing | P3 |
| Baseline profile run configuration | `android.jar`: `com.android.tools.idea.run.configuration.AndroidBaselineProfileRunConfiguration` | missing | P3 |
| Baseline profile inspection in APK | `android.jar`: `com.android.tools.idea.apk.viewer.BaselineProfilePrettyPrinter` | missing | P3 |

---

## Summary

Counts of the rows above, by Rust Studio status and by area.

| Area | Rows | implemented | partial | missing |
|---|---:|---:|---:|---:|
| Gradle sync and build tooling | 18 | 3 | 9 | 6 |
| Build variants | 9 | 1 | 5 | 3 |
| APK, app bundle and splits | 12 | 0 | 2 | 10 |
| Run configurations | 21 | 1 | 6 | 14 |
| Deployment and launch | 14 | 3 | 4 | 7 |
| Logcat | 20 | 4 | 6 | 10 |
| Debugger | 38 | 9 | 5 | 24 |
| Profiler | 30 | 0 | 6 | 24 |
| Layout Inspector and preview | 16 | 3 | 1 | 12 |
| Database Inspector | 15 | 1 | 6 | 8 |
| Device Explorer and device streaming | 17 | 6 | 7 | 4 |
| Emulator management | 15 | 8 | 2 | 5 |
| Test runners and coverage | 19 | 1 | 1 | 17 |
| Benchmarks and baseline profiles | 9 | 0 | 0 | 9 |
| **Total** | **253** | **40** | **60** | **153** |

Reading of the totals:

- The **build/run/deploy/logcat** spine is largely covered in part: Gradle task execution, device install/launch, logcat streaming and the embedded device mirror exist, while variant editing, run-configuration editors, Apply Changes and multi-device deployment do not.
- The **debugger** covers the Java/JDWP basics (breakpoints, steps, frames, locals, evaluate, watches, attach) but none of the depth: conditional breakpoints, native/LLDB, hybrid debugging, memory-instance view, renderers and hot-swap.
- The **profiler** is the largest gap: Rust Studio reads `dumpsys` counters for CPU, memory and frames and `/proc/net` for network, but has no trace capture, heap dump analysis, allocation tracking, LeakCanary, energy or startup profiling.
- **Tests and benchmarks** are almost entirely absent; only JaCoCo report import is implemented.
