# Parity ledger - RS-001..RS-400

Statuses: todo | partial | implemented (acceptance not re-run) | verified

Tracked against `Rust-Studio-400-Feature-Port-Catalog.md`. A status of implemented means the repo has the feature; the catalog acceptance check still has to be re-run and recorded before it counts as verified.

This is the legacy RS-001..RS-400 view, last updated 2026-12-18. Current per-row state for all 800 ids lives in `.coding-progress/features.json` (local) and is summarised in `EVIDENCE-INDEX.md` and `LEDGER-SUMMARY.md`.

| ID | Size | Feature | Status |
|---|---|---|---|
| RS-001 | B | Project import | implemented |
| RS-002 | B | Project creation wizard | implemented |
| RS-003 | B | Workspace session restoration | implemented |
| RS-004 | B | Integrated terminal | implemented |
| RS-005 | M | Module creation wizard | implemented |
| RS-006 | M | Keymap customization | implemented |
| RS-007 | M | Editor split groups | todo |
| RS-008 | S | Recent projects | implemented |
| RS-009 | S | Close project | implemented |
| RS-010 | S | Open project in another window | todo |
| RS-011 | S | Pin an editor tab | todo |
| RS-012 | S | Reopen closed tab | implemented |
| RS-013 | S | Close other tabs | partial |
| RS-014 | S | Move tab to another split | todo |
| RS-015 | S | Hide tool windows | implemented |
| RS-016 | S | Resize a tool window | implemented |
| RS-017 | S | Switch editor theme | todo |
| RS-018 | S | Editor font and zoom | implemented |
| RS-019 | S | Project scratch file | implemented |
| RS-020 | S | Reveal file in Explorer | implemented |
| RS-021 | B | Incremental syntax highlighting | implemented |
| RS-022 | B | Multi-caret editing | todo |
| RS-023 | B | Context-aware formatting | implemented |
| RS-024 | B | Live templates | implemented |
| RS-025 | M | Per-document undo history | implemented |
| RS-026 | M | Safe save and external changes | implemented |
| RS-027 | M | Code folding | partial |
| RS-028 | S | Duplicate line or selection | implemented |
| RS-029 | S | Delete current line | implemented |
| RS-030 | S | Move line up or down | implemented |
| RS-031 | S | Toggle line comments | partial |
| RS-032 | S | Toggle block comments | todo |
| RS-033 | S | Extend and shrink selection | implemented |
| RS-034 | S | Match enclosing bracket | implemented |
| RS-035 | S | Auto-close quotes and brackets | todo |
| RS-036 | S | Smart indentation | todo |
| RS-037 | S | Soft-wrap long lines | implemented |
| RS-038 | S | Show invisible whitespace | todo |
| RS-039 | S | Convert line endings | verified |
| RS-040 | S | Clipboard history | implemented |
| RS-041 | B | Search Everywhere | implemented |
| RS-042 | B | Indexed symbol navigation | partial |
| RS-043 | B | Project-wide Find and Replace | implemented |
| RS-044 | B | Semantic Find Usages | implemented |
| RS-045 | M | Type hierarchy | implemented |
| RS-046 | M | Call hierarchy | partial |
| RS-047 | M | Structure view | implemented |
| RS-048 | M | Go to implementation | implemented |
| RS-049 | S | Go to file | implemented |
| RS-050 | S | Go to line and column | partial |
| RS-051 | S | Go to last edit | implemented |
| RS-052 | S | Navigate back and forward | implemented |
| RS-053 | S | Recent files switcher | implemented |
| RS-054 | S | Named or numbered bookmarks | implemented |
| RS-055 | S | Breadcrumb navigation | implemented |
| RS-056 | S | File-mask filtering | implemented |
| RS-057 | S | Regex search | verified |
| RS-058 | S | Whole-word matching | verified |
| RS-059 | S | Find next occurrence | implemented |
| RS-060 | S | Preview a definition | implemented |
| RS-061 | B | Variant-aware Kotlin analysis | implemented |
| RS-062 | B | Java–Kotlin cross-language navigation | implemented |
| RS-063 | B | Typed code completion | implemented |
| RS-064 | B | Cross-module rename | partial |
| RS-065 | B | Change method signature | implemented |
| RS-066 | B | Extract method | implemented |
| RS-067 | B | Move class or package | partial |
| RS-068 | M | Safe delete | implemented |
| RS-069 | M | Inline variable | partial |
| RS-070 | M | Introduce variable | partial |
| RS-071 | M | Implement interface methods | implemented |
| RS-072 | M | Generate overrides | implemented |
| RS-073 | M | Optimize imports | implemented |
| RS-074 | M | Type-aware quick fixes | implemented |
| RS-075 | S | Parameter information | implemented |
| RS-076 | S | Quick documentation | implemented |
| RS-077 | S | Auto-import prompt | implemented |
| RS-078 | S | Generate getters and setters | implemented |
| RS-079 | S | Surround with try/catch | partial |
| RS-080 | S | Highlight usages in file | implemented |
| RS-081 | B | Android Gradle project sync | implemented |
| RS-082 | B | Variant switching | implemented |
| RS-083 | B | Gradle task execution | partial |
| RS-084 | B | Dependency graph inspection | implemented |
| RS-085 | B | Build Analyzer | implemented |
| RS-086 | B | AGP Upgrade Assistant | implemented |
| RS-087 | M | Version catalog navigation | implemented |
| RS-088 | M | Composite build import | implemented |
| RS-089 | M | Generated source roots | implemented |
| RS-090 | M | Build script editor support | implemented |
| RS-091 | M | Add a library dependency | implemented |
| RS-092 | S | Gradle JDK selector | implemented |
| RS-093 | S | Offline Gradle mode | implemented |
| RS-094 | S | Resync action | implemented |
| RS-095 | S | Rebuild project | partial |
| RS-096 | S | Cancel an active build | implemented |
| RS-097 | S | Click a build error | implemented |
| RS-098 | S | Expand a task's output | implemented |
| RS-099 | S | Copy build output | implemented |
| RS-100 | S | Locate built artifact | partial |
| RS-101 | B | Android resource browser | implemented |
| RS-102 | B | Resource reference resolution | implemented |
| RS-103 | B | Resource rename | implemented |
| RS-104 | B | Merged manifest inspection | implemented |
| RS-105 | B | Translations editor | implemented |
| RS-106 | M | Vector Asset Studio | implemented |
| RS-107 | M | Adaptive launcher icon generation | implemented |
| RS-108 | M | Extract string resource | implemented |
| RS-109 | M | Resource qualifier creation | implemented |
| RS-110 | S | New resource file | implemented |
| RS-111 | S | New values resource | implemented |
| RS-112 | S | Resource name validation | implemented |
| RS-113 | S | Color gutter swatch | implemented |
| RS-114 | S | Edit color with picker | implemented |
| RS-115 | S | Preview a drawable | implemented |
| RS-116 | S | Filter translations by locale | implemented |
| RS-117 | S | Flag missing translations | implemented |
| RS-118 | S | Mark string non-translatable | implemented |
| RS-119 | S | Inspect manifest permissions | implemented |
| RS-120 | S | Jump from manifest to component | implemented |
| RS-121 | B | Android layout rendering | partial |
| RS-122 | B | Layout design surface | partial |
| RS-123 | B | ConstraintLayout editing | partial |
| RS-124 | B | Layout validation grid | todo |
| RS-125 | M | Bidirectional component tree | partial |
| RS-126 | M | Attribute inspector | partial |
| RS-127 | M | Blueprint view | todo |
| RS-128 | M | Constraint chains | partial |
| RS-129 | M | Guidelines and barriers | partial |
| RS-130 | S | Code, Split and Design modes | implemented |
| RS-131 | S | Widget palette search | implemented |
| RS-132 | S | Assign a view ID | partial |
| RS-133 | S | Adjust a margin | partial |
| RS-134 | S | Set wrap or match dimensions | implemented |
| RS-135 | S | Preview screen orientation | implemented |
| RS-136 | S | Select preview device | implemented |
| RS-137 | S | Select preview theme | partial |
| RS-138 | S | Zoom to fit layout | implemented |
| RS-139 | S | Show sample design-time text | implemented |
| RS-140 | S | Surface render failures | partial |
| RS-141 | B | Compiled Compose Preview | partial |
| RS-142 | B | Interactive Compose Preview | partial |
| RS-143 | B | Compose animation inspection | implemented |
| RS-144 | B | Live Edit on a device | partial |
| RS-145 | B | Compose UI Check | partial |
| RS-146 | M | Multipreview annotations | partial |
| RS-147 | M | Preview parameter providers | partial |
| RS-148 | M | Run Preview on device | partial |
| RS-149 | M | Compose preview screenshot tests | partial |
| RS-150 | M | Compose inspection of recomposition | partial |
| RS-151 | S | Discover preview functions | partial |
| RS-152 | S | Preview display name | implemented |
| RS-153 | S | Preview groups | implemented |
| RS-154 | S | Preview dark mode | partial |
| RS-155 | S | Preview locale | partial |
| RS-156 | S | Preview font scale | partial |
| RS-157 | S | Preview dimensions | partial |
| RS-158 | S | Preview background | partial |
| RS-159 | S | Preview system UI | partial |
| RS-160 | S | Refresh after compilation errors | todo |
| RS-161 | B | SDK package manager | partial |
| RS-162 | B | AVD creation wizard | implemented |
| RS-163 | B | Emulator lifecycle management | implemented |
| RS-164 | B | Wireless device pairing | implemented |
| RS-165 | B | Interactive device mirroring | partial |
| RS-166 | B | Remote device streaming | partial |
| RS-167 | M | Emulator snapshot management | partial |
| RS-168 | M | Emulator location routes | partial |
| RS-169 | M | Foldable emulator postures | partial |
| RS-170 | M | Device file explorer | implemented |
| RS-171 | S | Refresh connected devices | implemented |
| RS-172 | S | Explain unauthorized status | implemented |
| RS-173 | S | Select an AVD system image | partial |
| RS-174 | S | Cold boot an AVD | todo |
| RS-175 | S | Wipe AVD user data | partial |
| RS-176 | S | Rename an AVD | partial |
| RS-177 | S | Rotate emulator screen | partial |
| RS-178 | S | Capture a device screenshot | implemented |
| RS-179 | S | Record a device session | partial |
| RS-180 | S | Simulate low battery | partial |
| RS-181 | B | Variant-correct deployment | implemented |
| RS-182 | B | Apply Changes | partial |
| RS-183 | B | Multiple-device execution | partial |
| RS-184 | B | Logcat tool window | partial |
| RS-185 | M | Named run configurations | implemented |
| RS-186 | M | Before-launch tasks | partial |
| RS-187 | M | Split APK installation | partial |
| RS-188 | M | Logcat query language | partial |
| RS-189 | M | Crash-to-source navigation | todo |
| RS-190 | S | Choose deployment device | partial |
| RS-191 | S | Launch a specified activity | partial |
| RS-192 | S | Run a deep link | partial |
| RS-193 | S | Deploy without launching | partial |
| RS-194 | S | Stop the running app | todo |
| RS-195 | S | Rerun last configuration | partial |
| RS-196 | S | Pause log display | partial |
| RS-197 | S | Scroll Logcat to end | implemented |
| RS-198 | S | Clear Logcat view | implemented |
| RS-199 | S | Filter to current package | partial |
| RS-200 | S | Open another Logcat tab | todo |
| RS-201 | B | Java/Kotlin debug attach | partial |
| RS-202 | B | Source breakpoint binding | partial |
| RS-203 | B | Expression evaluation | partial |
| RS-204 | B | Exception breakpoints | partial |
| RS-205 | B | Watchpoints | partial |
| RS-206 | M | Conditional breakpoint | partial |
| RS-207 | M | Non-suspending logpoint | partial |
| RS-208 | M | Kotlin coroutine debugging | todo |
| RS-209 | M | Smart Step Into | partial |
| RS-210 | M | Evaluate watches | partial |
| RS-211 | S | Step over | partial |
| RS-212 | S | Step into | partial |
| RS-213 | S | Step out | partial |
| RS-214 | S | Run to cursor | partial |
| RS-215 | S | Resume or pause execution | partial |
| RS-216 | S | Mute all breakpoints | partial |
| RS-217 | S | Switch stack frame | partial |
| RS-218 | S | Switch suspended thread | partial |
| RS-219 | S | Expand an object in Variables | partial |
| RS-220 | S | Detach debugger | partial |
| RS-221 | B | Local JVM test runner | partial |
| RS-222 | B | Instrumented test runner | partial |
| RS-223 | B | Test results tree | partial |
| RS-224 | B | Coverage visualization | partial |
| RS-225 | B | Managed device test matrix | partial |
| RS-226 | M | Debug a single test | todo |
| RS-227 | M | Parameterized test reporting | partial |
| RS-228 | M | Test recording with Espresso | partial |
| RS-229 | M | Test result import | partial |
| RS-230 | S | Run from gutter | partial |
| RS-231 | S | Run all tests in package | partial |
| RS-232 | S | Rerun failed tests | partial |
| RS-233 | S | Stop a test run | partial |
| RS-234 | S | Show ignored tests | implemented |
| RS-235 | S | Sort tests by duration | todo |
| RS-236 | S | Hide passing tests | todo |
| RS-237 | S | Open test declaration | partial |
| RS-238 | S | Show assertion difference | partial |
| RS-239 | S | Show per-test console output | partial |
| RS-240 | S | Export results | partial |
| RS-241 | B | System trace capture | partial |
| RS-242 | B | CPU call-stack sampling | partial |
| RS-243 | B | Java/Kotlin method tracing | partial |
| RS-244 | B | Heap dump inspection | partial |
| RS-245 | B | Managed allocation recording | partial |
| RS-246 | B | Native allocation profiling | partial |
| RS-247 | B | Power profiling | partial |
| RS-248 | B | Frame timing analysis | partial |
| RS-249 | M | CPU flame chart | partial |
| RS-250 | M | Top-down and bottom-up views | partial |
| RS-251 | M | Heap reference paths | partial |
| RS-252 | M | Native symbol resolution | partial |
| RS-253 | S | Choose profiling process | partial |
| RS-254 | S | Select trace time range | partial |
| RS-255 | S | Zoom to trace event | partial |
| RS-256 | S | Expand a thread track | partial |
| RS-257 | S | Inspect event duration | partial |
| RS-258 | S | Import saved capture | partial |
| RS-259 | S | Export system trace | partial |
| RS-260 | S | Trigger garbage collection | partial |
| RS-261 | B | Database Inspector | partial |
| RS-262 | B | Network Inspector | partial |
| RS-263 | B | Live Layout Inspector | partial |
| RS-264 | B | Background Task Inspector | partial |
| RS-265 | B | App Quality Insights | partial |
| RS-266 | M | Database cell editing | partial |
| RS-267 | M | Network response rules | partial |
| RS-268 | M | 3D layout snapshot | partial |
| RS-269 | M | Layout reference overlay | partial |
| RS-270 | M | Room DAO query shortcuts | partial |
| RS-271 | S | Browse database schema | partial |
| RS-272 | S | Export database query results | partial |
| RS-273 | S | Toggle live table updates | partial |
| RS-274 | S | Inspect HTTP headers | partial |
| RS-275 | S | Inspect response body | partial |
| RS-276 | S | Inspect view bounds | partial |
| RS-277 | S | Search view attributes | partial |
| RS-278 | S | Capture a layout snapshot | partial |
| RS-279 | S | Inspect a worker's state | partial |
| RS-280 | S | Filter crash issues by release | partial |
| RS-281 | B | Android Lint execution | partial |
| RS-282 | B | On-the-fly editor inspections | partial |
| RS-283 | B | Project inspection runner | partial |
| RS-284 | B | Batch quick fixes | partial |
| RS-285 | B | Lint baseline management | partial |
| RS-286 | M | Inspection profile configuration | partial |
| RS-287 | M | Suppression insertion | partial |
| RS-288 | M | Data-flow nullability analysis | partial |
| RS-289 | M | Unused resource detection | partial |
| RS-290 | M | API compatibility inspection | partial |
| RS-291 | M | Accessibility lint | partial |
| RS-292 | S | Open next problem | partial |
| RS-293 | S | Show issue explanation | partial |
| RS-294 | S | Filter Problems by severity | todo |
| RS-295 | S | Inspect just the current file | partial |
| RS-296 | S | Set a rule severity | partial |
| RS-297 | S | Show available intentions | implemented |
| RS-298 | S | Preview quick-fix changes | partial |
| RS-299 | S | Navigate to a related location | partial |
| RS-300 | S | Export inspection results | partial |
| RS-301 | B | Commit workflow | partial |
| RS-302 | B | Three-way merge editor | partial |
| RS-303 | B | Interactive rebase | todo |
| RS-304 | B | History browser | partial |
| RS-305 | B | Local History restoration | implemented |
| RS-306 | M | Partial hunk staging | partial |
| RS-307 | M | Shelf and unshelve changes | partial |
| RS-308 | M | Cherry-pick a commit | todo |
| RS-309 | M | Compare revisions | partial |
| RS-310 | M | Git log graph | partial |
| RS-311 | S | New branch from current revision | partial |
| RS-312 | S | Switch branches | partial |
| RS-313 | S | Fetch remotes | partial |
| RS-314 | S | Push preview | partial |
| RS-315 | S | Annotate with blame | implemented |
| RS-316 | S | Show file history | todo |
| RS-317 | S | Copy commit hash | partial |
| RS-318 | S | Revert a working-tree hunk | partial |
| RS-319 | S | Add to ignore rules | partial |
| RS-320 | S | Show whitespace in diff | partial |
| RS-321 | B | Signed release artifact wizard | partial |
| RS-322 | B | Android App Bundle generation | partial |
| RS-323 | B | APK Analyzer | partial |
| RS-324 | B | Compare two APKs | partial |
| RS-325 | B | DEX code inspection | partial |
| RS-326 | M | Decode packaged resources | partial |
| RS-327 | M | Inspect binary AndroidManifest | partial |
| RS-328 | M | Debug a prebuilt APK | todo |
| RS-329 | M | Keystore creation | partial |
| RS-330 | M | Bundle-based deployment | partial |
| RS-331 | S | Select signing alias | partial |
| RS-332 | S | Choose signing schemes | partial |
| RS-333 | S | Show compressed versus raw size | partial |
| RS-334 | S | Inspect DEX method count | partial |
| RS-335 | S | Filter DEX packages | partial |
| RS-336 | S | Load R8 mapping | partial |
| RS-337 | S | Inspect final SDK declarations | partial |
| RS-338 | S | Extract an APK entry | partial |
| RS-339 | S | Preview packaged XML | todo |
| RS-340 | S | Show estimated download size | partial |
| RS-341 | B | CMake Android project import | partial |
| RS-342 | B | Native code intelligence | partial |
| RS-343 | B | Native debugger integration | partial |
| RS-344 | B | Java/native dual debugging | partial |
| RS-345 | B | Native crash symbolization | partial |
| RS-346 | M | ndk-build project support | partial |
| RS-347 | M | Native build variant selection | partial |
| RS-348 | M | JNI declaration navigation | partial |
| RS-349 | M | Native dependency configuration | partial |
| RS-350 | M | Native memory watches | partial |
| RS-351 | M | LLDB data breakpoints | partial |
| RS-352 | M | Disassembly view | partial |
| RS-353 | S | Add C++ source file | partial |
| RS-354 | M | New native app template | partial |
| RS-355 | S | Select NDK version | partial |
| RS-356 | S | Set native debugger type | partial |
| RS-357 | S | Add symbol directory | partial |
| RS-358 | S | Inspect CPU registers | partial |
| RS-359 | S | Execute LLDB console command | partial |
| RS-360 | S | Navigate to a header | partial |
| RS-361 | B | App Links Assistant | partial |
| RS-362 | B | Target SDK Upgrade Assistant | partial |
| RS-363 | B | Navigation graph editor | partial |
| RS-364 | B | Firebase project integration | partial |
| RS-365 | M | Nested navigation graphs | partial |
| RS-366 | M | Navigation arguments | partial |
| RS-367 | M | Navigation deep links | partial |
| RS-368 | M | Navigation action animations | partial |
| RS-369 | M | Image Asset Studio notification icons | partial |
| RS-370 | M | WebP conversion with preview | partial |
| RS-371 | M | Digital Asset Links generation | partial |
| RS-372 | S | Choose graph start destination | partial |
| RS-373 | S | Add a global navigation action | partial |
| RS-374 | S | Configure pop-up behavior | partial |
| RS-375 | S | Set a destination's label | partial |
| RS-376 | S | Set a destination preview layout | partial |
| RS-377 | S | Inspect navigation graph XML | partial |
| RS-378 | S | Inspect WebP quality changes | partial |
| RS-379 | S | Add URL host and path | partial |
| RS-380 | S | Check a domain association | partial |
| RS-381 | B | Structural search and replace | partial |
| RS-382 | B | Pull request review | partial |
| RS-383 | B | Plugin lifecycle management | todo |
| RS-384 | B | AI-assisted code editing | partial |
| RS-385 | M | Java bytecode decompiler view | partial |
| RS-386 | M | Markdown preview | partial |
| RS-387 | M | JSON schema assistance | partial |
| RS-388 | M | EditorConfig support | partial |
| RS-389 | M | Patch file application | partial |
| RS-390 | M | External file-change detection | partial |
| RS-391 | S | Attach library sources | partial |
| RS-392 | S | Copy qualified reference | partial |
| RS-393 | S | Toggle read-only file state | partial |
| RS-394 | S | Choose file encoding | partial |
| RS-395 | S | Toggle editor line numbers | partial |
| RS-396 | S | Show execution gutter markers | partial |
| RS-397 | S | Speed search in project tree | partial |
| RS-398 | S | View TODO comments | partial |
| RS-399 | S | Compare a file with clipboard | partial |
| RS-400 | S | Terminal command history | implemented |

Counts: implemented 119 | partial 250 | todo 28 | verified 3 (400 rows).