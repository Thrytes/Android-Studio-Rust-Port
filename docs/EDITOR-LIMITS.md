# Editor limits and scaling notes

What the text editor does today, what has been measured, and what to fix next.
Every claim below names the file (and function) it can be checked against.

## What exists today

**Storage.** `Document` (`src/studio.rs`) keeps a buffer as a `String`
(`text`) plus two full copies for change tracking: `saved_text` (last saved
version) and `mirror` (text at the last recorded edit). `caret` and `anchor`
are character offsets, not bytes; `set_caret` clamps them with
`text.chars().count()`.

**History.** `EditHistory` (`src/history.rs`) stores only the changed region
(`start`, `removed`, `inserted`) per edit, bounded by `MAX_STEPS` and
`MAX_BYTES`, so undo memory follows edit size rather than file size.

**Rendering.** `editor_body` (`src/gui.rs`) builds one
`egui::TextEdit::multiline` over the whole buffer with
`desired_rows(line_count)`. Its layouter passes the entire buffer and token
list to `highlight::layout_tokens` on every call, and
`ui.ctx().fonts_mut(|f| f.layout_job(job))` shapes the whole job. There is no
viewport-only path and no per-line layout cache.

**Highlighting.** Incremental at the token level: `dirty_range` finds the
changed line range, `widen_range` grows it over multi-line tokens, and
`incremental` re-tokenises only that range (`src/highlight.rs`).
`Studio::refresh_highlight` (`src/studio.rs`) keeps one
`Arc<Vec<String>>` token list for the active buffer and shares it with the
layouter by pointer. It still clones the full document text every frame
(`doc.text.clone()`) to compare against the cache.

**Conversions.** `LineIndex` (`src/lineindex.rs`) stores char-offset line
starts and answers offset <-> line with binary search (`partition_point`); it is
used by `open_find_in_files_hit` in `src/studio.rs` to turn a search hit's
line/column into a caret offset. UTF-16 appears only at the LSP boundary (`lsp::position_at` /
`lsp::offset_at`, which use `char::len_utf16`). Other caret conversions are
linear char scans (`offset_of`, `line_col_at` in `src/studio.rs`).

**Diagnostics.** `editor_body` recomputes squiggle ranges each frame from
`lsp_diagnostics`, converting LSP UTF-16 columns through `lsp::offset_at`.
`RangeSet` (`src/rangeset.rs`) merges overlapping ranges, but it is not
referenced outside its own module today.

## Measured

Source: [`BENCHMARKS.md`](../BENCHMARKS.md), table "Latest results" (2026-12-20,
median of 5 runs). These are library micro-benchmarks, not end-to-end IDE
latency. They were re-measured at commit `7686f33` on a shared machine with other
workers running, so treat deltas against earlier runs with care.

- Full re-tokenisation of a 2000-line / ~110 KB file (`highlight_full`):
  median 8.799 ms, p95 9.522 ms.
- One-line incremental re-tokenisation (`highlight_incremental_one_line`):
  median 5.231 ms, p95 6.288 ms.
- 1000 offset->line lookups (`line_index_lookup_x1000`): median 3.231 ms,
  p95 3.321 ms.
- 10k-line index build plus 1000 lookups (`line_index_build_10k`): median
  0.513 ms, p95 0.536 ms.

**Opening a 10 MB file.** `large_file_open_10mb` (open plus the first 200
lines tokenised) measures median 25.941 ms, p95 27.737 ms, and
`large_file_full_highlight_10mb` (full-file tokenisation, a separate cost)
measures median 1162.986 ms, p95 2026.560 ms - same "Latest results" table.
The open-to-first-viewport number passes the `< 500 ms` target from the
targets table; the full-highlight cost is a separate number and is much
larger.

The harness measures tokenisation (`highlight::tokens_for_lines` and
`highlight::incremental` in `benchmarks/ide.rs`), not the per-frame egui
`LayoutJob` shaping done in `editor_body`.

## Known risks

- **Very long single lines.** Each layer is linear over the text: the
  tokeniser scans char by char per line (`highlight::scan_line`),
  `LineIndex::new` walks every char, and the TextEdit lays out the whole
  buffer. A 10 MB line is one gutter row and one line for the index, with no
  wrapping short-circuit.
- **Resident copies.** One open document holds `text`, `saved_text`,
  `mirror` and `highlight_text`, plus one heap `String` per token in
  `Vec<String>`; a large file is in memory several times over.
- **CRLF.** The buffer keeps `\r\n`. `src/lineindex.rs` documents that `\r`
  belongs to its line and only `\n` starts a new one; `highlight::lines` also
  splits on `\n` only, so `\r` stays in the line text and tokens, and caret
  offsets count it as a normal char.
- **Emoji and combining marks.** Offsets are Rust `char`s (Unicode scalar
  values), not grapheme clusters: a caret can land between a base letter and a
  combining mark, or inside a ZWJ emoji. The LSP boundary maps each scalar with
  `char::len_utf16` (`src/lsp.rs`), so surrogate pairs are handled, but grapheme
  boundaries are not modelled anywhere.
- **Concurrent diagnostics.** Squiggles are recomputed from the current
  diagnostic list every frame; `RangeSet` merging exists but is not wired, so
  overlapping diagnostics are painted individually and cost grows with their
  count.

## Next steps, in order

1. **Rope or piece table** for `Document::text` instead of `String`: every
   edit, mirror update and saved-text comparison currently copies the whole
   buffer.
2. **Viewport-only layout**: hand the layouter only the visible line range
   instead of the whole buffer (`editor_body` in `src/gui.rs`).
3. **Per-line layout cache**: cache each line's `LayoutJob`/galley keyed by
   line text and token version; today the whole job is rebuilt every frame.
4. **Incremental highlight is already done** (`highlight::incremental`,
   measured in `BENCHMARKS.md`); extend its cache key to diagnostics rather
   than re-tokenising.
5. **Use `LineIndex` on the caret path** instead of the linear `offset_of` /
   `line_col_at` scans in `src/studio.rs`, and wire `RangeSet` for diagnostic
   ranges.

All five are still open at this refresh (2026-12-20): `Document::text` is still
a `String`, `editor_body` still lays out the whole buffer, `RangeSet` has no
consumer outside its module, and the highlight cache key is still the document
text only.
