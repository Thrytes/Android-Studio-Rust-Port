# Rust Studio UI design system

The GUI uses one token set and reusable components in `src/gui.rs`. Other
windows (Device Tools, device manager, etc.) inherit the same theme through
`apply_theme_mode`.

## Tokens

- **Surfaces:** `BG` (editor/shell), `PANEL` (tool windows), `HEADER` (bars,
  rail), `CARD` (cards), `FIELD` (inputs), `DIALOG_BG`, `CHIP`.
- **Borders:** `BORDER`; dividers use `toolbar_separator`.
- **Text:** `BRIGHT` (titles/emphasis), `TEXT` (body), `MUTED` (captions),
  `GUTTER` (editor gutter).
- **Accent and states:** `ACCENT`, `ACCENT_DIM`, `SELECTED_BG`, `HOVER_BG`,
  `RUN_GREEN`, `SUCCESS_BADGE`/`SUCCESS_TEXT`, `ERROR`, `ERROR_BADGE`,
  `WARNING`, `INFO_BADGE`.
- **Mode:** `apply_theme_mode(ctx, light)` provides the dark (default) and
  improved light palettes, rounded controls, focus outlines, and shadows;
  `apply_high_contrast` keeps shape cues with collapsed colours.
- **Spacing:** 4 pt rhythm via `SPACE_XS`..`SPACE_LG`.
- **Radii:** `RADIUS_SM`, `RADIUS_MD`, `RADIUS_LG`.
- **Typography:** `FONT_PAGE_TITLE`, `FONT_DIALOG_TITLE`, `FONT_SECTION`,
  `FONT_CARD_TITLE`, `FONT_BODY`, `FONT_LABEL`, `FONT_CAPTION`,
  `FONT_BADGE`, plus `EDITOR_FONT` monospace.

## Components in `src/gui.rs`

- `card_frame`, `dialog_surface`, `section_heading`, `dialog_header`
- `primary_button`, `secondary_button`, `status_pill`
- `toolbar_separator`, `search_field`, `nav_item`
- `letter_badge`, `plugin_accent`, `plugin_badge_text`
- `empty_state`, `welcome_mark`

## Screens upgraded

- **Settings / Customize Rust Studio:** resizable dialog with header,
  search, left navigation, sectioned scrolling content, settings persistence,
  and a footer with Apply/Close.
- **Plugin Manager:** header actions (Reload, Import from VS Code...,
  Marketplace), status summary pills, card-based loaded plugins, servers and
  errors, and card-based catalog rows with letter badges.
- **Marketplace:** larger dialog, header with Close, search, category filters,
  count/verified pills, card-based results with badges and empty state.
- **Main workspace:** grouped toolbar with separators and Run emphasis, styled
  activity rail with active indicator and tooltips, tab strip with accent on
  the active tab, branded empty editor state with working Open file, Open
  project, Go to file and Recent files actions, and a bordered status bar.
- **VS Code import:** dialog surface, header hierarchy, scroll-friendly sizing
  and footer action row.
- **Device Tools:** taller scroll area so expanded sections stay usable after
  spacing changes.

## Known limits

- Screenshots in this pass were not captured; the GUI was verified with the
  headless `egui_kittest` suite, not by viewing the rendered window.
- High-DPI Windows scaling, OS accessibility APIs and phone real-run flows
  still need manual verification on a display.
