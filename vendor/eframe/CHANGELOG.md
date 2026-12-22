# Changelog

## ZAR-RS local changes - 2026-12-22

Based on upstream `eframe` 0.38.0, revision
`21a8dcf42b84f2e8cbdcfd8b2b414488535d0d67`. These changes are local to the
ZAR-RS project and `zarg`; they are not an upstream eframe release.

### Accessibility and viewport lifecycle

- Initialize AccessKit for every native viewport, including dialogs and other
  secondary viewports, with both the Glow and WGPU renderers.
- Track AccessKit activation per viewport and keep accessibility enabled until
  the last active viewport closes. Deactivation after removing a viewport now
  occurs only when no active viewport remains.
- Create windows hidden on Windows and macOS until AccessKit initialization has
  completed, then restore the requested visibility. This prevents the macOS
  crash that occurred when opening `zarg` dialogs.
- Added viewport-lifecycle unit tests and renderer smoke coverage for native
  dialogs.

### Dependencies

- Updated `windows-sys` from 0.61.2 to 0.101.
- Updated `parking_lot` from 0.12.5 to 0.13.0.
- Updated the wasm32 `wgpu` dependency from 30.0 to 31.0.

### Additional notes

- Applied formatting-only adjustments to embedded views, system-font
  integration, and web canvas glyph code.
- See `LOCAL-PATCHES` for the upstream archive hash, licensing information, and
  guidance for removing the override when upstream provides equivalent support.
