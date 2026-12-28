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
| large_file_open_10mb | micro | ms | 1 | 13.525 | 13.525 | 13.525 |  |
| large_file_full_highlight_10mb | micro | ms | 1 | 327.291 | 327.291 | 327.291 |  |
| large_file_snapshot_100000 | large | ms | 1 | 8496.327 | 8496.327 | 8496.327 |  |
| large_tree_scan_100000 | large | ms | 1 | 49.910 | 49.910 | 49.910 |  |
| large_studio_open_100000 | large | ms | 1 | 7936.680 | 7936.680 | 7936.680 |  |
| large_index_build_100000 | large | ms | 1 | 1105.320 | 1105.320 | 1105.320 |  |
| large_symbol_search_100000 | large | ms | 1 | 146.902 | 146.902 | 146.902 |  |
| large_incremental_update_100000 | large | ms | 1 | 15.939 | 15.939 | 15.939 |  |
| large_incremental_resync_unchanged_100000 | large | ms | 1 | 8197.133 | 8197.133 | 8197.133 |  |
| large_global_search_100000 | large | ms | 1 | 27520.171 | 27520.171 | 27520.171 |  |
| large_private_mb_100000 | large | MB | 1 | 376.816 | 376.816 | 376.816 | process private bytes after loading fixture sources and building the index |
| large_working_set_mb_100000 | large | MB | 1 | 354.445 | 354.445 | 354.445 | process working set after loading fixture sources and building the index |
| large_close_reopen_100000 | large | ms | 1 | 8094.093 | 8094.093 | 8094.093 |  |
| large_private_after_close_mb_100000 | large | MB | 1 | 406.816 | 406.816 | 406.816 | process private bytes after closing the project |
