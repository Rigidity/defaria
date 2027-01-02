# Layer sources

Where each grayscale layer image came from. Update the row when a layer is
replaced, and add one for every new layer.

Layers use only the 8 gray levels `cargo test` checks for (`gray()` in
`crates/defaria_core/src/content/palette.rs`); the material's palette
colors them. `scripts/split-layers.py` makes layers from a color image; its
settings for each are in `scripts/layers/`.

| File | Source | Date |
|---|---|---|
| `roasted_blooms.png` | Retro Diffusion `rd_craft__item`, request `f3a7c125-ccde-47c5-8887-7de5fd60b979`, `food/crisp-blooms_2.png`, converted with `scripts/split-layers.py roasted_blooms` | 2026-12-30 |
| `roskar.png` | Retro Diffusion `rd_craft__texture`, request `8401e18e-9c0f-42d7-9c61-a7ee8f504c1e`, `drafts/textures/rose-cloud_1.png` saved as `geology/rose-cloud_1.png`, then `scripts/split-layers.py roskar` | 2026-12-30 |
| `ivrel.png` | Retro Diffusion `rd_craft__texture`, request `5d8c31b7-5114-4a49-8b6f-a50bb00886fc`, `drafts/textures/pale-silt_2.png` reduced to grayscale as `geology/ivrel_2.png`, then `scripts/split-layers.py ivrel` | 2026-12-30 |
| `duskrock.png` | Retro Diffusion `rd_craft__texture`, request `40adc5a3-1051-40dd-a2a9-319115dec089`, `drafts/textures/charcoal-fault_1.png` reduced to grayscale as `geology/duskrock_1.png`, then `scripts/split-layers.py duskrock` | 2026-12-30 |
| `machine_seam.png` | Art repo draft `drafts/machines/ceramic-centrifuge_1_side.png` (Retro Diffusion `rd_craft__block`, request `a70def2a-5804-436b-b778-975753598049`), split by `scripts/split-layers.py machine_seam` | 2026-12-31 |
| `machine_fins.png` | Art repo draft `drafts/machines/ceramic-heat-generator_3_side.png` (Retro Diffusion `rd_craft__block`, request `3e7784b1-0f27-47f3-97ae-24840e73d303`), split by `scripts/split-layers.py machine_fins` | 2026-12-31 |
| `machine_bands.png` | Art repo draft `drafts/machines/ceramic-mixer-two-windows_3_side.png` (Retro Diffusion `rd_craft__block`, request `24ce18c1-aeb6-4a09-843e-f5ed3e388da4`), split by `scripts/split-layers.py machine_bands` | 2026-12-31 |
| `press_front.png`, `press_piston.png` | Art repo draft `drafts/machines/ceramic-press-piston_1_front.png` (Retro Diffusion `rd_craft__block`, request `4d164966-e92c-473c-a380-e1ee5eec6233`), split by `scripts/split-layers.py press_front` | 2026-12-31 |
| `fuel_mixer_front.png`, `fuel_mixer_glass.png` | Art repo draft `drafts/machines/ceramic-mixer-two-windows_3_front.png` (Retro Diffusion `rd_craft__block`, request `24ce18c1-aeb6-4a09-843e-f5ed3e388da4`), split by `scripts/split-layers.py fuel_mixer_front` | 2026-12-31 |
| `quarry_side.png`, `quarry_stripes.png` | Art repo draft `drafts/machines/scrap-drill_3_front.png` (Retro Diffusion `rd_craft__block`, request `762fa525-c245-4058-bd95-cbd8b8f1675e`), split by `scripts/split-layers.py quarry_side` | 2026-12-31 |
| `quarry_top.png` | Art repo draft `drafts/machines/scrap-drill_3_top.png` (Retro Diffusion `rd_craft__block`, request `762fa525-c245-4058-bd95-cbd8b8f1675e`), split by `scripts/split-layers.py quarry_top` | 2026-12-31 |
| `launch_controller_front.png`, `launch_controller_display.png`, `launch_controller_keys.png` | Art repo draft `drafts/ships/button-wall-computer_1_front.png` (Retro Diffusion `rd_craft__block`, request `0fc656b7-4732-4ea5-ad90-6b103ef6e7b5`), split by `scripts/split-layers.py launch_controller_front` | 2026-12-31 |
| `life_support_side.png`, `life_support_bubbles.png` | Art repo draft `drafts/machines/ceramic-air-maker_3_front.png` (Retro Diffusion `rd_craft__block`, request `f6b8318d-9bca-4c58-a028-33b3e65d5d93`), split by `scripts/split-layers.py life_support_side` | 2026-12-31 |
| `thruster_side.png`, `thruster_bands.png` | Art repo draft `drafts/ships/thruster-blue_1_side.png` (Retro Diffusion `rd_craft__block`, request `ffeaeb6d-a0d6-4a46-8530-fcb57b567744`), split by `scripts/split-layers.py thruster_side` | 2026-12-31 |
| `thruster_nozzle.png` | Art repo draft `drafts/ships/thruster-blue_1_front.png` (Retro Diffusion `rd_craft__block`, request `ffeaeb6d-a0d6-4a46-8530-fcb57b567744`), split by `scripts/split-layers.py thruster_nozzle` | 2026-12-31 |
| `machine_side.png` | Draft `machines/ceramic-battery-charge-bars_2_top` in the art repo (Retro Diffusion `rd_craft__block`, request `7fb415ec-7cd7-4157-b309-3f7b597642f9`), converted to gray levels by `scripts/split-layers.py machine_side` | 2026-12-28 |
| `port.png` | Draft `ruins/relay-socket_1_front` in the art repo (Retro Diffusion `rd_craft__block`, request `12fb6ea1-1625-4808-bb79-8942648717e9`), converted to gray levels by `scripts/split-layers.py port`. The socket cut from the middle, for a port of any metal | 2026-12-28 |
| `pump_grate.png`, `pump_front.png` | Draft `machines/ceramic-pump-grate_3_front` in the art repo (Retro Diffusion `rd_craft__block`, request `379cc2d5-b5b4-4563-8f5a-d69c2af83e77`), converted to gray levels by `scripts/split-layers.py pump_front` | 2026-12-28 |
| `outlet_spout.png`, `outlet_front.png` | Draft `machines/ceramic-outlet_1_front` in the art repo (Retro Diffusion `rd_craft__block`, request `bf5eba51-c5dd-44c6-91f9-5815250b2c5b`), converted to gray levels by `scripts/split-layers.py outlet_front` | 2026-12-28 |
| `battery_bars.png`, `battery_side.png` | Draft `machines/ceramic-battery-charge-bars_2_front` in the art repo (Retro Diffusion `rd_craft__block`, request `7fb415ec-7cd7-4157-b309-3f7b597642f9`), converted to gray levels by `scripts/split-layers.py battery_side` | 2026-12-28 |
| `solar_frame.png`, `solar_grid.png`, `solar_cell.png` | Draft `machines/ceramic-solar-panel_2_top` in the art repo (Retro Diffusion `rd_craft__block`, request `48fa0c92-9e13-471a-abf9-a29367762fcf`), converted to gray levels by `scripts/split-layers.py solar_panel` | 2026-12-28 |
| `tank_window.png`, `tank_bands.png`, `tank_side.png`, `tank_fill_1.png`, `tank_fill_2.png`, `tank_fill_3.png`, `tank_fill_4.png` | Draft `machines/ceramic-tank_3_front` in the art repo (Retro Diffusion `rd_craft__block`, request `38a55f98-beee-4b06-8e14-ccc7d8048557`), converted to gray levels by `scripts/split-layers.py tank_side`. The window, empty; `tank_fill_1.png` to `tank_fill_4.png` are the same window with its fluid cut at each level, by `scripts/split-layers.py` with each one's name | 2026-12-28 |
| `tank_end.png` | Draft `machines/ceramic-tank_3_top` in the art repo (Retro Diffusion `rd_craft__block`, request `38a55f98-beee-4b06-8e14-ccc7d8048557`), converted to gray levels by `scripts/split-layers.py tank_end` | 2026-12-28 |
| `crate_side.png`, `crate_end.png`, `crate_nails.png` | Drafts `building/violet-vertical-boards_2` and `_3` (Retro Diffusion `rd_craft__texture`, request `6be88060-4dd3-44a8-b04e-87c98156a080`), framed and braced with `scripts/split-layers.py crate_side crate_end`. The lid and sides share the same Brindle nail layer. | 2026-12-31 |
| `electric_furnace_coil.png`, `electric_furnace_front.png` | Draft `machines/ceramic-electric-furnace_3_front` in the art repo (Retro Diffusion `rd_craft__block`, request `803fff4a-955c-4dfc-aac6-307caac5e368`), converted to gray levels by `scripts/split-layers.py electric_furnace_front` | 2026-12-28 |
| `combustion_generator_fire.png`, `combustion_generator_front.png` | Draft `machines/ceramic-heat-generator_3_front` in the art repo (Retro Diffusion `rd_craft__block`, request `3e7784b1-0f27-47f3-97ae-24840e73d303`), converted to gray levels by `scripts/split-layers.py combustion_generator_front` | 2026-12-28 |
| `pipe_side.png` | `work/pipe-pieces/side` in the art repo, put together from draft `building/copper-pipe-side_1` and `_3` (Retro Diffusion `rd_craft__texture`, request `dd6e6705-66ef-4856-9878-db01e0673db8`) by its `scripts/pipe-pieces.py`, converted to gray levels by `scripts/split-layers.py pipe_side` | 2026-12-28 |
| `pipe_end.png` | `work/pipe-pieces/end` in the art repo, put together from draft `ruins/relay-socket_1_front` (Retro Diffusion `rd_craft__block`, request `12fb6ea1-1625-4808-bb79-8942648717e9`) by its `scripts/pipe-pieces.py`, converted to gray levels by `scripts/split-layers.py pipe_end` | 2026-12-28 |
| `pipe_bend.png` | `work/pipe-pieces/bend` in the art repo, put together from draft `building/copper-pipe-side_1` and `_3` (Retro Diffusion `rd_craft__texture`, request `dd6e6705-66ef-4856-9878-db01e0673db8`) by its `scripts/pipe-pieces.py`, converted to gray levels by `scripts/split-layers.py pipe_bend` | 2026-12-28 |
| `pipe_tee.png` | `work/pipe-pieces/tee` in the art repo, put together from draft `building/copper-pipe-side_1` and `_3` (Retro Diffusion `rd_craft__texture`, request `dd6e6705-66ef-4856-9878-db01e0673db8`) by its `scripts/pipe-pieces.py`, converted to gray levels by `scripts/split-layers.py pipe_tee` | 2026-12-28 |
| `pipe_cross.png` | `work/pipe-pieces/cross` in the art repo, put together from draft `building/copper-pipe-side_1` and `_3` (Retro Diffusion `rd_craft__texture`, request `dd6e6705-66ef-4856-9878-db01e0673db8`) by its `scripts/pipe-pieces.py`, converted to gray levels by `scripts/split-layers.py pipe_cross` | 2026-12-28 |
| `tube_collar.png` | `work/pipe-pieces/flange` in the art repo, put together from draft `building/copper-pipe-side_1` and `_3` (Retro Diffusion `rd_craft__texture`, request `dd6e6705-66ef-4856-9878-db01e0673db8`) by its `scripts/pipe-pieces.py`, converted to gray levels by `scripts/split-layers.py tube_collar` | 2026-12-28 |
| `wire.png` | Draft `building/copper-mesh_2` in the art repo (Retro Diffusion `rd_craft__texture`, request `b9418f32-84cd-485d-bde9-de63d73a82bd`), converted to gray levels by `scripts/split-layers.py wire`. The tile the strips of a wire show | 2026-12-28 |
| `items/bucket_bands.png`, `items/bucket.png` | Draft `tools/copper-bucket_4` in the art repo (Retro Diffusion `rd_craft__item`, request `ce9ed7e1-a1e1-4d1e-b6e3-b83306ba38fd`), converted to gray levels by `scripts/split-layers.py bucket` | 2026-12-28 |
| `smooth_stone.png` | Draft `building/polished-stone-slab_1` in the art repo (Retro Diffusion `rd_craft__texture`, request `6453a183-4642-497e-9c63-70ed2fb69a37`), converted to gray levels by `scripts/split-layers.py smooth_stone` | 2026-12-29 |
| `moss.png` | Draft `plants/velvet-moss-pile_1` in the art repo (Retro Diffusion `rd_craft__texture`, request `a6a05d1a-5770-4f4b-bbb3-37a20ec68cde`), converted to gray levels by `scripts/split-layers.py moss`. Its darkest pixels left out, for the stone to show | 2026-12-28 |
| `ribbon_grass.png` | Draft `plants/thin-glowing-reeds_3` in the art repo (Retro Diffusion `rd_fast__mc_item`, request `cc8cb6f0-091f-4b76-bdcd-3aee5a3fdf4f`), converted to gray levels by `scripts/split-layers.py ribbon_grass` | 2026-12-28 |
| `rattlebrush.png` | Draft `plants/dry-forked-twigs_6` in the art repo (Retro Diffusion `rd_fast__mc_item`, request `f58879d8-984c-4b97-9d81-b9c0d6465331`), converted to gray levels by `scripts/split-layers.py rattlebrush` | 2026-12-28 |
| `items/wrench_handle.png`, `items/wrench_head.png` | Draft `tools/wrench-copper-teal_1` in the art repo (Retro Diffusion `rd_craft__item`, request `9f469dfd-aaf7-42c6-b03c-7118b01e025b`), converted to gray levels by `scripts/split-layers.py wrench` | 2026-12-28 |
| `torch_flame.png`, `torch_binding.png`, `torch_stick.png` | Draft `lighting/reed-torch-green-flame_4` in the art repo (Retro Diffusion `rd_craft__item`, request `f3072a41-bb64-463d-bf8e-24b2793e2ce8`), converted to gray levels by `scripts/split-layers.py torch` | 2026-12-28 |
| `glass_frame.png`, `glass.png` | Draft `building/copper-edged-glass_2_top` in the art repo (Retro Diffusion `rd_craft__block`, request `f69d4770-1b62-41fc-adb9-726f015074f3`), converted to gray levels by `scripts/split-layers.py glass`. `glass_frame.png` is stained glass's too | 2026-12-28 |
| `stained_glass.png` | Draft `building/copper-edged-glass_2_top` in the art repo (Retro Diffusion `rd_craft__block`, request `f69d4770-1b62-41fc-adb9-726f015074f3`), converted to gray levels by `scripts/split-layers.py stained_glass` | 2026-12-28 |
| `velvet_moss_low.png`, `velvet_moss_mid.png`, `velvet_moss_top.png` | Draft `plants/velvet-moss-scattered-mounds_2` in the art repo (Retro Diffusion `rd_craft__item`, request `25996d19-c82c-4824-8a23-9caf09ca6b71`), converted to gray levels by `scripts/split-layers.py` with each one's name. The whole image, its pixels of level 3 and up, and those of level 5 and up, for the slices the moss on the ground is stacked from | 2026-12-28 |
| `items/velvet_moss.png` | Draft `plants/velvet-moss-cushions_3` in the art repo (Retro Diffusion `rd_craft__item`, request `02cf062e-154c-494a-ac50-3735d2ca4d05`), converted to gray levels by `scripts/split-layers.py velvet_moss`. The moss item's icon | 2026-12-28 |
| `stone.png` | Draft `terrain/home-flecked-stone_2` in the art repo (Retro Diffusion `rd_craft__texture`, request `7b608c22-2883-4096-94c4-6f3e72266284`), converted to gray levels by `scripts/split-layers.py stone`. Also the loose stones, and what ore and moss are drawn over | 2026-12-27 |
| `dirt.png` | Draft `terrain/home-root-soil_1` in the art repo (Retro Diffusion `rd_craft__texture`, request `943c92cb-5554-4b1e-b32b-c04f37e9d3d5`), converted to gray levels by `scripts/split-layers.py dirt` | 2026-12-25 |
| `sand.png` | Draft `terrain/home-pink-sand_4` in the art repo (Retro Diffusion `rd_craft__texture`, request `2cfb3316-8e24-4711-86d4-2eade2b9c5b8`), converted to gray levels by `scripts/split-layers.py sand` | 2026-12-25 |
| `turf.png` | Draft `terrain/home-bluegreen-turf_1` in the art repo (Retro Diffusion `rd_craft__block`, request `c0dbefe0-6f0a-4953-9bd1-4e667ad81509`), converted to gray levels by `scripts/split-layers.py turf`. The top of every turf | 2026-12-25 |
| `grass.png` | Draft `terrain/home-bluegreen-turf_1` in the art repo (Retro Diffusion `rd_craft__block`, request `c0dbefe0-6f0a-4953-9bd1-4e667ad81509`): the turf hanging over a soil's side, split from the soil and converted to gray levels by `scripts/split-layers.py grass` | 2026-12-25 |
| `log_side.png`, `log_top.png`, `log_top_bark.png` | Draft `plants/log-teal-scale-bark_1` in the art repo (Retro Diffusion `rd_craft__block`, request `646b04ef-be2a-42f4-b866-43d298af19e6`), converted to gray levels by `scripts/split-layers.py log_side` and `log_top`, the bark round the end marked by hand | 2026-12-25 |
| `hushwood_log_side.png`, `hushwood_log_top.png`, `hushwood_log_top_bark.png` | Draft `plants/log-lilac-diamond-bark_1` in the art repo (Retro Diffusion `rd_craft__block`, request `82199906-93dd-4142-8d95-5530518ea285`), converted to gray levels by `scripts/split-layers.py hushwood_log_side` and `hushwood_log_top`, the bark round the end marked by hand | 2026-12-25 |
| `paperthorn_log_side.png`, `paperthorn_log_top.png`, `paperthorn_log_top_bark.png` | Draft `plants/log-orange-peeling-bark_1` in the art repo (Retro Diffusion `rd_craft__block`, request `5c500a4f-f271-495f-bf46-adba61257e00`), converted to gray levels by `scripts/split-layers.py paperthorn_log_side` and `paperthorn_log_top`, the bark round the end marked by hand | 2026-12-25 |
| `leaves` | `drafts/plants/leaves-rust-fans_4.png` | `e012f675-8e8f-4ba0-8a19-635f308f00c7` |
| `wickwood_log_side.png`, `wickwood_log_top.png`, `wickwood_log_top_bark.png` | Draft `plants/log-frost-veined_2` in the art repo (Retro Diffusion `rd_craft__block`, request `2726fb83-7093-4b4a-9e50-f7fa8721717c`), converted to gray levels by `scripts/split-layers.py wickwood_log_side` and `wickwood_log_top`, the bark round the end marked by hand | 2026-12-28 |
| `wickwood_leaves` | `drafts/plants/leaves-violet-feathery_4.png` | `8d055dd8-b238-41b5-badc-306c4bd66e58` |
| `wool.png` | Draft `materials/wool-fleece-curls_1` in the art repo (Retro Diffusion `rd_craft__texture`, request `a228193a-3328-4605-8c23-b8013743d9de`), converted to gray levels by `scripts/split-layers.py wool` | 2026-12-28 |
| `items/dye_paste.png`, `items/dye_bowl.png` | Draft `materials/dye-wooden-bowl_2` in the art repo (Retro Diffusion `rd_craft__item`, request `1871cc00-c9c7-4f51-86d8-cf710e8156e2`), split and converted to gray levels by `scripts/split-layers.py dye` | 2026-12-28 |
| `hushwood_leaves` | `drafts/plants/leaves-bluegreen-round_3.png` | `4ebc7576-39a7-47e4-88ac-8bc0130c478e` |
| `paperthorn_leaves` | `drafts/plants/leaves-deep-red-spiky_2.png` | `b7dba5ae-d931-4401-9619-2e183b6d4b7e` |
| `items/stick.png` | Draft `materials/stick-side-twig_3` in the art repo (Retro Diffusion `rd_craft__item`, request `be01c437-54af-49c4-b2ca-e16bcd5c772b`), converted to gray levels by `scripts/split-layers.py stick`. Also the loose stick on the ground | 2026-12-27 |
| `items/pickaxe_head.png`, `items/pickaxe_handle.png` | Draft `tools/metal-rock-pick-seagreen_2` in the art repo (Retro Diffusion `rd_craft__item`, request `f4362fa7-7c9e-4df5-8a56-90baffedae98`), split into layers and converted to gray levels by `scripts/split-layers.py pickaxe`. Every head material uses the one shape | 2026-12-23 |
| `planks.png` | Draft `building/teal-orange-planks_2` in the art repo (Retro Diffusion `rd_craft__texture`, request `b8cd4103-cbb6-4fee-b709-c7b980c4d38b`), converted to gray levels by `scripts/split-layers.py planks` | 2026-12-25 |
| `cobblestone.png` | Placeholder: a copy of the test mods' `cobblestone.png`, drawn procedurally (`scripts/draw-stone.py`, since removed): nine rounded stones, the cells of a wrapping jittered Voronoi diagram, with dark gaps between them, each lit from the top left | 2026-12-01 |
| `stone_bricks.png` | Placeholder: a copy of the test mods' `stone_bricks.png` (Retro Diffusion `rd_lite__default`, request `c3a8834d-7bd5-4913-b897-b176d32d68b4`, converted to gray levels, then by hand into a running bond of 7×3 bricks) | 2026-12-01 |
| `thatch.png` | Placeholder: a copy of the test mods' `thatch.png` (Retro Diffusion `rd_lite__default`, request `e41984a0-701a-4c74-ab59-128a39f14cc1`, converted to gray levels): bundles of straw in overlapping rows | 2026-12-01 |
| `pinlight_stem.png`, `pinlight_petals.png`, `pinlight_center.png` | Placeholder: a copy of the test mods' `daisy_*.png` (Retro Diffusion `rd_fast__mc_item`, request `188e4f3b-2e6d-49d2-bffa-e0eb03040d74`, generated in color and split by hue into one layer per part by `scripts/split-plants.py`, since removed; see the base game's `SOURCES.md` before #254 in git history) | 2026-12-01 |
| `cinderbloom_stem.png`, `cinderbloom_bloom.png` | Draft `plants/upright-flame-flower_2` in the art repo (Retro Diffusion `rd_craft__item`, request `fc2e2a09-a0fc-474a-b295-a821e5501dfc`), split and converted to gray levels by `scripts/split-layers.py cinderbloom`. An agent's pick, for the designer to look at | 2026-12-28 |
| `duskbell_stem.png`, `duskbell_bloom.png` | Draft `plants/violet-crown-flower_3` in the art repo (Retro Diffusion `rd_fast__mc_item`, request `6b2448cb-7784-487d-98de-2889901ff291`), split and converted to gray levels by `scripts/split-layers.py duskbell`. An agent's pick, for the designer to look at | 2026-12-28 |
| `foldleaf.png` | Placeholder: a copy of the test mods' `fern.png` (Retro Diffusion `rd_fast__mc_item`, request `c309b6fb-2067-4cf1-b5b4-0406b402a45e`, one layer; see the base game's `SOURCES.md` before #254 in git history) | 2026-12-01 |
| `milkcap_cap.png`, `milkcap_stalk.png` | Placeholder: a copy of the test mods' `mushroom_*.png` (Retro Diffusion `rd_fast__mc_item`, request `8bd6c6d6-ae95-4a5d-bf8f-fa46b6cb7e76`, generated in color and split by hue into one layer per part by `scripts/split-plants.py`, since removed, the grass it stood on cut away by hand; see the base game's `SOURCES.md` before #254 in git history) | 2026-12-01 |
| `lamp_cage.png`, `lamp_glass.png` | Draft `lighting/copper-cage-lamp_2_front` in the art repo (Retro Diffusion `rd_craft__block`, request `85fe90cd-c8e6-4aaf-8877-8235c63f1bb1`), split into the cage and the glass and converted to gray levels by `scripts/split-layers.py lamp`. Every lamp uses the one shape, on all six sides | 2026-12-26 |
| `tube_side.png`, `tube_end.png`, `tube_bend.png`, `tube_tee.png`, `tube_cross.png` | Placeholder: copies of the test mods' tube layers, drawn procedurally (`scripts/draw-machines.py`, since removed): the pipe's layout in glass (solid rims, a nearly clear middle, a highlight streak) | 2026-12-01 |
| `items/axe_head.png`, `items/axe_handle.png` | Draft `tools/metal-felling-blade-apricot_2` in the art repo (Retro Diffusion `rd_craft__item`, request `b1894129-a84e-49e5-a6f0-e326f3fcae05`), split into layers and converted to gray levels by `scripts/split-layers.py axe`. Rock and metal heads use the one shape | 2026-12-23 |
| `items/shovel_head.png`, `items/shovel_handle.png` | Draft `tools/metal-d-handle-spade_1` in the art repo (Retro Diffusion `rd_craft__item`, request `0b345c9b-8f69-47b2-bb9d-b4e6be6a6520`), split into layers and converted to gray levels by `scripts/split-layers.py shovel`. Rock and metal heads use the one shape | 2026-12-23 |
| `items/chainsaw_body.png`, `items/chainsaw_chain.png`, `items/chainsaw_grip.png` | Art repo draft `tools/power-chainsaw_3` (Retro Diffusion `rd_craft__item`, request `111c893b-fcc7-4eca-b0e2-9059271f659f`), split and converted to gray levels by `scripts/split-layers.py chainsaw`. The chain and body take their metals’ colors, the grip keeps its orange palette | 2026-12-26 |
| `items/drill_body.png`, `items/drill_bit.png`, `items/drill_grip.png` | Draft `tools/power-drill-conical-bit_1` in the art repo (Retro Diffusion `rd_craft__item`, request `9091df41-40b5-4300-a158-ea1f85c253e2`), split into layers and converted to gray levels by `scripts/split-layers.py drill`, the bit marked by hand since it's the body's color. The grip has a fixed palette, the others the drill's materials | 2026-12-23 |
| `items/loose_drill_bit.png` | Art repo draft `tools/drill-bit_4` (Retro Diffusion `rd_craft__item`, request `647ca66c-294b-4ec6-b827-ecd66293fd70`), converted to gray levels by `scripts/split-layers.py loose_drill_bit`. The bit on its own, off the drill, in its metal's colors. An agent's pick, for the designer to look at | 2026-12-27 |
| `items/loose_saw_chain.png` | Art repo draft `tools/saw-chain-toothed_2` (Retro Diffusion `rd_craft__item`, request `54e26e57-40bd-41a9-a605-2195ef03b642`), converted to gray levels by `scripts/split-layers.py loose_saw_chain`. The chain on its own, off the chainsaw, in its metal's colors. An agent's pick, for the designer to look at | 2026-12-27 |
| `items/loose_chainsaw_body.png`, `items/loose_chainsaw_grip.png` | Art repo draft `tools/chainsaw-body_3` (Retro Diffusion `rd_craft__item`, request `69ff9052-731b-487a-bff6-2ad8a7061c37`), split and converted to gray levels by `scripts/split-layers.py loose_chainsaw_body`. The body on its own, without a chain: its metal's colors, and the chainsaw's orange grip. An agent's pick, for the designer to look at | 2026-12-27 |
| `cracks/stage_0.png` to `stage_9.png` | The ten crack images from new-defaria: its two shades (61 and 155) mapped to levels 2 and 4, its nearly clear pixels made fully transparent. Multiplied into the block being mined | 2026-11-28 |
| `water.png` | Drawn procedurally (a script since removed): a strip of 16 frames of two sets of slanted ripples crossing and drifting opposite ways, fully solid; the water material's palette carries its alpha | 2026-11-26 |
| `items/metal_chunk.png` | Art repo draft `ores/lump-apricot-cubes_1` (Retro Diffusion `rd_craft__item`, request `2f790f53-1506-4dae-8186-33b42663b1e8`), converted by `scripts/split-layers.py metal_chunk` | 2026-12-25 |
| `items/ingot.png` | Draft `materials/ingot-stamped-bar-silver_1` in the art repo (Retro Diffusion `rd_craft__item`, request `0db67555-53bf-43db-832f-e90677b9a0a0`), converted to gray levels by `scripts/split-layers.py ingot` | 2026-12-27 |
| `acid.png` | Three frames from `drafts/fluids/green-acid_1.png` through `green-acid_3.png` (Retro Diffusion `rd_craft__texture`, request `bd7b6663-e919-4286-865f-b6d6a8093270`), stacked and converted by `scripts/split-layers.py acid` | 2027-01-01 |
| `acidcap.png`, `acidcap_stem.png` | Bittercap from `drafts/plants/home-tiered-mushroom_1.png` (Retro Diffusion `rd_craft__item`, request `64a915aa-f430-4918-8c8f-ee99319a251a`), remapped and shaped with `scripts/split-layers.py acidcap` | 2027-01-01 |
| `osmar_ore.png` | `drafts/ores/ore-ice-navy-shards_3.png` (Retro Diffusion `a693920a-328d-4dcb-9d93-334488fdb518`), split with `scripts/split-layers.py osmar_ore` | 2027-01-01 |
| `items/osmar_vest.png` | `drafts/gear/suit-chest_4.png` (Retro Diffusion `f888e5c5-d4d0-483e-bf18-3f795a6b3ed1`), split with `scripts/split-layers.py osmar_vest` | 2027-01-01 |
| `crystal_cluster.png` | `drafts/lighting/teal-crystal-cluster_2.png` (Retro Diffusion `07f2580d-0441-40e2-b878-37e002eaa548`), split with `scripts/split-layers.py crystal_cluster` | 2027-01-01 |
| `crystal_core.png` | `drafts/ores/lump-lime-crystal_2.png` (Retro Diffusion `d84b0d6b-8069-48aa-a863-3f1d2b5f72e1`), split with `scripts/split-layers.py crystal_core` | 2027-01-01 |
| `crystal_bud.png` | `drafts/lighting/teal-crystal-cluster_1.png` (Retro Diffusion `07f2580d-0441-40e2-b878-37e002eaa548`), split with `scripts/split-layers.py crystal_bud` | 2027-01-01 |
| `items/crystal_shard.png` | `drafts/ores/lump-white-branching-crystal_3.png` (Retro Diffusion `ad434f49-5c94-4652-ae11-34105846b8b2`), split with `scripts/split-layers.py crystal_shard` | 2027-01-01 |
| `oilcap.png`, `oilcap_gills.png`, `oilcap_stem.png` | Soot Cap from `drafts/plants/home-ringed-cave-mushrooms_1.png` (Retro Diffusion `rd_craft__item`, request `75ac5927-cf64-4015-8b1e-c6862bae564b`), trimmed into staggered caps on fine stems and split with `scripts/split-layers.py oilcap` | 2027-01-01 |
| `lava.png` | Drawn by `scripts/lava-frames.py`: a strip of 16 frames of churning melt with a little dark crust, from noise that tiles and loops. Lava's texture | 2026-12-25 |
| `oil.png` | A strip of 2 frames, the draft `fluids/oil-glossy-waves-more_2` in the art repo (Retro Diffusion `rd_craft__texture`, request `36af3f3c-f422-4ab4-b519-166a2c3d64dc`) and the same moved 2 pixels right and 5 down, wrapping round, converted to gray levels by `scripts/split-layers.py oil`. Oil's surface, provisional | 2026-12-28 |
| `stone_furnace_front.png`, `stone_furnace_arch.png`, `stone_furnace_fire.png`, `stone_furnace_side.png`, `stone_furnace_posts.png`, `stone_furnace_top.png` | Draft `machines/carvedstone-smelter-arch_3` in the art repo (Retro Diffusion `rd_craft__block`, request `7f0649d2-7e52-4360-b719-fb1e5c48430a`), converted to gray levels by `scripts/split-layers.py stone_furnace_front stone_furnace_side stone_furnace_top`, the arch and firebox marked and the arch shaded by hand. The furnace, with the wooden posts split out of the same side draft on 2026-12-31 | 2026-12-25 |
| `items/volcanite.png` | Draft `ores/lump-black-facets_3` in the art repo (Retro Diffusion `rd_craft__item`, request `53ed5cc3-6591-415a-bcff-703e4e8541ba`), converted to gray levels by `scripts/split-layers.py volcanite` | 2026-12-27 |
| `items/oil_coke.png` | Art repo draft `ores/lump-black-facets_1`, converted to gray levels by `scripts/split-layers.py oil_coke` | 2026-12-31 |
| `items/charcoal.png` | Draft `ores/lump-orchid-nuggets_3` in the art repo (Retro Diffusion `rd_craft__item`, request `19cb517f-6ad3-42d7-b85e-7a1e632ae656`), converted to gray levels by `scripts/split-layers.py charcoal` | 2026-12-25 |
| `separator_front.png`, `separator_rim.png` | Art repo draft `machines/ceramic-centrifuge_1_front` (Retro Diffusion `rd_craft__block`, request `a70def2a-5804-436b-b778-975753598049`), converted by `scripts/split-layers.py separator_front` | 2026-12-25 |
| `crusher_front.png`, `crusher_jaws.png` | Art repo draft `machines/ceramic-crusher-teeth_1_front` (Retro Diffusion `rd_craft__block`, request `9541b6ab-6bfe-4305-94e8-30071f3f57f6`), converted by `scripts/split-layers.py crusher_front` | 2026-12-25 |
| `items/metal_dust.png` | Art repo draft `materials/powder-ash_1` (Retro Diffusion `rd_craft__item`, request `1d819c08-4321-449b-95c1-132f5a7df8ae`), converted by `scripts/split-layers.py metal_dust` | 2026-12-25 |
| `items/ribbon_pack_weave.png`, `items/ribbon_pack_straps.png` | Art repo draft `gear/ribbon-grass-backpack_2` (Retro Diffusion `rd_craft__item`, request `e44a39e5-49ce-4b2c-886f-f15e829eb7b7`), split and converted to gray levels by `scripts/split-layers.py ribbon_pack`. An agent's pick, for the designer to look at | 2026-12-27 |
| `items/wick_headlamp_band.png`, `items/wick_headlamp_lamp.png` | Art repo draft `gear/glowing-headband-lamp_3` (Retro Diffusion `rd_craft__item`, request `b08893a4-b712-4632-8d0f-3b08bc4a9a42`), split and converted to gray levels by `scripts/split-layers.py wick_headlamp`. An agent's pick, for the designer to look at | 2026-12-27 |
| `honeybell_bloom.png`, `honeybell_stem.png` | Draft `plants/home-lantern-flower_2` in the art repo (Retro Diffusion `rd_craft__item`, request `14aac6e8-3554-47e8-a96f-c5251a098c90`), split and converted to gray levels by `scripts/split-layers.py honeybell`. An agent's pick, for the designer to look at | 2026-12-28 |
| `wick_tip_bud.png`, `wick_tip_stalk.png` | Draft `plants/mint-buds-on-stems_1` in the art repo (Retro Diffusion `rd_fast__mc_item`, request `0fb644a6-9ba8-4c68-8bfe-6d5c5cff8e3d`), split and converted to gray levels by `scripts/split-layers.py wick_tip`. An agent's pick, for the designer to look at | 2026-12-28 |
| `sapling_bark.png`, `sapling_leaves.png` | Draft `plants/airy-green-sapling_6` in the art repo (Retro Diffusion `rd_fast__mc_item`, request `e385e100-92b9-4d07-bdfc-eb3d0dfe083d`), split and converted to gray levels by `scripts/split-layers.py sapling`. An agent's pick, for the designer to look at | 2026-12-28 |
| `hushwood_sapling_bark.png`, `hushwood_sapling_leaves.png` | Draft `plants/drooping-teal-seedling_4` in the art repo (Retro Diffusion `rd_fast__mc_item`, request `9dc87b36-77d8-4189-80cc-0cc1430e64ea`), split and converted to gray levels by `scripts/split-layers.py hushwood_sapling`. An agent's pick, for the designer to look at | 2026-12-28 |
| `paperthorn_sapling_bark.png`, `paperthorn_sapling_leaves.png` | Draft `plants/airy-copper-sapling_6` in the art repo (Retro Diffusion `rd_fast__mc_item`, request `b3ebc910-0abb-45dc-976f-ab4ece6b55c6`), split and converted to gray levels by `scripts/split-layers.py paperthorn_sapling`. An agent's pick, for the designer to look at | 2026-12-28 |
| `wickwood_sapling_leaves.png`, `wickwood_sapling_bark.png` | Draft `plants/airy-mint-sapling_7` in the art repo (Retro Diffusion `rd_fast__mc_item`, request `d57f91cd-f665-4774-ac4a-56c3ba2a8bd6`), split and converted to gray levels by `scripts/split-layers.py wickwood_sapling`. An agent's pick, for the designer to look at | 2026-12-28 |
| `petrified_wood_side.png` | Draft `terrain/petrified-log_4_side` in the art repo (Retro Diffusion `rd_craft__block`, request `3066fe03-03a2-4e78-8452-e69062c95ed2`), converted to gray levels by `scripts/split-layers.py petrified_wood_side`. An agent's pick, for the designer to look at | 2026-12-28 |
| `petrified_wood_top.png` | Draft `terrain/petrified-log_4_top` in the art repo (Retro Diffusion `rd_craft__block`, request `3066fe03-03a2-4e78-8452-e69062c95ed2`), converted to gray levels by `scripts/split-layers.py petrified_wood_top`. An agent's pick, for the designer to look at | 2026-12-28 |
| `bedroll_pillow.png`, `bedroll_blanket.png` | Draft `decorations/bedroll-from-above_2` in the art repo (Retro Diffusion `rd_craft__texture`, request `82684bf2-79d0-4f39-8b8a-671272ce39c6`), split and converted to gray levels by `scripts/split-layers.py bedroll`. An agent's pick, for the designer to look at | 2026-12-28 |
| `items/bedroll_strap.png`, `items/bedroll_roll.png` | Draft `decorations/bedroll_2` in the art repo (Retro Diffusion `rd_craft__item`, request `0fec3e96-41e3-4eed-8474-5b5c94b80f03`), split and converted to gray levels by `scripts/split-layers.py rolled_bedroll`. An agent's pick, for the designer to look at | 2026-12-28 |
| `gravestone.png` | Draft `decorations/star-gravestone_1` in the art repo (Retro Diffusion `rd_craft__texture`, request `81f7e9b2-0a34-414d-bebe-85ef8721596c`), converted to gray levels by `scripts/split-layers.py gravestone`. An agent's pick, for the designer to look at | 2026-12-28 |
| `chunk_loader_bolts.png`, `chunk_loader_side.png` | Draft `machines/ceramic-chunk-loader_3_side` in the art repo (Retro Diffusion `rd_craft__block`, request `20cb26c4-7f0f-49d8-bec5-0a663a16cfc5`), split and converted to gray levels by `scripts/split-layers.py chunk_loader_side`. An agent's pick, for the designer to look at | 2026-12-28 |
| `chunk_loader_top.png` | Draft `machines/ceramic-chunk-loader_3_top` in the art repo (Retro Diffusion `rd_craft__block`, request `20cb26c4-7f0f-49d8-bec5-0a663a16cfc5`), converted to gray levels by `scripts/split-layers.py chunk_loader_top`. An agent's pick, for the designer to look at | 2026-12-28 |
| `items/glow_paste_leaf.png`, `items/glow_paste.png` | Draft `materials/glow-paste-leaf_3` in the art repo (Retro Diffusion `rd_craft__item`, request `425a4ae0-d374-47b1-aed9-44ec140ae429`), split and converted to gray levels by `scripts/split-layers.py glow_paste`. An agent's pick, for the designer to look at | 2026-12-28 |
| `wick_lantern_glow.png`, `wick_lantern_reeds.png` | Draft `lighting/woven-reed-lantern_2_side` in the art repo (Retro Diffusion `rd_craft__block`, request `b9281f99-96bf-446a-a887-1da2fab2eb9b`), split and converted to gray levels by `scripts/split-layers.py wick_lantern`. An agent's pick, for the designer to look at | 2026-12-28 |
| `wick_lantern_cap.png` | Draft `lighting/woven-reed-lantern_2_top` in the art repo (Retro Diffusion `rd_craft__block`, request `b9281f99-96bf-446a-a887-1da2fab2eb9b`), converted to gray levels by `scripts/split-layers.py wick_lantern_cap`. An agent's pick, for the designer to look at | 2026-12-28 |
| `powered_lamp_panel.png`, `powered_lamp_frame.png` | Draft `lighting/panel-lamp-cool_4_side` in the art repo (Retro Diffusion `rd_craft__block`, request `1ad0aa43-32dc-4bf9-8999-7e107f0c3cbe`), split and converted to gray levels by `scripts/split-layers.py powered_lamp`. An agent's pick, for the designer to look at | 2026-12-28 |
| `light_tile_inlay.png`, `light_tile_stone.png` | Draft `lighting/inlaid-light-tile_2` in the art repo (Retro Diffusion `rd_craft__texture`, request `a301ec5c-516b-44c8-a31e-368243a68f76`), split and converted to gray levels by `scripts/split-layers.py light_tile`. An agent's pick, for the designer to look at | 2026-12-28 |
| `brindle_ore.png` | Draft `ores/ore-apricot-cubes_2` in the art repo (Retro Diffusion `rd_craft__texture`, request `3646ed69-3c7f-46d2-a434-441223843003`), its rock left out and the ore converted to gray levels by `scripts/split-layers.py brindle_ore`. An agent's pick, for the designer to look at | 2026-12-28 |
| `luma_ore.png` | Draft `ores/ore-seagreen-veins_3` in the art repo (Retro Diffusion `rd_craft__texture`, request `1c82c87f-d879-4941-9b3b-c575ae46ee37`), its rock left out and the ore converted to gray levels by `scripts/split-layers.py luma_ore`. An agent's pick, for the designer to look at | 2026-12-28 |
| `veyrite_ore.png` | Draft `ores/ore-orchid-nuggets_3` in the art repo (Retro Diffusion `rd_craft__texture`, request `d41512e4-7390-41a1-b918-1d6203abd16f`), its rock left out and the ore converted to gray levels by `scripts/split-layers.py veyrite_ore`. An agent's pick, for the designer to look at | 2026-12-28 |
| `volcanite_ore.png` | Draft `ores/ore-black-red-ember-seeds_4` in the art repo (Retro Diffusion `rd_craft__texture`, request `ef120c40-8078-4e57-894f-2fe240fe0099`), its rock left out and the ore converted to gray levels by `scripts/split-layers.py volcanite_ore`. An agent's pick, for the designer to look at | 2026-12-28 |
| `ore.png` | `ore_overlay.png` from new-defaria (its `textures/ore.json5` laid it over the rock in the ore's palette): its three shades (113, 131 and 157) mapped to levels 4–6, transparent around the flecks. An ore that has no image of its own | 2026-12-01 |

## Alderra shorelines

Unused Retro Diffusion drafts in defaria-art, converted with
`scripts/split-layers.py`. The terrain splits isolate existing chips or
fissures by colour so the local ground shows between them.

| Layer settings | Source | Request |
| --- | --- | --- |
| `gravel` | `drafts/terrain/ice-frozen-gravel_1.png` | `178e3725-fdeb-4810-a5f4-d9a8d273c796` |
| `silt_cracks` | `drafts/terrain/barren-cracked-ground_2.png` | `1b092664-79c6-421d-8b9d-95720bdfcbba` |
| `silt_forks` | `drafts/terrain/barren-cracked-ground_1.png` | `1b092664-79c6-421d-8b9d-95720bdfcbba` |

## Stillwater Marsh

New 16×16 Retro Diffusion Craft drafts under `stillwater/` (revised plants under `stillwater-v2/`). The two
transparent tiles have their background keyed out. The matching settings
in `scripts/layers/` convert each draft into its grayscale layers.

| Layer settings | Source | Request |
| --- | --- | --- |
| `silverreed` | `drafts/plants/bent-sedge_4.png` | `1ba4c32b-3c38-4e3a-9a39-c75ba16444b1` |
| `stillbloom` | `drafts/plants/meadow-star_2.png` | `ddc9366a-08e9-4aa4-8a37-0e55625e4286` |
| `marshcap` | `drafts/plants/small-bonnets_1.png` | `ece31344-8303-4474-a1f4-69e454004974` |
| `raftleaf` | `drafts/plants/round-pad_2.png` | `9bb67429-05a3-4068-a9e1-43663a0d7091` |
| `driftwillow_sapling` | `drafts/plants/bent-sapling_2.png` | `0d30916d-c395-4040-b2e7-7c31c31be01d` |
| `driftwillow_log_side` | `drafts/textures/ashen-bark-tile_1.png` | `5336f3a8-2f6d-4b25-8094-f9144be2c5c4` |
| `driftwillow_log_top` | `drafts/textures/pale-rings-tile_1.png` | `a9024d92-b28d-4a54-ba0e-98da010710a8` |
| `driftwillow_leaves` | `drafts/plants/leaves-teal-round_3.png` | `40722dfc-7fa4-4fa4-85e9-eb4066a1a4a0` |
| `driftwillow_planks` | `drafts/textures/pale-planks-tile_2.png` | `299081ed-d494-40ee-a7eb-51be77e8c120` |
| `marsh_grass` | `drafts/textures/jade-turf_2.png` | `054c0449-de2f-4566-9e9c-d683af83fda8` |
| `marsh_fringe` | `transparent/hanging-grass-tile_2.png` | `4c567cf0-9f10-425c-ac07-63b435871e5d` |

## Eshara

Retro Diffusion Craft drafts in defaria-art. The Bellows and Amber Seep
settings use strips in `work/` made from the drafts below. Both canisters use the same
cylinder with different casing and band colours. Only the refinery window
changes colour when running.

| Layer settings | Source | Request |
| --- | --- | --- |
| `volcanic_grit` | `drafts/terrain/volcanic-cinder-soil_1.png` | `dd04e755-c238-49f6-8462-f98656051129` |
| `rust_sand` | `drafts/terrain/barren-red-dust_2.png` | `33a87cba-28a8-4e26-85c0-37003cffe43c` |
| `salt_dust` | `drafts/terrain/barren-pebbled-dust_1.png` | `fccba391-1df8-4b1d-a951-5ac654d09af7` |
| `white_crust` | `drafts/terrain/white-salt-plates_4.png` | `a26a2dbe-dd26-4ac6-be1d-9b09f9cf0111` |
| `finstone` | `drafts/terrain/rust-fin-bands_4.png` | `08be6073-53c3-46b2-a471-c7bb1040f7dc` |
| `basin_rock` | `drafts/terrain/basin-cinder_2.png` | `e45056f2-2592-414c-9a53-bde29f86ca25` |
| `silven_plate` | `drafts/building/tread-plate_2.png` | `c6427b64-c5bd-474d-be74-2a9fa38ac63f` |
| `silven_ore` | `drafts/ores/ore-bluewhite-foil_1.png` | `6fa6d4e5-e936-49e8-b8ac-61a63458fee6` |
| `aurex_ore` | `drafts/ores/ore-barren-yellow-needles_2.png` | `262bc833-aae4-4241-81fc-84f1b0cb8d8a` |
| `cindral_ore` | `drafts/ores/ore-volcanic-hot-metal_1.png` | `f57c0bfe-3424-4f70-8c30-84877909fb2f` |
| `prism_salt_ore` | `drafts/ores/ore-prismatic-pockets_2.png` | `5560a696-05b6-4189-b3bb-c8c8db1c0523` |
| `prism_salt` | `drafts/ores/lump-rainbow-oxide_2.png` | `eb58f2ef-c602-40d5-8ad3-82d10eb361e5` |
| `power_cell` | `drafts/materials/part-battery-pack_1.png` | `0d2e1c67-f645-4779-838f-e82d0a5d13ab` |
| `battery_pack` | `drafts/gear/backpack_3.png` | `ed34b357-2e2c-49ea-b9c2-5d8d27bc8011` |
| `pack_frame` | `drafts/gear/backpack_1.png` | `ed34b357-2e2c-49ea-b9c2-5d8d27bc8011` |
| `jet_frame` | `drafts/gear/jet-pack_3.png` | `476114b2-dc12-433c-9a6f-112320c58a2b` |
| `jetpack` | `drafts/gear/jet-pack_2.png` | `476114b2-dc12-433c-9a6f-112320c58a2b` |
| `polymer` | `drafts/materials/resin-slab_2.png` | `1f48a484-6a96-4e8c-a87d-722cbd6609c2` |
| `seal` | `drafts/materials/part-rubber-roll_2.png` | `31ed5ce8-af09-409c-b7df-42bd10902128` |
| `respirator` | `drafts/gear/breathing-mask_2.png` | `c808e9ec-a00f-4179-8f8f-8928b36c7d11` |
| `control_chip` | `drafts/materials/part-glowing-chip_3.png` | `2c8f4d77-48af-4de4-8198-ae7253e235f0` |
| `heat_suit` | `drafts/gear/suit-chest_2.png` | `f888e5c5-d4d0-483e-bf18-3f795a6b3ed1` |
| `fuel_concentrate` | `drafts/ships/item-fuel-canister_2.png` | `ad8fdbd4-e4f9-46ca-81d0-c04e4802a8d6` |
| `ion_nozzle` | `drafts/ships/thruster-blue_2_front.png` | `ffeaeb6d-a0d6-4a46-8530-fcb57b567744` |
| `ion_shell` | `drafts/ships/thruster-blue_2_side.png` | `ffeaeb6d-a0d6-4a46-8530-fcb57b567744` |
| `cargo_side` | `drafts/ships/cargo-container_2_front.png` | `7350b0a7-90c3-44bc-954e-921d5e25c6a1` |
| `cargo_end` | `drafts/ships/cargo-container_2_top.png` | `7350b0a7-90c3-44bc-954e-921d5e25c6a1` |
| `amber_seep` | `drafts/fluids/resin-ripples_3.png` | `0da55b2a-8816-4db0-9b02-05851851e0d5` |
| `light_hull` | `drafts/ships/ribbed-hull-panel_1.png` | `fb567df0-df77-4773-af9f-30ec9a3cbb92` |
| `amber_binder` | `drafts/materials/amber-resin-lump_4.png` | `5b79d3bc-b872-45f8-88be-c77709132323` |
| `air_canister` | `drafts/gear/air-cylinder_1.png` | `38729302-1f90-43db-8163-1a1889f5bcb6` |
| `seep_refinery_front` | `drafts/machines/retort-porthole_3_front.png` | `6a6d84de-26cf-4077-bc97-446d14faac24` |
| `glass_threads` | `drafts/plants/hanging-glass-threads_2.png` | `1bbf6922-b1c9-41cb-8370-8ec0b6b63277` |
| `bellows` | `drafts/plants/bellows-fronds_{1,2}.png` | `fd07866b-4c5d-4f13-9d1a-fd723c178174` |
| `ringcap`, `ringcap_stem` | `drafts/plants/ice-clear-mushrooms_2.png`, lowered one pixel, caps and stems reshaped and shaded in `scripts/layers/ringcap.json` | `15352293-9528-42f5-a2fd-8a613b7283a4` |
| `lamproot` | `drafts/plants/purple-pod-vine_3.png`, roots thinned and tips brightened in `scripts/layers/lamproot.json` | `6aee4490-0419-41c4-895c-83a1855e14ec` |

## Farming

Mature crops use the corresponding wild sprite to keep species and dye
colors recognizable. Mulch retains the old thatch and both irrigation
machines share the pump's housing to show that they work with pipes.

| Layers | Source from the art catalog | Date |
| --- | --- | --- |
| `sprout_leaf.png`, `sprout_root.png` | Draft `plants/home-crop-sprouts_2` (Retro Diffusion `rd_craft__item`, request `9618ee27-5fcd-455a-ab76-5341df8c0ff0`), via `scripts/split-layers.py field_sprout` | 2026-12-31 |
| `field_blades.png` | Draft `plants/home-curled-grass_2` (Retro Diffusion `rd_craft__item`, request `38763f2c-4741-4700-9f81-92973d974992`), via `scripts/split-layers.py field_blades` | 2026-12-31 |
| `field_buds.png`, `field_tips.png` | Draft `plants/home-orange-tip-grass_1` (Retro Diffusion `rd_craft__item`, request `fd6d1b8e-796b-4c85-b06c-005267c6f938`), via `scripts/split-layers.py field_buds` | 2026-12-31 |
| `tilled.png` | Draft `terrain/home-tilled-violet-soil_1` (Retro Diffusion `rd_craft__texture`, request `4fddfa4f-bb0e-4418-a8b8-1e4c76c69f62`), via `scripts/split-layers.py tilled` | 2026-12-31 |
| `hoe_head.png`, `hoe_handle.png` | Draft `tools/metal-sickle-violet_2` (Retro Diffusion `rd_craft__item`, request `ac0c4403-01e1-48b0-9ca0-323c6d48c3d4`), via `scripts/split-layers.py hoe` | 2026-12-31 |
| `can_shell.png`, `can_level.png` | Draft `tools/container-water-canister_1` (Retro Diffusion `rd_craft__item`, request `d055605f-258d-4ec3-9cb3-65929041aad6`), via `scripts/split-layers.py watering_can` | 2026-12-31 |
| `basin_rim.png`, `basin_inlet.png` | Draft `machines/ceramic-water-purifier_2_front` (Retro Diffusion `rd_craft__block`, request `04269076-5add-4bb6-8d3c-1712e0cf5533`), via `scripts/split-layers.py rain_basin` | 2026-12-31 |
| `spray_head.png` | Draft `machines/ceramic-pump-grate_2_front` (Retro Diffusion `rd_craft__block`, request `379cc2d5-b5b4-4563-8f5a-d69c2af83e77`), via `scripts/split-layers.py spray_head` | 2026-12-31 |
| `fabricator_front.png`, `fabricator_window.png` | Draft `machines/ceramic-assembler-claw_2_front` (Retro Diffusion `rd_craft__block`), via `scripts/split-layers.py fabricator_front` | 2027-01-01 |
