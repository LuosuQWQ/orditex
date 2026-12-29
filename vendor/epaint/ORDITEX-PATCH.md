# Orditex local patch to epaint 0.29.1

Upstream epaint 0.29 has no font weight/embolden control. Painting a galley several times with
sub-pixel offsets accumulates anti-aliased alpha and looks blurry. Upstream egui later addressed
this class of problem with outline thickening (see emilk/egui issue #9012 and the epaint 0.38
outline stroke), but upgrading the whole GUI stack is out of scope for this pinned release.

This vendored copy adds two backwards-compatible items:

- `FontData::embolden: f32` (fraction of the font size, default 0.0) and a builder
  `FontData::embolden(value)`;
- in `src/text/font.rs`, when a glyph has `embolden > 0`, its regular coverage bitmap is
  morphologically dilated by a small disk (`dilate_coverage`) into one larger bitmap before it is
  written to the font atlas. The output is a single anti-aliased coverage mask; advances and
  vertical metrics are unchanged. `embolden == 0` follows the original rasterisation path.

Only rasterisation of outlined glyphs is changed. No other upstream behaviour is modified.
epaint is licensed MIT OR Apache-2.0 (see its Cargo.toml metadata).
