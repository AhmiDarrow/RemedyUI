# Fuzz finds

Inputs the fuzz targets (`fuzz/`) found, kept as regression tests.

- `slow-autohint-styles.woff`: `inter-latin-400-normal.woff` (Inter, SIL Open Font License,
  `../inter/OFL.txt`) with a few bytes changed by the `font_file` target. Working out its
  autohinter glyph styles takes about a second in a release build; it was done again for
  every size hinted.
