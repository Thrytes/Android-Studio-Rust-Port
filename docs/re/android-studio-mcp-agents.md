# Android Studio MCP and AI-agent capabilities

Read-only inspection of the installed Android Studio at `G:\Android Studio` on 2026-12-18.
Nothing from the installation was executed. Evidence comes from `plugin.xml` descriptors,
jar entry names, embedded XML fragments, message bundles and printable strings inside
class files (read with .NET zip/byte readers).

- Product: Android Studio
- Build: `AI-262.10968.63.2623.17128235` (`product-info.json`, `build.txt`)
- Product code: `AI`; data directory name: `AndroidStudio2026.2.3`
- 1097 jars were scanned; 2227 entries matched `mcp`, `modelcontextprotocol` or
  `model context protocol`.

## Bundled plugins that match AI / agent / Gemini / MCP / assistant / copilot

Every bundled plugin descriptor found carries the same version,
`262.10968.63.2623.17128235`. No bundled plugin directory or descriptor matched
"copilot".

| Plugins dir | Plugin id | Display name | Why it matched |
|---|---|---|---|
| `gemini` | `com.google.tools.ij.aiplugin` | Gemini | Gemini AI/agent assistant; contains the MCP client implementation |
| `platform-acp-plugin` | `com.intellij.platform.acp` | Agent Client Protocol | Platform API for launching ACP agent processes |
| `lume-aiplugin` | `com.google.lightbuild.aiplugin` | Lightbuild AI Plugin | AI support for the Lightbuild project system; contributes Studiobot skill/context providers |
| `app-link-assistant-ai` | `com.google.applinkassistant.ai` | App Links Assistant AI | "Provides AI features for App Links Assistant" |
| `url-assistant` | `com.google.applinkassistant` | App Links Assistant | Declares the `aiCodeHandler` extension point (AI hook; the plugin itself is not AI) |
| `grazie` | `tanvd.grazi` | Natural Languages | AI-backed rephrase/translate actions; descriptor references `intellij.libraries.ai.grazie.spell.gec.engine.local` |
| `completionMlRanking` | `com.intellij.completion.ml.ranking` | Machine Learning Code Completion | Descriptor category "Local AI/ML Tools" |
| `gmd-code-completion` | `com.android.gmdcodecompletion` | GMD Code Completion | ML code-completion plugin |

Adjacent name matches that are not AI: `targetsdkversion-upgrade-assistant`
(`com.google.targetsdkversionassistant`, "Android SDK Upgrade Assistant") and the App Links
Assistant above. There is no JetBrains "AI Assistant" plugin bundled; the ACP platform code
only refers to it as an optional requirement when launching ACP agents
(`messages/AcpPlatformBundle.properties`: "the AI Assistant plugin is required").

## Gemini plugin (`com.google.tools.ij.aiplugin`)

Descriptor `META-INF/plugin.xml` in `plugins/gemini/lib/aiplugin.jar`:

- `<id>com.google.tools.ij.aiplugin</id>`, `<name>Gemini</name>`, vendor Google,
  `since-build="262.10968.63" until-build="262.10968.63"`.
- It `xi:include`s many fragments, among them `META-INF/aiplugin-agents.xml`,
  which includes `META-INF/aiplugin-mcp-client.xml`, `META-INF/aiplugin-acp-config.xml`
  and `META-INF/aiplugin-acp-ui.xml`.

### MCP client classes (jar entry names, `aiplugin.jar`)

- Host: `com/google/aiplugin/mcp/McpHost.class`, `McpHostImpl.class`,
  `McpHostImpl$StudioBotToolWindowListener.class`, `McpHostBundle.class`.
- Registry and config: `com/google/aiplugin/mcp/config/GlobalMcpServerRegistry.class`,
  `McpServerRegistry.class`, `McpServers.class`, `McpServerConfig.class`,
  `LocalMcpServerConfig.class`, `HttpSSEMcpServerConfig.class`,
  `StreamableHttpMcpServerConfig.class`, `McpAdminConfig.class`, `McpServerProvider.class`,
  `LocalFileMcpServerProvider.class`, `McpClientFactory.class`, `McpHttpClient.class`.
- Transports/UI: `com/google/aiplugin/mcp/local/McpLocalTransport.class`,
  `com/google/aiplugin/mcp/config/McpServersConfigurable.class`,
  `McpServersConfigurableProvider.class`, `McpUi.class`, `McpUiImpl.class`.
- Auth: `com/google/aiplugin/mcp/auth/McpAuthService.class`, `DcrService.class`,
  `McpLoginAuthenticator.class`, `McpSecretStore.class`, `McpApplicationSettings.class`,
  `OAuthConfig.class`, `OAuthProtectedResourceMetadata.class`,
  `AuthorizationServerMetadata.class`.
- Agent-side server: `com/google/studiobot/agentsdk/acp/tools/McpToolServerService.class`
  (with `$httpServer`, `createMcpServer`, `handleToolCall` inner classes),
  `McpToolWrapper.class`, `McpPayload.class`, `McpToolHandler.class`,
  `com/google/studiobot/agentsdk/permissions/McpPermission.class`.

### MCP SDK bundled

`aiplugin.jar` contains the MCP Kotlin SDK client: 858 entries under
`io/modelcontextprotocol/kotlin/sdk/`, including `client/Client.class`,
`StdioClientTransport.class` and `SseClientTransport.class`.

`plugins/gemini/lib/mcp-sdk-libraries.jar` is misleadingly named: its 100 entries are only
`io/github/oshai/kotlinlogging` and `kotlinx/atomicfu` support classes, not the MCP SDK.

### Settings pages

- MCP: `applicationConfigurable id="com.android.studio.ml.McpConfigurable"`,
  provider `com.google.aiplugin.mcp.config.McpServersConfigurableProvider`,
  `parentId="com.android.studio.ml.bot.mainConfigurable"`,
  key `mcp.settings.title` = "MCP Servers" (`messages/McpHostBundle.properties`).
- The parent `com.android.studio.ml.bot.mainConfigurable` is the Gemini/AI settings page
  (`com.android.studio.ml.bot.configuration.StudioBotConfigurable`), registered under
  group `tools`. The ACP bundle refers to this area as Settings > Tools > AI.
- MCP UI has Marketplace and installed-server tabs, a JSON editor, "Import JSON file",
  and an "Enable MCP Servers" toggle (`McpHostBundle.properties`).

### Extension points and services (from `META-INF/aiplugin-mcp-client.xml`)

- Extension points: `com.google.aiplugin.mcp.commandModifier`,
  `com.google.tools.ij.aiplugin.mcpServerProvider`.
- Implementations: `NodeNpxMcpCommandModifier`, `LocalFileMcpServerProvider`,
  and `ShellSandboxMcpCommandModifier` (declared in `aiplugin.v2.agent-runtime.xml`).
- Application services: `GlobalMcpServerRegistry`, `McpHttpClient`,
  `CredentialedMcpServersManager`, `McpAuthService`, `McpClientFactory`, `McpUi`,
  `DcrService`, `McpLoginAuthenticator`, `McpSecretStore`, `McpApplicationSettings`.
- Project service: `com.google.aiplugin.mcp.McpHost` implemented by `McpHostImpl`, plus a
  `ToolWindowManagerListener` on the StudioBot tool window.

## Where MCP configuration lives in this version

- **User MCP servers:** `<IDE config dir>/mcp.json`.
  `McpServersConfigurable$Companion` calls `PathManager.getConfigDir` with
  `CONFIGURATION_FILE_NAME` = `mcp.json`; `LocalFileMcpServerProvider` also references
  `mcp.json`. `bin/idea.properties` has no `idea.config.path` override, so the platform
  default config directory applies (on Windows, under the `AndroidStudio2026.2.3` user
  data directory).
- **JSON shape:** `{"mcpServers": { "<name>": { ... } }}`, as shown in the
  `mcp.settings.json.placeholder` message. Server configs are polymorphic: local/stdio,
  HTTP SSE, streamable HTTP, unknown.
- **Enable flag:** setting key `STUDIOBOT_MCP_SERVERS_ENABLED`
  (`MCP_ENABLED_KEY_SETTING` in `McpServersConfigurable$Companion`).
- **Auth state:** persistent component `McpApplicationSettingsImpl` stores state in
  `mcp_auth.xml`; tokens are kept in the IntelliJ credential store (strings "MCP Login"
  and "McpCredentialStorage" in `McpSecretStoreImpl`).
- **Enterprise/admin config:** `AdminPermissionSettings.getMcpConfigJson` is parsed by
  `McpAdminConfigKt.parseMcpAdminConfig` into `McpAdminConfig`/`McpAdminServerConfig`;
  the UI can be "Locked by administrator" or "MCP disallowed by administrator".
  `baicode_grpc.jar` also contains `AdminControls$McpControls`.
- **Registry:** the settings UI searches the MCP registry; the default URL in
  `McpHostBundle.properties` is `registry.modelcontextprotocol.io`.
- **Telemetry:** `libstudio.proto.jar` contains `McpEnablementEvent` (an analytics proto).

## Agent Client Protocol (ACP)

### Platform plugin `com.intellij.platform.acp`

Descriptor `META-INF/plugin.xml` in `plugins/platform-acp-plugin/lib/platform-acp-plugin.jar`:

- Name "Agent Client Protocol", vendor JetBrains, category IDE Settings,
  version `262.10968.63.2623.17128235`.
- Description: "Provides the Agent Client Protocol (ACP) API for launching ACP agent
  processes and discovering available agents from any plugin. Used by AI Assistant, code
  review, coding agents, and other plugins..."
- Extension points: `com.intellij.platform.acp.agentsCatalogProvider`,
  `com.intellij.platform.acp.processLauncherProvider`.
- Services: `AcpAgentsCatalog` (`AcpAgentsCatalogImpl`),
  `AcpProcessLauncher` (`AcpProcessLauncherImpl`).
- Class names in `plugins/platform-acp-plugin/lib/modules/intellij.platform.acp.jar`
  include `AcpAgentId`, `AcpAgentStartConfig`, `AcpAgentsCatalog`,
  `AcpCatalogEntry`, `AcpProcessLauncher`, `AcpServerProcessHandler`,
  `AcpRuntimeOverrides`, plus `AcpProcessLaunchException` variants.

### Gemini's ACP integration (`aiplugin.jar`)

- Settings page: `applicationConfigurable id="com.android.studio.ml.AcpConfigurable"`,
  provider `com.google.aiplugin.acp.config.AcpServersConfigurableProvider`,
  same parent as MCP, key `acp.settings.title` = "Agents".
- Extension point `com.google.aiplugin.acp.bundledAgentServerProvider`; services
  `LocalAcpServerRegistry`, `RemoteAcpRegistryService`, `AcpSecretService`,
  `AcpSettingsNavigator`.
- ACP jars: `acp-jvm-0.30.1.jar` and `acp-model-jvm-0.30.1.jar`. The model includes
  MCP server configuration types for agents (`McpServer$Stdio`, `McpServer$Http`,
  `McpServer$Sse`, capabilities classes).
- Config file: `acp.json` (`LocalAcpServerRegistry$Companion`; bundle text
  "Custom agent declared in acp.json"). The class has separate studio, JetBrains and
  legacy config-file getters; the exact directories could not be determined from entry
  names alone.
- Agent registry: `https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json`.
- `messages/AcpHostBundle.properties` describes ACP as standardising IDE-to-agent
  communication for agents "such as Claude Code, Goose, Gemini, OpenCode, and Codex",
  includes Antigravity sign-in strings (server executable `.par`, `GEMINI_HOME`), and
  points users to Settings > Tools > AI > Agents.

## Is a JetBrains MCP Server plugin or proxy bundled?

No. Evidence:

- No `mcpserver` plugin directory exists under `G:\Android Studio\plugins`, and
  `mcpserver` is not in `product-info.json`'s `bundledPlugins` or `modules` lists.
- `product-info.json` does declare a custom command `stdioMcpServer` with
  `vmOptionsFilePath: "bin/mcp-server.vmoptions"`, a classpath containing
  `../plugins/mcpserver/lib/mcpserver.jar`,
  `../plugins/mcpserver/lib/io.modelcontextprotocol.kotlin.sdk.jar`,
  `../plugins/mcpserver/lib/io.github.oshai.kotlin.logging.jvm.jar` and
  `../plugins/mcpserver/lib/ktor-server-sse-jvm.jar`, and
  `mainClass: "com.intellij.mcpserver.stdio.McpStdioRunnerKt"`.
- In this installation `bin/mcp-server.vmoptions` does not exist, and the only file name
  containing "mcp" anywhere in the installation is
  `plugins/gemini/lib/mcp-sdk-libraries.jar`. The `mcpserver` jars are absent.
- `lib/intellij.platform.ide.jar` contains only MCP UI icons
  (`expui/nodes/mcpServer.svg`, `mcpServerWidget.svg`, light/dark variants); no MCP server
  classes were found in any `lib` jar.
- No MCP proxy classes or plugin were found.

Conclusion: the stdio MCP server entry point is declared in `product-info.json`, but its
implementation jars and VM options are not present in this installation, so it is not
bundled here and could not be started.

## Other MCP-bearing artifacts (evidence only)

| Artifact | MCP evidence |
|---|---|
| `plugins/gemini/lib/acp-model-jvm-0.30.1.jar` | ACP model classes for MCP servers (stdio/HTTP/SSE, capabilities) |
| `plugins/gemini/lib/gemini-coder_proto_shaded.jar` | `McpServerToolCallContent`, `McpServerToolResultContent`, Antigravity `McpStdioTransport`/`McpHttpTransport`/`McpServerConfig` protos |
| `plugins/gemini/lib/baicode_grpc.jar` | `AdminControls$McpControls` |
| `plugins/gemini/lib/libv1internal_java_rest.jar` | Cloud Code API model `McpSetting` |
| `plugins/android/lib/libstudio.proto.jar` | `McpEnablementEvent` analytics proto |
| `plugins/gemini/lib/openai-java-core-4.32.0.jar` | OpenAI SDK MCP tool models (provider SDK, not the Studio MCP host) |
| `plugins/gemini/lib/anthropic-java-core-2.26.0.jar` | Anthropic SDK MCP tool/agent models (provider SDK) |

Substring false positives: `org.eclipse.cdt.core` (`PDOMCPP...` class names) and Bouncy
Castle `CMCPublicationInfo` in `intellij.libraries.bouncy.castle.provider.jar` and
`gradle-api-9.6.0.jar`.

## What Rust Studio already has for agents

From this repository's `AGENTS.md` and `docs/re/parity-ledger.md`:

- `AGENTS.md` is an agent handoff document: instructions for an AI agent or human
  continuing work without the original session (project identity, build/test commands,
  push procedure, architecture map, conventions, handoff checklist). It documents how
  agents should work on the repo, not an in-IDE AI agent feature.
- Rust Studio itself is described as a native Android IDE in Rust (`egui`/`eframe` GUI,
  Gradle wrapper and `adb.exe` integration). No MCP, ACP, AI assistant or agent runtime is
  listed in its architecture map.
- The parity ledger has 400 entries and no MCP or ACP rows. Agent-adjacent entries are
  still open: `RS-384 AI-assisted code editing` = todo and
  `RS-383 Plugin lifecycle management` = todo.
- A repository-wide search for `mcp` / `agent client protocol` / `acp` (excluding
  `target/`) found only a historical note in
  `docs/re/day-11-android-studio-deep-inspection.md` saying no REA MCP tools were
  registered in that session. It is not an implementation.

## Could not be determined from the installation

- Runtime behaviour of MCP or ACP (nothing was executed).
- Whether the declared `stdioMcpServer` command can run at all in this installation,
  given the missing `bin/mcp-server.vmoptions` and `mcpserver` jars.
- The exact directory of `acp.json` (the code exposes studio/JetBrains/legacy config-file
  getters, but the literal paths were not recovered from entry names).
- The effect of enterprise policy on MCP for a particular user (admin config is read at
  runtime from `AdminPermissionSettings`).
- Contents of the binary `modules/module-descriptors.dat`, which was not parsed.
