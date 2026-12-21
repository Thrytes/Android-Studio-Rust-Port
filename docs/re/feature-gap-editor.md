# Editor & Code-Intelligence Feature Gap

Evidence-based inventory of the editor/code-intelligence surface of the installed Android Studio, compared with what this repository (Rust Studio) implemented at inspection time.

Snapshot from the 2026-12 Android Studio inspection: the status column records the Rust Studio tree at that time, not the current product state. Current status lives in `FEATURES.md`, `HANDOFF.md` and `docs/WIRING-QUEUE.md`.

## Scope and method

- **Android Studio installation:** `G:\Android Studio` (the only `studio64.exe` found on the G: volume).
- **Version:** `AI-262.10968.63.2623.17128235` (Android Studio 2026.2.3, product code `AI`), from `G:\Android Studio\product-info.json`.
- **Size:** 76 bundled plugin directories, 1,097 jars, ~3.3 GB.
- **Rust Studio:** this repository (`D:\PROJECTS\ANDROID STUDIO RUST PORT`), status from `src/` module names, `src/lib.rs`, `src/studio.rs`, and `docs/re/day-*.md` / `HANDOFF.md`.
- **Access:** read-only. No file in the installation or in the repository was modified; this document is the only new file.
- **Status meaning:** `implemented` = the workflow exists and is wired; `partial` = a subset, an approximation, or only available through the opt-in Kotlin LSP; `missing` = no evidence in the Rust Studio source.

### Evidence sources inspected

Android Studio:

- `G:\Android Studio\lib\intellij.platform.ide.impl.jar` → `idea/PlatformActions.xml`, `idea/LangActions.xml`, `idea/PriorityEditorLangActions.xml`, `idea/ProblemsViewActions.xml`, `keymaps/$default.xml`.
- `G:\Android Studio\lib\intellij.platform.vcs.impl.jar` → `META-INF/VcsActions.xml`.
- `G:\Android Studio\lib\intellij.platform.execution.impl.jar` → `META-INF/PlatformExecutionActions.xml`.
- `G:\Android Studio\lib\intellij.platform.usageView.jar` → `idea/UsageViewActions.xml`.
- `G:\Android Studio\lib\intellij.platform.lvcs.jar` and `intellij.platform.lvcs.impl.jar` (Local History classes).
- `G:\Android Studio\plugins\java\lib\modules\intellij.java.backend.jar` → `META-INF/JavaActions.xml`.
- Plugin descriptors: `plugins/android/lib/android.jar` (`META-INF/plugin.xml` + `android-plugin.xml`, `android-lint-plugin.xml`, `android-editing-documentation.xml`, `android-lang.xml`), `plugins/Kotlin/lib/kotlin-plugin.jar`, `plugins/java/lib/java-impl.jar`, `plugins/platform-bookmarks-plugin`, `plugins/platform-todo-plugin`, `plugins/platform-structuralSearch-plugin`, `plugins/vcs-git`, `plugins/git4insights`, `plugins/editorconfig-plugin`, `plugins/grazie`, `plugins/groovy-live-templates`, `plugins/completionMlRanking`, `plugins/markdown`, `plugins/terminal`.
- Jar-name inventory under `lib/` and `plugins/` (e.g. `intellij.spellchecker.jar`, `intellij.emojipicker.jar`, `intellij.regexp.jar`, `intellij.platform.duplicates.analysis.jar`).

Rust Studio:

- `src/lib.rs` module list, `src/studio.rs` public API, and the feature modules named per row.
- `docs/re/day-06-line-commands.md`, `day-08-editor-history`, `day-11-android-studio-deep-inspection`, `day-12-kotlin-lsp`, `day-13`, `day-14`, `day-15` … `day-25`, `HANDOFF.md`, `FEATURES.md`.

## 1. Editing basics

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| Typing / insert text | AS: `intellij.platform.ide.impl.jar :: idea/PlatformActions.xml` - `EditorEnter`, `EditorBackSpace`, `EditorDelete` | implemented - `gui.rs` multiline `TextEdit` editor | High |
| Undo | AS: `PlatformActions.xml` - `Undo` | implemented - `src/history.rs` diff-based undo stack | High |
| Redo | AS: `PlatformActions.xml` - `Redo` | implemented - `src/history.rs` | High |
| Copy / Cut | AS: `PlatformActions.xml` - `EditorCopy`, `EditorCut` | implemented - `TextEdit` clipboard plus `cliphistory.rs` feed | High |
| Paste | AS: `PlatformActions.xml` - `EditorPaste` | implemented - `TextEdit` | High |
| Paste from clipboard history | AS: `PlatformActions.xml` - `PasteMultiple` | implemented - `src/cliphistory.rs` (Ctrl+Shift+V, ring of 30) | Medium |
| Paste without formatting | AS: `PlatformActions.xml` - `EditorPasteSimple` | missing | Low |
| Duplicate line | AS: `PlatformActions.xml` - `EditorDuplicateLines` | implemented - `Studio::duplicate_line` (Ctrl+D) | High |
| Delete line | AS: `PlatformActions.xml` - `EditorDeleteLine` | implemented - `Studio::delete_line` | High |
| Move line up | AS: `PlatformActions.xml` - `MoveLineUp` | implemented - `Studio::move_line` | High |
| Move line down | AS: `PlatformActions.xml` - `MoveLineDown` | implemented - `Studio::move_line` | High |
| Join lines | AS: `PlatformActions.xml` - `EditorJoinLines` | missing | Medium |
| Split line | AS: `PlatformActions.xml` - `EditorSplitLine` | missing | Low |
| Start new line | AS: `PlatformActions.xml` - `EditorStartNewLine` | partial - plain Enter, no "start new line after statement" behaviour | Medium |
| Start new line before | AS: `PlatformActions.xml` - `EditorStartNewLineBefore` | missing | Low |
| Toggle line comment | AS: `PlatformActions.xml` - `CommentByLineComment` | implemented - `Studio::toggle_comment` (`//`) | High |
| Toggle block comment | AS: `PlatformActions.xml` - `CommentByBlockComment` | partial - `toggle_comment` uses `<!-- -->` for XML only; no block-comment toggle for Java/Kotlin | Medium |
| Indent selection | AS: `PlatformActions.xml` - `EditorIndentSelection` | missing | Medium |
| Unindent selection | AS: `PlatformActions.xml` - `EditorUnindentSelection` | missing | Medium |
| Complete statement (Smart Enter) | AS: `LangActions.xml` - `EditorCompleteStatement` | partial - `smart_newline` splits brackets/keeps indent; no statement completion | Medium |
| Auto-indent on Enter | AS: `LangActions.xml` - smart-enter/indent family | implemented - `Studio::smart_newline` (day-25) | High |
| Reformat code | AS: `PlatformActions.xml` - `ReformatCode` | partial - XML/JSON local formatters, Kotlin LSP formatting; no general code-style formatter | High |
| Toggle case | AS: `PlatformActions.xml` - `EditorToggleCase` | implemented - `src/caseconv.rs` + `Studio::toggle_case_selection` (Ctrl+Shift+U) | Low |
| Sort lines | AS: `PlatformActions.xml` - `EditorSortLines` | implemented - `src/lineops.rs` (Ctrl+Alt+S) | Medium |
| Trim trailing whitespace | AS: save-action family (`Trim trailing spaces`) | implemented - `src/saveactions.rs` | Medium |
| Convert line separators | AS: `PlatformActions.xml` - `ConvertToWindowsLineSeparators`, `ConvertToUnixLineSeparators`, `ConvertToMacLineSeparators` | partial - LF↔CRLF toggle only (`lineops`, Ctrl+Alt+E); no CR | Low |
| Show whitespaces | AS: `PlatformActions.xml` - `EditorToggleShowWhitespaces` | missing | Low |
| Show line numbers | AS: `PlatformActions.xml` - `EditorToggleShowLineNumbers` | implemented - `src/editorsettings.rs` (persisted) | Medium |
| Show indent guides | AS: `PlatformActions.xml` - `EditorToggleShowIndentLines` | missing | Low |
| Soft wraps | AS: `PlatformActions.xml` - `EditorToggleUseSoftWraps` | implemented - `src/editorsettings.rs` | Medium |
| Breadcrumbs | AS: `PlatformActions.xml` - `EditorToggleShowBreadcrumbs` | implemented - `Studio::breadcrumbs` | Low |
| Gutter icons toggle | AS: `PlatformActions.xml` - `EditorToggleShowGutterIcons` | partial - breakpoint/bookmark markers exist, no general gutter-icon configuration | Low |
| Sticky selection | AS: `PlatformActions.xml` - `EditorToggleStickySelection` | missing | Low |
| Insert/overwrite mode | AS: `PlatformActions.xml` - `EditorToggleInsertState` | missing | Low |
| Column selection mode | AS: `PlatformActions.xml` - `EditorToggleColumnMode` | missing | Medium |
| Scroll to center | AS: `PlatformActions.xml` - `EditorScrollToCenter` | missing | Low |
| Match brace | AS: `LangActions.xml` - `EditorMatchBrace` | implemented - `src/bracketmatch.rs` underlines the matching bracket | Medium |
| Navigate to code block start/end | AS: `LangActions.xml` - `EditorCodeBlockStart`, `EditorCodeBlockEnd` | missing | Low |
| Editor / IDE zoom | AS: `PlatformActions.xml` - `ZoomInIdeAction`, `ZoomOutIdeAction`, `ZoomCurrentWindow` | implemented - Ctrl+Plus/Minus/0 via egui zoom (day-13) | Low |
| Spellchecking | AS: `lib/intellij.spellchecker.jar`, `intellij.spellchecker.xml.jar` | missing | Low |
| Grammar checking (Grazie) | AS: bundled `plugins/grazie` | missing | Low |
| Scratch files | AS: `PlatformActions.xml` - Scratch actions; `plugins/android/...` scratch support | implemented - `src/scratch.rs` (Ctrl+Alt+Shift+Insert) | Medium |
| File encoding detection / switch | AS: `PlatformActions.xml` - File Encodings settings | implemented - `src/encoding.rs`, `Studio::switch_encoding` | Medium |
| Reload externally changed file | AS: editor "Reload from Disk" workflow | implemented - `src/filewatch.rs` auto-reload/warn | Medium |
| Emoji picker | AS: `lib/intellij.emojipicker.jar` | implemented - `src/emojipicker.rs` (Ctrl+Alt+Shift+E) | Low |
| Markdown preview | AS: bundled `plugins/markdown` | implemented - `src/markdown.rs` (Ctrl+Shift+M) | Medium |
| Markdown export to HTML | AS: markdown plugin export | implemented - `src/markdownexport.rs` (Ctrl+Alt+Shift+M) | Low |

## 2. Multi-caret

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| Clone caret above | AS: `PlatformActions.xml` - `EditorCloneCaretAbove` | missing | Medium |
| Clone caret below | AS: `PlatformActions.xml` - `EditorCloneCaretBelow` | missing | Medium |
| Add / remove caret (Alt+Click) | AS: `PlatformActions.xml` - `EditorAddOrRemoveCaret` | missing | Medium |
| Add caret per selected line | AS: `PlatformActions.xml` - `EditorAddCaretPerSelectedLine` | missing | Medium |
| Select next occurrence | AS: `PlatformActions.xml` + `keymaps/$default.xml` - `SelectNextOccurrence` | missing | High |
| Select all occurrences | AS: `PlatformActions.xml` + `keymaps/$default.xml` - `SelectAllOccurrences` | missing | High |
| Unselect previous occurrence | AS: `PlatformActions.xml` + `keymaps/$default.xml` - `UnselectPreviousOccurrence` | missing | Medium |
| Rectangular selection by mouse drag | AS: `keymaps/$default.xml` - `EditorCreateRectangularSelectionOnMouseDrag` | missing | Medium |
| Add rectangular selection | AS: `keymaps/$default.xml` - `EditorAddRectangularSelectionOnMouseDrag` | missing | Medium |
| Paste multiple / multi-line paste | AS: `PlatformActions.xml` - `PasteMultiple` | partial - `cliphistory` pastes one remembered entry, not per-caret | Low |

## 3. Selections

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| Select word at caret | AS: `LangActions.xml` - `EditorSelectWord` | missing | High |
| Unselect word | AS: `LangActions.xml` - `EditorUnSelectWord` | missing | Medium |
| Select line | AS: `PlatformActions.xml` - `EditorSelectLine` | missing | High |
| Select single line at caret | AS: `PlatformActions.xml` - `EditorSelectSingleLineAtCaret` | missing | Medium |
| Select all | AS: `PlatformActions.xml` - `$SelectAll` | implemented - native `TextEdit` (Ctrl+A) | High |
| Caret movement with selection (Shift+arrows) | AS: `PlatformActions.xml` - `EditorUpWithSelection`, `EditorDownWithSelection`, `EditorLeftWithSelection`, `EditorRightWithSelection` | implemented - `TextEdit` anchor/caret, documented in day-08 | High |
| Word-wise selection | AS: `PlatformActions.xml` - `EditorNextWordWithSelection`, `EditorPreviousWordWithSelection` | partial - depends on widget support, not verified by a test | Medium |
| Page selection | AS: `PlatformActions.xml` - `EditorPageUpWithSelection`, `EditorPageDownWithSelection` | partial - widget-level | Low |
| Line start/end selection | AS: `PlatformActions.xml` - `EditorLineStartWithSelection`, `EditorLineEndWithSelection` | partial - widget-level | Medium |
| Text start/end selection | AS: `keymaps/$default.xml` - `EditorTextStartWithSelection`, `EditorTextEndWithSelection` | missing | Low |
| Code block start/end selection | AS: `keymaps/$default.xml` - `EditorCodeBlockStartWithSelection`, `EditorCodeBlockEndWithSelection` | missing | Low |
| Highlight usages in file | AS: `LangActions.xml` - `HighlightUsagesInFile` | partial - `src/selectionhighlight.rs` shows occurrence count only, no in-editor highlighting | High |
| Go to next / previous usage | AS: `LangActions.xml` - `GotoNextElementUnderCaretUsage`, `GotoPrevElementUnderCaretUsage` | missing | Medium |

## 4. Code folding

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| Toggle fold region | AS: `LangActions.xml` - `CollapseRegion`, `ExpandRegion` | implemented - `src/foldregions.rs` + `Studio::toggle_fold` | High |
| Fold selection | AS: `PlatformActions.xml` - `CollapseSelection` | partial - folds are computed per document, no explicit fold-of-selection command | Medium |
| Expand all | AS: `LangActions.xml` - `ExpandAllRegions` | implemented - `Studio::expand_all_folds` | Medium |
| Collapse all | AS: `LangActions.xml` - `CollapseAllRegions` | missing | Medium |
| Expand recursively | AS: `LangActions.xml` - `ExpandRegionRecursively` | missing | Low |
| Collapse recursively | AS: `LangActions.xml` - `CollapseRegionRecursively` | missing | Low |
| Expand to level 1-5 | AS: `LangActions.xml` - `ExpandToLevel1` … `ExpandToLevel5` | missing | Low |
| Expand all to level 1-5 | AS: `LangActions.xml` - `ExpandAllToLevel1` … `ExpandAllToLevel5` | missing | Low |
| Collapse block | AS: `keymaps/$default.xml` - `CollapseBlock` | missing | Low |
| Fold documentation comments | AS: `PlatformActions.xml` - `CollapseDocComments`, `ExpandDocComments` | missing | Low |
| Fold import groups | AS: folding of imports (`ImportList` folding) | implemented - `src/foldregions.rs` handles import groups | Medium |
| Fold XML elements | AS: XML folding in `intellij.xml.*` | implemented - `src/foldregions.rs` XML elements | Medium |
| Fold brace blocks | AS: `LangActions.xml` - folding actions | implemented - `src/foldregions.rs` brace blocks | High |
| Fold block comments | AS: `LangActions.xml` - folding actions | implemented - `src/foldregions.rs` block comments | Medium |
| Custom region folding (`//region`) | AS: `PlatformActions.xml` - `GotoCustomRegion` | missing | Medium |
| Folding gutter indicators | AS: editor folding outline in gutter | implemented - `gui.rs` fold arrows | Medium |

## 5. Completion

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| Basic code completion | AS: `LangActions.xml` - `CodeCompletion` | partial - `src/lsp.rs` + `kotlin_lsp.rs` only, Kotlin only, opt-in via `RUSTUDIO_KOTLIN_LSP` | High |
| Smart type completion | AS: `LangActions.xml` - `SmartTypeCompletion` | missing | High |
| Hippie completion (buffer words) | AS: `LangActions.xml` - `HippieCompletion` | missing | Medium |
| Hippie backward completion | AS: `LangActions.xml` - `HippieBackwardCompletion` | missing | Low |
| Class name completion | AS: `LangActions.xml` - `ClassNameCompletion` | missing | Medium |
| Completion popup navigation / accept | AS: `PlatformActions.xml` - `EditorChooseLookupItem` family | implemented - `Studio::completion_step`, `apply_selected_completion` | High |
| Replace lookup item | AS: `PlatformActions.xml` - `EditorChooseLookupItemReplace` | partial - `apply_completion` replaces only the identifier prefix | Medium |
| Complete statement from lookup | AS: `PlatformActions.xml` - `EditorChooseLookupItemCompleteStatement` | missing | Low |
| Inline completion | AS: `LangActions.xml` - `InlineCompletion`, `CallInlineCompletionAction` | missing | Medium |
| Next inline completion variant | AS: `LangActions.xml` - `NextInlineCompletionSuggestionAction` | missing | Low |
| Insert next inline word | AS: `LangActions.xml` - `InsertInlineCompletionWordAction` | missing | Low |
| Insert next inline line | AS: `LangActions.xml` - `InsertInlineCompletionLineAction` | missing | Low |
| Parameter info / signature help | AS: `LangActions.xml` - `ParameterInfo` | partial - `lsp_signature_at_caret` (Kotlin LSP only) | High |
| Parameter name hints (inlay) | AS: `LangActions.xml` - `ParameterNameHints` | missing | Medium |
| Type hints (inlay) | AS: Kotlin/Java `hints.type.*` | missing | Medium |
| Kotlin parameter/value hints | AS: `plugins/Kotlin/.../plugin.xml` - `kotlin.parameters.hints`, `kotlin.values.hints` | missing | Low |
| ML-ranked completion | AS: bundled `plugins/completionMlRanking`, Kotlin `com.intellij.completion.ml.ranking` | missing | Medium |
| Auto-import during completion | AS: `KotlinReferenceImporter` (`plugin-kotlin.xml`), Java import completion | partial - imports are removed/optimized explicitly; no completion-time import insertion | High |

## 6. Inspections

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| On-the-fly code inspection | AS: `LangActions.xml` - `CodeInspection.OnEditor` | partial - LSP diagnostics (Kotlin) plus build-time Gradle errors | High |
| Run inspection by name | AS: `LangActions.xml` - `RunInspection` | missing | Medium |
| Inspect code (scope) | AS: `LangActions.xml` - `InspectCode` | missing - only Gradle build output is surfaced | Medium |
| Code cleanup | AS: `LangActions.xml` - `CodeCleanup` | missing | Medium |
| Silent code cleanup | AS: `LangActions.xml` - `SilentCodeCleanup` | missing | Low |
| View offline inspection results | AS: `LangActions.xml` - `ViewOfflineInspection` | missing | Low |
| Suppress warning / inspection | AS: `LangActions.xml` - `SuppressFixes` | missing | High |
| Configure inspections | AS: `LangActions.xml` - `ConfigureInspectionsAction` | missing | Medium |
| Change inspection profile | AS: `LangActions.xml` - `ChangeInspectionProfile` | missing | Low |
| Disable inspection | AS: `LangActions.xml` - `DisableInspection` | missing | Medium |
| Highlighting level menu | AS: `LangActions.xml` - `PopupHector` | missing | Low |
| Toggle essential highlighting | AS: `LangActions.xml` - `ToggleEssentialHighlighting` | missing | Low |
| Android Lint inspections | AS: `plugins/android/lib/android.jar :: META-INF/android-lint-plugin.xml` - 437 `AndroidLint*Inspection` registrations (464 classes in `lint/inspections` per day-11) | missing | High |
| Unused import inspection | AS: `plugins/Kotlin/.../plugin.xml` - `UnusedImport`; Java `unused` inspection | partial - `src/imports.rs` Optimize Imports removes them, no inspection highlight | High |
| Unused variable / parameter | AS: Kotlin `UNUSED_PARAMETER`, Java inspections | missing | Medium |
| Redundant override | AS: Kotlin `RedundantOverride` | missing | Low |
| Typo inspection | AS: `AndroidLintTyposInspection`, spellchecker inspection | missing | Low |
| Deprecated API inspection | AS: `AndroidLintDeprecatedInspection`, `AndroidLintDeprecatedSinceApiInspection` | missing | Medium |
| String-format inspection | AS: `AndroidLintStringFormatMatchesInspection`, `AndroidLintStringFormatInvalidInspection` | missing | Medium |
| XML / layout inspections | AS: `AndroidLintUnusedAttributeInspection`, `AndroidLintObsoleteLayoutParamInspection`, … | missing | Medium |
| Quick fix from inspection | AS: `LangActions.xml` - `QuickFixes` | partial - LSP code actions only (`lsp_code_actions_at_caret`) | High |
| Problems tool window | AS: `idea/ProblemsViewActions.xml` | partial - build errors and LSP diagnostics are listed; no inspection-tree actions | High |
| Inline diagnostic underlines | AS: editor daemon highlighting | partial - Kotlin LSP squiggles (day-12 slice 8) | High |
| Gutter severity markers | AS: editor gutter highlighting | partial - gutter line numbers colored by LSP severity | Medium |
| Duplicate code detection | AS: `lib/intellij.platform.duplicates.analysis.jar` | missing | Low |
| Spellchecking inspection | AS: `lib/intellij.spellchecker.jar` | missing | Low |

## 7. Intentions

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| Show intention actions (Alt+Enter) | AS: `LangActions.xml` - `ShowIntentionActions` | partial - LSP code actions at caret only | High |
| Apply quick fix | AS: `LangActions.xml` - `QuickFixes` | partial - `Studio::apply_code_action` (LSP workspace edits) | High |
| Suppress warning intention | AS: `LangActions.xml` - `SuppressFixes` | missing | Medium |
| Generate code (Alt+Insert) | AS: `LangActions.xml` - `Generate` | missing - Alt+Insert opens the New File dialog in Rust Studio, not code generation | High |
| Override methods | AS: `LangActions.xml` - `OverrideMethods` | missing | High |
| Implement methods | AS: `LangActions.xml` - `ImplementMethods` | missing | High |
| Delegate methods | AS: `LangActions.xml` - `DelegateMethods` | missing | Low |
| Generate getters / setters | AS: `plugins/java/.../plugin.xml` - `GenerateGetter`, `GenerateSetter`, `GenerateGetterAndSetter` | missing | High |
| Generate constructor | AS: `plugin-java-impl.xml` - `GenerateConstructor` | missing | High |
| Generate equals / hashCode | AS: `plugin-java-impl.xml` - `GenerateEquals`; Kotlin `KotlinGenerateEqualsAndHashCode` | missing | Medium |
| Generate toString | AS: `plugin-java-impl.xml` - `Actions.ActionsPlugin.GenerateToString` | missing | Medium |
| Convert Java to Kotlin | AS: `plugin-kotlin.xml` - `ConvertJavaToKotlin` | missing | Medium |
| Fix doc comment | AS: `LangActions.xml` - `FixDocComment` | missing | Low |
| Surround with | AS: `LangActions.xml` - `SurroundWith` | implemented - `src/surround.rs` (Ctrl+Alt+T: if, try/catch, braces, comments) | Medium |
| Unwrap | AS: `LangActions.xml` - `Unwrap` | missing | Medium |
| Android extract style | AS: `android-plugin.xml` - `AndroidExtractStyleAction` | missing | Low |
| Android inline include | AS: `android-plugin.xml` - `AndroidInlineIncludeAction` | missing | Low |

## 8. Refactoring

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| Rename symbol | AS: `PlatformActions.xml` - `RenameElement` | partial - `open_rename` / `apply_rename` via LSP rename, Kotlin only | High |
| Rename file | AS: `PlatformActions.xml` - `RenameFile` | implemented - `Studio::rename_active_file` (F2) | High |
| Extract method | AS: `LangActions.xml` - `ExtractMethod`; Kotlin `ExtractFunction` | missing | High |
| Extract variable | AS: `LangActions.xml` - `IntroduceVariable` | missing | High |
| Extract constant | AS: `LangActions.xml` - `IntroduceConstant` | missing | Medium |
| Extract field | AS: `LangActions.xml` - `IntroduceField` | missing | Medium |
| Extract parameter | AS: `LangActions.xml` - `IntroduceParameter` | missing | Medium |
| Extract parameter object | AS: `PlatformActions.xml` - `IntroduceParameterObject` | missing | Low |
| Extract class | AS: `PlatformActions.xml` - `ExtractClass` | missing | Low |
| Extract interface | AS: `PlatformActions.xml` - `ExtractInterface` | missing | Low |
| Extract superclass | AS: `PlatformActions.xml` - `ExtractSuperclass` | missing | Low |
| Extract include (Android layout) | AS: `android-plugin.xml` - `AndroidExtractAsIncludeAction` | missing | Low |
| Inline | AS: `PlatformActions.xml` - `Inline` | missing | High |
| Change signature | AS: `PlatformActions.xml` - `ChangeSignature` | missing | High |
| Pull members up | AS: `PlatformActions.xml` - `MembersPullUp` | missing | Low |
| Push members down | AS: `PlatformActions.xml` - `MemberPushDown` | missing | Low |
| Safe delete | AS: `PlatformActions.xml` - `SafeDelete` | missing | Medium |
| Move element | AS: `PlatformActions.xml` - `Move` | missing | Medium |
| Move file to another module | AS: `PlatformActions.xml` - `MoveFileToAnotherModule` | missing | Low |
| Convert to instance method | AS: `plugin-java-impl.xml` - `ConvertToInstanceMethod` | missing | Low |
| Extract module | AS: `PlatformActions.xml` - `ExtractModule` | missing | Low |
| Refactor quick list | AS: `PlatformActions.xml` - `Refactorings.QuickListPopupAction` | missing | Low |
| Optimize imports | AS: `PlatformActions.xml` - `OptimizeImports` | implemented - `src/imports.rs` (Ctrl+Alt+O) | High |

## 9. Navigation

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| Go to declaration | AS: `LangActions.xml` - `GotoDeclaration` | partial - `Studio::goto_declaration_at_caret` (Android resource resolver, LSP fallback) | High |
| Go to declaration only | AS: `LangActions.xml` - `GotoDeclarationOnly` | partial - same resolver path | Medium |
| Go to implementation | AS: `LangActions.xml` - `GotoImplementation` | missing | High |
| Go to type declaration | AS: `LangActions.xml` - `GotoTypeDeclaration` | missing | Medium |
| Go to super method | AS: `LangActions.xml` - `GotoSuperMethod` | missing | Medium |
| Go to test | AS: `LangActions.xml` - `GotoTest` | missing | Medium |
| Go to related symbol | AS: `LangActions.xml` - `GotoRelated` | missing | Low |
| Go to file | AS: `PlatformActions.xml` - `GotoFile` | implemented - `Studio::open_goto_file` | High |
| Go to class | AS: `PlatformActions.xml` - `GotoClass` | implemented - `src/symbolindex.rs`, Ctrl+N | High |
| Go to symbol | AS: `PlatformActions.xml` - `GotoSymbol` | partial - LSP `workspace/symbol`, Kotlin only (Ctrl+Alt+Shift+N) | High |
| Go to line | AS: `PlatformActions.xml` - `GotoLine` | implemented - `Studio::open_goto_line` / `apply_goto_line` | High |
| Go to action | AS: `PlatformActions.xml` - `GotoAction` | implemented - global Find Action (`commandpalette.rs`) | High |
| Search Everywhere | AS: `PlatformActions.xml` - `SearchEverywhere` | partial - command palette only; no unified files/classes/symbols/actions tab | High |
| Back | AS: `PlatformActions.xml` - `Back` | implemented - `Studio::nav_back`, `recent_locations.rs` | High |
| Forward | AS: `PlatformActions.xml` - `Forward` | implemented - `Studio::nav_forward` | High |
| Recent files | AS: `PlatformActions.xml` - `RecentFiles` | implemented - `Studio::open_recent_files` (Ctrl+E) | High |
| Recent locations | AS: `PlatformActions.xml` - `RecentLocations` | implemented - `src/recent_locations.rs` (Ctrl+Shift+E) | High |
| Recent changed files | AS: `PlatformActions.xml` - `RecentChangedFiles` | missing | Low |
| File structure popup | AS: `PlatformActions.xml` - `FileStructurePopup` | implemented - `Studio::open_file_structure` (Ctrl+F12) | High |
| Breadcrumbs | AS: editor breadcrumbs (`EditorToggleShowBreadcrumbs`) | implemented - `Studio::breadcrumbs` | Medium |
| Navigation bar | AS: `PlatformActions.xml` - `ViewNavigationBar` | partial - breadcrumbs only, no full navigation bar | Low |
| Select in (target) | AS: `PlatformActions.xml` - `SelectIn` | missing | Medium |
| Show file path | AS: `PlatformActions.xml` - `ShowFilePath` | partial - path shown in the status bar | Low |
| Find usages | AS: `LangActions.xml` - `FindUsages` | partial - `lsp_find_usages_at_caret`, Kotlin LSP only | High |
| Show usages popup | AS: `LangActions.xml` - `ShowUsages` | partial - chooser of LSP references | High |
| Find usages in file | AS: `LangActions.xml` - `FindUsagesInFile` | missing | Medium |
| Type hierarchy | AS: `LangActions.xml` - `TypeHierarchy` | missing | Medium |
| Method hierarchy | AS: `LangActions.xml` - `MethodHierarchy` | missing | Low |
| Call hierarchy | AS: `LangActions.xml` - `CallHierarchy` | missing | Medium |
| Go to next error | AS: `PlatformActions.xml` - `GotoNextError` | partial - build error list is clickable | Medium |
| Go to previous error | AS: `PlatformActions.xml` - `GotoPreviousError` | partial - build error list is clickable | Medium |
| Incremental search | AS: `LangActions.xml` - `IncrementalSearch` | partial - find bar highlights while typing | Medium |

## 10. Search

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| Find in file | AS: `PlatformActions.xml` - `Find` | implemented - `Studio::open_find` (Ctrl+F) | High |
| Find next | AS: `PlatformActions.xml` - `FindNext` | implemented - `Studio::find_step` | High |
| Find previous | AS: `PlatformActions.xml` - `FindPrevious` | implemented - `Studio::find_step` | High |
| Replace in file | AS: `PlatformActions.xml` - `Replace` | implemented - `Studio::replace_active` (Ctrl+R) | High |
| Replace all in file | AS: replace-all in the find bar | implemented - `Studio::replace_all_active` | High |
| Find in files | AS: `PlatformActions.xml` - `FindInPath` | implemented - `src/findinfiles.rs`, worker thread, open buffers | High |
| Replace in files | AS: `PlatformActions.xml` - `ReplaceInPath` | implemented - `preview_replace_in_files` + `apply_replace_in_files` (day-25) | High |
| Find selection in files | AS: `PlatformActions.xml` - `FindSelectionInPath` | implemented - `Studio::open_find_in_files_selected` | Medium |
| Toggle find in selection | AS: `keymaps/$default.xml` - `ToggleFindInSelection` | missing | Low |
| Regex search | AS: `PlatformActions.xml` - `EditorSearchSession.ToggleRegex` | implemented - `src/regexlite.rs`, regex toggle | High |
| Match case | AS: `PlatformActions.xml` - `EditorSearchSession.ToggleMatchCase` | implemented - `FindState::case_sensitive` | High |
| Whole words only | AS: `PlatformActions.xml` - `EditorSearchSession.ToggleWholeWordsOnlyAction` | missing | Medium |
| File mask / include-exclude | AS: find-in-path file mask field | implemented - `src/filemask.rs` | Medium |
| Search scope (module/directory) | AS: find-in-path scope selector | partial - project-wide only | Medium |
| Search history | AS: `PlatformActions.xml` - `ShowSearchHistory` | implemented - `src/searchhistory.rs` | Medium |
| Find word at caret | AS: `PlatformActions.xml` - `FindWordAtCaret` | missing | Medium |
| Find previous word at caret | AS: `PlatformActions.xml` - `FindPrevWordAtCaret` | missing | Low |
| Search Everywhere | AS: `PlatformActions.xml` - `SearchEverywhere` | partial - command palette only | High |
| Duplicate code search | AS: `lib/intellij.platform.duplicates.analysis.jar` | missing | Low |

## 11. Structural search

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| Structural search dialog | AS: `plugins/platform-structuralSearch-plugin/.../plugin.xml` - `StructuralSearchPlugin.StructuralSearchAction` | missing | Medium |
| Structural replace | AS: `plugin-structuralSearch.xml` - `StructuralSearchPlugin.StructuralReplaceAction` | missing | Medium |
| Java structural-search templates | AS: `platform-structuralSearch-plugin` + Java plugin templates | missing | Medium |
| Kotlin structural-search templates | AS: `platform-structuralSearch-plugin` + Kotlin support | missing | Low |
| XML structural-search templates | AS: `platform-structuralSearch-plugin` + XML support | missing | Low |
| Template variables and constraints | AS: structural search dialog (`$var$`, constraints) | missing | Low |
| Save custom template | AS: structural search template manager | missing | Low |
| Scope matching and preview | AS: structural search results view | missing | Low |

## 12. Code style

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| Code style scheme settings | AS: `PlatformSettings` - `ChangeCodeStyleScheme` | missing | Medium |
| Reformat code | AS: `PlatformActions.xml` - `ReformatCode` | partial - XML/JSON formatters, Kotlin LSP formatting; no full code-style engine | High |
| Reformat file dialog | AS: `PlatformActions.xml` - `ShowReformatFileDialog` | missing | Low |
| Optimize imports | AS: `PlatformActions.xml` - `OptimizeImports` | implemented - `src/imports.rs` | High |
| Convert indents to spaces | AS: `PlatformActions.xml` - `ConvertIndentsToSpaces` | missing - only a tab-size editor setting exists | Low |
| Convert indents to tabs | AS: `PlatformActions.xml` - `ConvertIndentsToTabs` | missing | Low |
| Convert line separators | AS: `PlatformActions.xml` - `ConvertToWindowsLineSeparators`, `ConvertToUnixLineSeparators`, `ConvertToMacLineSeparators` | partial - LF↔CRLF only (`lineops`) | Low |
| Remove BOM | AS: `PlatformActions.xml` - `RemoveBom` | missing - encoding preserves a BOM but there is no remove command | Low |
| EditorConfig support | AS: bundled `plugins/editorconfig-plugin` | missing | Medium |
| Format on save | AS: "Actions on Save" setting | implemented - `Studio::save_active` runs the formatter first | Medium |
| Save actions (trim, final newline, collapse blanks) | AS: "Actions on Save" settings | implemented - `src/saveactions.rs` | Medium |
| Rearrangement rules | AS: code style → Arrangement (`Arrangement.*` actions) | missing | Low |
| Emacs-style indent | AS: `LangActions.xml` - `EmacsStyleIndent` | missing | Low |
| Dump formatting model | AS: `PlatformActions.xml` - `DumpFormattingModel` | missing | Low |
| Kotlin / Android code-style preset | AS: Settings → Code Style → Kotlin (Android style) | missing | Medium |
| Import popups toggle | AS: `LangActions.xml` - `ViewImportPopups` | missing | Low |
| XML formatter | AS: XML plugin formatting | implemented - `src/xmlformat.rs` (Ctrl+Alt+L on XML) | Medium |
| JSON formatter | AS: JSON plugin formatting | implemented - `src/jsonformat.rs` | Medium |

## 13. Live templates

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| Insert live template | AS: `LangActions.xml` - `InsertLiveTemplate` | implemented - `src/livetemplates.rs` (Ctrl+J) | High |
| Surround with live template | AS: `LangActions.xml` - `SurroundWithLiveTemplate` | implemented - `surround.rs` templates | Medium |
| Expand template by Tab | AS: `PlatformActions.xml` - `ExpandLiveTemplateByTab` | missing | Medium |
| Next template parameter | AS: `PlatformActions.xml` - `NextTemplateParameter` | partial - caret lands at `$0$`; no parameter navigation | Medium |
| Previous template parameter | AS: `PlatformActions.xml` - `PreviousTemplateParameter` | missing | Low |
| Next template variable | AS: `PlatformActions.xml` - `NextTemplateVariable` | missing | Low |
| Previous template variable | AS: `PlatformActions.xml` - `PreviousTemplateVariable` | missing | Low |
| Template parameter navigation | AS: `PlatformActions.xml` - `TemplateParametersNavigation` | missing | Low |
| Save selection as template | AS: `LangActions.xml` - `SaveAsTemplate` | missing | Low |
| Built-in Kotlin / Java templates | AS: Kotlin and Java plugins (many templates) | implemented - 12 templates in `livetemplates.rs` (`sout`, `logd`, `toast`, `fori`, …) | High |
| Groovy live templates | AS: bundled `plugins/groovy-live-templates` | missing | Low |
| Android live templates | AS: Android plugin templates | missing | Low |
| Template settings editor | AS: Settings → Live Templates | missing | Low |

## 14. File templates

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| New file from template | AS: `PlatformActions.xml` - `NewFromTemplate` | implemented - `src/filetemplate.rs` starter content per file type | High |
| Save file as template | AS: `LangActions.xml` - `SaveFileAsTemplate` | missing | Low |
| Manage project templates | AS: `plugin-java-impl.xml` - `ManageProjectTemplates` | missing | Low |
| Template project properties | AS: `PlatformActions.xml` - `TemplateProjectProperties` | missing | Low |
| Empty Activity template | AS: `plugins/android/lib/android.jar :: android-npw.xml` / `android-templates.xml` | implemented - New Project wizard template selector | High |
| Basic Activity template | AS: Android new-project wizard templates | implemented - template selector | Medium |
| Compose Activity template | AS: `android-compose-ide-plugin`, wizard templates | implemented - template selector | High |
| Kotlin Multiplatform template | AS: Android new-project templates | missing | Low |
| Room template | AS: `android-room.xml` (Room support) | missing | Low |
| Plain Java template | AS: Android new-project templates | missing | Low |

## 15. TODO

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| TODO tool window | AS: bundled `plugins/platform-todo-plugin`, group `TodoMainGroup` | implemented - TODO tab in the Build panel (`scan_todos`) | High |
| TODO item navigation | AS: `platform-todo-plugin` TODO view | implemented - click an item to open it | High |
| TODO pattern configuration | AS: Settings → Editor → TODO Patterns | missing | Medium |
| TODO filtering | AS: TODO view filter | missing | Low |
| Group TODO by module / package | AS: `TodoViewGroupByShowModules`, `TodoViewGroupByShowPackages`, `TodoViewGroupByFlattenPackage` | missing | Low |
| Rescan TODOs | AS: TODO view refresh | implemented - Rescan button | Medium |

## 16. Bookmarks

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| Toggle bookmark | AS: `platform-bookmarks-plugin :: META-INF/plugin.xml` - `ToggleBookmark` | implemented - `Studio::toggle_bookmark` (F11) | High |
| Show bookmarks | AS: `plugin-bookmarks.xml` - `ShowBookmarks` | implemented - `Studio::open_bookmarks` (Shift+F11) | High |
| Edit / rename bookmark | AS: `plugin-bookmarks.xml` - `EditBookmark` | missing | Medium |
| Next bookmark | AS: `plugin-bookmarks.xml` - `GotoNextBookmark` | missing | Medium |
| Previous bookmark | AS: `plugin-bookmarks.xml` - `GotoPreviousBookmark` | missing | Medium |
| Toggle bookmark with mnemonic | AS: `plugin-bookmarks.xml` - `ToggleBookmarkWithMnemonic` | missing | Low |
| Numbered bookmark set | AS: `plugin-bookmarks.xml` - `ToggleBookmark0` … `ToggleBookmark9` | implemented - `src/numberedbookmarks.rs` (Ctrl+Shift+digit) | Medium |
| Numbered bookmark jump | AS: `plugin-bookmarks.xml` - `GotoBookmark0` … `GotoBookmark9` | implemented - Ctrl+digit | Medium |
| Bookmark tool window | AS: `plugin-bookmarks.xml` - `ActivateBookmarksToolWindow` | partial - dialog-style list, not a docked tool window | Low |
| Bookmark persistence | AS: bookmarks survive IDE restarts | partial - in-memory for the session (day-13) | Low |

## 17. Local history

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| Snapshot on save | AS: `lib/intellij.platform.lvcs.jar` - `com/intellij/history/LocalHistory.class` | implemented - `src/history.rs` snapshots before overwrite | High |
| Show history for file | AS: Local History actions (`LocalHistory.ShowHistory`) | implemented - `Studio::open_local_history` (Ctrl+Alt+H) | High |
| Restore a revision | AS: Local History revert | implemented - `Studio::restore_history` as one undo step | High |
| Diff a revision against current | AS: Local History diff | implemented - `src/diff.rs` + `Studio::open_history_diff` | High |
| Put label on a revision | AS: Local History label | missing | Low |
| Show history for selection | AS: Local History selection history | missing | Low |
| Delete a revision | AS: Local History delete | missing | Low |
| Retention configuration | AS: Local History retention settings | partial - fixed newest 50 revisions per file | Low |
| Project-wide history | AS: Local History for the whole project | missing | Low |

## 18. VCS annotations

| Feature | Evidence (where you saw it) | Rust Studio status (implemented / partial / missing) | Priority (High/Medium/Low) |
|---|---|---|---|
| Annotate / blame | AS: `intellij.platform.vcs.impl.jar :: META-INF/VcsActions.xml` - `Annotate` | implemented - `src/gitblame.rs` (Ctrl+Alt+B dialog) | High |
| Inline blame annotations in the editor | AS: annotate editor/gutter presentation | partial - dialog only, no inline gutter annotation | High |
| Annotate operations popup | AS: `VcsActions.xml` - `Vcs.Operations.Popup.Annotate` | missing | Medium |
| Copy revision number | AS: annotate context menu | missing | Low |
| Annotate previous revision | AS: `VcsActions.xml` - `FileHistory.AnnotateRevision` | missing | Low |
| Rollback changed lines | AS: `keymaps/$default.xml` - `Vcs.RollbackChangedLines` | missing | Medium |
| Git status panel | AS: bundled `plugins/vcs-git` (`git` actions) | implemented - `src/gitparse.rs` Git tab | High |
| Commit UI | AS: `vcs-git-commit-modal`, Commit tool window | missing | High |
| File history (git log) | AS: `vcs-git` - `Git.Log`, `VcsHistoryActionsGroup` | missing | Medium |
| Annotate stack trace | AS: `VcsActions.xml` - `AnnotateStackTraceAction` | missing | Low |

## Summary

| Category | Features | Impl. | Part. | Miss. |
|---|---:|---:|---:|---:|
| 1. Editing basics | 47 | 26 | 6 | 15 |
| 2. Multi-caret | 10 | 0 | 1 | 9 |
| 3. Selections | 13 | 2 | 4 | 7 |
| 4. Code folding | 16 | 7 | 1 | 8 |
| 5. Completion | 18 | 0 | 4 | 13 |
| 6. Inspections | 26 | 0 | 6 | 20 |
| 7. Intentions | 17 | 0 | 2 | 14 |
| 8. Refactoring | 23 | 2 | 1 | 20 |
| 9. Navigation | 32 | 10 | 11 | 11 |
| 10. Search | 19 | 12 | 2 | 5 |
| 11. Structural search | 8 | 0 | 0 | 8 |
| 12. Code style | 18 | 5 | 2 | 11 |
| 13. Live templates | 13 | 3 | 1 | 9 |
| 14. File templates | 10 | 4 | 0 | 6 |
| 15. TODO | 6 | 3 | 0 | 3 |
| 16. Bookmarks | 10 | 4 | 2 | 4 |
| 17. Local history | 9 | 4 | 1 | 4 |
| 18. VCS annotations | 10 | 2 | 1 | 7 |
| **Total** | **305** | **86** | **45** | **174** |

**Summary count: 86 implemented / 45 partial / 174 missing (305 evidenced features).**

Counted from the tables above (one row = one feature). `partial` includes features that only work through the opt-in Kotlin LSP or that are line-scan approximations rather than IntelliJ-grade PSI analysis.
