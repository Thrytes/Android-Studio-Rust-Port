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
| highlight_full | micro | ms | 3 | 3.250 | 3.508 | 3.508 |  |
| highlight_incremental_one_line | micro | ms | 3 | 4.713 | 4.784 | 4.784 |  |
| line_index_lookup_x1000 | micro | ms | 3 | 3.068 | 3.259 | 3.259 |  |
| bracket_match_nested_200 | micro | ms | 3 | 0.004 | 0.006 | 0.006 |  |
| livetemplate_fill_mirror | micro | ms | 3 | 0.002 | 0.002 | 0.002 |  |
| fuzzy_rank_10k | micro | ms | 3 | 15.053 | 15.091 | 15.091 |  |
| json_format_medium | micro | ms | 3 | 0.117 | 0.135 | 0.135 |  |
| line_index_build_10k | micro | ms | 3 | 0.242 | 0.274 | 0.274 |  |
| diff_large | micro | ms | 3 | 0.572 | 0.720 | 0.720 |  |
| find_in_files_generated | micro | ms | 3 | 1.162 | 1.414 | 1.414 |  |
| json_format_large | micro | ms | 3 | 6.493 | 6.731 | 6.731 |  |
| plugins_manifest_parse | micro | ms | 3 | 0.032 | 0.034 | 0.034 |  |
| plugins_registry_load_dir | micro | ms | 3 | 0.530 | 0.614 | 0.614 |  |
| plugins_run_config_expand_x100 | micro | ms | 3 | 0.082 | 0.083 | 0.083 |  |
| plugins_route_file_x1000 | micro | ms | 3 | 0.314 | 0.346 | 0.346 |  |
| studio_open_fixture | micro | ms | 3 | 7.643 | 7.783 | 7.783 |  |
| project_index_fixture | micro | ms | 3 | 0.151 | 0.154 | 0.154 |  |
| workspace_restore_fixture | micro | ms | 3 | 0.002 | 0.004 | 0.004 |  |
| studio_open_stress | micro | ms | 3 | 32.185 | 32.490 | 32.490 |  |
| project_index_stress | micro | ms | 3 | 22.414 | 24.098 | 24.098 |  |
| large_file_open_10mb | micro | ms | 3 | 20.101 | 22.930 | 22.930 |  |
| large_file_full_highlight_10mb | micro | ms | 3 | 491.480 | 512.182 | 512.182 |  |
| tab_switch_fixture | micro | ms | 3 | 0.009 | 0.017 | 0.017 |  |
| undo_100_edits | micro | ms | 3 | 0.004 | 0.005 | 0.005 |  |
| large_file_snapshot_1000 | large | ms | 3 | 118.019 | 119.120 | 119.120 |  |
| large_tree_scan_1000 | large | ms | 3 | 40.479 | 40.690 | 40.690 |  |
| large_studio_open_1000 | large | ms | 3 | 163.520 | 163.577 | 163.577 |  |
| large_index_build_1000 | large | ms | 3 | 10.833 | 11.104 | 11.104 |  |
| large_symbol_search_1000 | large | ms | 3 | 1.038 | 1.182 | 1.182 |  |
| large_incremental_update_1000 | large | ms | 3 | 0.011 | 0.017 | 0.017 |  |
| large_incremental_resync_unchanged_1000 | large | ms | 3 | 120.186 | 122.284 | 122.284 |  |
| large_global_search_1000 | large | ms | 3 | 352.806 | 357.971 | 357.971 |  |
| large_private_mb_1000 | large | MB | 1 | 23.309 | 23.309 | 23.309 | process private bytes after loading fixture sources and building the index |
| large_working_set_mb_1000 | large | MB | 1 | 29.555 | 29.555 | 29.555 | process working set after loading fixture sources and building the index |
| large_close_reopen_1000 | large | ms | 3 | 180.120 | 187.183 | 187.183 |  |
| large_private_after_close_mb_1000 | large | MB | 1 | 24.031 | 24.031 | 24.031 | process private bytes after closing the project |
| legacy_sync_catalog_plugin_rows_200 | micro | ms | 3 | 6228.576 | 6338.979 | 6338.979 |  |
| discovery_scan_200_entries | synthetic | ms | 3 | 0.444 | 0.445 | 0.445 |  |
| filter_catalog_200_entries | synthetic | ms | 3 | 0.006 | 0.007 | 0.007 |  |
| discovery_scan_500_entries | synthetic | ms | 3 | 0.891 | 0.891 | 0.891 |  |
| filter_catalog_500_entries | synthetic | ms | 3 | 0.008 | 0.009 | 0.009 |  |
| discovery_scan_1000_entries | synthetic | ms | 3 | 0.881 | 0.882 | 0.882 |  |
| filter_catalog_1000_entries | synthetic | ms | 3 | 0.015 | 0.017 | 0.017 |  |
