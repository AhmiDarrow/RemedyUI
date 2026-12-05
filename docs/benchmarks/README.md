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

`linux-x86_64.json` was saved on an 8-thread Xeon VM with 3,692 system fonts installed.
