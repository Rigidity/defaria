# Layer sources

Where each grayscale layer image came from. Update the row when a layer is
replaced, and add one for every new layer.

Layers use only the 8 gray levels `cargo test` checks for (`gray()` in
`crates/defaria_core/src/content/palette.rs`); the material's palette
colors them.

| File | Source | Date |
|---|---|---|
| `stone.png` | `rock.png` from [new-defaria](https://github.com/Rigidity/new-defaria/tree/main/assets/mods/defaria/images), its six palette shades mapped to levels 1–6 in order | 2026-11-28 |
| `soil.png` | `soil.png` from new-defaria, mapped the same way. Every soil and the top of every turf | 2026-11-28 |
| `grass.png` | `grass.png` from new-defaria (the turf hanging over a soil's side), mapped the same way, transparent below | 2026-11-28 |
| `log_side.png` | `log_side.png` from new-defaria, mapped the same way, then edited by hand in Aseprite | 2026-11-29 |
| `log_top.png` | `log_top.png` from new-defaria, mapped the same way, then edited by hand in Aseprite: the rings, under the bark layer | 2026-11-29 |
| `log_top_bark.png` | Drawn by hand in Aseprite: the bark ringing a log's end, over `log_top.png` in the wood's bark palette, transparent inside | 2026-11-29 |
| `leaves.png` | `leaves.png` from new-defaria, mapped the same way, with its holes | 2026-11-28 |
| `items/stick.png` | `stick.png` from new-defaria, mapped the same way, transparent around it | 2026-11-29 |
| `items/pickaxe_handle.png` | `pickaxe_handle.png` from new-defaria, mapped the same way, transparent around it | 2026-11-29 |
| `items/pickaxe_head.png` | `pickaxe_head.png` from new-defaria, mapped the same way, transparent around it. Drawn over the handle | 2026-11-29 |
| `torch_stick.png` | Placeholder, drawn procedurally: the torch's stick, two columns from row 8 down, lit on the left. Under `torch_flame.png` | 2026-11-29 |
| `torch_flame.png` | Placeholder, drawn procedurally: a flame two pixels wide on rows 6 and 7 (what the torch's model shows), with a tip above that only the icon shows | 2026-11-29 |
| `cracks/stage_0.png` to `stage_9.png` | `destroy_stages/destroy_stage_<n>.png` from new-defaria: its two shades (61 and 155) mapped to levels 2 and 4, its nearly clear pixels made fully transparent. Multiplied into the block being mined | 2026-11-28 |
| `water.png` | Drawn procedurally (a script since removed): a strip of 16 frames of two sets of slanted ripples crossing and drifting opposite ways, fully solid; the water material's palette carries its alpha | 2026-11-26 |
| `tuft.png` | Drawn procedurally (a script since removed): nine blades of grass rising from the bottom edge and bending outward, transparent around them | 2026-11-25 |
