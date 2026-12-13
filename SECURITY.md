# Security policy

## Supported versions

Rust Studio is pre-1.0. Security fixes land on `main`; there are no maintained
release branches yet.

## Reporting a vulnerability

Please do not open a public issue for a vulnerability. Report it privately to
the repository maintainer through GitHub's private vulnerability reporting
("Security" tab, "Report a vulnerability") on
`https://github.com/Thrytes/Android-Studio-Rust-Port`.

Include the affected revision, the exact command or UI path, and a minimal
reproduction. You should get an acknowledgement within a few days.

## Scope notes

- The IDE executes the project's own Gradle wrapper and the Android SDK's
  `adb.exe`; a malicious project build script is code execution by design.
  Review external build scripts before running them.
- MCP/CLI clients are local and scoped by default. Do not expose the server on
  an untrusted network.
- Never attach signing keys, keystores or `.env` files to a report.
