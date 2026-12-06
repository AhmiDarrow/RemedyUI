# Reference-scene baselines

`cargo xtask bench` runs the reference scenes in `crates/remedy-ui/benches/scenes.rs` in a
release build and compares each scene's median with the baseline saved here for the machine's
OS and architecture (`<os>-<arch>.json`). A scene slower than its baseline by more than 25%
(and at least 0.25 ms) fails; `--tolerance <percent>` changes the margin. Each scene counts its best median of three runs of the whole set (`--runs <n>`): a busy or shared machine only ever slows a run down. After a change that
is meant to move a number, run `cargo xtask bench --save` and commit the new baseline with the
reason in the commit message.

Every scene is a whole app on the in-memory host drawing with the CPU renderer at 1280 × 800,
so a number is everything a frame costs: reactive updates, layout, text, paint, compositing
and pixels.

| Scene | What one sample is |
| --- | --- |
| `startup_process_to_first_frame` | A fresh process starting the settings page and drawing its first frame |
| `first_frame_settings` | In a running process: building the settings page (6 cards of fields, switches, checks, sliders, buttons) and drawing it |
| `idle_frame` | A vsync with nothing changed (nothing is laid out, painted or drawn) |
| `scroll_virtual_list_100k` | One wheel notch over a 100,000-row virtual list, and its frame |
| `flip_card_3d` | A card turned 3° further in perspective, and its frame |
| `preserve_3d_cube_spin` | A six-face preserve-3d cube turned 3°, and its frame |
| `cards_3d_100` | 100 cards each turned to a new angle, and the frame |

`linux-x86_64.json` was saved on an 8-thread Xeon VM with 3,692 system fonts installed. It
predates the p99 and worst columns; they appear in it from its next `--save`.

## What the numbers mean

- **First frame** is the frame drawn into the in-memory host's surface. Nothing is sent to a
  compositor or shown on a display, so a window system's own latency is not in it.
- **Start-up** starts a fresh process for each sample and times it from outside, from launch
  to that first frame. The samples run back to back, so the OS's file cache is warm: it is a
  warm start, not a first launch after boot.
- **The renderer** is the CPU renderer for every scene, so the numbers do not depend on a GPU
  or its driver.
- **Each scene reports** its median, p95, p99, worst and best sample, and the sample count.
  With few samples (start-up takes 7) p99 is the worst sample; frame scenes take 60 to 240.
  Users feel the worst frames, so read p99 and worst next to the median.
- **A saved baseline** keeps each scene's run with the best median out of three runs of the
  whole set (`--runs`): a busy machine only ever slows a run down.

## Running them

```sh
cargo xtask bench                 # compare with this machine kind's baseline
cargo xtask bench --save          # save a new baseline (commit it with the reason)
cargo bench -p remedy-ui --features headless --bench scenes -- --json scenes.json
```

The last runs the set once and writes every column, without comparing. When you publish a
number, give the machine (CPU, threads, OS), the renderer and the scene it comes from.
