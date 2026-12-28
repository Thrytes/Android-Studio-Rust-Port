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
| diff_large | micro | ms | 3 | 1.005 | 1.211 | 1.211 |  |
| json_format_large | micro | ms | 3 | 15.919 | 17.887 | 17.887 |  |
| large_file_open_10mb | micro | ms | 3 | 55.854 | 64.675 | 64.675 |  |
| large_file_full_highlight_10mb | micro | ms | 3 | 909.089 | 996.856 | 996.856 |  |
| large_file_snapshot_10000 | large | ms | 3 | 1315.028 | 1447.700 | 1447.700 |  |
| large_tree_scan_10000 | large | ms | 3 | 100.002 | 105.333 | 105.333 |  |
| large_studio_open_10000 | large | ms | 3 | 1547.104 | 1702.456 | 1702.456 |  |
| large_index_build_10000 | large | ms | 3 | 99.220 | 103.922 | 103.922 |  |
| large_symbol_search_10000 | large | ms | 3 | 13.531 | 13.713 | 13.713 |  |
| large_incremental_update_10000 | large | ms | 3 | 0.202 | 0.296 | 0.296 |  |
| large_incremental_resync_unchanged_10000 | large | ms | 3 | 1064.517 | 1108.143 | 1108.143 |  |
| large_global_search_10000 | large | ms | 3 | 3876.630 | 4356.790 | 4356.790 |  |
| large_private_mb_10000 | large | MB | 1 | 59.605 | 59.605 | 59.605 | process private bytes after loading fixture sources and building the index |
| large_working_set_mb_10000 | large | MB | 1 | 44.422 | 44.422 | 44.422 | process working set after loading fixture sources and building the index |
| large_close_reopen_10000 | large | ms | 3 | 1321.397 | 1329.974 | 1329.974 |  |
| large_private_after_close_mb_10000 | large | MB | 1 | 63.020 | 63.020 | 63.020 | process private bytes after closing the project |
