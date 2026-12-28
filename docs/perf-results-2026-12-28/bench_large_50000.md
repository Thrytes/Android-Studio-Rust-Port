# Rust Studio benchmark report

- os: Windows_NT
- host: SUBXD
- logical_cpus: 12
- processor: AMD64 Family 25 Model 80 Stepping 0, AuthenticAMD
- rustc: rustc 1.99.1 (58cf8f9c3 2026-10-13)
- build_profile: bench (release)
- project_fixture: fixtures/variants-app
- project_files: 10
- project_bytes: 4761
- catalog_entries: 200
- path_length_chars: 1781

| Bench | Suite | Unit | Runs | Median | p95 | Max | Note |
|---|---|---|---|---|---|---|---|
| large_file_open_10mb | micro | ms | 1 | 24.942 | 24.942 | 24.942 |  |
| large_file_full_highlight_10mb | micro | ms | 1 | 498.701 | 498.701 | 498.701 |  |
| large_file_snapshot_50000 | large | ms | 1 | 4659.832 | 4659.832 | 4659.832 |  |
| large_tree_scan_50000 | large | ms | 1 | 58.380 | 58.380 | 58.380 |  |
| large_studio_open_50000 | large | ms | 1 | 3948.834 | 3948.834 | 3948.834 |  |
| large_index_build_50000 | large | ms | 1 | 338.583 | 338.583 | 338.583 |  |
| large_symbol_search_50000 | large | ms | 1 | 48.534 | 48.534 | 48.534 |  |
| large_incremental_update_50000 | large | ms | 1 | 4.232 | 4.232 | 4.232 |  |
| large_incremental_resync_unchanged_50000 | large | ms | 1 | 4365.595 | 4365.595 | 4365.595 |  |
| large_global_search_50000 | large | ms | 1 | 13874.091 | 13874.091 | 13874.091 |  |
| large_private_mb_50000 | large | MB | 1 | 202.715 | 202.715 | 202.715 | process private bytes after loading fixture sources and building the index |
| large_working_set_mb_50000 | large | MB | 1 | 195.844 | 195.844 | 195.844 | process working set after loading fixture sources and building the index |
| large_close_reopen_50000 | large | ms | 1 | 4332.248 | 4332.248 | 4332.248 |  |
| large_private_after_close_mb_50000 | large | MB | 1 | 207.301 | 207.301 | 207.301 | process private bytes after closing the project |
