# Writing your own backdrop effect

A **backdrop** is a Prism effect drawn behind a whole window's interface: an aurora, a sea, rain
on glass. RemedyUI ships a dozen (`aurora`, `fire`, `nebula`, `ocean`, `star_drift`,
`rain_glass`, `lava`, `forest_glow`, ...), and an app can bring its own, or let a person load a
`.rfx` file. Anything a built-in does, yours can: they are written in the same language
([the reference](rfx.md)).

## The short version

```rfx
// Dusk: a slow band of colour that breathes, over a dark sky. About as cheap as a
// backdrop gets: a quarter of the window's pixels and three octaves of noise.
effect dusk(
    color top = #0b1030,
    color glow = #ff7a59,
    float speed = 0.3 in 0..2,
) {
    fps 20;        // the most frames it draws a second (15 to 30 is plenty)
    scale 0.35;    // the fraction of the window's pixels it draws, then stretched to fit
    still 3.0;     // the moment to show when nothing moves (Off quality, no GPU, reduced motion)

    pass sky {
        let drift = fbm(vec2(uv.x * 2.0 + time * speed * 0.1, uv.y * 3.0), 5);
        let band = exp(-pow((uv.y - 0.7 - (drift - 0.5) * 0.3) * 4.0, 2.0));
        out = vec4(mix(top.rgb, glow.rgb, band * 0.6), 1.0);
    }
}
```

## Using it in an app

```rust,no_run
use remedy_ui_engine::effects::Limits;
use remedy_ui_engine::media_effects::{BackdropQuality, backdrop_from_source};
# fn build(ui: &remedy_ui_engine::view::Ui, source: &str) {
// `Limits::default()` for a file you ship; `Limits::untrusted()` for a person's file.
match backdrop_from_source(ui, source, &Limits::untrusted(), BackdropQuality::Auto) {
    // First child of the window's root: everything after it draws over it.
    Ok((el, backdrop)) => { ui.root().child(el); /* backdrop.set_quality(..) from a setting */ }
    // Show the person why: the message names the line and column.
    Err(why) => eprintln!("the backdrop did not compile: {why}"),
}
# }
```

A source that does not compile is an error value, never a panic. With
[`Limits::untrusted`](https://docs.rs/remedy-ui-engine) the compiler also refuses effects that
cost too much (instructions, passes, particles, loops), so a stranger's file cannot hang the
window.

## What the app gets for free

- **Quality tiers.** Auto, High, Low and Off, as for built-ins. Auto picks by the graphics
  card: High on a dedicated one, 80 % resolution at 20 frames a second on a built-in one, Low
  on battery, a still picture without a graphics card.
- **A cost budget.** If frames take too long, the backdrop steps its resolution and rate down
  by itself, and holds a still frame rather than slow the window.
- **Slows down when nobody is there**, and **holds its frame while the window is in the
  background**, on its own, without changing the rest of the app's motion.
- **A Low variant, made for you.** At Low the backdrop draws a lighter copy of your effect:
  every `fbm(...)`, `ridged(...)` and `turbulence(...)` whose last argument is a whole number
  `n` of 3 or more is rewritten to use about 60 % of the octaves (`max(2, ceil(3n/5))`; calls
  nested inside other arguments too), and particle effects draw half their particles with
  no secondary effects. If the copy does not compile it is left out and Low draws your effect
  as written, at Low's resolution and frame rate. To get a good Low variant:
  - write the octave count as a literal (`fbm(p, 5)`, not `fbm(p, k)`),
  - do not name your own function ending in `fbm(` (it is skipped on purpose),
  - keep the cost in noise octaves and particle counts rather than in loops.

## Writing one that is cheap

1. **Draw few pixels.** `scale 0.35` is a tenth of a full-size window's pixels; the present
   pass stretches it with a cubic filter and dithers, so soft pictures look the same. Pass
   `scale 0.25` for a part that has no edges (a mist) and sample it from the main pass.
2. **Few octaves.** Three octaves of `fbm` look like five at a third of the window's size.
3. **Few frames.** `fps 20` and the backdrop blends between frames at up to 30.
4. **Stay dark and low contrast.** Text sits on top.
5. **Make `still` a good picture.** It is what shows with no graphics card or at Off.

## In FreeSpeak

FreeSpeak lists a person's own backdrops in Settings > Appearance > Animated backgrounds:
*Custom effect...* loads one `.rfx` file, and every `.rfx` in the `backdrops` folder of the
profile folder is listed in the picker by file name. Files are compiled with
`Limits::untrusted()`; one that fails shows its error under the picker and the backdrop
stays as it was.
