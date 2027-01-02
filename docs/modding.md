# Modding

Everything you can see in the world (blocks, items, the models and textures
they're drawn with, and the colors those textures use) is defined in
[JSON5](https://json5.org) files, grouped into mods. The base game is a mod
too, `assets/mods/defaria/`, though it only has the terrain's blocks for
now; the test mods' `assets/test-mods/fixture/` (see [Tests and the test
mods](#tests-and-the-test-mods)) has an example of every file kind below.

Mods load once, at startup. A broken file is logged as an error naming the
file (and the line, for syntax errors) and left out, along with anything
that refers to it; everything else still loads. Unknown fields are errors,
so a misspelt key never fails silently. If there were errors, the game says
so before it opens a world, and the player can go back or play anyway.

What a world has of a mod that's gone, or didn't load, is kept: its blocks are
air and its items are "Missing item"s until the mod is back, when they're
themselves again (see `docs/world-format.md`).

`cargo content-check` loads the mods as the game does and prints every
error, without starting the game (`--mods test-mods`, or any folder of
`assets/` or absolute path, for other mods). `cargo content-schema`
writes a [JSON Schema](https://json-schema.org) of each kind of file into
`target/schemas/` (`blocks.schema.json`, and `mod.schema.json` for
manifests), made from the same types the loader reads, with the
descriptions below; editors that read schemas can complete and check
mod files with them.

`cargo editor` opens the content editor: every mod's files listed by
kind, each shown as a form made from its schema (what a field means is
its label's hover text), checked by the game's loader as it's edited.
Use the + beside a kind to name a new file. The editor checks a new
definition with the mods on disk before writing it. A block starts with
a model and textures from the mod or its declared dependencies. If a
necessary file is missing, add it first. New files are saved immediately. ⌘S saves all unsaved edits.
A field that names another definition lists what it can name, opens
it, and shows red if it names nothing; each file lists what uses it,
and renaming one rewrites every reference to it. Images open in a pixel
editor that paints only in the gray levels, shows the image colored by
any material's palette and tiled, and the textures that use it as the
game draws them; "Open in Aseprite" opens the file there, and what's
saved there shows in the editor. A block's page shows it in 3D, drawn
as the game draws it, in any of its states, alone or beside itself, and
an item's its icon and the block it places. Scripts open in a code
editor with Luau colored, and a script that doesn't load shows its
error at its line; "Open externally" opens it in your own editor (with
`luau-lsp`, for completion), and what's saved there shows in the
editor.
The forms keep comments and the layout of untouched values. Moving a
list entry moves its notes with it. Removing an entry leaves its
comments for you to keep or delete in the JSON5 tab. That tab saves
your exact text, including changes to just comments or spacing.

When another editor changes a file, an unedited copy reloads automatically.
For unsaved edits, follow the link in Problems. Balance can combine
number changes as described below. For whole-file conflicts, **Reload from disk** takes
the outside version. **Keep and save** replaces it with yours. A deleted
file can be recreated or its edits discarded. Save all skips conflicts
and saves the other files. Undo after Revert restores even incomplete JSON5.

The editor writes a temporary copy before replacing a file. A rename
also prepares the patches and references before changing any files. If a
write or move fails, your edits stay open and the editor tries to put
the files back. If another edit or a disk error prevents that, the error
names the hidden `.defaria-…` folder beside each affected file. Compare
its `original` with the file on disk before retrying. Save a copy of any
other changes you want to keep, including any `withdrawn` file there.
Recovery is manual in that case. A rename across files isn't atomic if
the editor or computer stops mid-rename.

### Comparing and tuning numbers

**Balance**, beside **Files** at the top of the editor, puts the mods'
numbers side by side: Materials, Tools, Machines, Wires & pipes, Items,
Blocks and Recipes. Search each to filter its rows by name, file, tag or
category, and click a column's heading to sort by it (again for the
most first, and again for the files' own order). A row's name opens its
page.

What a cell looks like says where its number comes from:

| Cell | Means |
|---|---|
| White | Written in the file. |
| Gray | Left out of the file. The game uses this instead. |
| — | Left out, and it has none, which isn't the same as 0. |
| Blue | Worked out by the game, such as a pickaxe's damage from its head's material. Two numbers are the least and most of its states. |
| Amber | Not what's on disk: changed and not saved, or changed on disk since. Its hover text has what's on disk. |
| Empty | It can't have that number. Hovering says why. |

Click a number to type another. Enter takes it and goes down, Tab to the
right (with Shift, up and left), and Escape leaves it as it was. Emptying a
cell leaves the field out, if it can be. A number worked out from a
material's stat goes to that stat when it's clicked. That stat is shared by
everything made of the material; a **factor** column has what one tool or
wire multiplies it by. ⌘Z undoes the last change made in the table,
whichever file it was in. If the file has changed since, only that number
goes back, and not if it's the one that changed.

It edits the same open files as their pages do, so ⌘S saves them,
comments and layout stay, and the loader's check runs on what isn't saved
yet: worked out numbers follow a change after a moment. With the game open
in a dev build, saving restarts its world with the new numbers.

Files changed by another program show their new numbers within a couple of
seconds. If the number being typed over changes, what's typed waits until
you choose **Use mine** or **Drop mine**. Rows keep their places while
numbers change. **Sort again** puts them back in order.

If you already changed a number in Balance, the editor compares your
edits and the file on disk with the last version it loaded or saved.
Changes to different numbers appear together, still unsaved here. If
you both changed the same number to different values, choose **Use mine**
or **Use disk** for that number. Neither choice writes the file. Press
⌘S when you're ready. If the edits can't safely be combined, for example
because a recipe ingredient moved or both copies have new comments, the
editor still asks which whole file to keep. After a merge the file page's
undo and redo histories stop at any step that could restore an older
copy of someone else's work.

What it doesn't do:

- Only single numbers can be typed in. An average of materials' stats, a
  range, a block's drops and anything that's a list are on their page.
- Most columns show only if some file sets them (the factors always do). Ones
  no file has yet are on the page.
- Mods define what their stats mean, so a stat has no unit or help.
- Blocks a shape makes (slabs, stairs) aren't listed: their numbers come
  from the block they're cut from. A recipe that also makes them (`shapes`)
  shows only what its file says, which is for whole blocks.
- A number changed by another mod's patch shows as its own file has it, with
  what the game uses in its hover text.
- Tools' damage per second is for hits that count in full, by a tool of a
  high enough level, with nothing scripts add.

## A mod folder

```text
assets/mods/<folder>/
  mod.json5          the manifest
  images/            16×16 grayscale PNGs
  materials/         palettes
  textures/          images and materials, layered into tiles
  models/            mesh data with texture slots
  blocks/            blocks and their states
  shapes/            forms blocks are cut into: slabs, stairs
  items/             items (blocks get one automatically)
  categories/        headings items are listed under in the inventory
  networks/          kinds of network conduits form
  recipes/           what recipes take and make, and who makes them
  reactions/         what fluids do where they meet
  particles/         bursts of particles other files name: steam
  sounds/            sound effects, and their .ogg files
  features/          things the terrain generator puts in the world: blocks, trees, structures, veins, pools and rocks
  biomes/            kinds of land a planet's climate picks: their ground and shape
  planets/           worlds: their ground, seas, land, sky, weather, and the features they place
  themes/            the interface's colours
  systems/           star systems: which planets go round a star, for the pause menu's chart
  structures/        saved boxes of blocks that structure features place
  kits/              what a new player starts with
  players/           the rules players play by: health, reach, falls
  cracks/            the cracks drawn on a block being mined
  stats/             survival stats beside health
  patches/           changes to other mods' definitions, see Patches
  quests/            what players are guided to do, and what it gives
  clues/             what players learn of the story, kept in their journal
  scripts/           Luau scripts, see scripting.md
```

Every folder except the manifest is optional, and each may have
subfolders.

## Ids and references

A definition's id is its mod's id, a colon, and the filename without its
extension. In mod `defaria`, `blocks/stone.json5` is block
`defaria:stone`, and `blocks/ores/iron.json5` is block `defaria:iron`.
Each kind has its own ids, so block `defaria:stone`, texture
`defaria:stone` and material `defaria:stone` are three different things.

Subfolders organize files without changing ids. Within one mod and kind,
filenames must be unique across all subfolders. The same rule applies to
scripts, images and sound clips. Patches use the target mod, kind and
filename, regardless of the definition's subfolder.

Names are lowercase letters, digits, `_`, `-` and `.`. Mod ids are lowercase letters, digits and `_`.

Inside a file, a reference without a colon means the same mod: in mod
`defaria`, `"stone"` means `"defaria:stone"`. To use another mod's
definition, write its full id, `"othermod:stone"`, and list that mod as a
dependency.

A block a [shape](#shapes) makes from another has the id
`<shape id>(<block id>)`: `defaria:stairs(defaria:planks)`, its item
too. Either part may leave out its mod as any reference does, so in mod
`defaria`, `"stairs(planks)"` is that block.

**Tags** group materials, blocks and items, so a property, a texture,
a shape, a recipe or a port's filter can take every one with the tag,
a mod's included. They aren't
ids: they have no mod, and the same tag means the same group in every
mod. Wherever something has tags (`tags: ["rock", "building"]`) it can
have several, and wherever a reference takes a `#tag` it takes a list
of them too, picking what has any of them.

## `mod.json5`

```json5
{
  id: "moreores",                 // required: the namespace of everything here
  name: "More Ores",              // required
  version: "1.2.0",
  description: "Adds copper and tin.",
  authors: ["Someone"],
  dependencies: ["defaria"],      // these load first
  side: "both",                   // "both" (the default), "server" or "client"
  main: "rules",                  // optional: the mod's main script, see below
}
```

Mods load after their dependencies, otherwise in order of id. A mod whose
dependency is missing, broken or circular isn't loaded. Two mods may not
share an id. The folder's name doesn't matter.

`side` says where the mod belongs, once a server plays with clients (see
[Multiplayer](#multiplayer)):

- `both`: blocks, items, everything below, and scripts both sides load.
  A server sends its `both` mods to every client that joins.
- `server`: scripts only the server runs, such as gameplay rules or admin
  tools, through its `main` script. Never sent: clients don't see them.
- `client`: scripts only a client runs, kept on that client: a player's
  own, optional, and the server doesn't know about them.

`main` names one of the mod's scripts (as a script id: `"rules"` is
`scripts/rules.luau`) as its main script, which the server calls for
what happens across the world: players joining, leaving, dying, being
hurt, mining and chatting (see "Mod-wide hooks" in
[scripting.md](scripting.md#mod-wide-hooks)). A `main` that isn't one of
the mod's scripts is reported, and the mod has none.

A `server` or `client` mod holds only `scripts/` (and its manifest): a
definition or an image in one is an error, and the mod isn't loaded.
Everything a mod defines changes the block and item states both sides
must number the same, and a client never has the server's `server` mods,
nor the server its clients' `client` ones. Put content in a `both` mod.
For the same reason a `both` mod can't depend on a `server` or `client`
mod, nor one side's mod on the other's; any mod may depend on `both`
mods, and a side's mods on each other. In single player every mod loads,
each side's scripts on their own side.

## Images

`images/<name>.png`, referenced as `<name>` (or `<mod>:<name>`). An image
is 16×16 and grayscale: it may use only the 8 gray levels
`0, 36, 73, 109, 146, 182, 219, 255`, plus transparency. Each level is an
index into a palette, so an image is shape and shading only, and one image
can be stone in one texture and copper in another.

An image can also be a strip of animation frames: 16 wide, with frames of
16×16 stacked down it, the first on top. A texture using one needs an
`animation` (see [Animation](#animation)).

Images load through the asset server, so in dev builds editing one updates
the game while it runs. An image that's missing, won't load, is the wrong
size or uses other colors is logged, and the tiles that use it show a
magenta and black checkerboard until it's fixed.

## Materials

`materials/<name>.json5`: what things are made of. A material colors
grayscale images with its palette, and blocks and items can be made of
any material with a tag: one log file gives an oak, a birch and a spruce
log, and a mod adding a wood gets its logs, planks and tool handles too.

```json5
{
  name: "Oak",                     // defaults to the id, e.g. "Oak"
  tags: ["wood"],                  // groups that properties choose from
  palette: ["#5a3e22", "#8a643a", "#a87e4c", "#be945e"],
  // Other palettes for particular uses, by role. A layer with
  // `role: "bark"` uses this one; materials without it use `palette`.
  palettes: {
    bark: ["#2e2014", "#483422", "#5e462e", "#74583a"],
  },
  // Optional: images of its own for some textures (see below).
  images: { log_side: "oak_bark" },
  hardness: 1,                     // required: how hard it is to break
  weight: 1,                       // required: what a block of it weighs
  // The tool that works it (see below).
  tool: { kind: "axe" },
  // Other named numbers, for blocks and items to read.
  stats: { throughput: 0.5, max_temperature: 570 },
  // Optional: what blocks of it sound like and break into, where they
  // don't say (see "Sounds" and "Particles it breaks into" under Blocks).
  sounds: { all: "wood" },
  particles: { break: "splinters" },
}
```

`hardness` and `weight` are what blocks and items made of the material
count toward their own (see [Hardness, weight and stats](#hardness-weight-and-stats)).
Hardness has no unit: dirt is about 0.5, stone 1.5 and iron 3. Weight is
what a whole block of the material weighs, on the game's
[weight scale](#weight): wood 1, earth 1.5, stone 2, metal 3 or 4. Every
material needs both.

`images` gives a material a look of its own beyond its colors. A texture
that takes any material (see [Textures](#textures)) has an image for every
layer, which each material shows in its own palette, so a new wood or ore
needs no images. For a texture named here, the layer the material colors
shows the material's image instead:

```json5
// materials/birch.json5
images: {
  leaves: "birch_leaves",
  // A texture it colors several layers of: which, by their `role`.
  log_top: { heartwood: "birch_log_top", bark: "birch_log_top_bark" },
},
```

- A texture of another mod's goes by its full id: `"defaria:ore": "tin_ore"`.
  An image is the material's mod's, unless it names another.
- A layer without a `role` goes by the name of its input: `head` for
  `$head` or `#head`.
- The texture's other layers, a layer you don't give an image for, and
  textures you don't name stay as they are.
- It's for the textures themselves: the `pieces` of a
  [connected](#connected-textures) one stay the texture's.

Make a texture's own images fit any material, and keep `images` for what
players know by its shape: ores, bark, leaves. Tools, ingots and machines
are better told apart by their colors alone, or each new material would
need a picture for each of them.

`tool` is the kind of tool that works it (`pickaxe`, `axe`, `shovel`, or
any name a mod's items use), and with a `level`, the least level of tool
that does (default 0: any). What's made mostly of the material needs that
tool to be mined, so a new rock or metal needs nothing more for its
blocks to want a pickaxe; see [Mining and tools](#tools). A material
without one breaks by hand. The level is apart from the hardness: an ore
can be soft and still need a better pickaxe.

`stats` are any other numbers a material has, by name, read the same way
(blocks and items average them over their materials). A name is lowercase
letters, digits and `_`, and isn't `hardness` or `weight`; a value is at
least 0. Names aren't qualified with the mod: a mod's materials give the
same stats another mod's do, so its metals work in that mod's wires. A mod adding stats of its own should start their names with its id
(`mymod_mana`) so they don't clash. The test mods' (`assets/test-mods/fixture`):

| Stat | Meaning | Materials |
|---|---|---|
| `conductivity` | How well it carries power, copper being 1 | copper 1, gold 0.7, iron 0.17 |
| `throughput` | How much a pipe or tube of it carries, iron being 1 | gold 1.5, copper 1.25, iron 1, woods 0.5 |
| `max_temperature` | The hottest it holds, in kelvin | iron 1811, copper 1358, gold 1337, woods 570 |
| `tool_damage` | As a tool's head, how much hardness each hit takes off a block (see [mining and tools](#tools)) | iron 1, stone 0.7 |
| `tool_level` | As a tool's head, its level | iron 2, stone 1 |
| `tool_interval` | Seconds between tool hits when the tool reads this material stat | 0.25 |
| `tool_durability` | As a tool's head, how much use it has in it before it breaks | iron 540, stone 390 |
| `tool_heating`, `tool_cooling` | As the body of a tool that [heats up](#tools-that-heat-up), how much it heats each second it works and cools each it doesn't | (the base game's metals) |

The base game's pickaxes use `mining_damage` and `tool_interval` together
so that changing swing speed needn't also increase damage per second.
A pickaxe takes 90% of its head's interval between hits. A drill uses
0.8 times its bit material's mining damage and 0.36 times
its interval before heat speeds it up. Axes, shovels and chainsaws
still use `tool_damage`.

| Head | `tool_damage` | `mining_damage` | `tool_interval` | `tool_level` | `tool_durability` |
|---|---|---|---|---|---|
| Ivrel | 0.18 | 0.16 | 0.25 | 1 | 120 |
| Greystone | 0.26 | 0.22 | 0.25 | 1 | 200 |
| Duskrock | 0.23 | 0.2 | 0.25 | 1 | 350 |
| Roskar | 0.33 | 0.3 | 0.25 | 1 | 140 |
| Saltstone | 0.2 | 0.17 | 0.22 | 1 | 85 |
| Finstone | 0.3 | 0.26 | 0.25 | 1 | 220 |
| Basin Rock | 0.28 | 0.25 | 0.29 | 1 | 440 |
| Brindle | 0.42 | 0.38 | 0.27 | 2 | 1000 |
| Luma | 0.52 | 0.5 | 0.25 | 2 | 460 |
| Veyrite | 0.68 | 0.62 | 0.23 | 3 | 1500 |
| Aurex | 0.78 | 0.69 | 0.21 | 4 | 1100 |
| Cindral | 1 | 0.9 | 0.25 | 4 | 2400 |
| Silven | 0.84 | 0.74 | 0.18 | 4 | 1200 |

And its drill and chainsaw bodies:

| Body | `tool_heating` | `tool_cooling` | Works from cold to overheating |
|---|---|---|---|
| Aurex | 0.15 | 1.5 | 6.7 seconds |
| Cindral | 0.12 | 1 | 8.3 seconds |
| Silven | 0.2 | 1 | 5 seconds |
| Brindle | 0.22 | 0.8 | 4.5 seconds |
| Veyrite | 0.18 | 1 | 5.6 seconds |
| Luma | 0.16 | 1.2 | 6.3 seconds |

Each palette is 2 to 8 hex colors, darkest first: `#rrggbb`, or
`#rrggbbaa` with an alpha, for see-through materials like water. They're
spread evenly over
the 8 gray levels and blended in between (in Oklab, so the steps look
even). With exactly 8 colors, each level gets its own color as given. Few
steps between the darkest and lightest colors give a calm texture; many
give a busy one.

## Textures

`textures/<name>.json5`: one 16×16 tile, made by coloring images and
stacking them, bottom layer first.

```json5
// Grass hanging over the edge of a dirt side face.
{
  layers: [
    { image: "dirt", material: "dirt" },
    { image: "grass_side", material: "grass" },
  ],
}
```

Each layer has an `image` and either a `material` or a `palette` of its own
(the same format as a material's). Transparent pixels show the layers
below. An opaque block's faces should end up fully opaque; see-through
blocks (see [Rendering](#rendering)) and item icons may be transparent.

A layer's `material` can be an **input**, `$name`, which whoever uses the
texture fills in. `role` picks one of the material's `palettes` (its main
one if it has none by that name):

```json5
// textures/log_side.json5: bark of any wood.
{
  layers: [{ image: "log_side", material: "$wood", role: "bark" }],
}
```

A block or item names a texture with inputs together with its materials:
`{ texture: "log_side", materials: { wood: "birch" } }`. Every input needs
a material, and only inputs can be given. Each combination in use becomes
its own tile, made once.

An input can instead be a **tag**, `#name`: an input called `name` that
takes only materials with that tag. A texture whose inputs are all tags is
made for every combination of tagged materials as the game loads, so every
tile it could need exists, and a mod adding a material with the tag gets
its tiles without writing a texture:

```json5
// textures/soil_turf.json5: the side of any soil under any turf. Every
// soil is dirt.png in its own colors, but those with an image of their own
// (sand's `images` has `soil_turf: "sand"`).
{
  layers: [
    { image: "dirt", material: "#soil" },
    { image: "grass_side", material: "#turf" },
  ],
}
```

A layer's `material` can be a list of tags, `["#soil", "#mud"]`: one
input, named after the first tag (`soil`), taking materials with any of
them.

A material can have [an image of its own](#materials) for a layer it
colors. A missing image is reported, and the tiles that use it show the
placeholder. A texture's inputs are all `$name`s or all `#tag`s, not a
mix.

All mods together have room for 2048 tiles, counting every combination a
tagged texture makes and every animation frame after the first. A
texture whose combinations don't fit is reported and left out; one whose
frames don't fit shows only its first.

### Foliage

A standalone cutout texture for a leafy cube can set `foliage: 0.9`.
The strength ranges from 0 (off by default) to 1. Positive values mirror
some faces horizontally, vary the tint across nearby blocks, shade the
underside and reduce small gaps at a distance. Connected textures need
their edges to line up, so they cannot use this setting.

### Animation

A texture whose images are strips of frames (see [Images](#images)) steps
through them, with `animation` saying how:

```json5
// textures/lava.json5
{
  layers: [{ image: "lava", material: "lava" }],
  animation: {
    frame_time: 0.5, // seconds each frame shows for: needed with frames
    blend: true,     // fade each frame into the next (default false)
    scroll: 0.25,    // blocks a second it moves along flowing fluid (default 0)
  },
}
```

The animation loops: after the last frame comes the first. Layers can
hold different numbers of frames, and repeat until they line up (two
frames over three make six); a still layer shows in every frame. A
texture has at most 64 frames. Item icons show the first. `blend` suits
slow motion, like lava's; without it, frames switch at once.

`scroll` is for fluids: a fluid's faces that flow move their texture
along the flow at that speed: its top downhill, its sides down while it
falls, and across along the flow otherwise. Faces of still fluid don't.
The flow is smooth from block to block (each corner of a face takes the
average of the voxels around it, fading out toward still fluid), and a
fluid's texture is laid on by where it is in the world, one tile a
block, so it runs on across the faces rather than restarting at each.
A texture without frames can scroll too: `animation: { scroll: 1 }`.
The game's clock restarts every hour, so a loop (frames times
`frame_time`) and a scroll that fit a whole number of times into an hour
never jump.

A texture can pulse with light even with a single image. For example,
the flame in `textures/torch.json5` occupies the top five rows of the tile.

```json5
animation: { flicker: { rows: 5, glow: 2.8, rate: 1.5 } },
```

`rows` counts pixels from the top of the texture (1 to 16). The glow
brightens the existing colours by up to `glow` times their brightness
(0 to 4). `rate` controls the main rhythm in cycles per second (above 0,
at most 10). The pulse travels up the rows with a phase set by the
voxel lighting each face. The model, texture coordinates and light cast
stay fixed. Fluid faces ignore this setting.

### Connected textures

A texture with `connect` joins its neighbours: where a face showing it
meets another face in its plane showing the same texture on that side,
the frame between them goes, so a wall of glass reads as one sheet
rather than a grid of panes.

```json5
// textures/glass.json5
{
  layers: [{ image: "glass", material: "glass" }],
  connect: { border: 1 },
}
```

Each quarter of a face picks one of five pieces, by whether it joins
the neighbour beside it across its vertical edge, the one across its
horizontal edge and the one across the corner between them: its own
look (joined to neither), joined left or right only, joined above or
below only, joined both but not across the corner (an inner corner),
and joined all three (the middle, no frame at all). It shows that
quarter of the piece. The texture's own `layers` are the first piece,
and the look of a face that joins nothing, and of the block's item
icon. The other four come from one of:

- **`border`**: the width in pixels, 1 to 7, of the frame round the
  texture's edge. The pieces are made from the texture itself: where a
  face joins, the frame along that edge is covered by the pixels just
  inside it, stretched out to the edge; an inner corner keeps only the
  frame's corner. Enough for a plain frame, as glass has.
- **`pieces`**: layers, as `layers` are (materials, inputs and roles
  alike), whose images are strips of the four pieces, 16 wide and 64
  high, top to bottom: joined left and right, joined above and below,
  the inner corner and the middle. A layer of one 16×16 image is the
  same in all four. For a frame drawn to join (planks, bookshelves).

A neighbour joins when its face on the same side has the same texture
(the same tile, materials included: red stained glass joins red, not
blue), covers that whole side or is the same block in the same state
(a slab beside a full block doesn't join it; two slabs alike do), and
isn't hidden by what's in front of it, so the wall keeps its frame
where a block stands out of it. `with`, a
[matcher](#matching-blocks-and-items), joins other blocks as well:
`with: "#glass"` joins every glass, whatever its face shows.

Which way is left and up goes by the face's texture, so a turned block
joins along its turned texture. Only the faces on a block's sides
connect, and those whose texture lies square in them (not a plant's
slanted quads). Connected textures work on opaque, cut-out and
translucent blocks alike, and can't be animated. Each takes four more
of the [2048 tiles](#textures), for each combination of materials.

## Models

`models/<name>.json5`: the vertex data a block (and later an entity) is
drawn with. Faces don't name textures; they name slots, which the block
fills.

```json5
{
  // Each slot, and the slot it falls back to when the block leaves it
  // empty (or null). Here a block can fill `all`, or `side` and `end`, or
  // single faces.
  slots: {
    all: null,
    side: "all",
    end: "all",
    up: "end",
    down: "end",
    north: "side", south: "side", east: "side", west: "side",
  },
  // Sides of the block this model covers completely. A neighbour's face
  // against one of these is hidden, and light doesn't pass through them
  // (unless the block is see-through: see Rendering).
  occludes: ["up", "down", "north", "south", "east", "west"],
  // The boxes the player bumps into and the crosshair picks. Optional:
  // left out, it's the box around every face (here the whole block).
  collision: [{ from: [0, 0, 0], to: [1, 1, 1] }],
  // The boxes the crosshair picks, if not the collision boxes. Optional.
  // target: [{ from: [0.125, 0, 0.125], to: [0.875, 0.875, 0.875] }],
  faces: [
    {
      texture: "up",       // the slot whose texture this face shows
      cull: "up",          // hidden when the neighbour above covers its bottom
      vertices: [
        { pos: [0, 1, 1], uv: [0, 1] },
        { pos: [1, 1, 1], uv: [1, 1] },
        { pos: [1, 1, 0], uv: [1, 0] },
        { pos: [0, 1, 0], uv: [0, 0] },
      ],
    },
    // ...one per side for a cube. See models/cube.json5.
  ],
}
```

- **Positions** are in blocks: a full block runs from `[0, 0, 0]` to
  `[1, 1, 1]`. Up is +Y, south is +Z and east is +X, so north is −Z and
  west is −X.
- **UVs** are within the tile, from `[0, 0]` at its top left to `[1, 1]`
  at its bottom right.
- A face has 3 or 4 **vertices**, counter-clockwise when you look at its
  front. Only the front is drawn. It's lit by the light in front of it: the
  voxel past its `cull` side, or the block's own voxel if it has no `cull`.
- **`cull`** is for faces that lie on the block's boundary: the face is
  hidden when the neighbour on that side `occludes` the side facing it.
  Leave it out for faces that should always draw.
- **`collision`** is a list of boxes, each from one corner to the
  opposite one, in the same block coordinates. They must be inside the
  block and not flat. Left out, it's the one box around all the faces
  (`models/slab_bottom.json5` gets `[0, 0, 0]` to `[1, 0.5, 1]` that way), or
  nothing if the faces are all in one plane. `collision: []` makes a block
  you walk through. By default the crosshair still picks it. Boxes
  turn with the block's `rotate` (or the part's: see [Parts](#parts)).
- **`target`** is the boxes the crosshair picks (to mine the block, use
  it or place against it), in the same form, if they aren't the
  collision boxes: a plant you walk through has a smaller box than its
  whole block, so you can aim past it at what's behind. Left out, the
  crosshair picks the `collision` boxes, or the whole block if there are
  none, except on a block marked `surface_detail`. An explicit `target` can't be empty. `models/cross.json5` picks a box around the
  middle of its crossed quads, 14/16 high; `models/low_cross.json5`, the
  mushroom's, one 11/16 high.

### Models made of boxes

A model can give **`boxes`** instead of `faces`, and the engine makes
their faces:

```json5
// models/stairs_straight_bottom.json5: a slab with a step on its north half.
{
  boxes: [
    { from: [0, 0, 0], to: [1, 0.5, 1] },
    { from: [0, 0.5, 0], to: [1, 1, 0.5] },
  ],
}
```

- Each box gets a face on each side, but where another box covers it
  (the slab's top under the step). A face on the block's edge culls
  against the neighbour there; one inside it has no `cull`.
- Each face shows the part of its texture a full block's face would
  where it is, so pieces side by side, or two halves in one voxel, look
  like one block, and it's in the slot of the side it faces. Turned by
  a block's `rotate`, the boxes turn and their faces are made again, so
  they still line up, each in the slot of the side it faces now: a
  stair facing east has its `up` texture on top the same way round as
  one facing north.
- Its slots are a full block's (`all`, `side`, `end` and the six sides,
  as `models/cube.json5` has them) unless it gives its own, which must
  include the six sides.
- It covers the sides its boxes fill completely, so it has no
  `occludes`. It bumps into its boxes, and the crosshair picks them,
  unless it gives its own `collision` or `target`.

## Blocks

`blocks/<name>.json5`.

```json5
{
  name: "Stone",                    // defaults to the id, e.g. "Stone"
  description: "Hard, grey and everywhere.",  // optional: shown under the name
  model: "cube",
  textures: { all: "stone" },       // slot → texture
}
```

**`description`** says what it's for, under the name in its item's
tooltip, with `{property}` filled in as in `name`, but from the item's
properties only (not a block property the item doesn't carry, like a
log's `axis`), and its lines kept. The item's own `description`, if it
has one, replaces it. In descriptions, `{head.description}` inserts the
optional `description` from the material selected by the `head` property.
Use the item's own material property name in place of `head`. A missing
description or an empty optional material contributes no text.

`textures` fills the model's slots; each slot it leaves empty falls back as
the model says. **`tags`** puts the block in groups, which [shapes](#shapes)
pick blocks by: `tags: ["cuttable"]` gets the test mods' slabs and
stairs. The block's item has its tags too. A texture is its id, or its id with materials for its
inputs (see [Textures](#textures)). A face whose slot ends up with no texture is an error.
Textures for slots a state's model doesn't have are ignored for that state,
so a block can set textures for several models and switch between them in
variants (or fill every model of its [parts](#parts)); naming a slot that
none of the block's models has is an error.

### Light

```json5
{
  name: "Red Lamp",
  model: "cube",
  textures: { all: "red_lamp" },
  light: [15, 3, 2],               // red, green, blue: 0 to 15 each
}
```

`light` makes the block give off light: a level from 0 to 15 for each of
red, green and blue. The highest level sets the reach. A level-15 lamp
lights up to 14 blocks away, losing one level per step before filters.
For drawing, the three levels give its colour at the source. The whole
colour fades with the strongest level. Where pools overlap, the brighter
contribution wins in each channel after fading. In dim light the renderer
brightens colours with low luminance and mixes in some neutral light.
Scripts still read the integer levels, which fall separately per channel.
A block that gives off light is drawn fully lit, unless its `glows`
says otherwise. Variants can set `light` too; a later one replaces an
earlier one's.

**`extended_light: true`** doubles the distance covered by the last seven
levels for drawing only. For example, `light: [15, 14, 12], extended_light: true`
keeps the first eight steps unchanged and fades out at step 22 instead
of 15. A level-4 glow fades out at 8. Zero stays dark. Walls still stop
light, and filters and detours spend the same path budget as steps.
Scripts and gameplay keep the ordinary levels. Omit the field for normal
reach. A variant inherits it independently of `light` and can set it to
`false` again. The longer reach costs extra work near edits and for
shadows of moving lights.

Its item gives off the same light in the player's hand, while they have
one (or play in creative): a torch lights the way as it's carried, for
everyone who can see the player carrying it. The light is the state its
item places, at the eyes, and moves with them. It
goes where block light from there would: it stops at walls and at the
sides blocks cover, is dimmed by water and goes around corners, though
in the open it reaches a round distance as far as the levels say, not
block light's diamond (see `crates/defaria_client/src/dynamic_light.rs`).

**`glows`** says which faces glow instead, by their texture slot, and how
brightly each is drawn at least, however dark it is: a level from 0 to
15. The other faces are lit as any block's are. So a machine that's
working can show its fire without its whole casing shining:

```json5
// What the electric furnace's lit variant sets.
{
  when: { lit: "true" },
  textures: { north: "electric_furnace_front_lit" },
  light: [6, 4, 2],
  glows: { north: 10 },
}
```

A slot takes in the sides that fall back to it, and turns with `rotate`,
as in `textures`. `glows` lights nothing around the block, which is
`light`'s job; either works without the other. A variant's `glows`
replaces the block's whole, and `glows: {}` is no faces.

Light doesn't pass through a side a block covers (its model's
`occludes`), going in or out, but it passes through every other side, and
through every side of a see-through block (see [Rendering](#rendering)). So a
slab, which covers only its bottom, is lit from above and from the sides,
and a roof of slabs shades what's under it like a full roof. A block that
gives off light shines out of every side, covered or not. A block whose
model covers all six sides is opaque: no light gets in, and it shades the
corners of the faces next to it (ambient occlusion).

```json5
{
  name: "Water",
  render: "translucent",
  light_filter: 2,                 // 0 to 15; left out, 0
}
```

`light_filter` dims light coming into the block: it loses that many
levels on top of the one per block, from lamps and the sky alike. Sky
light shining straight down stays at full strength only through blocks
with no filter: coming into water it drops 2 levels, and from there 3
levels a block, like any light that isn't at full strength, so a deep
lake's floor is dark. The base game's water has 2 and leaves 1, so the
ground under a tree is shaded; glass and plants have none. It's the
block's, the same for all its states; variants can't change it. A fluid
that doesn't fill its voxel leaves the voxel's own light alone, so a plant
standing in a puddle is lit as on dry ground, and dims the light it
passes on, and the faces under and beside it, in proportion to how full
it is: a film not at all, a voxel nearly full as a full one.

### Rendering

`render` says how the block's faces are drawn:

```json5
// blocks/leaves.json5
{
  name: "{wood} Leaves",
  properties: { wood: { materials: "#wood", default: "oak" } },
  model: "cube",
  render: "cutout",
  textures: { all: { texture: "leaves", materials: { wood: "{wood}" } } },
}
```

- **`"opaque"`**, the default: every pixel is solid, and alpha is ignored.
  A side the model covers hides the neighbour's face against it, unless
  the block is a fluid (see [Fluids](#fluids)).
- **`"cutout"`**: pixels with alpha under one half are holes, the rest
  solid. For leaves and plants. Nothing is hidden next to it, not even
  the same block, since you can see through its holes.
- **`"translucent"`**: pixels blend with what's behind them by their
  alpha, from the image or the palette (`#rrggbbaa`). For glass and
  water. A side it covers hides only the same block's translucent faces
  against it, so a wall of glass or a pond of water looks like one body,
  and only where the two faces that meet have the same texture (the same
  tile, materials included). So a seam shows between red and blue stained
  glass, whether a material property or a plain one picks the color, but
  not between two of a block's states that look the same there (other
  properties, such as a connection, don't split it). Where a state's
  faces against one side have different textures, none of them is
  hidden; where the neighbour covers the side but has no faces against
  it, there's no seam to keep, and they're hidden.

Variants can set `render`; a later one replaces an earlier one's. Light
passes through every side of a cut-out or translucent block, and they
cast no ambient occlusion.

`double_sided: true` draws each face from behind as well, lit as its front
is, for blocks you can be inside: water's surface shows from underneath,
and lava's from inside it. It's set on the block, not in variants.

### Fluids

`fluid` makes a block a fluid: nothing bumps into it, whatever its model's
`collision`, and the crosshair passes through it (so you can't mine it; a
[fluid container](#items) in hand aims at it). A fluid isn't a voxel's
block but sits beside it, in a layer of its own: a voxel of water is air
with water in it. A block placed where it is keeps as much of it as the
block leaves room for (its `fluid_room`, below), and pushes the rest
aside: sideways first, into the nearest voxels on the same level with
room for it, reached through the same fluid (so a block dropped into a
full pond raises the pond around it a little, rather than piling water
on top); only when none within a short reach has room, into the voxel
above, then the one below. It flows on from there. Only what none of
those has room for is deleted. Breaking the block leaves the fluid.
Since you can
be inside one, even an opaque fluid like lava doesn't hide the faces of
solid opaque blocks next to it, so the floor and walls of a lava pool show
from inside; it still hides its own faces, and those of anything else
see-through (water, glass, leaves), so only one face is drawn where they
meet. Make a fluid `double_sided` too, so its surface shows from inside.
A fluid's item places it only in creative: in survival that would make
fluid from nothing, so fluid comes into the world only from containers
and the terrain.

A voxel of a fluid holds an amount of it, from a sliver to a full block,
and is drawn that high, at one of 16 heights (a full block with the same
fluid above it). Any fluid at all is drawn at least a sixteenth high,
except fluid lying on a full voxel of itself, which is drawn at its
nearest height: a sliver poured on a pond shows as the pond's surface. Fluid flows: it only ever moves between voxels, so none
is made or lost. Each step, a voxel's fluid first falls into the voxel
below, as much as fits. Then fluid at rest flows sideways by columns: a
run of it up a column, full but for its top, has one surface, and two
neighbouring columns meet through openings, the cells open to it in both.
Fluid flows downhill through an opening, as much as its `speed` and how
much of the opening is wet let through, so a narrow gap passes less than
a wide breach. A body of it (columns joined through openings under its
surface) levels as one, so a pond fills a long channel in a few seconds
however far it reaches (a trench one wide too); a gap one wide in a wall,
a few blocks long at most, isn't part of either side, so water pours
through it into a basin only as fast as the gap lets it. The world's sea (its planet's
`sea` fluid, at the planet's sea level) is as big as its planet's
`sea.area` says, far bigger than what's loaded of it: a cut breached
from it fills to the sea's level, and fluid poured into it goes into the
sea, which keeps what it gives and takes in, and stands lower or higher
by that spread over its area. What spills
over a ledge falls from it as a sheet against the side it came over, as
wide as the ledge and as thick as what's falling, and that's as much of
the voxel as there is to be burned by. Only standing fluid slows a player
and is swum in, so a fall can't be climbed. Fluid only flows into the room
blocks leave (all of air's voxel, half a slab's) and into the same fluid:
two different fluids that touch stop there, unless they react (see
[Reactions](#reactions)).
A fluid has no `model` (nor `rotate`): the engine draws it as a box as
high as it's full, its sides cut to fit with their texture cut off rather
than squashed. Give it textures as for a full block: `all`, or `side` and
`end`, or each face's own (`up`, `down`, `north` and so on).

`fluid` says how it flows and what it's like to be in, with amounts in
blocks (1 is a full block):

```json5
// blocks/water.json5
{
  name: "Water",
  render: "translucent",
  double_sided: true,
  fluid: {
    rate: 20,          // flow steps a second
    speed: 20,         // blocks a second through each block of an opening
    fall: 1,           // the most that falls into the voxel below in a step
    film: 0.0625,      // the thinnest layer that spreads onto dry ground
    ripple: 0.002,     // the smallest difference that flows sideways
    move_speed: 0.5,   // how fast you move in it, as a fraction of walking
    view: { color: "#1d3f73", distance: 14 }, // the fog with your eyes in it
    evaporation: 0.00025, // how fast a film of it dries up under open sky
    sound: "water", // optional: what it sounds like where it flows
  },
  textures: { all: "water" },
}
```

- **`rate`**: how many times a second it flows. Each step, flow moves
  a column at most, so this is also how fast a front can travel, in
  blocks a second. A higher rate costs more.
- **`speed`**: how fast it flows, above 0: the most that passes through
  an opening, in blocks a second for each block of the opening that's
  wet, and how quickly a body of it levels (a quarter of `speed` / `rate`
  of the way a step). Water's 20 fills a 40-long channel from a pond in
  about four seconds. A gap a block wide passes about 6 blocks a second
  of water whatever its speed, since a step moves at most a quarter of the
  difference across an opening; lava's 0.4 makes it ooze.
- **`fall`**: how much falls into the voxel below in a step, from a
  sliver to 1. Under 1, what goes over a ledge falls as a thinner sheet.
- **`film`**: fluid thinner than this stays where it is on dry ground
  (it still runs off an edge). Water's sixteenth lets a block of it spread
  thin over a wide puddle; lava's 0.45 keeps it in a thick blob.
- **`ripple`**: two columns of it closer than this don't flow into each
  other through an opening (a body of it still levels, to the
  thousandth). At least 0.002.
- **`move_speed`**: how fast the player walks and swims in it, from 0 to
  1 of walking speed. It also scales swimming up and sinking.
- **`view`**: the fog's `color` (`#rrggbb`) and how far you can see
  (`distance`, in blocks) with your eyes under its surface.
- **`temperature`**: how hot it is, in kelvin, against what
  [pipes](#fluid-networks) carry. Left out, any pipe carries it.
- **`evaporation`**: how fast a film of it (thinner than `film`, so it no
  longer spreads) dries up under open sky, in blocks a second, from 0 to
  1. Left out, it's 0 and it never does: lava. Water's 0.001 dries a
  sixteenth of a block in about a minute. Open sky means full sky light
  just above it, so a roof, or water above, stops it. Fluid lying on more
  of itself (a bucket poured on a pond, spread thin over it) isn't a film,
  and stays. A film in a
  block's room (a slab's half) dries too, leaving the block. It's gone
  for good: nothing brings it back as rain.
- **`sound`**: a [sound](#sounds-1) heard where it flows, looped:
  where it falls into a voxel with room for it, or (at least a `film`
  deep) runs across onto dry ground or into the same fluid lower by a
  `ripple`. Still fluid (a pond, the sea) is silent. Each chunk's flowing
  voxels of it sound as one, from their middle, louder the more of them
  there are (full at 12). Left out, it's silent. See [Looped
  sounds](#looped-sounds).

#### Room for fluid

`fluid_room` says how much of a block's voxel fluid can share with it,
in blocks, from 0 to 1. Left out, it's 0: the block fills its voxel, and
placing it into fluid pushes all of it aside. A block that leaves room
keeps that much of any fluid when it's placed into it, and fluid flows
into the room it leaves, as into air; breaking the block leaves the fluid
behind. Any fluid works, not just water.

```json5
// blocks/tuft.json5 (in part): grass water flows through.
fluid_room: 1,
```

The test mods' plants leave all of their voxel, and a block a
[shape](#shapes) makes leaves the room its boxes don't fill: half a
slab's voxel, a quarter of a stair's. The
fluid is drawn in the part of the voxel the block doesn't cover: a slab's
half full of water reaches the top of its voxel, so the pond's surface
runs on unbroken over it, and less stands that much higher than the
slab. Light treats the voxel as the block and the fluid together (a slab
in lava glows), collision and the crosshair are the block's alone, and
flow compares levels by how high the fluid stands, the room the block
takes counting as filled. A fluid can't have a `fluid_room`.

### Hardness, weight and stats

Every block state and item state has a hardness (how long it takes to
break; no unit, dirt about 0.5 and stone 1.5) and a weight, on the
[weight scale](#weight). Each is an attribute: a number,

```json5
{ name: "Lamp", model: "cube", textures: { all: "lamp" }, hardness: 0.3, weight: 1 }
```

or, for something made of materials, a `base` times the weighted average
of one stat of its material properties' materials:

```json5
// blocks/stone.json5: mostly rock, so ore counts a quarter.
hardness: { materials: { rock: 3, ore: 1 } },
// All of the rock's weight, and a quarter of the ore's on top.
weight: { sum: true, materials: { rock: 1, ore: 0.25 } },

// blocks/stone_bricks.json5: a block of rock.
weight: { materials: { rock: 1 } },

// A wire's stat (see below): 500 for each unit of its metal's
// conductivity, and 50 for a metal that doesn't say.
stats: { capacity: { base: 500, stat: "conductivity", materials: { metal: 1 }, default: 0.1 } },
```

- **`materials`** names material properties and how much each counts.
  Stone with iron ore is `(3 × 1.5 + 1 × 3) / 4 = 1.875` hard. A property
  at `none` doesn't count, so plain stone is just its rock's 1.5. Every
  state needs a material in at least one of them, so counting only
  optional properties is an error (in the state where all are `none`,
  there'd be nothing to average); count one that isn't optional, or
  write a number.
- **`sum: true`** adds up what each counts for rather than averaging
  them, for a block that holds one thing inside another. Stone of weight 2
  with iron ore of weight 3 is `1 × 2 + 0.25 × 3 = 2.75` heavy, and plain
  stone 2; averaged, the ore would add less than its quarter.
- **`stat`** is the materials' stat it averages: `hardness`, `weight` or
  one of their [`stats`](#materials). Left out, it's the stat named like
  the field, so `hardness` averages hardness and a conduit's
  `max_temperature` averages `max_temperature`. A stat no material has is
  an error (it's likely misspelt).
- **`default`** is the value for a material without the stat. Left out,
  every material a counted property can be must have it: one that doesn't
  is an error naming the material and the stat.
- **`base`** multiplies the average or the sum; it defaults to 1. A material's weight
  is per whole block, so a half-height block's base is 0.5 (a
  [shape](#shapes) works that out from its boxes), and a tool's is how
  many blocks of its materials it counts as (a pickaxe is `1`, a stick
  `0.1`).
- Left out, a block's hardness and weight are 0.

#### Weight

Weights are on a gameplay scale, not real masses: they're there to
decide how much a player carries, so the range is squeezed (gold isn't
eight times stone) and small things weigh more than their size would
say. The base game's player carries at most **500** (its
[`max_weight`](#players); in survival, as creative has no limit), a hard
limit: what doesn't fit is refused. What they [wear](#things-to-wear) can raise it. Against
that:

| What | Weight |
|---|---|
| A block of stone | 2 |
| A block of dirt, sand or soil | 1.5 |
| A block of wood, or of water | 1 |
| A block of metal | 3 or 4 |
| A machine | 3 or 4 |
| Leaves, a lamp | 0.2 to 1 |
| A tool (pickaxe, axe) | about 1 to 2 |
| A stick, a torch, a plant | 0.05 to 0.1 |

So a player carries about 250 stone, or a few kinds of block and the
tools to work them. Keep a mod's weights near these, so its items fit
beside the base game's.

A block can have other numbers too, by name, in `stats`, each an
attribute:

```json5
// blocks/pipe.json5
stats: {
  throughput: { base: 2, materials: { material: 1 } },   // the stat `throughput`
  conductivity: { materials: { material: 1 } },
  size: 0.25,                                            // the same for every state
},
```

Stat names are as for materials, and a stat a block leaves out it
doesn't have. Any other field that works a number out from materials
takes an attribute too, read the same way.

Each state's values are worked out once, at load, so the game never
averages while it runs.

### States, properties and variants

A block can have **properties**, each with a list of values; the first is
the default, unless the long form names one (see below). Every
combination of values is a separate block state, which can look
different. Chunks store block states, so a block carries its property
values wherever it is. A state is named `id[property=value,…]` (in saves
and scenarios), so property names and values can't be empty or contain
`[`, `]`, `=` or `,`.

```json5
// A log: `axis` is the direction the trunk runs.
{
  name: "Log",
  properties: { axis: ["y", "x", "z"] },
  model: "cube",
  textures: { side: "log_side", end: "log_top" },
  variants: [
    { when: { axis: "x" }, rotate: [0, 0, 90] },
    { when: { axis: "z" }, rotate: [90, 0, 0] },
  ],
}
```

For each state the game starts from the block's own `model`, `textures`,
`rotate`, `light` and `glows`, then applies every variant whose `when`
matches, in order. A later variant's `model`, `rotate`, `light` and
`glows` replace earlier ones, and its `textures` are merged in slot by
slot. A `when` value may be one value or a list of any that match: `{ when: { axis: ["x", "z"] } }`. A variant with
no `when` always applies.

- **`rotate`** turns the model about its center: `[x, y, z]` degrees, in
  multiples of 90, applied about X first, then Y, then Z. Faces, their
  `cull` sides and `occludes` all turn with it.
- **`{property}`** in a model or texture name (or a texture's materials)
  is replaced by the state's value. One line can cover every color:

  ```json5
  {
    properties: { color: ["white", "red", "blue"] },
    model: "cube",
    textures: { all: "wool_{color}" },
  }
  ```

A variant can also set `name`, which replaces the block's.

A block may have up to 4096 states.

### Parts

A block's `parts` add models to a state, each where its `when` matches,
so a pipe can be a core with an arm for every side it joins rather than
a model for each of the 64 ways its arms can go:

```json5
// models/pipe_arm.json5 points north; each part turns it to its side.
// `connect` becomes the six properties `north` to `down` (see
// Connections), which the engine sets as pipes join.
{
  properties: { connect: { connections: true } },
  conduit: { network: "fluid", capacity: 0.5, throughput: 1 },
  textures: { side: "pipe_side", end: "pipe_end" },
  parts: [
    { model: "pipe_core" },                          // no `when`: always
    { when: { north: "true" }, model: "pipe_arm" },
    { when: { south: "true" }, model: "pipe_arm", rotate: [0, 180, 0] },
    { when: { west: "true" }, model: "pipe_arm", rotate: [0, 90, 0] },
    { when: { east: "true" }, model: "pipe_arm", rotate: [0, 270, 0] },
    { when: { up: "true" }, model: "pipe_arm", rotate: [90, 0, 0] },
    { when: { down: "true" }, model: "pipe_arm", rotate: [270, 0, 0] },
    // ...and the middle cube's faces on the sides it isn't joined on,
    // `pipe_cap`, each part's `when` naming several properties; the
    // test mods' blocks/pipe.json5 has them all.
  ],
}
```

- A state is made of its own model (the block's `model`, or whatever its
  variants chose), if it has one, then every part whose `when` matches,
  in order. A block with `parts` doesn't need a `model`. `when` works as
  a variant's (see [Conditions](#conditions)).
- **`rotate`** turns only that part, about the block's center, as a
  block's `rotate` does. The block's own `rotate` (and its variants')
  turns only its own model, not the parts.
- **`textures`**: a part's slots are filled from the state's textures
  (the block's, with its variants'), then the part's own `textures`, which
  are for that part only and must name slots its model has.
- **`model`** may use `{property}`, as anywhere else.
- The state is the union of its parts: all their faces, all their
  collision and target boxes, and every side any of them `occludes`.
  Each part's faces cull against the neighbours as they would on their
  own; parts in the same block don't hide each other's faces, so leave
  out faces one part covers inside another (the pipe's arm has no face
  against the middle cube). The crosshair outlines the union of the
  target boxes as one shape, so a shape built of several boxes shows no
  seams between them.
- A part whose `when` needs exactly one of the block's
  [connection](#connections) sides `"true"` (`when: { north: "true" }`,
  or `{ facing: "up", north: "true" }`) **reaches** that side: aimed at,
  its target boxes are that side's for the [wrench](#items). A part
  naming none (a core) or several reaches none.
- A fluid can't have parts.

#### Parts drawn by their neighbours

A part's **`next`** says what the block on some of its sides must be for
it to be there: for each side, a [matcher](#matching-blocks-and-items),
such as `{ block: "wire", when: { on: "down" } }`, or
`{ not: "railing" }` for anything but a railing. A block can change shape with the blocks around it this way, with
no property of its own for it:

```json5
// A railing (in part): a post that grows a rail toward each railing
// beside it, and a foot where it stands on anything but another post.
parts: [
  { model: "railing_post" },
  { model: "railing_rail", next: { north: { block: "railing" } } },
  { model: "railing_rail", rotate: [0, 90, 0], next: { west: { block: "railing" } } },
  { model: "railing_foot", next: { down: { not: { block: "railing" } } } },
],
```

- The part's `when` must match too, as for any part.
- Every side it names must match. The blocks are looked up as the chunk
  is drawn, so the part changes as its neighbours do, without the
  state changing.
- Where it's there, things bump into its collision boxes and the
  crosshair picks its target boxes (which reach a side as any part's
  do), so what it draws is bumped into and aimed at as drawn. It covers no
  sides, whatever its model `occludes`: light and what hides a
  neighbour's faces don't change with the neighbours.
- A state whose own parts leave nothing to aim at, while such parts
  have target boxes, is aimed at as the whole block where none of them
  is there.
- A block with such parts isn't a [half](#halves).

### Material properties

A property can be a material instead of a list of words:

```json5
// blocks/stone.json5: any rock, with or without ore in it.
{
  name: "{rock}",
  properties: {
    rock: { materials: "#rock", default: "greystone" },
    ore: { materials: "#ore", optional: true },
  },
  model: "cube",
  textures: { all: { texture: "stone", materials: { rock: "{rock}" } } },
  variants: [
    {
      when: { ore: { not: "none" } },
      name: "{rock} {ore} Ore",
      textures: { all: { texture: "ore", materials: { rock: "{rock}", ore: "{ore}" } } },
    },
  ],
}
```

- **`materials`** is a material, `#tag` for every material with that tag
  (in order of id), or a list of them. A material that comes up again is
  skipped.
- **`default`** is the value the block has unless something sets it: a
  material (`"stone"`), or `none` for an optional one. Left out, it's the
  first: `none` if the property is optional, else the first material, which
  for a tag is whichever id sorts first, and a mod can change that. So give
  a tagged property a `default`.
- **`optional: true`** adds the value `none`, for no material.
- The values are the materials' ids (`defaria:granite`), and that's what
  `{rock}` gives in texture and model names and in `materials`.
- **Names.** In `name`, `{property}` gives the material's name
  ("Granite"), nothing for `none` (spaces left over are dropped), or a
  plain property's value as it's written.

Tag inputs (see [Textures](#textures)) suit material properties: soil is
any `#soil` material, with or without a `#turf` growing on it, and dirt,
sand and gravel each have their own image:

```json5
// blocks/soil.json5
{
  name: "{soil}",
  properties: {
    soil: { materials: "#soil", default: "dirt" },
    turf: { materials: "#turf", optional: true },
  },
  model: "cube",
  textures: { all: { texture: "soil", materials: { soil: "{soil}" } } },
  variants: [
    {
      when: { turf: { not: "none" } },
      name: "{soil} with {turf}",
      textures: {
        up: { texture: "turf", materials: { turf: "{turf}" } },
        side: { texture: "soil_turf", materials: { soil: "{soil}", turf: "{turf}" } },
      },
    },
  ],
}
```

A mod adds a soil, say `clay`, with a material tagged `soil` and an image
`clay.png`; a turf, say `moss`, needs only a material tagged `turf`.

The long form works for plain values too, and can name the default the
same way: `{ values: ["x", "y", "z"], default: "y" }`. The default comes
first among the values; the others keep their order.

An item's tooltip lists the values of its properties under its name, so
the versions of a tool with different handles tell apart: "Iron
Pickaxe", then `Handle: Oak`. A property the name already fills in
(`{head} Pickaxe`) isn't listed again, a material shows its name, a
plain value its value in title case, and an optional material at `none`
isn't listed. The long form's **`name`** is what the property is called
there; left out, it's the property's own name in title case (`head` is
"Head"): `head_part: { materials: "#metal", name: "Head" }`. It only
shows for properties the item has (a block's `item` ones).

### Fluid properties

A block's property can be the [fluid](#fluids) it shows: **`fluids`** is a
fluid (a block with `fluid`), `#tag` for every fluid with that tag, in
order of id, or a list of them. It's for a machine's [`gauge`](#machines)
to set, so it's never part of the block's item:

```json5
// blocks/tank.json5
properties: { fluid: { fluids: "#tankable", default: "water" } },
```

The values are the fluids' ids (`defaria:water`), which is what `{fluid}`
gives in a texture's name and `materials`; in the block's name it gives
the fluid's name. `when` takes a fluid or a `#tag`. Give a tagged property
a `default`, or it's the fluid whose id sorts first, which another mod can
change. The block has a state for each fluid, times its other properties'
values, and at most 4096 in all.

To have your fluid go in every tank that takes a tag, tag it: the base
game's tank, and the test mods', take `#tankable`. It also needs a
material with the same id (`materials/acid.json5` for
`blocks/acid.json5`), which tanks color their texture by
(`materials: { fluid: "{fluid}" }`). A tagged fluid without one is an
error on its own file: tanks still take it, but look empty.

### Placement

A plain property can be set as the block is placed, from where you click
or where you look, with `place`:

```json5
// A log runs along the face it's placed against.
properties: {
  axis: { values: ["y", "x", "z"], place: "face" },
},
```

- **`"face"`** uses the side of the block you click: placing on top of a
  block is `up`, against its east side `east`.
- **`"nearest"`** uses the side of the placed block's voxel nearest
  where you click: the side that touches the block clicked, unless the
  property has no value for that side, when it's the nearest of those
  it has. So a property with only the four sides, placed on a block's
  north side, is `south` wherever on that side you click, and placed on
  a floor is the side of its voxel the click is toward. One with only
  `up` and `down`, placed on a block's side, is `up` on its upper half.
  Sides equally near (a click in the very middle of a face) go to the
  way you look, or across the ground, if that's one of them, and else
  to the later one in the list `up`, `down`, `north`, `south`, `east`,
  `west`: a slab clicked in the middle of a block's side is a bottom
  slab.
- **`"look"`** uses the way you look, along its strongest axis: looking
  down is `down`, looking mostly west is `west`. If the property has no
  value for `up` or `down` and you look more up or down than across, it
  uses the way you face across the ground instead, so a machine placed
  on the floor in front of you faces the way you look.
- Each gives each direction the value named after its axis (`x`,
  `y` or `z`), or else after itself (`up`, `down`, `north`, `south`,
  `east`, `west`). A property whose values are neither needs `values`.
- **`{ from, values }`** says which value each direction gives; `from` is
  `"face"`, `"nearest"` or `"look"`. A direction it leaves out keeps the value the
  block would have had (from its item, or the default), but it must name
  at least one:

  ```json5
  // A slab half: on top of a block it sits low, under one it sits high,
  // and on a block's side in the half you click.
  half: {
    values: ["bottom", "top"],
    place: { from: "nearest", values: { down: "bottom", up: "top" } },
  },
  ```

  A vertical slab is a shape of its own, standing against the block
  whose side you click, and on a floor or under a ceiling in the half
  of its voxel you click:

  ```json5
  half: { values: ["north", "south", "east", "west"], place: "nearest" },
  ```

`place` is for blocks' plain properties only, and not with `item: true`:
the item doesn't carry a value that placing picks.

### Replaceable blocks

`replaceable: true` makes a block one that placing replaces, as it does
air (with or without fluid in it): a block placed against it goes into
its voxel instead of beside it, and a block placed beside another can go
where it stands. The test mods' plants are, so you can build over a
meadow.

```json5
// blocks/tuft.json5 (in part)
replaceable: true,
```

- The crosshair still picks it, unlike a fluid, so you can mine it: give
  its model a small [`target`](#models) so it's easy to aim past.
- For a surface detail such as a shell impression, add `surface_detail: true`
  to the block so the crosshair picks the ground through it. This requires
  `support`, `replaceable: true`, `item: false` and `fluid_room: 1`. Its model
  must have no collision, target boxes, occlusion or `next` parts. A detail
  occupies a voxel. Ships can land over a dry detail and a drill can cut
  the ground directly beneath it.
  It can't have drops, a block entity, a script, contact effects, a fluid
  definition, a ship function or a respawn point. Other blocks can't rest
  on a detail, and no item may place one.
- In survival, its item goes into the inventory of the player who builds
  over it, if it fits; otherwise it's lost.
- A block isn't placed over another state of the same block: a tuft
  placed against a tuft goes beside it, as against any other block, so
  a row of them can be planted.

### Halves

A state that fills exactly one half of its voxel, such as a slab, can
share the voxel with another half that fills the other side: a stone
bottom under a planks top, or two vertical slabs back to back. The game
sees that from the state itself; there's nothing to declare. A state is a
**half** when:

- its only collision box is one half of the voxel: `[0, 0, 0]` to
  `[1, 0.5, 1]` for the bottom, `[0, 0.5, 0]` to `[1, 1, 1]` for the top,
  or the same split along X or Z;
- its model `occludes` the side of the voxel that half is against;
- the crosshair picks it by that same box (no smaller `target`);
- it's drawn `opaque`, and gives off no `light` or
  [particles](#particles-it-gives-off);
- and it's a plain block: not a fluid, a conduit or a machine, not
  `replaceable`, and with no `block_entity`, `script`, connections,
  `support` or [parts drawn by their neighbours](#parts-drawn-by-their-neighbours).

Any two halves on opposite sides of the same axis fit together, whatever
their blocks: a slab with a slab, a vertical slab with a vertical slab.
Placing a block whose item places a half into a voxel holding the other
half fills it: clicking the open side of a half (the
top of a bottom slab), or placing against a face with a half just in
front of it. The new half is the state of the placed block that fills
the open side, with the item's values (its rock, say) and the values
its `place` properties pick from the face and view, all but its half.

The voxel is then one block made of both: it covers every side, so it
hides its neighbours' faces, stops light and shades corners like a full
block, and has no room for fluid. Each half's faces are drawn, but not
the two between them, so their models should show the part of the
texture a full block's face would there (a [model made of
boxes](#models-made-of-boxes) does), to leave no seam where the halves
meet. The crosshair picks the half it's on, and hits damage and break
that half alone, giving its item and leaving the other as it was.

The voxel keeps its two halves beside its block, whose state is the
engine's block `combined`, one for each axis (`combined[axis=y]`):
what light, physics and scripts see there. Nothing is made per pair, so
any number of halves combine. A server command names the voxel by its
halves joined by a `+`: `fill ... slab(stone)[half=bottom]+slab(planks)[half=top]`.

### Connections

A block that joins whatever is next to it, such as a fence, has a
property with `connections`, naming the rule it connects by:

```json5
properties: {
  connect: { connections: "fence" },   // a rule, like an id: `fence` is `<this mod>:fence`
},
```

A [conduit](#conduits) connects by its network instead, and says so with
`true`:

```json5
properties: {
  metal: { materials: "#metal" },
  connect: { connections: true },   // joins by its `conduit`'s network and group
},
```

- It becomes six plain properties, `north`, `south`, `east`, `west`, `up`
  and `down`, each `"false"` or `"true"`, which `when` and `{property}`
  use like any other. Its own name isn't used. They count toward the 4096
  states: 64 for each combination of the block's other properties.
- The engine sets them, not the player: each side is `"true"` when the
  block on that side accepts the connection on the side facing it. By a
  rule, that's a block with a `connections` property naming the same
  rule, on any side. By a network, it's a conduit on the same network
  kind and in the same group (or both in none), on any side, or (once
  machines have them) a block with a port of that kind on that face. So
  pipes join pipes (of any material), and wires join wires, but not each
  other. They're set as the block is placed, whenever a neighbour
  changes, and when a chunk loads beside it; a side facing a part of the
  world that isn't loaded keeps its value.
- A `connections` property has nothing else: no `values`, `default`,
  `item` or `place`. A block has at most one, and no other property
  called one of the six sides. It's for blocks only; the item doesn't
  carry the sides. `true` is only for a conduit, and a conduit must have
  one with `true`.

### Corners

Stairs turn corners with the stairs around them: a stair with another
across its back or front turns to meet it, making an inner or outer
corner. A
property with `corners` is set by the engine to how the block turns:

```json5
properties: {
  facing: { values: ["north", "south", "east", "west"], place: "look" },
  half: { values: ["bottom", "top"], place: { from: "nearest", values: { down: "bottom", up: "top" } } },
  shape: { corners: { rule: "stairs", facing: "facing", half: "half" } },
},
model: "stairs_{shape}_{half}",
```

- Its values are `straight`, `inner_left`, `inner_right`, `outer_left`
  and `outer_right`; `when` and `{property}` use them like any other.
- **`rule`** is like an id (`stairs` is `<this mod>:stairs`): blocks
  with the same rule turn corners together, whatever their blocks, so
  stone stairs meet planks stairs.
- **`facing`** names the block's property for the side its tall back is
  on, whose values are `north`, `south`, `east` and `west`.
- **`half`**, if it's given, names its property for which half of the
  voxel it's in: only blocks whose half has the same value turn
  together, so stairs of every shape on one rule should name their
  halves alike (`bottom`, `top`).
- With a block of the same rule behind its back facing across it, it
  turns an **outer** corner toward where that one faces: `outer_left`
  if that's a quarter turn counter-clockwise from its own facing (seen
  from above: west of north), `outer_right` the other way. With one in
  front of it facing across it, an **inner** corner the same way. Not
  where the block beside it on that side faces its own way, which
  carries its straight run on. A block whose neighbour isn't loaded
  keeps its corner.
- The engine sets it as the block is placed, whenever a neighbour
  changes, and when a chunk loads, as it does connections. A `corners`
  property goes alone, as a `connections` one does, and a block has at
  most one.

### Conduits

A wire, pipe or tube is a block with a `conduit`: it carries one kind of
network, and the conduits joined to each other form a network.

```json5
// blocks/wire.json5
{
  name: "{metal} Wire",
  properties: {
    metal: { materials: "#metal", default: "copper" },
    connect: { connections: true },
  },
  conduit: {
    network: "electric",                     // networks/electric.json5
    capacity: 0,                             // holds nothing
    // 4000 for each unit of its metal's conductivity.
    throughput: { base: 4000, stat: "conductivity", materials: { metal: 1 } },
  },
  // ...model, parts and textures as for any block
}
```

- **`network`** is a [network kind](#networks), a reference like any
  other.
- **`group`**, optional, keeps conduits of the same kind apart: two
  conduits join only if both have the same group or neither has one. It
  can use `{property}`, filled with the state's value (a material's id),
  so one cable file with a `color` property and `group: "{color}"` gives
  cables of each colour that run side by side without joining.
- **`capacity`** is what one of it holds and **`throughput`** what it
  passes on a second, both in its network's solver's units (the base
  game's pipes: blocks of fluid; wires: energy; tubes: items). Each is an
  [attribute](#hardness-weight-and-stats), so it can come from the block's
  materials' stats. A network's capacity is the sum of its conduits'.
- **`max_temperature`**, for a conduit of a fluid network, is the hottest
  fluid it carries, in kelvin, an attribute too. Left out, any (see
  [Fluid networks](#fluid-networks)).
- **`spans`**, optional, makes it a pole that holds
  [cables](#cables) to others like it. Only on a network whose solver is
  `energy`.

A network follows the connection properties: two conduits are on the same
network when their sides facing each other are both joined. A conduit's
joined side facing any other block is a port on the network (a machine's
face). Conduits in a chunk that unloads stay on their networks,
remembered, and are saved with the world, so a line between two loaded
places keeps running through what isn't loaded; machines in an unloaded
chunk take no part. A network with a joined side facing a chunk whose
conduits aren't known (never loaded) is frozen, as it may go on out
there: its solver skips it until the chunk loads. A conduit joins a block that isn't a conduit only
on a face where that block has a [port](#machines) of its kind.

Every conduit has a [block entity](#block-entities), which keeps which of
its faces are blocked: a [wrench](#items) closes a face, and a blocked
face is never joined, from either side, whatever is next to it. So two
pipes side by side can be kept apart, and a wire kept off a machine's
face. The block doesn't have to ask for the block entity.

#### Cables

A conduit with `spans` holds cables strung through the air to others of its
network kind and `group` that have `spans` too. A cable joins the two as if
they touched.

```json5
conduit: {
  network: "electric",
  capacity: 0,
  throughput: { base: 16000, stat: "conductivity", materials: { metal: 1 } },
  spans: {
    reach: 24,
    most: 6,
    at: [0.5, 0.9, 0.5],
    texture: { texture: "wire", materials: { metal: "{metal}" } },
  },
},
```

- **`reach`** is how long a cable may be, in blocks, 2 to 64. Between two
  poles that differ, the shorter counts.
- **`most`** is how many cables it holds, 1 to 16 (6 left out).
- **`at`** is where they hang from, in blocks within its own (its middle,
  left out).
- **`thickness`**, in blocks (0.0625 left out), and **`sag`**, how far down
  a cable's middle hangs as a part of its length (0.05 left out), are how
  they look, with **`texture`**, whose average color they are. It's named as
  the block's own textures are, and may be one the block doesn't show. A cable
  between two poles that differ looks halfway between them.

One placed is strung to the nearest pole of each line in reach that it
isn't on yet. Poles on top of each other are a mast: the cables hang
from its top, moving up as it grows. A [wrench](#items) used on one pole and
then on another strings a cable between them, or takes down the one there
is. A full, opaque block in the way of a new cable stops it, not a slab, glass
or leaves; one put there later doesn't cut it. Cables are saved with the planet's conduits, so a
line carries on through land that isn't loaded, and go with their poles.

### Conditions

A `when` gives each property it cares about one of:

- a value, or a list of values any of which match: `"x"`, `["x", "z"]`;
- for a material property, a material (`"granite"`), `"#tag"` for any
  material with that tag, or `"none"`;
- for a [property of `fluids`](#fluid-properties), a fluid or `"#tag"`;
- `{ not: … }` with any of those, for every other value.

Each value must match something the property can be.

### Matching blocks and items

Wherever a file says which blocks or items something takes (a plant's
`support`, a part's `next`, an item port's `filter`, a recipe's item
inputs), it writes a **matcher**, the same way everywhere:

- `"stone"`: a block or item, in all its states; `"#rock"`: every one
  with that [tag](#ids-and-references).
- `["stone", "#soil"]`: any of a list of matchers.
- `{ not: "stone" }`: anything the matcher inside doesn't match (air
  too, for blocks).
- `{ block: "soil", when: { soil: "dirt" } }` (`item` in place of
  `block` for items): the states `block` matches whose properties match
  `when` (see [Conditions](#conditions)). `block` can be any matcher,
  and left out it's every block: `{ when: { wood: "oak" } }` is anything
  of oak. A block or item `block` matches that lacks a property `when`
  names, or all the values it asks for, is passed by, and values in a
  list or a `not` that one hasn't got are left out for it; a value none
  of them has is an error.
- `materials: "#metal"`, on its own or beside `block` and `when` (a
  material, a tag or a list of them): only states with a material
  property that's one of them, whatever it's called.

A matcher that matches nothing, or names a block, item, tag or material
that isn't there, is an error naming it. Scripts match blocks and items
the same way, with `block:is(matcher)` and `world.item_is(item,
matcher)` (see `docs/scripting.md`); there, a block, item or tag no mod
has just doesn't match, so a script can ask about another mod's.

### Support

A plant says what it must stand on with `support`: a
[matcher](#matching-blocks-and-items), such as a list of blocks, each in
all its states or, with a `when`, only those that match.

```json5
// blocks/tuft.json5 (in part): on dirt or loam, grassy or bare, and on
// any soil under grass, but not on bare sand.
support: [
  { block: "soil", when: { soil: ["dirt", "loam"] } },
  { block: "soil", when: { turf: "fern_grass" } },
],

// blocks/mushroom.json5 (in part): on dirt or loam, any stone or
// mossy stone.
support: [
  { block: "soil", when: { soil: ["dirt", "loam"] } },
  { block: "stone" },
  { block: "mossy_stone" },
],
```

An object with `side`, `blocks` or `solid` is a rule; any other object
is a matcher. A rule rests a block on another side, or on anything solid
there:

```json5
// A block hung on the face it was placed against (its `on`, set from
// the face clicked), on any block whose face toward it is solid.
support: { side: "{on}", solid: true },
```

- **`side`**: the side it rests on: `"down"` (the default, and what a
  matcher on its own means), another direction, or `"{property}"` for a property
  whose values are all directions.
- **`blocks`**: the blocks that hold it there, a matcher, or
  **`solid: true`** for any block that covers its face toward it
  (stone, planks, a slab's full side; not air, a plant, a wire or a
  pipe). Give one or the other.

For a matcher or a rule:

- A player can place it only against what holds it; anywhere else the
  click does nothing, and uses nothing up. Placed into a plant from the
  plant's side, where the side that face gives it holds nothing, it's
  placed as though on top of what the plant stands on.
- When the block on the side it rests on stops holding it (it's broken,
  or replaced, by anyone: a player, a script, flowing fluid), it breaks,
  on the same frame, and so does anything resting on it in turn. A
  player who mines that block in survival gets its item too, if it
  fits, and a script's `block:destroy({ drops = true })` leaves it lying
  there; broken any other way, it gives nothing, unless it says
  `drops_unsupported`, below. A block a script or a
  scenario's `fill` puts where it can't rest breaks the same way, once
  the commands of that frame have run (so a later `fill` on the same
  frame can still give it something to rest on); `fill` says how many
  of the blocks it put had nothing to rest on (not those resting on
  what it replaced). A wire filled into the air breaks so, and leaves
  no network.
- It isn't checked while the block it rests on is in a chunk that isn't
  loaded, or is one no loaded mod defines, nor when chunks load: terrain
  only grows plants where they stand.
- With **`drops_unsupported: true`** beside its `support`, what it
  [`drops`](#drops) is left lying where it was when it loses its support.
  A survival player who mined what it rested on takes that along instead,
  and only what doesn't fit is left lying. Nothing's left when a creative
  player did, nor when it's built over. For what's worth going back for,
  such as a lamp hung on a wall. (A block with something in it is always
  left lying, [with that in it](#taking-blocks-up-with-what-they-hold).)

A block without `support` stands anywhere, in mid-air too.

### Tools

Players mine by hitting blocks. Each hit takes some of the block's
[hardness](#hardness-weight-and-stats) off it, and the block breaks once
it's all gone. The damage stays when they stop: it's saved with the world
and every player sees it, as [cracks](#cracks), until the block
[mends](#mending). Holding the button hits
as often as the tool in hand can, and clicking is the same hits made one at
a time, so a block takes as many either way. Each half of a voxel of two
(a [double slab](#halves)) is damaged on its own.

A block that needs a tool takes damage only from one of that kind, of its
level or more: a hand, another tool or too low a level does nothing at
all. One that needs none breaks by hand or with anything held, each hit
taking what the player's [`hand`](#players) does (0.125) off its hardness.
(A creative player breaks any block at once.)

A block with **`mineable: false`** can't be mined at all, whatever's in
hand, nor in creative: only a script, a server command (`fill`) or the
block itself takes it away. (One with `support` still breaks when that's
mined, and a `replaceable` one can be built over.) A script's `on_hit`
isn't asked about it.

Which tool a block needs comes from what it's made of:

- The **kind** is its main material's [`tool`](#materials): the one that
  counts most in its `hardness` mix (the first property's, if two count the
  same). If that has no `tool`, it breaks by hand.
- The **level** is the highest that any material in its `hardness` mix asks
  for of the same kind: stone holding an ore that needs a level 2 pickaxe
  needs one, though the rock needs only level 0.
- A block whose hardness is a number has no main material. **`made_of`**
  names one: it gives the block its tool, and its [sounds](#sounds) where
  it names none. It can also name another than the mix's main one,
  `{property}` for that property's material, or `#tag` for any material
  with the tag, where a block doesn't keep which it was made with: a crate
  made of any wood is `made_of: "#wood"`. Those must all need the same kind
  of tool.
- **`tool`** on the block is over all that: its `kind`, its `level` or
  both. `kind: "hand"` makes a block break by hand whatever it's made of.

```json5
// blocks/stone.json5: a pickaxe, as its rock says (as much counts of the
// ore); the level is the rock's or the ore's, whichever is higher.
hardness: { materials: { rock: 1, ore: 1 } },
made_of: "{rock}",

// blocks/pump.json5: a machine, mined as iron is.
hardness: 2,
made_of: "iron",

// A vault that needs a better pickaxe than its iron does.
hardness: 6,
made_of: "iron",
tool: { level: 2 },
```

Slabs and stairs cut from a block need the same tool. A block that no
item can mine (no tool of the kind has the level) is an error, so nothing
in the game is unbreakable by mistake.

Hitting a block with what can't damage it makes the sound that
[`plays: ["blocked"]`](#sounds-1), and says what the block needs under the
crosshair. Scripts can change what any hit does: see `on_hit` in
[scripting.md](scripting.md#hits).

In survival, **Auto switch** under Settings → Controls defaults to **Tools
Only**. It can switch tools when the player holds a tool that can't damage
the block. **Always** also switches from an empty hand or another item.
**Never** leaves the choice to the player.

The first tool on the hotbar from the left that can damage the block makes
that hit. A [venting](#tools-that-heat-up) tool is picked only if no other
can. The choice uses the same kind and level checks for every mod's tools
and doesn't consider what scripts do to hits. The tool stays selected.
If the item in hand already does damage, however slowly, it stays in hand.

What damage a block has goes with it: it's gone once the block breaks or
another takes its place, and stays as the same block's properties change
(a pipe joining another).

#### Mending

A damaged block that's left alone mends by itself, its cracks drawing back
until it's whole, on a [planet](#planets) that says how:

```json5
// planets/home.json5
mending: { delay: 10, time: 60 },
```

- **`delay`**: how many seconds after its last hit a block starts to, from
  1 to 86400 (a day).
- **`time`**: how many seconds one that was about to break then takes to be
  whole, over 0 and up to 86400. A block half as damaged takes half as long.

On a planet without `mending`, damage lasts until the block breaks.

Mining steadily never loses anything to it. The delay counts from when the
player who hit the block could hit again: later for a tool with a long
`interval`, or one that the hit [overheats](#tools-that-heat-up), which has
to vent (heat a script adds as it's hit isn't counted). A hit that would
break the block, but for the player having no room for what it gives or a
script keeping its tree up, puts mending off as well. A hit with something
that can't damage the block doesn't. When several players hit a block, the
latest of their times counts.

Blocks mend by the world's time, so they go on while their chunk isn't
loaded, or while everyone's on another planet, and stop while the game is
paused. Moving the time on with the `time` command mends them as much as
waiting would have. A chunk that loads starts the delay again from when it
was saved. Scripts read how damaged a block is now with `block.damage`, and
`block:set_damage` starts the delay as a hit does.

### Sounds

`sounds` says what a block sounds like when it's broken, placed, hit
(by each hit that damages it) and walked on, each a
[sound](#sounds-1). `all` is any it doesn't name:

```json5
// blocks/glass.json5: rings as it breaks, otherwise sounds like stone.
sounds: { all: "stone", break: "glass" },
```

A material can have `sounds` too, in the same shape: a block takes
what it leaves out from its materials, its `made_of` first and then in
the order of its material properties (the first that has one), so every log, plank and stair of a
wood sounds like the wood. A block with neither is silent. Everyone in
range hears what happens to a block, whoever did it, from where it
happened; each player's footsteps sound like what they walk on, every
1.8 blocks, and not while they fly.

### Particles it breaks into

`particles` names the [particle effects](#particles) that come off a
block when it's broken, and off the face that's hit with each hit that
damages it:

```json5
// blocks/mushroom.json5: a cloud of spores, and bits of it when hit.
particles: { break: "spores" },
```

A material can have `particles` too, which a block takes what it leaves
out from as it does `sounds`. A block with neither throws bits coloured by
its texture; so does an effect without `colors`, in its own way. An
effect with a `spread` of 0 comes from the middle of the block or face,
and one of about 0.5 from all of it.

### Particles it gives off

`gives_off` is a [particle effect](#particles) that comes off a block
over and over, for as long as it's there, such as smoke. A variant's
replaces the block's, so only some states need give any off:

```json5
// blocks/combustion_generator.json5: smoke from its top while it burns.
variants: [
  { when: { lit: "true" }, gives_off: { particles: "smoke", every: 0.3, at: [0.5, 1.05, 0.5] } },
],
```

- **`every`**: seconds between one burst and the next, 0.05 to 60. Blocks
  beside each other take turns.
- **`at`**: where the middle of each burst is, in blocks from the
  block's low corner as in its model, each -1 to 2. It turns with the
  block's `rotate`. The default is the block's middle, `[0.5, 0.5, 0.5]`:
  inside a full block, where they're hidden until they fly out.
- **`air_only`** requires the burst centre to be in a loaded voxel with
  no block or fluid. For example, `at: [0.5, -0.12, 0.5], air_only: true`
  sheds leaves only under exposed branches. Leave it off for effects that
  start in the block itself.

It's only for show, so each player sees their own: only the 64 nearest
blocks within 32 blocks of a player give any off, and fewer if theirs
would come to more than 1000 particles at once, or while there are that
many of any kind about. One gives none off while
an opaque block covers where they start. A fluid can't have `gives_off`.

### The block's item

Every block gets an item with the same id. The item has the block's
material properties (and any property with `item: true`), and places the
block with those values and the rest at their defaults: there's an Oak
Log and a Birch Log item, but no item per axis. Set `item: false` on a
property to leave it out, or on the block to have no item at all.

The item is as hard and as heavy as the block state it places. To change
the item (its name, icon, variants, uniqueness, hardness, weight or
stats), add an item file with the same name: what it leaves out comes
from the block. It can't add properties or a `block`. Its `tags` are
added to the block's.

### Drops

Mining a block in survival gives its own item, unless it lists
**`drops`**: what it gives instead, each an item output with a chance,
in the states a `when` matches.

```json5
// blocks/leaves.json5 (in part): themselves when cut with an axe, and a
// stick of their wood one time in twenty.
drops: [
  { item: "leaves", properties: { wood: "{wood}" }, tool: { kind: "axe" } },
  { item: "stick", properties: { wood: "{wood}" }, chance: 0.05 },
],
```

- **`item`**: the item's id, with **`properties`** its property values
  (the rest at their defaults). `"{property}"` is the broken block's
  value of that property, so leaves of any wood drop that wood's stick.
- **`count`**: how many, a number (default 1) or `[min, max]` for any
  number between them, as likely; at most 100. A range's least can be 0.
- **`chance`**: how likely, over 0 and at most 1 (the default, always).
  Each drop is rolled on its own.
- **`when`**: the block's states it drops from (see
  [Conditions](#conditions)); left out, all of them.
- **`tool`**: `{ kind: "shears", level: 1 }` drops it only when the block
  is mined with a [tool](#tools) of that kind in hand, of that level or
  more (default 0): a comb of honey for a knife, ice whole for a fine
  enough pickaxe. Without either `tool` or `unless_tool`, it drops
  however the block breaks. It says
  only what's given: what tool the block needs is its own `tool`. Naming
  one no item is is an error. When it's the block's own item that takes a
  tool, a survival player who looks at the block without that tool in hand
  is told so under its name: "Only kept with an axe", or "a better axe" with
  one in hand that isn't of its level. Listed for several kinds of tool, it
  names the first.
- **`unless_tool`**: the same kind and minimum level as `tool`, but skips
  the drop when the tool matches. Use only one per drop. For example,
  sticks with `unless_tool: { kind: "axe" }` and a shrub with
  `tool: { kind: "axe" }` give sticks by hand and just the shrub with an axe.
  A broken tool counts as an empty hand.

`drops: []` gives nothing. What a block drops goes into the miner's
inventory, all of it or, if it's too heavy to carry, none, and the
block isn't broken. One that [keeps what it holds](#taking-blocks-up-with-what-they-hold)
and is too heavy can't be hit at all, and the player is told why. A plant broken with what it rests on gives its
drops the same way. A shaped block (a slab) drops its own item, not its
block's drops. Drops are only for survival: creative gives nothing.

### Block entities

A block with `block_entity` gives each of its voxels data of its own,
beyond its state, saved with its chunk: what a machine stores, or a
script's table. Placing the block makes a new one; changing only its
state (a furnace turning lit) keeps it; replacing the block removes it, and
breaking it gives it to the block's item (below).

```json5
{
  name: "Counter",
  model: "cube",
  textures: { all: "lamp" },
  block_entity: {
    // Plain data a new one starts with: numbers, strings, booleans,
    // and lists and tables of them. Optional.
    data: { count: 0, label: "start" },
  },
}
```

Set `block_entity: { script_placeable: true }` to allow a script to
create this block with `block:set`, for example when a hoe tills dirt.
It starts with fresh parts. A script still cannot overwrite an existing
block entity this way. Only opt in for blocks safe to create for free.

`block_entity: {}` gives the block one with no data of its own (or an
empty table, for a block with a [script](#scripts)). Features of the
game (machines, conduits, scripts) add their own parts to the block
entities of the blocks they apply to.

#### Taking blocks up with what they hold

A block broken into its own item keeps what its block entity held in that
item, and placing the item puts it all back: a crate its items, a furnace
its fuel, the fire burning in it and a half-done smelt, a tank its fluid, a
battery its charge, a scripted block its `data`, a machine its sides as set
with a [wrench](#items). Nothing has to ask for it.
It's so for whatever breaks the block and leaves its item: mining in
survival, a script's `block:destroy({ drops = true })`.

- The first of the block's [`drops`](#drops) whose item places the same
  block takes it. A block whose drops have none such loses it instead: what
  its slots held is left lying there, and the rest is gone. The same goes for
  one something else replaces.
- One that breaks because its [support](#support) went is left lying there
  with what it held in it.
- In creative, where breaking a block gives nothing, one with something in
  it is still taken up.
- An item with something in it is an entry of its own, never one of a
  stack, and shows what's in it when it's pointed at. One whose block had
  nothing beyond what a new one has is a plain item, and stacks.
- It weighs what's in it too, all the way down. A block that would be too
  heavy to carry with what it holds can't be mined at all: a hit does no
  damage, doesn't wear the tool and says how heavy it is.
- It's never used up as an ingredient, as fuel or by a recipe, nor eaten,
  and doesn't disappear when it lies in the world. A script's
  `player:take` leaves it.
- A crate in a crate in a crate is as deep as they go: see a machine's
  [`nesting`](#machines).
- What belongs to where a block stands rather than to the block stays
  behind: a pipe's share of its network's fluid (which goes back to the
  network or spills), the faces of a wire, pipe or tube that a wrench
  blocked, a gravestone's items. (An [item put down](#items-put-down) is
  given on its own.)

### Chunk loaders

A block with `loads_chunks` keeps the chunks around it loaded and
running (light, fluid, networks, machines, scripts) while nobody is
near, so a far base keeps working. What it loads isn't drawn unless a
player is near enough to see it.

```json5
{
  name: "Chunk Loader",
  model: "cube",
  textures: { all: "chunk_loader" },
  // Chunks from its own: within `radius` sideways (a circle, as a
  // player's area is) and up and down; 0 to 4. 1 is its own chunk, the
  // four beside it and those above and below them.
  loads_chunks: { radius: 1 },
}
```

A [machine](#machines) can load chunks only while it works, with
**`while_active: true`**. It needs an `active_state`, which shows players
that it loads, and something that makes it work: `energy.use`, for power;
`energy.use` and `burns` together, for fuel (`burns` alone stops once its
buffer is full); a script that sets it active; or `recipes`, though one
stuck without energy, or room for what it makes, isn't working.

```json5
loads_chunks: { radius: 2, while_active: true },
machine: {
  ports: [{ faces: ["down"], network: "electric", role: "consume" }],
  energy: { capacity: 200, max_in: 200, use: 200 },  // 200 W
  active_state: { lit: "true" },
},
```

Ten seconds after it stops, it lets go of every chunk but its own: they
stop running, and unload as chunks do that a player leaves. Its own stays
loaded and running, so it starts again when it's fed, and loads the rest
once it's worked for ten seconds. Working and stopping count against each
other, so power that flickers keeps the chunks loaded, and too little
power, working it now and then, doesn't. What feeds it with nobody near
has to be in its own chunk, or loaded some other way: a generator in the
next chunk along stops with the rest.

It gets a block entity, and the world remembers where it is (see
`loaders.json5` in `docs/world-format.md`), so its chunks load when the
world starts. A world has at most 16 that load; one placed past that is
placed, but doesn't load. An idle one counts too. A shape can't be made of
it.

### Gravestones

A block with `grave: true` is a gravestone: a planet that names it in its
[`grave`](#planets) puts one where a survival player dies, on the
ground nearest the spot, holding everything they carried: their
inventory, with what their crafting queue had taken, fluid containers'
fluid and unique items' data. They're told where it is, by its name in
lower case, and it's marked with its name on their map and in the world
until it's empty. Anyone can use it (right click, without Shift) to take back
as much as they can carry; once it's empty, it's gone. It has to be
[`mineable: false`](#tools), and can't have `support` or be
`replaceable`: it would lose what it holds.

```json5
{
  name: "Gravestone",
  model: "gravestone",
  textures: { all: "gravestone" },
  grave: true,
  fluid_room: 1,
  mineable: false,
  // Only dying makes one.
  item: false,
}
```

It gets a block entity, which keeps what it holds. A shape can't be
made of it. With [`fluid_room: 1`](#room-for-fluid) it keeps all the fluid
where it lands. Emptying it leaves that fluid behind. Fluids in a grave
still react, but the block they would make can't replace the grave.

### Items put down

A block with `laid_item: true` is an item lying where a player put it down:
Shift and right click with any item that places no block puts it in the
block the player's rules name in their [`lays`](#players). There's one such
block for every item, other mods' too.

```json5
{
  name: "Item",
  model: "laid_item",        // no faces: the item is drawn there
  laid_item: true,
  // Putting an item down is what places it.
  item: false,
  hardness: 0.1,
  weight: 0.01,               // the item weighs its own besides
  fluid_room: 1,
  support: { solid: true },
  sounds: { all: "drop", break: "pickup" },
}
```

The item is drawn from its own picture, lying flat at the bottom of the
voxel, a block across and a pixel thick, its top away from who put it down,
over the block's own look if it has one. What the player looks at is named
as the item, and it gives off the [light](#items) it does in hand.

It's the very item that was in hand, with its wear, fluid and data, and
breaking the block gives it back so, in creative too, with whatever the block
`drops` besides. In creative, one the player carries none of is laid all the
same. One too heavy for whoever breaks it stays, as a
[block with something in it](#taking-blocks-up-with-what-they-hold) does. If
the block goes any other way (it loses its [support](#support), or a script
destroys it), the item is left lying there as a dropped one.

It goes where the block can be placed: with the `support` above, on solid
ground. Shift and right click keeps doing what it does with a wrench on a
machine with [ports for items or fluid](#machines) or on a wire, pipe or
tube, and with a
[fluid container](#items) on fluid or beside it, or on a block that's used by
right click (a machine with a screen, or one whose script has `on_use`). It
uses an item with a script on such a block too, or on one that's
[read](#clues) for a clue, and anywhere one that says it
[`uses_shift`](#items). Where an item lies already it does nothing.

It gets a block entity, which keeps the item, and must be `item: false`. A
shape can't be made of it. Its script, if it has one, runs `on_placed` and
`on_broken` as any block's does, and reads what lies there with
`block:laid_item()`.

### Respawn points

A block with `respawn: true` is a bed: using it (right click, without
Shift) makes it the player's respawn point, saved with the player. When
they die, they come back on top of it, as long as it's still there
(checked once its chunk has loaded); if it's gone, they come back where
new players start, and forget it.

The server checks the final standing position. A bed with submerged eyes
or a draining breathing reserve stays bound, but the player tries the local
start instead. A stat marked `breath: true` is a breathing reserve. Its
own rate plus current atmosphere and contact effects must be nonnegative.
A contact that empties the reserve also rules that spot out.

If the local start is unsafe, the first planet in load order marked
`respawn_refuge: true` offers its start. Without a marked refuge the
world's starting planet serves that role. The server checks the destination
too. If no safe start is available, the player can retry from the death
screen when conditions change. Ordinary travel does not trigger a rescue.

```json5
{
  name: "Bedroll",
  model: "bedroll",
  textures: { all: "bedroll" },
  respawn: true,
}
```

A shape can't be made of it.

### Ships

A ship is built of ordinary blocks on a launch pad. Three fields make the
blocks it needs, and each planet says [where it is](#where-ships-go) for
them. The pad and its controls stay behind when a ship leaves.

**`launch_pad`** makes a block a pad. A level rectangle of it is one pad,
and a ship is built in the space over it:

```json5
launch_pad: {
  max_size: 16,     // the most blocks long and wide a pad can be, 1 to 32
  height: 16,       // how many blocks high a ship on it can be, 1 to 32
  // The colours the ship is outlined in: around its outside, and, seen
  // through walls, around what's wrong with it.
  outline: { ship: "#7fe0ff", problem: "#ff6a4a" },
},
```

**`launch_control: true`** makes a block a pad's controls: using it (right
click) opens the ship's screen. It works on the pad it touches, corners too,
so it can stand on the ground beside a pad that's sunk in or lies on it.
Touching two pads, it's the nearer one's. The pad itself opens
nothing, so blocks are placed on it like on any other, and one block of
controls does for a whole pad. They're never part of the ship. Neither pads
nor their controls have block entities.

**`ship`** gives a block a job on a ship, at least one of these:

```json5
ship: {
  seat: true,           // the seat the ship's flown from
  life_support: 1,      // how many travellers it keeps alive
  thruster: {
    lift: 150,          // the weight it lifts where `gravity` is 1
    burn: 0.01,         // blocks of fuel for each unit of weight and step
    fuel: "#rocket_fuel",  // the fluids it burns: ids, or `#tag`s
  },
},
```

`lift` and `burn` can come from the block's materials, as its `hardness`
can (`{ base: 50, stat: "hardness", materials: { metal: 1 } }`). A
`launch_pad` can't be a machine or have `ship`, a block with
`launch_control` can't be any of those, and none of the three works on a
block with [shapes](#shapes) or shares its voxel with a slab.

- **The ship** is every block in the pad's space joined face to face to
  its one seat. Blocks that can't be mined, fluids and what placing a
  block [replaces](#replaceable-blocks) never join. If a block outside the
  space is joined to it, the ship can't fly: take the block away, or build
  a bigger pad.
- **The cabin** is the air over the seat, so leave the block over it
  empty. The ship's own blocks have to close it in, inside the pad's
  space. A block closes the sides it covers: all six for a full block,
  glass too, and only its flat side for a slab. The pad isn't part of the
  ship, so it isn't a floor.
- **Weight** is each block's `weight`, what its machines' slots and tanks
  hold, items put down aboard, items in tubes and fluid in pipes.
  It also includes what the pilot and everyone standing in the cabin
  carry or wear, including packed contents and unfinished crafts.
- **Lift** is what its thrusters add up to, over the planet's `gravity`.
- **Fuel** is what its tanks hold of any fluid its thrusters burn. With
  several kinds of thruster, it burns their average, by lift.

The ship's screen says what's wrong in plain words, what the ship adds up
to, how to add fuel if it's short, and the fuel each planet takes. A ship
that couldn't come straight back is only warned about.

Use **Next planet** to choose a destination. Leave the landing field
blank for that planet's suggested site, or enter three whole numbers
(`x y z`, with spaces). Stay near the controls and press **Launch**.
The server loads the area and looks for room, then checks the ship and
its passengers again. Leave two empty blocks one above the other in the
cabin for the pilot. Mount wires and other supported blocks on the ship
itself so their supports travel with them. Items deliberately put down
on the ship go with it. Loose drops stay behind. If the check fails,
the ship and fuel stay put.

During lift-off the ship is between planets. Its machines, scheduled
ticks and shipments pause. The tanks pay for the trip once, rounded up
to a litre, in proportion to the fuel in each. Passengers who leave the game rejoin aboard. The ship lands
in the same orientation, machines resume and networks reconnect.

The outline goes round the outside of the ship. What's in a cabin that's
closed, or would be with the outlined gaps filled, lifts too but isn't
outlined, and nor is a block with no collision, such as a torch.

### Scripts

`script` names a [Luau script](scripting.md) whose hooks run for the
block: when it's used (right click), placed, broken, when a block next
to it changes, and on random ticks. `"lamp"` is this mod's
`scripts/lamp.luau`; `"other:lamp"` is another mod's.

```json5
// blocks/switch_lamp.json5
{
  name: "Switched Lamp",
  properties: { lit: { values: ["false", "true"] } },
  model: "cube",
  textures: { all: "lamp_off" },
  variants: [{ when: { lit: "true" }, textures: { all: "lamp" }, light: [15, 14, 12] }],
  block_entity: { data: { switched: 0 } },  // its script keeps a count here
  script: "switch_lamp",
}
```

A machine's script also runs on network ticks (`on_tick`) and when it
finishes a recipe, and moves energy, fluid and items through its
buffer, tanks and slots ([scripting.md](scripting.md#machines)).

A scripted block changes its state (`block:set_state { lit = true }`)
and the blocks next to it. Only a block with a `block_entity` keeps data
of its own (`block.data`) between calls. The block's item doesn't take
its script: give the item its own with an item file.

### Machines

A block with `machine` takes part in networks: conduits join it on its
*ports*, and it holds energy, fluid and items in its block entity (it
gets one without saying `block_entity`). The solvers of each network
move things between machines' ports; recipes and scripts decide what a
machine does with what it holds.

```json5
// blocks/oven.json5
{
  properties: {
    lit: ["false", "true"],
    facing: { values: ["north", "south", "east", "west"], place: "look" },
  },
  // ...model and textures as for any block
  machine: {
    facing: "facing",              // the property its front goes by
    ports: [
      { faces: ["back"], network: "electric", role: "consume" },
      { faces: ["up"], network: "item", role: "input", slots: "input" },
      { faces: ["down"], network: "item", role: "output", slots: "output" },
      { faces: ["left", "right"], network: "fluid", role: "input" },
    ],
    // Joules; rates are per second (watts).
    energy: { capacity: 20000, max_in: 400, max_out: 0 },
    // In blocks of fluid; `accepts` left out takes any fluid.
    tanks: { water: { capacity: 4, accepts: ["water"] } },
    // How many slots in each group.
    slots: { input: 1, output: 1 },
    // Its state while it works; the defaults when it stops.
    active_state: { lit: "true" },
    // What it sounds like while it works, looped.
    sound: "machine",
    // The recipes it runs, by tag (see Recipes).
    recipes: "baking",
  },
}
```

Every field is optional; `machine: {}` is a machine with nothing.

- **`ports`**: each is one or more **`faces`** on one **`network`** kind
  (a [network kind](#networks) reference), with a **`role`**. Faces are
  sides (`up`, `down`, `north`, `south`, `east`, `west`), which turn with
  the state's `rotate`, or sides relative to the way the machine faces
  (`front`, `back`, `left`, `right`): `front` is the side its
  **`facing`** property names, and `left` and `right` are the machine's
  own, looking out of its front (a machine facing up or down has west on
  its left). A port with relative faces needs the machine's `facing`:
  the name of a property whose values are all sides,
  `machine: { facing: "facing", ... }`. A face has at most one port of each network kind, and
  conduits of that kind join the machine there by default. These same
  ports are the choices in the [wrench](#items) panel. A player can put
  a declared item or fluid port on any number of faces or turn it off,
  independently for each network kind. Its slot group or tank and any
  item filter go with it. For several inputs or outputs the panel names
  the group or tank and the original face. A storage port also offers
  either direction alone. If a pipe network joins both an inlet and
  an outlet of the same tank on a customized layout, the tank acts
  as one store on that network. Energy ports and machines without item or
  fluid ports are unaffected.
- **Roles** say what a port does, and each solver takes its own (how
  items move is under [Networks](#networks)):
  - energy networks: `produce` (gives energy from the buffer: a
    generator), `consume` (takes energy into it: a lamp) and `store`
    (both, as the network has too much or too little: a battery). An
    energy port needs `energy`;
  - fluid and item networks: `input` (takes from the network), `output`
    (gives to it) and `store` (both: a tank, a crate). A fluid port fills
    or drains a **`tank`**, and an item port a slot group, named with
    **`slots`**; either can be left out when the machine has only one.
- **`energy`**: `capacity` (the most it holds), `max_in` and `max_out`
  (the most it takes and gives in a second, 0 if left out), in joules
  and watts. Two more rates, also 0 if left out, make and use energy:
  **`generate`**, what it makes on its own each second while its buffer
  has room (a creative generator), and **`use`**, what it uses up each
  second while it works: it works, and is in its `active_state`, while
  its buffer pays for that (a powered lamp; short of power, it's lit or
  dark [as a recipe machine is](#recipes)). Machines that do work
  for recipes or scripts leave `use` out and are made active by those.
  **`max_generate`**, also 0 if left out, is the most the machine's
  [script](scripting.md#machines) may make each second, for a generator
  whose output depends on its surroundings (the test mods' solar panel
  makes up to 60 W as the sky above it allows). Without it a script
  can't make energy.
- **`irrigation`** uses exactly one tank. `"collector"` and `"soil"`
  intercept the planet's rain fluid in open sky. Only new rain in a
  simulated chunk counts. Excess runs off. A `"sprinkler"` supplies
  surrounding soil on request from its script. See
  [tank methods](scripting.md#machines) for amounts in thousandths of
  a block. A plant whose downward support lists the soil shares the
  plot's status and watering target. For a watering can set
  `fluid_container: { capacity: 0.42, water_to: 0.07 }` on an item.
  It refills only from fluids accepted by some soil and pours only into
  tanks. A use on soil tops up to `water_to` blocks, bounded by supply
  and tank space. Ordinary buckets keep their usual behavior.
- **`tanks`**: each by name, with a **`capacity`** in blocks of fluid and
  the fluids it **`accepts`**: a fluid (a block with `fluid`), `#tag` for
  every fluid with that tag, or a list of them; left out, any. A tank
  holds one fluid at a time.
- **`slots`**: each group by name, with how many slots (1 to 256). A slot
  holds one kind up to 100 items or 100 weight, whichever comes first.
  Stone weighing 2 fits 50. A `unique` or overweight item fits alone.
  Existing stacks above the limit stay intact and accept no more until
  below it. In `{ count, size }`, `size` sets both limits from 1 to 10000.
  `slots: { items: { count: 4, size: 1000 } }`.
  `{ max_weight }` instead makes a group with no number of slots: it holds
  any items until they weigh that much together (1 to 10000), as the
  player's inventory does, each kind in one slot and each unique item in
  its own, `slots: { items: { max_weight: 900 } }`. A machine's recipes and
  fuel can't use such a group. (It stops at 1000 kinds, however light, so
  that a world's crates can always be saved and sent.) Slots a recipe takes its
  inputs from, or that hold what a machine burns, never take an item with
  [something in it](#taking-blocks-up-with-what-they-hold). A group or a tank can also
  have a **`label`**, what the machine's screen calls it, and a group
  **`storage: true`**, which says it only keeps items (not for slots the
  machine's recipes, fuel or charging use): tubes bring it what no machine
  on them uses, whatever its ports' roles, and on its screen the player can
  have tubes bring it only the kinds in it, or so many of each at most.
  What the player puts in by hand is up to them.
- **`nesting`**: how many containers deep its slots go, counting itself, 1
  to 3 (the default: a crate in a crate in a crate). A container is an item
  whose block has slots, whether or not there's anything in it, so 1 is a
  crate that takes no crates or furnaces, and 2 one that takes them with no
  others inside.
- **`active_state`**: property values, other than their defaults, the
  machine has while working, set by the engine and undone when it stops. Its
  other properties (`facing`) stay as they are. A pump or outlet works
  while it moves fluid.
- **`sound`**: a [sound](#sounds-1) it makes while it works, looped from
  where it is (see [Looped sounds](#looped-sounds)). It needs an
  `active_state`, which is how everyone sees it's working.
- **`recipes`**: makes it a recipe machine, running the
  [recipes](#recipes) with any of these tags: a tag, or a list of them
  (`["smelting", "baking"]`). The short forms take inputs from the slot
  group and tank called `input` and put outputs in those called
  `output`; the long form names its own, slot groups and tanks alike:
  `recipes: { tags: "combustion", inputs: ["fuel"], outputs: [] }` (a
  name that's both a slot group and a tank means both; `tags` is a tag
  or a list). A recipe machine uses energy for its recipes itself, so it
  has no `energy.use`. The long form can also change how it runs them,
  against what each recipe says: **`speed`** times as fast (over 0,
  default 1), for the same energy, sooner; and using **`energy`** times
  what it takes (at least 0, default 1). `recipes: { tags: "smelting",
  speed: 2, energy: 1.5 }` halves every recipe's time and uses half as
  much again. What a recipe makes stays the same, energy too.
  **`power`** is how many watts it uses while running a recipe that says
  nothing of energy, such as one made by hand (0 left out). With
  **`choose: true`** the player picks on its screen what it makes, among
  what they know how to make: it makes nothing else, takes in only what
  that needs, and tubes bring it up to **`ahead`** times what one takes
  (at least 1, default 1), so the next is ready as it finishes one and one
  input can't crowd out another. `recipes: { tags: "hand", choose: true,
  ahead: 8, power: 250 }` is a machine that makes anything the player can.
- **`filter`**, on an item port: the items it passes, a
  [matcher](#matching-blocks-and-items). An `input` with a filter takes
  only those from the network, and an `output` offers only those. Left
  out, any item passes. `filter: { materials: "#wood" }` takes planks
  and logs of every wood; `filter: ["planks", "#fuel"]` planks and
  anything tagged `fuel`.
- **`drill`** lets a [machine script](scripting.md#machines) call
  `m:drill()` once in `on_tick`. For example,
  `drill: { blocks: ["stone", "soil"], radius: 1, depth: 24, energy: 500, slots: "output" }`
  spends 500 joules to mine one block into `output` (omit `slots` for a
  single group). The buffer must hold at least one cut, costing at least
  1 joule. The script chooses how often to try and what to show.
  - `radius` (0–2) extends to each side, so 1 digs a 3×3 shaft.
    `depth` (1–32) counts layers below the machine. The shallowest reachable
    block goes first, north to south then west to east. No cursor is saved.
    Each attempt with enough energy costs one script step per voxel in
    the entire shaft.
  - `blocks` is a [matcher](#matching-blocks-and-items). Only mineable
    blocks without a script, block entity or custom drops qualify, and
    only states their own item places exactly. This includes placed
    blocks. The drill substitutes for the tool.
  - Each column needs clear air above its target. Fluid, two halves in
    one voxel, missing content, obstructing blocks and frozen or unloaded
    chunks stop that column. A drill leaves supports in place under
    anything resting on them and waits for missing neighbours. It skips
    dry `surface_detail` marks in its column, including a mark directly
    atop the target. Marks on the sides still protect their support. It never
    spends power on a blocked cut or cuts when the output has no room.
- **`emits`**, for creative and test machines: `{ item, slots }` keeps
  the slot group `slots` (left out, the only one) full of `item`, in its
  default state, out of nothing, so tubes can take it away. The base
  game's Creative Item Source emits planks.
- **`burns`**: `{ stat, slots, power, heat_stat }` burns items for energy, without a
  network: see [Burning fuel](#burning-fuel).

A machine broken into its own item [keeps what it
held](#taking-blocks-up-with-what-they-hold). One that isn't, or that's
replaced by another block, drops what its slots held as dropped items
where it was; what its tanks and energy buffer held is lost.

A machine with slots, tanks or `recipes` has a **screen**,
which opens when the player uses it (right click) and is laid out from
these fields: its slot groups (a recipe machine's inputs, its progress,
then its outputs and other groups; a group of more than four slots is
a square-ish grid, and one more than eight rows tall scrolls; one with a
`max_weight` is rows that are added as it fills, and scroll, under what it
holds of that weight; parts too
wide for the machine's half wrap onto more lines) and a bar per tank with
its numbers under it, each under its `label`
(`slots: { scrap: { count: 2, label: "Off cuts" } }`,
`tanks: { waste: { capacity: 4, label: "Dirty water" } }`), or left out,
its name with the first letter capitalised and spaces for `_`. Under them
are a line of its energy and, for a recipe machine, what it makes: a row
for each thing, of the recipes the player [knows](#recipes), which puts in
what it takes when it's clicked. A button takes everything out of an
output, or out of any slot group of a machine without recipes. At the
bottom is what the machine's script says it's doing
([`m:set_status`](scripting.md#machines)). The player's items go into a recipe machine's input
slot groups (only what one of the recipes it runs takes; see
[Recipes](#recipes)), or any group of another machine, and come out of
any slot. Dropped on a slot, they go into that slot's group first (any
group but a recipe machine's outputs), so a group no recipe names, which
a script reads, can be filled by hand.

#### Burning fuel

A machine with **`burns`** makes its own energy by burning items, its
fuel: those with the [stat](#hardness-weight-and-stats) its **`stat`**
names (or whose block has it) more than 0, the seconds one burns. The
base game's machines all burn `fuel`; another could burn a stat of its
own, such as `charge`, which those don't.

```json5
machine: {
  slots: { input: 1, fuel: 1, output: 1 },
  energy: { capacity: 500 },  // holds at least a network tick's share of `power`
  // Watts while fuel burns, from the slot group `slots` (left out, the only one).
  burns: { stat: "fuel", slots: "fuel", power: 500 },
  recipes: "smelting",
}
// and on what burns, `blocks/log.json5` or `items/charcoal.json5`:
stats: { fuel: 15 },
```

It takes fuel from the slot group one item at a time, and each, as it
burns, puts `power` watts into the machine's energy buffer for its
stat's seconds: a log of 15 seconds in a 500 W furnace makes 7.5 kJ.
From the buffer, its recipes use it, or its energy ports give it to a
network, as any machine's. It lights the next item only when it has a
use for the energy: a machine without `recipes` (a generator) while its
buffer has room, a recipe machine while its recipe needs energy, so a
furnace with nothing to smelt keeps its fuel. What's burning burns on
until it's out, but waits, keeping what's left, while the buffer hasn't
room for a tick's share, so nothing is made and lost. The fuel group
takes only fuel, and a player's items go into it after a recipe
machine's inputs, though fuel one of its recipes takes (a log in a
furnace) only when it's put on the fuel slot. The fuel group can't be
one its recipes take from or put in. The screen shows a bar of what's
left of the fuel burning. With no energy port it hides the internal
buffer. The recipe book lists fuel and electric versions separately,
using each machine's own speed and cost. A machine without `recipes` (or `energy.use`)
is in its `active_state` on the ticks it burns, not while its fuel
waits; a recipe machine while it runs a recipe. What's burning is saved
with the machine, and a machine off any network burns its fuel as it
catches up on time its chunk was unloaded.

A recipe can require a hotter fuel with `min_heat`, a whole number
(default 0) on a machine recipe that uses energy. Machines without
`burns` ignore it. A burner can set `heat_stat: "fuel_heat"` to read the
fuel's `stats.fuel_heat` as a whole number, rounding down. With this option
the recipe machine's only energy source must be its fuel. Incoming
power, automatic or scripted generation and energy outputs from recipes
would mix ungraded energy into the fire. Missing or
negative values give ordinary heat (0). For example, charcoal has
`stats: { fuel: 5, fuel_heat: 1 }` and metal smelting has `min_heat: 1`.
Two logs burn for 30 seconds directly, or make three charcoal worth
15 seconds in total. Smelting one ingot takes 12 seconds.

Starting and continuing a recipe both require enough heat. A cooler
fire and its stored energy wait while a hotter job runs, then resume
when needed for a cooler recipe. Changing the fuel in the slot affects
the next fire. A running recipe keeps its progress while it waits.

`burns` needs the machine's `energy`, a `power` of at least 20 (a watt a
network tick), the slot group to be there and some item to have the stat;
any of them missing is an error. The stat is one of an item's own `stats`,
not its `hardness` or `weight`.

Every number of `energy` and `tanks` is an [attribute](#hardness-weight-and-stats), so a machine of better metal
can hold more. Names of tanks and slot groups are lowercase letters,
digits and `_`. A port naming a network kind, tank or slot group that
doesn't exist, a role the network's solver doesn't take, two ports on
one face and network kind, an empty filter, or a filter or `emits` naming
an item or material that doesn't exist, is an error.

## Shapes

`shapes/<name>.json5`: a form blocks are cut into, such as a slab or
stairs. A shape names blocks, and each gets a block of the shape,
`<shape id>(<block id>)`, so a mod adding a rock gets its slabs and
stairs from another mod's shapes, and a mod adding stairs gets them in
every other mod's blocks, without either listing the other's:

```json5
// shapes/slab.json5
{
  name: "{block} Slab",              // `{block}` is the block's own name
  blocks: ["#cuttable"],             // ids, and `#tag`s for every block with the tag
  properties: {
    half: {
      values: ["bottom", "top"],
      place: { from: "nearest", values: { down: "bottom", up: "top" } },
    },
  },
  model: "slab_{half}",
  // How a block is cut into it: one into two, by hand, in half a second.
  recipe: { tags: "hand", takes: 1, makes: 2, time: 0.5 },
}

// blocks/planks.json5 (in part)
tags: ["cuttable"],
```

- **`blocks`** is an id or `#tag`, or a list of them. An id with no block
  is an error; a tag no block has picks none.
- The shaped block is its block's: its properties, textures, `light`,
  `glows`, `render`, hardness, stats, category and item, its name in the shape's
  `name`, and its block's variants that read only properties it keeps,
  for their textures, name, `light`, `glows` and `render`. It weighs what its block
  does times the share of its voxel its boxes fill, has that share of its
  block's `fuel` and any other stat a machine
  [burns](#burning-fuel) (so cutting planks makes no fuel), and leaves the rest
  of the voxel as room for fluid (see [Room for fluid](#room-for-fluid)):
  a slab is half a block, a stair three quarters (for a model of faces
  rather than boxes, the share its collision boxes fill).
- **`category`** lists its blocks under another category than their
  block's: the test mods' stone is natural, but its slabs are building.
- It has the shape's **`properties`**, beside the block's: plain values,
  [placement](#placement) and [corners](#corners), not materials, which
  come from the block. One of the block's properties that means nothing
  in a shape is left out with **`shaped: false`** (the test mods' rock
  keeps its rock, but not its ore):

  ```json5
  ore: { materials: "#ore", optional: true, shaped: false },
  ```

  A block's variant that changes its model or turns it (a log's `axis`)
  can't be kept, since the shape's model replaces it: that's an error
  until the properties the variant reads are `shaped: false`.

- Its look is the shape's **`model`**, **`rotate`** and **`variants`**,
  which can change its model and turn it as a block's do. A shape
  variant's `name` may use `{block}` too, the block's own `name` (not
  its variants'). The shape's
  models and rules are the shape's mod's; the textures and materials
  are the block's.
- **`recipe`** cuts each block into the shape, as a [recipe](#recipes)
  would: by whoever makes its `tags`, `takes` of the block (default 1)
  into `makes` of the shape's (default 1), in `time` seconds. Each
  material makes its own (oak planks make oak slabs), whatever the
  block's `shaped: false` properties. So a block another mod tags
  `cuttable` can be cut without a recipe of its own. It takes nothing but
  the block: for anything else (energy, say), or for one block to be cut
  another way, write a recipe file that gives the shaped block
  (`slab(planks)`). A file that makes it from the same block replaces the
  shape's recipe for the items it gives and the tags it shares; one with
  other tags, one that makes it from something else (a slab turned on its
  side) or only by `chance`, and a `hidden` one are more ways to make it. Left out, a shape's
  blocks have only the recipes files give them. The recipe's id is its block's
  (`defaria:slab(defaria:planks)[wood=defaria:sailwood]`), which is how an
  item `teaches` it: `teaches: ["slab(planks)"]`. If files replace it for
  every material, there's none with that id to teach: name the files.
  It's also how many pieces a recipe with [`shapes: true`](#recipes) works
  on.
- Only a plain block can be shaped: not a fluid, a conduit or a machine,
  not `replaceable`, and with no `block_entity`, `script`, `support`,
  `parts` or property the engine sets. Each block a shape can't be made
  from is an error, and the shape is still made from the others. Shapes
  aren't made from shapes: a shaped block has no tags, and naming one in
  `blocks` is an error.
- A shape's models are best [made of boxes](#models-made-of-boxes), so
  they line up with whole blocks and with each other however they turn.

The base game and the test mods have the same three: `slab` and
`vertical_slab` (each half a [half](#halves), so two share a voxel) and
`stairs`, which turn [corners](#corners), all made from the blocks tagged
`cuttable` (in the base game, its rock, planks, cobbled and smooth stone, bricks, thatch and wool).

## Items

`items/<name>.json5`.

```json5
{
  name: "{head} Pickaxe",   // defaults to the id, e.g. "Pickaxe"
  description: "Breaks rock.",  // optional: shown under the name
  properties: {
    head: { materials: "#metal", default: "iron" },
    handle: { materials: "#wood", default: "oak" },
  },
  // The icon.
  texture: { texture: "pickaxe", materials: { head: "{head}", handle: "{handle}" } },
  variants: [],          // optional: other names and icons (see below)
  unique: true,          // each one its own entry; default false
  data: { uses: 0 },     // optional, unique items only: what each copy starts with (see below)
  block: "stone",        // optional: the block it places
  // As for blocks: a number, or a base times its materials' average.
  hardness: { materials: { head: 3, handle: 1 } },
  // About a block of its materials, head to handle 1 to 3.
  weight: { base: 1, materials: { head: 1, handle: 3 } },
  stats: { fuel: 15 },   // other numbers, by name
  action: "wrench",      // optional: what using it (right click) does
  flip_in_hand: false,   // optional: its icon turned over in hand (see below)
  upright_in_hand: false, // optional: its icon as it's drawn in hand (see below)
  script: "pickaxe",      // optional: its `on_use` runs when it's used
  uses_shift: false,     // optional: Shift is its script's too (see below)
  place_on_fluid: true,            // optional: aim at the surface when placing
  fluid_container: { capacity: 1 },  // optional: it holds fluid (a bucket)
  // optional: it's a tool (see below)
  tool: { kind: "pickaxe", damage: { materials: { head: 1 } }, level: 1 },
  food: { feeds: { hunger: 30 }, time: 1.5 },  // optional: it's eaten
  wear: { slots: ["head"], light: [4, 9, 6] },  // optional: it's worn
  sounds: { break: "shatter" },  // optional: sounds of its own (see below)
  tags: ["tool"],        // optional: groups it's in (see below)
}
```

`description` says what it's for, under the name in its tooltip (and
under its property values), with `{property}` filled in as in `name`.
A block's item has its block's description unless it has its own.

`tags` put the item in groups, which [recipe](#recipes) inputs
(`{ item: "#fuel" }`) and item ports' [filters](#machines)
(`filter: "#fuel"`) take items by, as every
[matcher](#matching-blocks-and-items) does, so another mod's fuel burns
in this mod's generator by being tagged `fuel`. A block's item has its block's tags as well as its own.
Scripts read them from `world.item_def(id).tags`.

`action` gives the item something built in to do when it's used:

- `"wrench"`: on a pole, strings or takes down [cables](#cables) (with
  Shift, it does what follows). On any other [conduit](#conduits), blocks the face aimed at, or
  opens it if it's blocked. On one of the conduit's arms, that's the side
  the arm reaches; on its core, the face clicked. (An arm is a part that
  [reaches](#parts) a side: one whose `when` needs that connection
  side joined, bends included.) A blocked face has no
  arm, so it's opened again from the core's face there, or from the face
  of the block next to it (a machine's port); aimed at that face while the
  conduit is joined to it, it blocks the conduit's face, so a joint with
  no arm to click (a wire lying on the machine) can be parted too. It
  places nothing, and
  while it's in hand right click on any block is its own: it doesn't
  open machines' inventory screens or use scripted blocks. With Shift, on
  what's neither a conduit nor a machine with sides to set, it's
  [put down](#items-put-down). Sneak and
  use (Shift + right-click by default) on a machine with item or fluid
  ports opens its six sides. The face aimed at is highlighted. In takes
  from the line, Out gives to it, Both keeps storage behaviour, and Off
  disconnects it. Changes take effect as you click. Reset all sides
  restores the mod's layout. A blocked conduit face stays blocked until
  you open it with the wrench.

`hardness`, `weight` and `stats` work as they do for
[blocks](#hardness-weight-and-stats), with the item's own properties;
weight is what one of the item weighs ([weight scale](#weight)). Left out, hardness
and weight are those of the block state the item places, or 0 for an
item that places none. An item has the stats of the block state it
places as well as its own, its own winning where both have one.

Set **`extended_light: true`** alongside an item's own `light` to extend
its [visual reach](#blocks) in hand or when laid down. With no item
`light`, the hand inherits both settings from the placed state.

**`light`** is the light it gives off in a player's hand: red, green and
blue, 0 to 15 each, as a block's [`light`](#blocks). Left out, that of the
block it places: a lantern that places nothing needs its own, and a lamp
that should be dimmer carried than placed can have one.

**`flip_in_hand`** turns the icon over when the item is drawn in a
player's hand. The hand holds an icon by its bottom left corner, with its
right side to the front, so a tool drawn with its handle in that corner
and its working edge on the left, as the base game's axe is, would be held
back to front. `true` turns it over along the line from its bottom left
corner to its top right, so the edge leads. It changes nothing else: not
the icon in the inventory, nor the item lying in the world, nor one drawn
as its block.

**`upright_in_hand`** says the icon stands in the hand as it's drawn, held
by the bottom of it, as a torch is, or lying on it if it's too wide to
close a hand round, as a bucket is. Without it the hand holds the icon by
its bottom left corner, tipped so the line to its top right stands up. An
item that places a block, such as a plant, is held upright unless this is
`false`; any other only if it's `true`. With `flip_in_hand` too, an upright
icon is turned over left to right.

**`uses_shift`** is for an item whose script does something else with Shift
held (`player.sneaking`). Shift and right click [puts down](#items-put-down)
an item that places no block, wherever it can lie, before its `on_use`;
with `true` it's never put down so, and the script gets the click.

`food` makes it something to eat. Right click with it in hand, held for
`time` seconds (default 1.5), eats one: it's taken from the inventory,
and each [stat](#stats) in `feeds` comes back by its amount, kept within
its most. `feeds` names stats as references (`hunger` is this mod's,
`other:thirst` another's), or `health`. An amount may be negative, for
food that costs a stat (not health: what hurts is a stat's `at_none` or
`at_most`),
but it must feed at least one. Only a survival player eats, and only while
some stat the food feeds isn't full; otherwise, or with Shift held, the
click goes on (to place the item's block, if it has one). Letting go of
the button, or putting the food out of hand, stops eating, and nothing
is eaten; each one takes a click. `leaves` names an item eating one
leaves the player with, in its default state (`leaves: "bowl"`, for
soup), whatever the weight limit.

`sounds` gives the item sounds of its own, each a [sound](#sounds-1), in
place of the one that plays for every item: `eat` for `food`
(`sounds: { eat: "slurp" }`), `break` for a `tool` with `durability`, and
`overheat` for a `tool` with `heat`. Naming one for something the item
doesn't do is an error.

`tool` makes it a tool, for mining the blocks that [need](#tools) its
kind:

- **`kind`**: what materials' and blocks' `tool` name (`pickaxe`, `axe`,
  `shovel`: any name), or a list of them, for a tool that does several
  jobs.
- **`damage`**: how much hardness each hit takes off. An attribute, worked
  out per state like `stats`, whose stat is `tool_damage`:
  `{ materials: { head: 1 }, default: 0.35 }` is the head material's, or
  0.35 for one without it.
- **`interval`** gives seconds between hits, independent of damage. Omit it
  for the current planet's [bare hand interval](#players), or write a
  number such as `interval: 0.1`. As an attribute it reads `tool_interval`
  from material `stats`. With `stats: { tool_interval: 0.2 }` on a material,
  `interval: { materials: { head: 1 }, default: 0.25 }` gives a pickaxe
  with that head 0.2 seconds per hit and one without the stat 0.25.
  A drill can use `interval: { materials: { bit: 1 }, base: 0.5 }` to take
  half its bit's time. Every resolved interval must be 0.05 to 5 seconds
  inclusive, before any speedup from heat.
- **`level`**: what it counts as against the level a block needs
  (default 0). An attribute, whose stat is `tool_level`.
- **`durability`**: how much use it has in it (see below). An attribute,
  whose stat is `tool_durability`.
- **`wear`**: how much of its durability each hit costs (default 1; it can
  be a fraction).
- **`steady`**: `true` for a tool held to a block rather than swung, as a
  drill is, with a short `interval`: the hand shakes instead of swinging,
  and a hit costs `wear` for its full `damage` and less for doing less (the
  last of a block), so what a block costs goes by its hardness alone.
- **`heat`**: it heats up as it works, and overheats (see
  [below](#tools-that-heat-up)).

A block that needs no tool breaks at a hand's pace whatever's in hand, so a
short `interval` breaks it no faster.

The stats are the item's too, but it can't set them itself in `stats`.
Only an item of its own can be a tool, not a block's.

A tool with `durability` wears out: each hit that damages a block, by a
survival player, costs its `wear`, and once it's used up it breaks. A
broken tool stays where it was, does no more than a bare hand and is never
switched to, until it's [repaired](#repairing). A hit that does no damage (the block needs another tool) costs
nothing, and neither do blocks that break by hand, nor those with no
hardness. So how many blocks a tool lasts is its durability over its
`wear`, over the hits a block takes (its hardness over the tool's `damage`,
rounded up): a stone pickaxe's 390 is 130 blocks of stone, of 3 hits each.
Only a `unique` item can have one, since each copy wears on its own; what
it has spent is saved with it. With several copies, the one in hand is the
one its hotbar slot names. Its tooltip says how much is left (`Durability:
42 of 390`, or that it's broken), and once it's worn its slot shows a ring
of it, green to red. A tool without `durability` never wears.

```json5
// items/shovel.json5: Greystone digs dirt in four hits, Luma in two.
tool: {
  kind: "shovel",
  damage: { base: 0.55, materials: { head: 1 }, default: 0.35 },
  level: { materials: { head: 1 }, default: 0 },
  durability: { materials: { head: 1 } },
  wear: 1,
},
```

#### Tools that heat up

`tool.heat` makes a tool that's faster once it's hot, and does nothing for
a while if it's worked until it overheats:

```json5
// items/drill.json5: its bit sets the pace and damage, its body the heat.
tool: {
  kind: ["pickaxe", "shovel"],
  interval: { base: 0.4, materials: { bit: 1 }, default: 0.25 },
  steady: true,
  damage: { base: 0.3, stat: "mining_damage", materials: { bit: 1 } },
  durability: { materials: { bit: 1 } },
  wear: 0.3,
  heat: {
    heating: { materials: { body: 1 }, default: 0.22 },
    cooling: { materials: { body: 1 }, default: 0.8 },
    hot: 0.5,
    speed: 1.9,
    vent: 2,
  },
},
```

- **`heating`**: how much it heats each second it's doing damage, from 0
  (cold) to 1. An attribute, whose stat is `tool_heating`.
- **`cooling`**: how much it cools each second it isn't, starting a tenth
  of a second after a hit's time is up, so quick clicks heat it as holding
  does. An attribute, whose stat is `tool_cooling`.
- **`hot`**: the heat it's faster from (default 0.5).
- **`speed`**: how many times as often it hits from there (default 1, up
  to 10). That's all heat changes, so a hot tool finishes a block sooner
  for the same wear.
- **`vent`**: at 1 it overheats, with the sound that
  [`plays: ["overheat"]`](#sounds-1) or its own (`sounds`), and does nothing for this many
  seconds, which leave it cold.

A bar under the crosshair shows how hot it is, with a mark at `hot`. How
that looks and what's said of it are the tool's, in its `heat`'s `look` and
`words`. Everything in them is optional, and a tool with neither shows a
plain white bar and nothing else:

```json5
// items/drill.json5: the metal glows red, and it lets off steam.
heat: {
  // ...as above
  look: {
    colors: { warming: "#73a6cc", hot: "#ffa626", over: "#ff4026" },
    warn: 0.82,
    glow: { color: "#ff400d", strength: 0.75 },
    shake: [1, 2.5],
    overheats: "steam_burst",
    vents: { particles: "steam_wisp", every: 0.12 },
  },
  words: { hot: "Fast", warn: "Ease off", over: "Overheated" },
},
```

- **`colors`**: the bar's, `#rrggbb`: `warming` from cold (default white),
  `hot` from `hot` up (default `warming`'s) and `over` from `warn` up and
  while it vents (default `hot`'s).
- **`warn`**: the heat, 0 to 1, to warn from that it's about to overheat;
  if that's below `hot`, from there. Left out, it doesn't.
- **`glow`**: what the tool glows in hand, and how much of that `color` it
  has at its hottest, `strength` (0 to 1). Left out, it doesn't glow.
- **`shake`**: how hard a `steady` tool shakes held to a block, cold and at
  its hottest, next to a steady tool that doesn't heat up: 0 to 5 each,
  default `[1, 1]`.
- **`overheats`**: a [particle effect](#particles) that comes off it as it
  overheats, once.
- **`vents`**: one that comes off it after that until it's vented, `every`
  so many seconds (0.05 to 60).
- **`words`**: what's said under the bar from `hot` up (`hot`), from `warn`
  up (`warn`) and while it vents (`over`). Each left out says nothing.

Only the player holding it sees all this. Each player keeps the heat
of each kind of tool they've used (same item, same properties), so one put
away cools, or vents, as it would in hand; mining switches to one that's
venting only when no other tool in the hotbar works. Heat isn't saved, and does
nothing in creative. Scripts read it as `hit.heat` and change it with
`player:heat_tool` ([scripting.md](scripting.md#hits)).

A worn tool is mended by a hand recipe with `repair` (see
[Repairing](#repairing)).

#### Tools made of parts

A tool with `parts` comes apart into other items, and players change its
parts for others in their inventory, anywhere and for nothing:

```json5
// items/drill.json5
properties: {
  bit: { materials: "#metal" },
  body: { materials: "#metal" },
},
parts: {
  bit: { item: "drill_bit", wears: true },
  body: { item: "drill_body" },
},

// items/drill_bit.json5
{
  name: "{metal} Drill Bit",
  properties: { metal: { materials: "#metal" } },
  unique: true,
  weight: { base: 0.3, materials: { metal: 1 } },
  // ...
}
```

- **Each key** is a property of the tool's, and every property it has needs
  one: a drill whose `bit` is iron has the iron `drill_bit`. The tool's name,
  picture and numbers come from its properties as any item's do, so another
  part changes them all.
- **`item`** is what the part is on its own: an item of one property,
  which has at least the values the tool's takes. Several
  tools can take the same part. A part that doesn't wear can place a
  block without a block entity, as a stick does. Placing a part that
  wears would lose its wear. A part can't be a tool or have `data`, a `fluid_container`
  or anything else that differs from copy to copy except wear. A part
  given `data` by a script can't be fitted, as that would lose the data.
  The tool property's `name` is what players see on the part.
- **`wears`** marks the part that wears out: one for each tool with a
  `tool.durability`, and none for an item without, such as a wrench, which has
  parts all the same. Its wear is the tool's: it stays with it when it's taken
  off, and comes along when it's fitted. So its item is `unique`, and the
  tool's `tool.durability` has to be the same whatever its other parts are.
  The part shows how much is left of it as the tool does, and a broken one is
  broken on any tool.
- A tool with `parts` is `unique`, and has no `weight`: it weighs what they
  do together.
- It stays the same copy whatever's fitted to it, with its place in the
  hotbar and its `data`. One with `data` of its own can't be taken apart, as
  that would have nowhere to go, and a tool that's [hot](#tools-that-heat-up)
  can't be changed until it's cold.

Players do it on the item's page in the inventory, which shows what each
part they carry would change before it's fitted. Making a tool from new parts is a recipe like any other (`inputs: [{ item:
"drill_bit", … }, { item: "drill_body", … }]`), which makes the parts that
are missing first; recipes never take a worn part.

#### Things to wear

An item with `wear` is worn, in one of the places the planet's
[player](#players) `wears` things:

```json5
// items/ribbon_pack.json5
wear: { slots: ["backpack"], adds: { max_weight: 150 } },
// items/wick_headlamp.json5
wear: { slots: ["head"], light: [8, 12, 11] },
```

- **`slots`** are where it goes, any one of them, as the `wears` of
  `players/` files name them. Each must be a slot some player has, but not
  every player needs it.
- **`adds`** is what it adds to the rules its wearer plays by, on top of what
  everything else they wear adds. `max_weight` is how much more they carry.
  `contact_protection` and `breath_protection` prevent a fraction (0 to 1)
  of direct contact damage and negative atmospheric rates on breath stats
  respectively. The strongest equipped value wins for each. All default off.
- **`extended_light`** inside `wear` extends only the worn glow, independently
  of the item's light in hand. See [block lighting](#blocks).
- **`light`** is the light it gives off while it's worn, as an item's
  [`light`](#items) is in the hand. With several, and one in the hand, the
  lights fade over their own ranges before the brightest of each colour
  shows. For it to give light in
  the hand too, give the item a `light` as well.

An item that places a block, or a `fluid_container`, can't be worn yet.

One item can do all of these, so a pack can have a lamp on it. Players put
one on with the **Wear** button on its page in the inventory, by dragging it
to its place above what they carry, or by using it (right click) from the hand.
A click takes it off, as does dragging it back, out of the inventory or onto
a hotbar slot, which has it then. Putting on another swaps the two.

What's worn is apart from what's carried: it weighs nothing against what the
player can carry, and no recipe uses it up. Nothing falls out: taking
something off, or swapping it, is refused if the player couldn't carry
everything after, with what came off, and they're told by how much. A player who dies leaves it in their
gravestone with the rest, and puts it on again as they take it back. What an
item is keeps to the item, such as a unique one's `data`, worn or not.

`place_on_fluid` lets a block item target the surface of a fluid. A click
on top places the block in the cell above. Normal placement on land still
works. This does not make the block rise or fall with the water level.

`fluid_container` makes it hold some of one fluid, up to `capacity`
blocks of it (a bucket holds 1). Right click with it in hand:

- on fluid (the crosshair stops at fluid while a container is in hand,
  at the height its surface is drawn), takes from that voxel, if some
  container can take that fluid: as much as one has room for and the
  weight limit lets in, a full block's worth or whatever a part-full
  voxel holds. A container part-filled with that fluid is topped up
  before an empty one is used.
- on fluid with Shift held, or with no container that can take it, pours
  a container of that fluid (never another) into the voxel, as much as
  fits, and the rest into the voxel in front of the face aimed at.
- on a block, pours the fullest container into the voxel in front of the
  face aimed at. On a block that does something when used (a machine
  with a screen, a scripted block) only with Shift held; without, the
  click uses the block. On any other, with no fluid beside it, Shift
  [puts the container down](#items-put-down).
- Pouring fills the room a voxel's block leaves for fluid (all of air's,
  a slab's half: see `fluid_room`), and taking takes the fluid a voxel
  holds beside its block (a slab in a pond), the block staying put.
- on a machine with [tanks](#machines), takes from a tank holding a
  fluid a container can take, or else (or with Shift) pours into a tank
  that takes the fluid and has room. With nothing to move, the click
  goes on to the machine.

What doesn't fit where it's poured stays in the container, so no fluid is
made or lost.

What a container holds is part of the item: containers count together
only with ones holding the same fluid and amount (empty ones together),
the fluid adds its weight (its block's `weight` per full block), and it's
saved with the inventory. Its slot shows how full it is in a gauge down
its left edge, in the fluid's color, and says what it holds in its
tooltip. A container acts on the containers in the inventory, in
creative too; the hotbar names the kind, and the click picks which one.

`teaches` lists recipes that analysing the item teaches, for
[hidden recipes](#crafting).

`script` names a [Luau script](scripting.md) whose `on_use` hook runs
when a player uses the item (right click with it in hand) instead of
placing its block. The test mods' Moss turns bare stone mossy.

Inventories count items, limited only by weight, so any number of an
item fits in one entry. A `unique` item is the exception: every copy is
its own entry, never counted with the others, since it carries data of
its own. Tools are unique.

A unique item's `data` is a table of plain values (numbers, strings,
booleans, lists and tables of them) each copy starts with, as a block's
`block_entity.data`: scripts read and change each copy's own (`item.data`
in its `on_use`, and through the player API; see
[scripting.md](scripting.md#players-and-items)), and it's saved with the
inventory or machine slot holding the copy. Any other item can't have
`data`, since its copies count together. A copy whose data a script has made
different from its item's isn't used up by crafting by hand, as a
filled bucket isn't.

`bar` shows one number of an item's `data` in a bar along the bottom of
its slot (above a worn tool's), and in its tooltip, as the test mods'
Hand Lamp does its charge:

```json5
// items/hand_lamp.json5
{
  name: "Hand Lamp",
  unique: true,
  data: { charge: 40 },
  bar: { data: "charge", max: 100, color: "#4fc3ff" },
  script: "hand_lamp",
}
```

- `data`: the name of the number in the item's `data`, which has to have
  it. It follows each copy's own as scripts change it; a copy whose script
  made it something else shows no bar.
- `max`: what the number is when the bar's full, more than 0. Scripts may
  go past it: the bar stays full, and the tooltip says the number.
- `color`: the bar's colour, `#rrggbb`.
- `name`: what the tooltip calls it. Default `data`'s name, `Charge` for
  `charge`.

Items have properties as blocks do, plain or material, and every
combination is a separate item state: an item carries its property values
in the hotbar and the inventory. `{property}` works in the name and the
texture as it does for blocks.

`variants` change the name or icon of the states a `when` matches (see
[Conditions](#conditions)). Every variant that matches applies, in order,
so a later one wins; what no variant sets is the item's own. A tool takes
a rock or a metal head, and a rock head has its own, chunkier image:

```json5
// items/pickaxe.json5
{
  name: "{head} Pickaxe",
  properties: {
    head: { materials: ["#metal", "#rock"], default: "iron" },
    handle: { materials: "#wood", default: "oak" },
  },
  texture: { texture: "pickaxe", materials: { head: "{head}", handle: "{handle}" } },
  variants: [
    {
      when: { head: "#rock" },
      texture: { texture: "pickaxe_rock", materials: { head: "{head}", handle: "{handle}" } },
    },
  ],
}
```

A block's item file can have variants too. Their `when` names the item's
properties, so not a block property with `item: false`.

An item that places a block passes on the values of the properties the
block has too (by name), and leaves the rest at their defaults.

The icon (in the hotbar and the inventory) is the `texture` tile, drawn
flat and scaled up. An item with no `texture` that places a block shows
that block instead, drawn in 3D from its model in its default state, seen
from above with its top, south and east faces showing. Icons redraw when
the textures hot reload. Every item state shows in the inventory.

## Categories

`categories/<name>.json5`: a heading the creative inventory lists items
under.

```json5
{
  name: "Building",   // required: the heading
  order: 20,          // lowest first; ties go by id. Default 0
}
```

A block or item names its category with `category`, a reference like any
other (`"building"`, or `"othermod:machines"`):

```json5
{ name: "Planks", model: "cube", textures: { all: "planks" }, category: "building" }
```

A block's item is in the block's category, unless an item file for it
says otherwise. Items in no category come last, under "Other". The base
game's are Natural (10), Materials (15), Building (20), Lighting (30),
Machines (35) and Tools (40);
leave gaps in `order` so other mods can slot theirs between.

## Fluid networks

The `fluid` solver runs each network as one shared tank: it holds as much
as its pipes' `capacity` together (half a block per base-game pipe), and
moves fluid between it and the tanks of the machines on it, each network
tick (20 a second, as energy networks):

1. `output` ports give their tank's fluid to the network, as much as
   there's room for;
2. `input` ports take it into theirs, as much as they hold, in equal
   shares when there isn't enough for all;
3. if those still want more, `store` ports give theirs to the network
   for them; otherwise the stores take what's left in the pipes.

What goes in and what comes out in a second are each at most the
network's throughput: the `throughput` of its slowest pipe, in blocks of
fluid a second. A network holds one fluid: it takes in only the one it
holds (any while it's empty). Two networks holding different fluids that
are joined hold both, and take nothing in, only give out, until one is
used up. A network doesn't take a fluid hotter than its coolest pipe can
carry: a fluid's **`temperature`** against a pipe's
**`max_temperature`**, an [attribute](#hardness-weight-and-stats), both in
kelvin (either left out: no limit).

```json5
// blocks/lava.json5
fluid: { temperature: 1400, ... },
// blocks/pipe.json5: copper (1358) won't carry lava, iron (1811) will.
conduit: { max_temperature: { materials: { metal: 1 } }, ... },
```

A broken pipe pours its share of its network (by volume) into its voxel,
for flow to spread. A network keeps all its fluid while some of its
pipes' chunks are unloaded, and it's saved with the world's networks.

Machines meet the world's fluid through a **`pump`** or an **`outlet`**,
each `{ rate, tank }`: blocks of fluid a second, and the tank it fills
or drains (left out, the machine's only tank). Both need the machine's
`facing`: what's in front of it is the side that property names.

- **`pump`**: each second it draws `rate` blocks of fluid into its tank,
  from the voxel in front of it and the fluid reached from there through
  fluid and air, no higher than that voxel, up to **`reach`** blocks away
  (sideways and down, added up; 0 to 32, default 8): so it drains a pond's
  bed, not just the voxel in front. It looks through at most 8 voxels for
  each block of reach, the nearest first, so it gets the whole way only
  along something narrow.
- **`outlet`**: each second it pours `rate` blocks of fluid from its
  tank into the voxel in front of it, if that's air or the same fluid,
  as much as fits, and flow spreads it.

```json5
// blocks/pump.json5 (in part)
machine: { facing: "facing", pump: { rate: 1 }, tanks: { fluid: { capacity: 1 } }, ... },
```

A **`gauge`** shows a tank on the block: `{ tank, level, fluid }`
names the tank (left out, the only one) and the properties it sets.
`level`, whose values are numbers from `0`, is set to how full the tank
is (rounded up, so any fluid shows); `fluid`, a [property of
`fluids`](#fluid-properties), to the fluid it holds, where that's one of
them (a tank of any other looks empty). Give either or both. A property
called `level` or `fluid` on a machine
without a gauge is only a property. The test mods' tank draws its sight
glass from them:

```json5
// blocks/tank.json5
properties: {
  level: { values: ["0", "1", "2", "3", "4"], item: false },
  fluid: { fluids: "#tankable", default: "water" },
},
variants: [
  {
    when: { level: { not: "0" } },
    textures: { side: { texture: "tank_level_{level}", materials: { fluid: "{fluid}" } } },
  },
],
machine: {
  gauge: { level: "level", fluid: "fluid" },
  tanks: { fluid: { capacity: 16, accepts: "#tankable" } },
  ...
},
```

## Networks

`networks/<name>.json5`: a kind of network that [conduits](#conduits)
form.

```json5
// networks/electric.json5
{
  name: "Electric",   // required
  solver: "energy",   // required: "energy", "fluid" or "item"
  color: "#ffd23f",   // optional: its lines are marked in the world
}
```

With a **`color`**, a player holding a wrench, or a block that joins the
network, sees the line they look at marked in it: arrows along it the way
things go, moving while they do, a square on each machine's port with an
arrow in or out, and a box round whatever is full or has something stuck
in it. They go through the middle of the first box of each block's
collision, its core. Left out, lines aren't marked.

The solver is the engine's code that runs the network: `energy` (power
from producers to consumers), `fluid` (one shared tank of one fluid) or
`item` (items moved between machines).

The `energy` solver runs 20 times a second. Energy is in joules, rates
in watts, and is held only in machines' buffers (wires hold none). Each
tick, `produce` ports offer what their machine holds, up to its
`max_out`; `consume` ports ask for what it has room for, up to its
`max_in`; `store` ports do both. Consumers are served from producers
first, then from storage; what producers have left charges storage.
What a consumer needs to keep running this tick (its `use`, or a
running recipe's share) comes before filling buffers, which share what's
left by their room; in a shortage, those needs are served whole, the
smallest first, until the power runs out, so some machines run and the
rest wait.
Each conduit passes on no more than its **throughput** (in the base game a
Luma wire 4000 W, a Brindle one 680 W), so one Brindle wire holds back only
what has to go through it: what's on the other side of it runs on as
before, and a second way round adds to the first. Power takes the shortest
way with room left. A
frozen network moves nothing, so its batteries keep their charge. A mod
can add a kind on any of them, a steam network on the `fluid` solver
say, and conduits on it join only each other. The test mods' kinds are
`electric`, `fluid` and `item`, with wires, pipes and tubes.

On an `item` network, items travel through the tubes from one
machine's slots to another's, one at a time, and you see them go: a
network sends as many items a second as its slowest tube's
`throughput`. Each goes from a port that gives (`output` or `store`) to
one that takes (`input` or `store`), but never from a `store` to a
`store`, nor back into the slot group it came from. Inputs of machines
that use items are filled first, then `storage` slots the player has keep
only some kinds, then other `storage` inputs, and `store` ports last, so
machines are fed first and each kind goes to the crate it's for. Within
each of those, items go round-robin between the ports that take them, so two crates on
one tube fill evenly. A full slot group takes no more (counting what's
already on its way to it), and the items wait where they are.

On its way, an item takes the shortest path of tubes to its taker (round
tubes that are backed up, with an item waiting at the end, if there's
such a path), and goes through each tube at its `throughput` in blocks a
second. A tube holds at most its `capacity` of items at once: one whose
next tube is full waits at the end of its own, so a busy line backs up,
and an item leaves a machine only into a tube with room. An item that
gets to its taker and doesn't fit, whose taker is gone, closed off or no
longer takes it, or whose way is cut (a tube broken, or the network
changed), goes on to its taker or another that takes it from where it
is, or waits there until one does. Other items can't pass one that's
waiting so. An item in a tube that's broken falls out as a dropped item.
A frozen network holds its items where they are, and items don't go into
tubes in chunks that aren't loaded: they wait at the edge of the loaded
world. Items in tubes are saved with the chunk their tube is in.

## Recipes

`recipes/<name>.json5`: what a recipe takes and makes, and who makes
it, by its **tags**: every machine whose `recipes` (see
[Machines](#machines)) names one of them, and the player, by hand, if
it's tagged `hand` (see [Crafting](#crafting)). A recipe machine takes
the inputs from its input slots and tanks, draws its energy inputs from
its buffer over the recipe's time, and puts the outputs in its output
slots and tanks, or its buffer. Its input slot groups take only items
that one of its recipes takes, whatever puts them there, so nothing sits
in a furnace that it can't smelt.

```json5
// recipes/smelt_sand.json5
{
  tags: ["smelting"],               // run by machines with `recipes: "smelting"`
  inputs: [
    { item: "soil", when: { soil: "sand", turf: "none" } },
    { energy: 1500 },               // joules, drawn evenly over its time
  ],
  outputs: [{ item: "glass" }],
  time: 3,                          // seconds
}
```

- **`tags`**: a tag or a list of them (at least one), each a plain name
  (lowercase letters, digits and `_`), not an id: any mod's recipes with
  a tag run in every machine that runs it, so a mod's `smelting` recipes
  work in another mod's furnace. One recipe can have several, so a crate
  tagged `["hand", "assembling"]` is made by hand or in an assembler.
- **`inputs`** (at least one) are each an item, a fluid or energy:
  - `{ item, when, materials, count }`: `count` (default 1, at most 100)
    of the items a [matcher](#matching-blocks-and-items) matches, its
    object form with `count` beside it: `{ item: "log" }` takes a log of
    any wood, `{ item: "#fuel" }` anything tagged `fuel`, and
    `{ item: "planks", when: { wood: "oak" }, count: 2 }` two oak
    planks. **`keep: true`** makes it needed but not used up: a hammer
    in a hand recipe, a mould in a machine, which stays in its input
    slot.
  - `{ fluid, amount }`: `amount` blocks of a fluid (a block with
    `fluid`), as little as a thousandth.
  - `{ energy }`: joules drawn from the machine's buffer, evenly over the
    recipe's time.
- **`outputs`** are each an item, a fluid or energy:
  - `{ item, properties, count, chance }`: an item output, as a block's
    [drops](#drops): `count` (a number, default 1, or `[min, max]`) of an
    item, with these property values and the rest at its defaults,
    `chance` of the time (over 0, at most 1, the default). A machine
    rolls it as the recipe finishes, and needs room for the most it
    could give to start one;
  - `{ fluid, amount }`;
  - `{ energy }`: joules made into the machine's buffer, evenly over the
    recipe's time. This is how a generator works: its recipes burn fuel
    into energy.
- **`time`**: how long it takes, in seconds, counted in network ticks (20
  a second). Crafting by hand takes it too.

**Several ways to make one item.** Recipes whose first item output is the
same item, in the same state, are ways to make that item, so the player
sees it once: one tile in the crafting list, one row in the recipe book
and in a machine's list, with each way to make it on its page. A torch
from leaves and a torch from charcoal are two files and one torch.

Made by hand, they're all used together: see
[Crafting](#crafting).

**Materials.** `materials` names materials the inputs and outputs use:
the recipe is made once for each combination, with `{name}` in them
filled with the material's id. A combination that only gives back what it
takes (white wool dyed white) is skipped, and so is one that names
something that isn't there, so one file smelts every ore that has an ingot
into it, and coal (an `#ore` but not a `#metal`) makes no recipe:

```json5
// recipes/smelt_ore.json5
{
  tags: ["smelting"],
  materials: { ore: "#ore" },       // a material, `#tag` or a list of them
  inputs: [{ item: "stone", when: { ore: "{ore}" } }, { energy: 2000 }],
  outputs: [{ item: "ingot", properties: { metal: "{ore}" } }],
  time: 4,
}
```

Each combination is its own recipe, with an id of the file's and its
materials: `defaria:smelt_ore[ore=defaria:brindle]`. A recipe none of whose
combinations work is an error.

**Shapes.** `shapes: true` makes a recipe for blocks work on every
[shape](#shapes) they're cut into as well, any mod's:

```json5
// recipes/dyed/dye_wool.json5
{
  tags: ["hand"],
  materials: { color: "#color" },
  inputs: [
    { item: "wool", when: { color: "white" }, count: 4 },
    { item: "dye", when: { color: "{color}" } },
  ],
  outputs: [{ item: "wool", properties: { color: "{color}" }, count: 4 }],
  shapes: true,                     // and wool slabs, wool stairs, ...
  time: 1,
}
```

- For each shape, the blocks it takes and gives that come in the shape are
  its pieces instead, in the same materials. The rest stays as it is: the
  dye, anything with `keep`, energy, the time, and blocks not cut into the
  shape. A block with something the shape leaves out (`shaped: false`), such
  as ore in stone, has no pieces.
- It takes as many pieces as the shape's own `recipe` cuts the blocks into,
  rounded down (at least 1): four blocks are eight slabs, or five stairs.
  What it gives keeps the recipe's proportions. Where either would be over
  100, which is all a slot holds, it takes and gives fewer. A shape with
  no `recipe` is left out, as is one that too few blocks are given for.
- Each shape's is a recipe of its own, with the shape in its id:
  `defaria:dye_wool(defaria:slab)[color=defaria:red]`. An item that
  `teaches` the file teaches them all.
- It's an error if no shape is made of both a block it takes and one it
  gives.

Slabs, stairs and the like need no recipes of their own: their
[shape](#shapes)'s `recipe` makes one for each block and material. Those
come after every mod's files, in load order.

Once everything has loaded, a recipe machine that can't run any recipe
with its tags is an error naming the block and why for each recipe:
none with them at all, items or fluids with no input or output slot group or
tank of the machine's to take or hold them, more of a fluid than its
tanks for it hold together, inputs or outputs needing more tanks (one
fluid each) than the machine has for them, or more slots (each a `size`'s worth by count and weight, 100 unless it says, of one kind
of item, or one unique item) than its
slot groups have slots, energy with no buffer or nothing to fill it (no
`consume` or `store` energy port with a `max_in`, and no `generate` or
`max_generate`), or
more energy in one tick than the buffer holds. A machine that can run
only some of them, and a recipe no machine runs that isn't a `hand`
recipe, are warnings.

**Running.** On each network tick, a machine that isn't running a recipe
tries the recipes with its tags in order (each mod's by id, mods in load order)
and starts the first whose inputs it holds, whose outputs would fit, and
whose first tick of energy it can pay for (and, for a generator, has room
for). It takes the inputs then. Each tick it pays its share of the
energy; while its buffer can't pay, or a generator's has no room, it
waits where it is, and goes on when it can. When every tick has run, the
outputs go in, or it waits until they fit, and the next recipe starts
straight away. The machine is in its `active_state` while it holds a
recipe, running or waiting for room or fuel. A fuel burner stays lit on
the tick that finishes one recipe when the next needs fresh heat or
energy. One that takes power
(`energy.max_in`) leaves it while it waits for that, so a player sees
which machines have no power: it goes dark half a second after its power
stops, is lit again half a second after it's back, and with some of the power it needs it stays lit if that's half or
more of it and dark if it's less, rather than blinking. Whatever put the inputs in its slots
and tanks (a player, a tube, a pipe, a script), it runs on them the same.

## Crafting

A recipe tagged `hand` is one the player makes by hand, in survival,
from the inventory screen: from what they carry, with no grid. It takes
and gives only items (fluids or energy in one are an error) and gives
at least one. The screen groups recipes by the item they give first. A
`+` marks an item with several known states. Shapes such as stairs and slabs
are separate items, and a repair has its own slot while there's a worn tool.

Click a slot for the page of what it makes: everything that making it takes
and gives, what it's like in numbers, and how many to make. Each property
that varies among known states gets a row of choices, by the names the mod
gives its values, each with an icon of what it leads to. A dim one shows
what it would take. The slot remembers the choice for this world, starting
with the first one the player can make. A search narrows the states first.
**Can make** counts the item once if any matching recipe works.

Recipes that give the same state are one result. The page makes it by all of
them together, as many as the player carries enough for, and where there are
several they choose which goes first. Clicking an ingredient leaves that
alone and uses something else. So many recipes for one thing (chunks from
every ore in every rock) need nothing of a mod to be made as one.

Right click on a slot makes it five times and Shift as many as possible, up
to ten of a `unique` item, each of which is its own inventory entry.

Every item's page lists the recipes that make it and those that take it, by
whom they're made, and a machine's those it makes. One recipe stands for the
others of its file.

Only recipes the player **knows** show and are made, as the recipe
asked for or to make its ingredients. A recipe is known once the player
can make its ingredients: each item input is something they've carried
at some point, or that a recipe they know makes (fluid and energy inputs
don't count). So a mod needs nothing to make its recipes discoverable:
carrying a new ore opens what's made from it, and everything that
follows from that. What a player has carried is saved with them, so
throwing something away doesn't forget its recipes. The recipe book (R)
lists what they know, by hand and by machine tag (a tag's name, made a
heading: `smelting` reads "Smelting"), and how many of all the recipe
files that is.

A recipe with **`hidden: true`** is never known from its ingredients:
only analysing an item that teaches it does, or a script
([`player:learn`](scripting.md#players-and-items)). That's for extra or
shortcut recipes ruins and wrecks hold, never ones the game needs. An
item teaches recipes with **`teaches`**, a list of recipe files (every
combination of their materials) and of blocks a shape's `recipe` makes
(`slab(planks)`):

```json5
// recipes/split_planks.json5: six planks from a log rather than four.
{ tags: ["hand"], hidden: true, materials: { wood: "#wood" },
  inputs: [{ item: "log", when: { wood: "{wood}" } }],
  outputs: [{ item: "planks", properties: { wood: "{wood}" }, count: 6 }],
  time: 1 }

// items/carpenters_notes.json5
{ name: "Carpenter's Notes", texture: "notes", teaches: ["split_planks"] }
```

Naming something in `teaches` that isn't a recipe is an error, as is
`teaches` on an item that does something else when used (places a
block, is food, or has a `script` or `action`); a hidden recipe no item
teaches is a warning, since then only a script can teach it.

**Analysing** an item that teaches recipes is using it: right click with
it in hand, in survival, learns them all, and chat says what was
learned, or that there's nothing new. The item is kept, and the recipes
join the book, marked new. Analysing comes after every use of the block
aimed at (a machine's screen opens first). In creative, which knows
every recipe, it teaches nothing to keep. Machines run every
recipe with their tags, known or not.

Ingredients that are missing but that another hand recipe makes are made
first, as in Factorio: the first hand recipe (in load order) whose first
item output they are and that the player has what it takes for, its own missing
ingredients made first too, up to 12 recipes deep; a recipe isn't made
to make its own ingredients. What a recipe gives after its first item is
a by-product: it's used if it's there, but nothing is made just to get
it (so list an input whose recipe gives a by-product before an input
that by-product is for). That way a recipe that cracks ore into a chunk
and plain rock never spends ore on a request that needs rock. A request
takes everything it needs from the player at once and joins the end of
their crafting queue, which makes one recipe after another, each taking
its `time`. What a recipe
asked for makes goes to the player as it's made, waiting while it
doesn't fit (their weight limit); what was made along the way and not
used goes to them at the end. Cancelling from the queue gives back what
was taken, as does switching to creative, which has no crafting. The
queue isn't saved: a player saved with one is saved with what it took
given back.

A kept input (`keep: true`) is taken with the job like any other, and
given back to it as each recipe that keeps it finishes, so one hammer
makes as many as there's wood for, and comes back to the player once
the job's done. Making missing ingredients counts only on what a recipe
surely gives (outputs with no `chance`, at their least). Each step rolls
its outputs as it finishes. A step giving items to the player waits for
room for its largest possible result, so waiting can't reveal a roll
while the player can still cancel. The queue shows the guaranteed count
of the first item and, on hover, the possible range for the remaining
crafts. When a step waits, the queue shows how much more weight to free
for that delivery, including by-products and any leftovers and kept
inputs due back with it. Hovering a recipe says which inputs it keeps
and each output's count and chance.

### Repairing

A hand recipe with `repair` mends a worn tool rather than making
something: its inputs are what mending takes, it needs no outputs, and
when it's done the most worn copy the player carries of the tools
`repair` matches gets `share` of its durability back (over 0, at most 1,
the default, as good as new). `item`, `when` and `materials` match tools
as an item input's do, `{name}` filled in by the recipe's `materials`;
each tool must have a [`durability`](#items). For a [tool made of
parts](#tools-made-of-parts), name the part that wears: it's mended on its
own and on every tool that has it.

```json5
// recipes/repair_rock_pickaxe_head.json5: 30% back for a loose stone of
// its rock.
{
  tags: ["hand"],
  materials: { rock: "#rock" },
  inputs: [{ item: "loose_stone", when: { rock: "{rock}" } }],
  repair: { item: "pickaxe_head", when: { material: "{rock}" }, share: 0.3 },
  time: 1,
}
```

It shows among the recipes only while the player carries a worn tool it
mends, as that tool with its wear bar, and one request makes it at most
once for each worn one. If
there's nothing left to mend when it's done (an earlier repair mended
it, or it was thrown away), what it took is given back. Only the player
repairs: a recipe with `repair` must be tagged `hand` and nothing else,
and can't keep an input (`keep`).

## Reactions

`reactions/<name>.json5`: what two fluids do where they meet. Fluids
without one just stop where they touch, as at a wall.

```json5
// reactions/lava_water.json5
{
  fluid: "lava",    // the fluid whose voxel is used up whole
  with: "water",    // the fluid it meets
  makes: "stone",   // what that voxel turns into...
  at_least: 0.5,    // ...if it holds at least this much, in blocks
  uses: 0.25,       // how much of the other fluid it uses up, per block
  particles: "steam", // optional: a particle effect shown where they meet
}
```

Where flowing fluid touches the other one, beside, above or below it,
the two voxels react once: `fluid`'s voxel turns into `makes` if it holds
at least `at_least` of a block (a whole block of it: a slab whose room
held lava turns to stone too), and otherwise its fluid cools away, and
`uses` of a block of `with` for each block of `fluid` there was is taken
from `with`'s voxel (all of it, if it holds less): lava turning a full
block to stone uses a quarter of a block of water, and a sliver cooling
away uses a quarter of the sliver. It's the same whichever fluid flows
onto which. Fluids react where they flow into each other, and where they
already touch when a chunk loads. `makes` is a solid block, so a
boundary reacts once and then it's a wall. `fluid` doesn't spread
sideways onto a voxel resting on `with` (it would only creep out in
slivers, each too thin to make anything), though it still runs
off edges onto it; `with` spreads onto `fluid` as usual, reacting as it
goes. Two fluids can only react one way: a second reaction naming the
same pair, either way round, is an error.

What a reaction uses up is the only fluid flow ever loses, besides what
blocks placed into fluid delete, having nowhere to push it; the headless
`fluids` report counts both (`displaced` and `reacted`).

`particles` names a particle effect (see [Particles](#particles)) that
shows, a puff each time, where the two met. It's only for show: what
`uses` takes is still gone, not turned into anything.

## Particles

`particles/<name>.json5`: a burst of particles, which other files name
to show something happening (a reaction's `particles`, a tool
[overheating](#tools-that-heat-up), a block
[breaking](#particles-it-breaks-into) or [burning](#particles-it-gives-off))
and scripts show
with [`world.show_particles`](scripting.md#the-world). Each particle is
a small square of one of the colours that faces the camera, flies out
from where the burst is, falls (or rises) and shrinks away at the end of
its life. Players see a burst when it happens in their range.

```json5
// particles/steam.json5
{
  count: 10,                          // particles a burst, 1 to 64
  colors: ["#f2f2f4", "#d9dce0"],     // each takes one, at random (see below)
  spread: 0.35,   // how far from the middle they start, each way, in blocks
  speed: 0.4,     // how fast they fly outward, at most, in blocks a second
  lift: 1.2,      // how fast they rise to start with
  gravity: -1.0,  // how fast they fall faster; negative rises
  life: 1.0,      // seconds each lasts (up to half again)
  size: 0.22,     // how wide each is, in blocks
}
```

`spread`, `speed`, `lift` and `gravity` are 0 if left out. Without
`colors`, they're picked from the texture of the block they come off (its
`particles` or `gives_off`), so one effect does for many blocks; anywhere
else they're white.

- `unlit: true` keeps sparks bright even in the dark. With no `colors`
  on a light source, unlit particles take its light colour at full
  brightness instead of sampling the texture. They cast no light.
- `flutter` makes each particle swing sideways and tumble. Give the
  period in seconds (0.25 to 10). `speed` sets the maximum sideways
  speed, with vertical motion from `lift` and `gravity` alone. Leave it
  out for the usual outward flight.

## Sounds

`sounds/<name>.json5`: a sound effect, which blocks and materials name
(see [Sounds](#sounds) under blocks) and scripts play with
[`world.play_sound`](scripting.md#the-world). Its files are Ogg Vorbis
(`.ogg`) files in the mod's `sounds/` folder beside it; each time it
plays, one of them is picked at random, and its pitch is varied a
little, so a run of footsteps doesn't sound mechanical.

```json5
// sounds/stone.json5
{
  files: ["stone_1", "stone_2", "stone_3"],  // sounds/stone_1.ogg, ...
  volume: 0.8,   // how loud, 0 to 1 (default 1)
  pitch: 0.1,    // its pitch varies by up to this share each way, 0 to 0.5 (default 0.1)
  gap: 0,        // the least seconds between one playing and the next, 0 to 10 (default 0)
  plays: [],     // what else in the game it's the sound of (default none)
}
```

A sound with a `gap` that would play sooner than that after its last is
left out: a dozen items picked up at once make one soft sound rather than
a dozen on top of each other. One less than half as far from the player
as the last plays all the same, so what someone picks up in the distance
doesn't keep the player's own quiet.

Besides blocks, a sound can be the sound of things the engine does,
listed in `plays`:

| Event | When |
|---|---|
| `click` | a button on a screen or menu is clicked (heard as it is, not from a place) |
| `pickup` | a player picks a dropped item up, from where it lay |
| `drop` | a player throws an item, from where it leaves their hand |
| `eat` | a player eats one of a food (unless the food has [its own](#items)) |
| `blocked` | a hit does nothing to a block, from the block (with none, the block's own `hit` plays) |
| `wear` | a player puts something [on](#things-to-wear) or takes it off |
| `tool_break` | a tool wears out in a player's hand, and is broken (unless it has [its own](#items)) |
| `overheat` | a tool [overheats](#tools-that-heat-up) in a player's hand (unless it has [its own](#items)) |

```json5
// sounds/click.json5
{ files: ["click_1", "click_2"], volume: 0.5, plays: ["click"] }
```

If two sounds play for one event, the one loaded later does (a later
mod's, or later in the same mod), so a mod can replace the base game's.
An event no sound plays is silent.

A file named `"other:stone_1"` is another mod's. A file that isn't
there is reported, and the sound plays the others; a sound with no
`files` plays nothing. A file that isn't Ogg Vorbis (Opus in an Ogg
file, say), or is cut short, is reported in the log as it loads and
never plays. Sounds play where they happen, quieter farther
off, at the volume the player sets in the settings. Headless runs and
tests play nothing, but count what would have played (the headless
`sounds` command).

The base game's sounds are placeholders, credited (file, author,
licence and source) in its `sounds/CREDITS.md`; a mod using others'
sounds should credit them the same way.

### Looped sounds

Some sounds go on while something lasts rather than once: a machine's
`sound` while it works, a fluid's where it flows, the rain's
(`weather.sound`) and a planet's `ambience`. Each loops its sound's
first file (make it one that loops without a click) at its `volume`
(its `pitch` isn't used), fading in over a second as it starts and out
as it stops. Machines and flowing fluid are heard from where they are,
fading with distance as other sounds do; only the 8 nearest within 24
blocks play. Headless runs and tests count each as it starts (the
`sounds` command).

## Planets

`planets/<name>.json5`: a world the engine's terrain generator builds,
and how it looks. The planet decides what the ground and seas are made
of, the numbers and curves that shape the land, and where trees grow and
which; the generator decides how those are put together. A world names
its planet by id in its `world.json5` (see `docs/world-format.md`),
picked when it's made: for now always the first planet loaded, the base
game's, as the new world screen doesn't offer others yet (a headless
scenario can pick another with `planet <id>`). A mod adding a
planet doesn't move existing worlds onto it. With no planet, a world
can't be played. A planet (or a feature) with a mistake in it is
reported, naming the field, and left out.

A planet also picks what a new player starts with there
(**`kit`**, from [`kits/`](#kits)), the cracks drawn on a block
being mined (**`cracks`**, from [`cracks/`](#cracks)), how damaged blocks
mend (**`mending`**, see [Mending](#mending)) and the
[gravestone](#gravestones) that holds what a survival player who dies
carried (**`grave`**, a block with `grave`). Left out, new players start
with nothing, mining shows no cracks, damage never mends, and dying keeps
everything. Its
**`gravity`** (0.1 to 4, default 1) is how hard players and dropped items
are pulled down there: at 0.5 a jump goes about twice as high as the
player's [`jump`](#players) says, and a fall speeds up half as fast and
hurts as one of half the height. At 2 a jump goes about half as high, as
does a swimmer climbing out of the water, so a player who jumps 2.25
blocks no longer gets up two over about 1.1, nor one over about 2.2. The
fastest a fall gets is the same everywhere. The rules players play by there, their
health, reach and the like, are its **`player`**, from
[`players/`](#players), which it has to name. Naming one that isn't there
is an error, and the planet doesn't load. A server
tells the clients that join which planet its world is on. Its
**`atmosphere`** (air, temperature, radiation changing players' stats)
is under [Hazards](#hazards), and its **`music`** under
[Music](#music).

```json5
// planets/home.json5
{
  kit: "kit",                       // what new players start with (kits/)
  player: "human",                  // the rules players play by (players/)
  cracks: "mining",                 // the cracks drawn as blocks are mined (cracks/)
  mending: { delay: 10, time: 60 }, // optional: how damaged blocks mend, in seconds
  grave: "gravestone",              // the block a dead player's things are left in
  gravity: 1,                       // optional: how hard it pulls, 1 being usual
  name: "Alderra",                  // optional: what players see it called
  space: { orbit: 10, climb: 2, landing: [64, 21, 92], radius: 16, flight_seconds: 4 },   // optional: where it is for ships, below
  sky: { ... },                     // its days and colours, below
  calendar: { ... },                // optional cycle of seasons
  weather: { ... },                 // optional: how it rains, below
  ground: {
    top: { block: "soil", properties: { soil: "dirt", turf: "fern_grass" } },
    soil: { block: "soil", properties: { soil: "dirt", turf: "none" } },
    depth: 3,                       // blocks of soil under the top, 0 to 1024
    rock: { block: "stone" },       // everything deeper, and peaks and cliffs
    shore: { block: "soil", properties: { soil: "sand", turf: "none" } },
  },
  sea: { fluid: { block: "water" }, level: 12, area: 16777216 },
  shape: { ... },                   // below
  features: [                       // optional: what's placed on the land, below
    { feature: "tuft", placement: { type: "surface", chance: 0.08 } },
    { feature: [{ feature: "oak" }], placement: { type: "cells", ... } },
  ],
}
```

Underwater, `ground.bed_patches` can mix a second sediment into the
shore layer. For example, `bed_patches: { sediment: { block: "gravel" },
scale: 21, threshold: 0.025 }` places patches where noise reaches the
threshold (-1 to 1). Larger scales make broader patches. The patch covers
the soil depth and follows local rock when its block is in `strata.blocks`.
A biome can set `ground.bed` for the submerged material between patches.
It defaults to that biome's shore. Exposed banks keep their shore block.

An optional **`strata`** section beside `ground` places irregular bodies
of rock across biome boundaries. Every material can occur at any height.

```json5
strata: {
  property: "rock", blocks: ["loose_stone"],
  region_scale: 1050, depth: 96,
  scale: 200, octaves: 2, squash: 2.5,
  deposit_weight: 0.28, intrusion_weight: 1,
  materials: [
    { material: "greystone", bias: 0.15 },
    { material: "ivrel", bias: -0.1, inland: -0.52, river: 0.3, rugged: -0.35 },
    { material: "roskar", bias: 0.03, inland: 0.28, erosion: 0.35, river: -0.2 },
    { material: "duskrock", bias: -0.23, rugged: 0.95, deep: 0.22 },
  ],
},
```

List 1 to 32 distinct materials. Each has a broad horizontal field at
`region_scale` seeded by world seed and material ID. Add its `bias` and
the weighted land signals before biome effects. Continentalness (`inland`)
and `erosion` range from -1 to 1. Mountain potential (`rugged`) and
proximity to river channels (`river`) range from 0 to 1. Masses have no
land signals. The `deep` weight ramps from zero at sea level to full
strength at `depth` blocks below. Omitted weights on a rock are zero.

Each rock also has a 3D field. Multiply its value by `deposit_weight`
and its cube by `intrusion_weight`, then add both to the regional score.
With optional `deep_deposit_weight` (0–16), the linear weight blends from
`deposit_weight` at sea level to this value at `depth` and stays there.
Larger values let local formations overtake surface geology underground.
The cubic term emphasizes local extremes. The greatest score wins, with ties going
to the first listed. Scores interpolate between chunk corners. Larger
`scale` makes broader deposits, and `squash` above one makes them flatter.
The ground rock and every additional block in `blocks` must accept all
those materials on `property`. Veins, pool rims and rock formations use
the material at their voxel. Surface cover takes it from the level under
its feet. Other properties such as ore and facing stay the same.
Structures and player-built blocks keep their chosen materials.

A planet can also have biomes, each with its own ground and land
(see [Biomes](#biomes)).

Each block is a block state: a `block` and the values of the
`properties` it doesn't leave at their defaults. A material property's
value is a material id, which can leave out the mod when it's the
planet's own.

The ground is layered by how deep each voxel is under the air above
it: the `top` (or, at and under the sea's edge, the `shore`), `depth`
blocks of `soil` (or `shore`), then `rock` all the way down. So every
ledge has a top, and the underside of an overhang is `rock`. Ground
high up (`shape.rock_line`) and on cliffs (`shape.cliff`) is `rock` to
the top. Hollows below `sea.level` fill
with `sea.fluid`, which must be a fluid (`fluid` in its block).
`sea.fill` (optional, more than 0, up to 1) is how full the voxels at its
surface are, in blocks: `0.875` leaves its shores standing an eighth of a
block (two pixels) out of it, and left out it's full to the brim. The sea
stands at that height ever after: a channel dug from it fills no higher.
`sea.area` (at least 1) is how many columns of sea the world is taken to
have: what the sea gives (to a cut breached from it, a pump) and takes
in moves its level by that much spread over them (4096 by 4096 columns:
a block of water moves it a sixteen-millionth of a block). Fluid below
where the sea stands, anywhere from its level now to `sea.level`, rises
to it, and fluid above falls to it, so the sea in voxels stays where it
was generated however its level moves, and a cut breached from it fills
to its level now. Where the start is under the sea, players start on the
nearest land above `sea.level` instead.

### Where ships go

A planet's **`space`** is where it is for [ships](#ships). Without one,
ships neither leave it nor go there. A planet with one sets these
landing and travel rules along with its position.

- **`landing`** gives the suggested coordinates of the bottom centre
  of an arriving ship. For even dimensions use the higher middle block.
- **`radius`** (1–24) sets how many blocks either way on each axis
  to search around the requested point. The closest fit wins. The
  whole bounding box must be dry, empty and clear of bodies, with
  solid support under at least one of the lowest occupied voxels.
  A partial block such as an upper slab can leave a visible gap. This works
  between decks or underground, without a view of the sky. Nothing
  is excavated. If the site fills up during flight, the ship waits
  for room and checks again. Anyone aboard can suggest a different
  point on the same planet while waiting.
- **`flight_seconds`** (2–60) sets how long the trip there takes,
  apart from loading and waiting for room.

- **`orbit`**: its place in the system, in steps from the middle.
- **`climb`**: how many steps leaving it takes where its `gravity` is 1.

`orbit` and `climb` are both 0 to 10,000. A trip is as many steps long as

> `climb` × `gravity` of the planet it leaves + the difference between the
> two planets' `orbit`s

and burns the ship's weight as it lifts off × its thrusters' `burn` ×
those steps, in blocks of fuel. Landing is free. Going from an orbit of 10
to one of 11, with a `climb` of 2 and a `gravity` of 1, takes 3 steps. So
the trial mods' first ship (weight 187, 16 of it a full tank of fuel, and
burning 0.01) needs 5.6 blocks for it.

Fuel weighs something too, so a ship that's short needs more than the
difference: what's missing ÷ (1 − a block of fuel's weight × `burn` ×
steps). To an orbit of 50, 42 steps, that ship would burn 78.5 blocks as
it is, but needs 124 aboard to get there. If `burn` × steps × the fuel's
weight is 1 or more, no amount of fuel is enough, and the planet is out of
reach.

The ship's screen calls a planet by its **`name`**, which is its id in
title case if it's left out.

A [star system](#star-systems) lists its planets too, for the chart on the
pause menu. The two are apart: keep its planets in the order of their
`orbit`s, or the chart shows a planet further out than ships find it.

### Placing features

A planet's **`features`** list what the generator places on the land,
each a `feature` (from [`features/`](#features)) and a `placement`
saying where, by its `type`:

- **`surface`**: a `block` feature, on a share of the ground's columns
  (`chance`, 0 to 1, to a thousandth), standing in the voxel above it:
  the tufts of grass on the base game's plains. It goes on the ground's
  `top`, its `shore` just out of the sea and its bare `rock` (but not on
  cliffs), wherever its block's [`support`](#blocks) lets it stand: the
  loose stones on any of them, the Wick Tips on soil. A block with
  no `support` goes only on the `top`; one that can stand on none of the
  ground is an error.

  Its `feature` can also be a list of `{ feature, from, to }`, to put
  different things among different [trees](#trees): the base game's Lush
  Forest has Hushwood sticks where its Hushwood grows and Sailwood sticks
  among its Sailwood. Each spot takes the first whose range holds the pick
  the trees there grow by, and nothing if none does, all with the one
  `chance`. That needs a `cells` placement in the same `features`, and
  each feature goes only on ground they can all stand on:

  ```json5
  {
    feature: [{ feature: "birch_stick", to: -0.25 }, { feature: "oak_stick", from: -0.25 }],
    placement: { type: "surface", chance: 0.01 },
  }
  ```
- **`cells`**: trees, one to a cell of a grid where noise says so (see
  [Trees](#trees)). Its `feature` is a list of trees to choose among,
  each `{ feature, from, to }`.
- **`structures`**: `structure` features, at most one to a cell of a
  grid, standing on the ground (see [Structures](#structures)).
- **`depth`**: a `vein` feature, a number to a cell of a grid, within a
  range of depths under the ground (see [Veins](#veins)).
- **`pools`**: a `pool` feature, a number to a cell of a grid, sunk into
  the top of the ground or within a range of depths under it (see
  [Pools](#pools)).
- **`rocks`**: a `rock` feature, a number to a cell of a grid, standing
  on the ground (see [Rock formations](#rock-formations)).

For now the generator places one `cells` placement and one `structures`
placement on a planet; more of either is an error. It places any number of
the others, in the order they're listed; of `surface` features, each rolls
its own chance, and the first listed wins a column. A [biome](#biomes) has
`features` of its own, placed only in it.

### Days and the sky

A planet's `sky` says how long its days are and what colour the sky is
through them:

```json5
sky: {
  day: 1440,                        // optional: seconds from one midnight to the next, 1 to 10000000
  start: 0.3,                       // optional: the time of day a new world starts at (0, the default: midnight)
  colors: [                         // at least one, in order of `time`, each once
    { time: 0.21, color: "#070b1c", light: "#44506f" },
    { time: 0.255, color: "#e9a06a", light: "#b88a78" },
    { time: 0.3, color: "#87bff2", light: "#ffffff" },
    // ...
  ],
}
```

A time of day is a number from 0 up to 1: 0 is midnight, 0.25 sunrise,
0.5 noon and 0.75 sunset (by convention; nothing but the colours makes
them so). At each `time` in `colors`, `color` is the sky's colour (the
clear colour, which the fog in the distance fades into) and `light` sky
light's colour at full strength: white lights the world as its textures
are, a darker colour dims it and a tinted one tints it. Between two
times the colours blend, and past the last time they blend back into the
first, across midnight; one entry is the sky all day. Block light isn't
touched, so lamps are as bright at night.

The world's time goes on 20 ticks a second while the game runs (not
while it's paused), and is saved with the world (see
`docs/world-format.md`). With no `day`, the time of day stays at `start`
for good. The `time` server command says the day and the time
(`day 3, 07:12`), and `time set` moves the world on to the next time of
day it names: `midnight`, `sunrise`, `noon`, `sunset`, a clock's `HH:MM`,
or a number from 0 to 1. It never takes the world's time back.

How bright the day is, its daylight (0 to 1), is the luminance of the
`light` colour: 1 for white, about 0.08 for the base game's night blue.
Gameplay goes by it, since sky light's levels in the voxels are the same
by night as by day: films of fluid evaporate as much slower, and scripts
read it as `world.time().daylight` (see `docs/scripting.md`), as the
test mods' solar panel does.

The sky can also hold the planet's star, its moons and stars, all
optional, drawn as plain discs and points far beyond the land:

```json5
sky: {
  // ...
  tilt: 20,                         // optional: how far south (+Z) of overhead their paths pass at their highest, 0 to 80 degrees
  star: { color: "#fff1c2", size: 8 },  // the planet's star: its colour, and how wide it looks, more than 0 to 60 degrees
  moons: [                          // optional, any number
    { color: "#d9dbe6", size: 5, period: 1.04, phase: 0.8 },
  ],
  stars: { count: 900, color: "#e6ebff", size: 0.35 },  // 1 to 10000 of them; the biggest's size, more than 0 to 2 degrees
}
```

The star follows the time of day: it rises in the east (+X) at 0.25,
is highest at noon (overhead, or `tilt` south of it), sets in the west
at 0.75 and is under the ground at midnight. Key `colors` to it, so the
sky and the ground darken as it goes down: the base game's sky is day
until the star is about 15 degrees up, glows orange as it touches the
horizon, has its light dimmed by then, and is night once the star is
about 12 degrees under (0.21 and 0.79 with its tilt). Its height at a
time of day `t` is `asin(sin(360° × (t − 0.25)) × cos(tilt))`. A moon goes the same way
round, once every `period` of the planet's days (at least 0.1): a
period of 1 keeps its place against the star, a little more falls
behind it day by day. Its `phase` (0 to 1, default 0) is where it is
when the world's time is 0, as a time of day would put the star: 0.5
is highest. With no `day`, the moons stay where their phases put them.
A sky has at most 16 moons. A moon is drawn in front of the star and
of the moons after it in the list. The stars are scattered over the whole sky the same way every
time, each its own size (half `size` to `size`) and brightness, and
turn with it once a day; they show as the sky's colour darkens, fully
in a night's near-black and not at all once it's as light as a
sunset's deep blue. Everything in the sky sets behind the horizon, at
eye level, whether or not there's land drawn there to hide it.

The world's other planets can show in the sky too, so a player sees
where they might go (`planets`, optional, at most 16):

```json5
sky: {
  // ...
  planets: [
    // Another of the loaded mods' planets, by id (not this one); its
    // colour, how wide it looks (more than 0 to 60 degrees), and its
    // way round the sky, as a moon's `period` and `phase`.
    { planet: "masses", color: "#b48ce6", size: 6, period: 1.02, phase: 0.13 },
    // `lit: false`: drawn whole, as a moon is, rather than lit by the star.
    { planet: "varied", color: "#e8e4c8", size: 2, period: 0.97, phase: 0.85, lit: false },
  ],
}
```

Each goes round the sky as a moon does. Its `phase` is how far round
from the star it is (in a period of 1, it keeps that place): near 0 it
hangs beside the star, near 0.5 opposite it. A planet is lit by the
star from where the star is in the sky, as a moon would be: beside
the star it's a thin crescent, a quarter of the way round it's half
lit, and opposite it it's full. Its dark side is see-through, so the
sky and stars show there, and the lit part shows by day as well as by
night, more plainly the bigger it is. The planets are drawn behind
the moons and the star, in front of the stars, the first in the list
nearest, and fade behind the rain's clouds as the moons do. A planet
naming one no loaded mod has, or itself, doesn't load.

### Calendar and seasonal weather

A planet with `sky.day` can repeat a calendar. Each season lasts
`days` local days (1–65535), including the first day, which starts at
`sky.start`. The date changes at midnight. Time comes from the shared
world clock, so a visit to another planet advances the date at home.
The HUD shows local time and the day within the season. Without a
calendar it shows the planet's day number, or just its fixed time if
the sky never moves.

```json5
calendar: {
  days: 7,
  seasons: [
    { name: "Bloom", sky: "#87bff2", light: "#ffffff", temperature: 16,
      dry: [900, 2100], precipitation: ["rain", "rain", "storm"] },
    { name: "Sun", sky: "#58adee", light: "#fff5dc", temperature: 26 },
  ],
},
```

List 1–256 seasons. Names are unique words of up to 16 letters,
digits, underscores or hyphens. `sky` replaces the clear sky colour at
full daylight and `light` tints the landscape, fading with daylight.
`temperature` is optional, in degrees Celsius for scripts. These values
do not change the daylight used by machines or add hazards.

Each clear spell uses the current season's `dry` range in seconds if
given. Each wet spell picks one entry from that season's
`precipitation` list with equal odds. Repeat entries for greater odds.
Omitting the list or leaving it empty gives ordinary rain on a wet
planet. A spell in progress finishes normally across midnight. A
calendar on a dry planet needs no weather entries.

Declare the other choices under `weather.variants`, for example
the following storm in a planet that already defines rain.

```json5
variants: [
  { name: "storm", wind: [16, -6], drift: 0, gloom: 0.96,
    tint: "#8493b4", rain_volume: 1, sound: "wind",
    look: { color: "#c5dafe", opacity: 0.65, speed: 23, size: [0.035, 1.1], count: 1800 } },
],
```

Variant names follow the same word rules and are case sensitive.
`rain` and `clear` are reserved. `look` and `gloom` work as below.
`wind` is horizontal speed [x, z] in blocks per second (−30 to 30 each),
with gusts. `drift` adds flutter (0–5 blocks per second). Compact
particles turn toward the viewer and long streaks lean with the wind.
`tint` filters the sky and its light as the spell builds.
`rain_volume` multiplies the rain loop (0–1), and the optional
`sound` plays alongside it. All forms deliver the same counted fluid
at the same strength. Frozen precipitation melts on arrival.

Try `/time season Bloom 3` to advance to day 3 of Bloom at the same
local time (day 1 if omitted). This advances the whole world's time
and may bring other scheduled work due. Use `/weather storm 1 120` to
start two minutes of storm, even out of season. On Alderra try
`/time season winter` and `/weather snow`. A change between two wet
spells fades the first out before the next comes in.

### Weather

A planet's `weather` says how it rains there; without one it never
does. Dry spells and rains take turns, each lasting a time picked
between its two, a rain as hard as a strength picked between
`strength`'s two:

```json5
weather: {
  fluid: { block: "water" },        // the fluid rain is
  rate: 0.0005,                     // blocks a second on each open column in the heaviest rain, more than 0 to 0.1
  dry: [1200, 3600],                // a dry spell's length, seconds: from, to (each 1 to 10000000)
  wet: [180, 600],                  // a rain's length, likewise
  strength: [0.4, 1],               // how hard a rain falls: from, to (each more than 0, at most 1)
  gloom: 0.55,                      // optional: how much the heaviest rain greys and darkens the sky, 0 (default) to 1
  sound: "rain",              // optional: the rain's sound, looped while it rains
  // Optional: the puddles it leaves on level ground.
  puddles: {
    cover: 0.12,                    // the share of the level ground under them at the most, more than 0 to 1
    after: 0.15,                    // how much rain covers that much, in blocks deep, 0.001 to 10
    spacing: 7,                     // about how far apart they are, in blocks, 2 to 64
  },
  // Optional: how it gathers in hollows, dips walled in all round.
  hollows: {
    depth: 0.5,                     // how deep it fills one, in blocks: at least the fluid's `film`, at most 1
    floor: 64,                      // the most blocks its floor may have (64 is 8 by 8), 1 to 256
  },
  // Optional, as is each of these: how the rain looks falling.
  look: {
    color: "#b8c7e6",               // a streak's, in full daylight; default a pale tint of the fluid's `view` colour
    opacity: 0.55,                  // how solid it is, 0 to 1
    speed: 22,                      // blocks a second, 0.1 to 60
    size: [0.03, 0.7],              // how wide and long, in blocks: 0.005 to 1, and 0.005 to 4
    count: 700,                     // how many around the camera in the heaviest rain, 0 to 2000
  },
}
```

The numbers in `look` there are its defaults. It changes nothing but
the look: how much falls is `rate`'s.

What the world's weather is now, and when it next changes, is saved
with it (`docs/world-format.md`); the same world plays the same weather
every time.

What rain leaves lying is real fluid, and goes by how much has fallen on
the whole planet, so it's the same wherever anyone stood. `rate` times the
rain's strength, a second, makes the land wetter; it dries again at the
fluid's `evaporation`, slower at night and in the rain. Under open sky
(rain falls through leaves, and what nothing collides with, such as a
torch or a flower):

- `puddles` spread over level ground, more than two steps from anywhere
  lower, and shrink as it dries: patches of a film just too thin to
  spread (less than the fluid's `film`), the same ones each time.
- `hollows` rise by as much as has fallen, up to `depth`. They don't dry
  up, and what's taken from one comes back only as more rain falls.

Slabs, stairs and other blocks that take part of their voxel hold none,
nor wall a hollow in, nor does the ground within two steps of them. On
slopes, ponds and the sea, rain soaks away. On a fluid it reacts with
(lava), it lands as drops, near players. What rain makes is counted: the
`fluids` command says it, as `made: rained`.

While it rains the sky and sky light grey and darken by `gloom` times its
strength, the star, moons, planets and stars fade behind the clouds, and
raindrops fall around the camera. Its `sound` loops while it rains, as loud as the rain is hard, and quieter under cover: as
loud as the sky light at the eyes is of full, but at least 0.3 under a
roof with open sky within 12 blocks above, and silent deeper under
cover than that.

The `weather` server command says the weather (`raining, 0.80 hard, for
4m 10s`, or `dry for 25m 03s`); `weather rain [<strength> [<seconds>]]`
makes it rain (1, the hardest, by default) and `weather clear
[<seconds>]` stops it, each for the seconds given or a time picked from
the planet's.

### Music

A planet's **`music`** is what plays there now and then, with silence
between: its `tracks`, each a [sound](#sounds-1) and a `when` (the same
conditions as an [atmosphere](#hazards)'s: `above`, `below`,
`sky_light`, `time`, `rain` and `submerged`), and `silence`, how many seconds of quiet come
between one track and the next, from the first to the second, picked
at random each time (default `[120, 360]`). Into a world, the first
track comes sooner, after a sixth to a half of the shortest silence.
A track can also name `biomes`, a list of biome ids. A missing or empty
list allows any location. Otherwise the player's current biome on this
planet must match one of the ids. While the biome is unknown, or in a
world without biomes, only unrestricted tracks can play.
When a silence ends, one of the tracks matching both the biome and
`when` plays at random. With none, it looks again after 15 seconds. A
track plays to its end wherever the player goes. Tracks play as they
are, not from a place and at their own pitch (a sound's `pitch` isn't
used for music), at their sound's `volume` times the player's music
volume and overall volume (in the settings).
Headless runs and tests count each as it starts (the `sounds`
command). Left out, the planet has no music.

```json5
// planets/home.json5
{
  // ...
  music: {
    silence: [120, 360],
    tracks: [
      // The meadow's day and night tracks. The other regions have their own pairs.
      { sound: "glowing_meadow_day", biomes: ["meadow"], when: { time: [0.25, 0.75] } },
      { sound: "glowing_meadow_night", biomes: ["meadow"], when: { time: [0.75, 0.25] } },
    ],
  },
}
```

Sound files can be in folders under `sounds/` (`"glowing_meadow_day"` is
`sounds/music/glowing_meadow_day.ogg`), and so can sound definitions
(`sounds/music/glowing_meadow_day.json5` is the sound `glowing_meadow_day`). A
file is at most 4 MiB, a few minutes of music at a modest quality.

### Ambience

A planet's **`ambience`** is background sounds, each looped while its
`when` holds for the player (the same conditions as music's), fading
in over a second as it starts to and out as it stops: wind up high, a
cave's hush deep down. Each plays its sound's first file at its
`volume`. Left out, none.

```json5
ambience: [
  { sound: "wind", when: { above: 60, sky_light: [13, 15] } },
  { sound: "cave", when: { below: 0, sky_light: [0, 2] } },
],
```

### The land's shape

A voxel is solid where a density is above 0, and the planet's `shape`
picks the generator that works it out, by its `type`: `land`, land on
a surface, with overhangs and sheer cliffs where it's rugged (the base
game's), or `masses`, land in three dimensions, thinning out upwards
into floating masses and arches.

#### `land`

The ground's height in each column is the sum of a few noises, each
mapped through a curve:

```json5
shape: {
  type: "land",
  height: 22,                       // where all the noise is 0
  hills: { scale: 80, octaves: 3, height: 36 },  // rolling hills, everywhere
  continents: {
    scale: 900, octaves: 4,
    height: [[-1, -45, 0], [-0.15, 0, 0], [0.1, 0, 0], [1, 110, 0]],
    mountains: [[-0.6, 0.25, 0], [0, 0.6, 0.8], [0.6, 1, 0]],
  },
  erosion: { scale: 500, octaves: 3, ruggedness: [[-0.7, 1, 0], [0.3, 0, 0]] },
  peaks: { scale: 300, octaves: 4, height: [[0, -35, 0], [1, 150, 350]] },
  rock_line: 100,                   // from `height` up, bare rock
  cliff: 4.5,                       // this steep (blocks up a block across), bare rock
  calm: { radius: 200, edge: 300 }, // optional: around the origin, the hills alone
}
```

Every noise has a `scale` (the size of its largest features, in blocks
sideways) and `octaves` (1 to 8 layers, each with detail half the size
of the last). Heights, levels, scales and every number in a curve are
within ±1048576 (2²⁰), and not `NaN` or `Infinity`; the ground's height
is kept within four times that, so a curve carrying on past its knots
can't break generation. A curve is a list of knots, `[x, y, slope]`, in order of
`x`: a smooth curve through each `y` with that slope there, carrying on
in a straight line past the first and last. The noises go from -1 to 1:

- `continents.height`: the land's height overall, lowland basins to
  plateaus, added to `height`.
- `continents.mountains` and `erosion.ruggedness`, each 0 to 1,
  multiply into how much of the peaks shows.
- `peaks.height`: ridged noise (0 in valleys, 1 on crests) to height,
  where the land is at its most rugged and mountainous.
- `hills.height`: how far the hills move the ground up or down.

Inside `calm.radius` of the origin the land is `height` and the hills
alone; the rest fades in over the next `edge` blocks. A ring like this
(`calm`, and `clearing` below) has a `radius` of 0 or more and an
`edge` of more than 0.

Optional `shape.shelves` sets local heights after terracing. For example,
`[{ at: [64, 92], height: 21, area: { radius: 12, edge: 24 } }]`
levels a circle about x 64, z 92, then blends back into the surrounding
height and ruggedness over 24 blocks. Later entries apply to the result
of earlier ones. Caves and features can still interrupt the surface.

Where the land is rugged (its `erosion.ruggedness` times its
`continents.mountains`, and none in the calm land), two more things
can shape it, each optional and each as much as it's rugged:

```json5
  // 3D noise moving the ground in or out by up to `depth` blocks:
  // squashed upwards, it lays out ledges and overhangs.
  overhangs: { scale: 40, squash: 4, octaves: 3, depth: 20 },
  // Steps `step` blocks tall: a flat ledge for `ledge` of each, then a
  // sheer cliff up to the next. Noise `scale` blocks across moves them up
  // and down, so they don't all line up.
  cliffs: { step: 14, ledge: 0.8, scale: 160 },
```

Rivers and plateaus, each optional too, change the land everywhere
(not only where it's rugged):

```json5
  // Channels where a noise is within `width` of 0, their beds at `bed`
  // (under the sea's level, they fill with the sea's fluid), banks
  // rising to the land within `banks` more. Land up to `reach` blocks
  // over the bed is cut down to it; higher, a valley up to `reach` deep,
  // shallowing to nothing where the land is three times `reach` over the
  // bed. So rivers run through lowlands and plains, climb out of the
  // water into valleys in the hills, and cut canyons through plateaus.
  rivers: { scale: 700, octaves: 3, width: 0.035, banks: 0.1, bed: 8, reach: 40 },
  // Where a noise is over `threshold`, the land rises to a flat top
  // `height` blocks over the shape's `height`, reaching it `edge` more
  // over: smaller for steeper sides. Only land no further below the top
  // than `height` rises all the way; it fades out by twice that, so no
  // plateau stands up out of a basin. Higher land is left as it is. The
  // hills wobble the edge, and a tenth of them stays on the top.
  plateaus: { scale: 450, octaves: 2, threshold: 0.5, edge: 0.1, height: 34 },
```

`width`, `banks` and `edge` are more than 0, at most 1; `threshold` is
-1 to 1, and `reach` and `plateaus.height` more than 0. Inside a river the land is smooth: no
overhangs or cliffs. Neither changes the calm land around the start.
The base game's planet has both (`scenarios/rivers-and-plateaus.txt`).

Caves, also optional, are carved out of `land`'s ground under its
surface, wherever it is (not only where it's rugged):

```json5
  caves: {
    depth: 96,                      // how far under the surface, 1 to 1024
    // Winding tunnels, where two noises are both within `width` of 0.
    tunnels: { scale: 72, squash: 1.6, octaves: 2, width: 0.1 },
    // Caverns where a noise is over `threshold`, from `below` blocks
    // under the surface, fading in over 16 blocks.
    caverns: { scale: 80, squash: 2, octaves: 2, threshold: 0.6, below: 40 },
  },
```

`tunnels` and `caverns` are each optional; `width` is 0 to 1,
`threshold` -1 to 1 and `below` 0 to `depth`. Tunnels narrow to nothing
over the last 16 blocks of the depth, and can open at the surface,
where nothing grows over them. Caves don't change the ground's layers:
their floors and walls are what the ground was there, rock deep down.
Above `sea.level` they're dry. Below it, those under the sea are
flooded with `sea.fluid`, and those under land are dry: nothing is
carved below the sea's level under land next to the sea, nor under the
sea where it or a column next to it is less than 3 blocks deep, so the
sea never meets a dry cave, no flooded pit opens in a beach, and
nothing flows when they load. Underground, where no sky light reaches,
the fog closes in to the chunks loaded around the player and darkens,
so a cave that runs on past them fades into the dark. See `scenarios/caves.txt` on the fixture planet.

On a planet with land caves, optional `cave_cover` at the planet root
places patches of growth in dry carved cells away from open shafts.
Give a `floor` or `ceiling` block state or both. The floor takes priority
where only one block fits. For example, Eshara uses

```json5
cave_cover: {
  floor: { block: "bellows" }, ceiling: { block: "glass_threads" },
  below: 6, scale: 15, threshold: 0.16, chance: 0.28,
},
```

`below` is the minimum depth in blocks. Above the 3D noise `threshold`
(−1 to 1, with `scale` in blocks), each eligible space has probability
`chance` (0 to 1, rounded to thousandths) of growing a block.

### Connected underground habitats

For land, optional `galleries` at the planet root takes over from
`shape.caves` in generator 9 worlds. Generator 8 worlds still use
`shape.caves`. Leave out `cave_cover` when using galleries. An example
from the test mods, simplified to one habitat, is

```json5
galleries: {
  spacing: 80, drop: 32, descent: 0.38, start: 24, exit_height: 24, entrances: 0.7, clearing: 20,
  scale: 160, squash: 2, depth: 200,
  habitats: [{
    bias: 0, deep: 0, width: 4, radius: 15, height: 10,
    floor: { block: "stone" }, fluid: { block: "water" }, pool_radius: 4, pool_chance: 1,
    fringe_chance: 0.42, fringe: { block: "mushroom" },
    plant: { block: "loose_stone" }, hanging: { block: "hanging_mushroom" }, chance: 0.05,
    deposit: { block: "stone", properties: { ore: "iron" } }, richness: [0.16, 0.35], below: 0,
  }],
},
```

Each junction connects east and south, with chance `descent` of dropping
one level on each path. Its neighbors can connect back. `spacing` (72–160)
and `drop` (28 to half the spacing) are typical distances in blocks.
The top junctions are `start` blocks below sea level (20–64). Each can
grow a ramp toward daylight with probability `entrances`. The ramp aims
for `exit_height` blocks above sea level (at least 1). For one-block
steps even at maximum jitter, `drop + 8` must fit within 74% of
`spacing - 20`, and `start + exit_height + 4` within 80% of
`spacing`. High ground can cover a ramp. Raise the exit and increase
spacing on planets with high plateaus. The sea and the `clearing` radius around the starting
coordinates keep solid roofs.

Optional `rift_chance` (0–1) cuts a ravine through some passages. Its
probability scales with the square of the shallower end's fraction of
`depth`, or the square root of its relief fraction if greater. Set
`rift_depths: [24, 48]` when enabling rifts. The two maximum drops
(in blocks, 1–48, lower first) apply at full depth and full relief.
Wall shelves vary in width and can end at a drop. Optional
`arch_chance` (0–1) leaves a short rock arch across some lengthwise
fissures, with open space beneath it. Entrance ramps stay intact.

Optional `relief_depths: [start, end]` blends from ordinary caves at
`start` blocks below sea level to full relief at `end` (at least one
block deeper). Vaults widen and rise, rock pillars and stepped shelves
form outside pool banks, and some rifts run lengthwise between ledges.
At full relief, rooms can reach 68 blocks high and rifts can drop 48
blocks. With this setting, `branch_chance` (0–1, default 0) adds diagonal
connections, scaling with the square root of the relief fraction.

A habitat's optional `min_depth` delays it until that many blocks
below sea level. Give at least one habitat available at depth zero. Each junction scores every habitat, so adding more
increases generation work. Each score uses the habitat’s own 3D noise plus
`bias` and a share of `deep` (both −1 to 1). The share rises from zero
at sea level to one at `depth` blocks below it, then stays there.
`scale` sets the noise size in blocks, `squash` its vertical compression.
The highest score chooses the room. Passage half width (3–7) and vault
height (5–16) blend along the path. Room `radius` (9–20) varies locally.

A positive `landmark_chance` reserves a habitat for isolated rooms. At
each junction one draw gives each landmark its configured share (sum at
most 1). Outside its `min_depth` and optional inclusive `max_depth`, its
share goes back to ordinary terrain. Optional `galleries.landmark_spacing`
(0–256 blocks, default 0) keeps centers of the same landmark apart in
three dimensions. Only candidates with the lowest seeded rank in range
survive, so the final frequency can be lower than the draw chance. These rooms use their own radius,
height and decoration. Approach tunnels use the ordinary habitat noise.
Keep an ordinary habitat at depth zero. Optional `roots` names a solid
standalone block for tapered clusters hanging from a chamber ceiling.

Use full, watertight blocks for the `floor` and the terrain galleries pass
through, including biome soil, shore, strata and veins. With
`local_floor: true`, the floor also follows local strata. A pool relies on
the rock or soil just below its water. Partial blocks such as slabs can
let water through or leave growth unsupported. The loader does not check
every terrain substitution. Optional passable `plant` and `hanging`
grow on floors and ceilings at `chance`. Both need either no support rule
or a `solid` support rule because their host can vary. Only the fringe
can require a particular substrate. From `below` blocks under sea
level, a room can have a one-block-deep pool of `fluid` at `pool_chance`
and patches of solid `deposit`, colored by local strata, around its
center. Set `pool_radius` to 2–12 blocks. Optional `channel_chance` (0–1) makes
a share of basins winding channels across the chamber instead of lakes.
Lakes and channels vary in orientation, bend and width. They recede
where another gallery cuts into the bed or its neighbors within six
blocks below the fluid, so a lower cavern can break up or remove a pool.
`richness` gives the chance per eligible
four-by-four area at sea level and at `depth`, varying linearly between
them. Each seam exposes the
local rock around its core. In habitats with deposits, floor cover stays
on the level bank, clear of steep ledges and thin overhangs. Pools use the planet’s `sea.fill` for their initial level and
never refill themselves. Optional `fringe` grows on the bank at `fringe_chance` or
around the center if no fluid is configured. Probabilities are 0–1.

### Terrain noise

A 3D noise's `squash` is how much smaller its features are upwards than
sideways, 1/64 to 64. `overhangs.depth` is 0 to 256, `cliffs.step` 1 to
1024 and `cliffs.ledge` 0 to under 1. With neither, the land is a
heightmap: one height a column, solid below and air above. The test
mods' `rugged` planet shows them off (`scenarios/rugged-land.txt`).

#### `masses`

Land in three dimensions: solid where 3D noise (-1 to 1) plus a curve
by height is above 0.

```json5
shape: {
  type: "masses",
  height: 30,                       // what trees' kinds are picked from
  noise: { scale: 72, squash: 1.6, octaves: 4 },
  // Height to what's added to the noise.
  density: [[0, 1.5, 0], [24, 0.5, -0.03], [60, 0, -0.008], [120, -0.45, -0.008], [170, -1.2, 0]],
}
```

Above 1 the land is solid whatever the noise, under -1 air, so the
`density` curve's first knot's `y` is more than 1 and its last's less
than -1, each with a slope of 0 or less: solid all the way down, air
all the way up. The two are at most 4096 blocks apart. Between, where
the curve is near 0, the noise makes masses, arches and floating land.
As on `land`, trees and structures stand on the highest top of each
column, and the cover grows on every top. The test mods' `masses` planet shows it
(`scenarios/floating-masses.txt`).

Changing a planet changes the land every world on it has yet to make.
What a world has already saved stays as it was, so there can be seams
where the two meet.

### Biomes

A planet can have **`biomes`**: kinds of land, each with its own ground
and shape, picked column by column by the planet's climate. Each biome
is a file of its own, `biomes/<name>.json5`, which the planets that have
it list by id:

```json5
// planets/home.json5
biomes: {
  // The planet's own climate: noises by any names it likes, each -1 to 1.
  climate: {
    warmth: { scale: 700, octaves: 3 },
    damp: { scale: 500, octaves: 3 },
  },
  blend: 0.4,                       // how far apart in the climate biomes blend
  list: ["grassland", "desert"],    // where two are as near, the first wins
}

// biomes/desert.json5
{
  // Where it is: a range of each climate noise, -1 to 1.
  climate: { warmth: [0.3, 1], damp: [-1, 0] },
  // Optional: its ground, where it isn't the planet's.
  ground: {
    top: { block: "soil", properties: { soil: "sand", turf: "none" } },
    soil: { block: "soil", properties: { soil: "sand", turf: "none" } },
    depth: 6,
  },
  // Optional: how it changes the planet's `land`.
  land: { height: -4, hills: 0.3, rugged: 0 },
}
```

Every column has a place in the climate: the value of each of the
planet's `climate` noises there (`scale` and `octaves` as for `land`'s
noises, at most 8 of them, any names but these two), and two of the
land's own: **`inland`**, how far inland and high the land is overall
(`continents`' noise), and **`smooth`**, how worn smooth it is
(`erosion`'s). A biome's `climate` is a range, `[low, high]` within -1
to 1, along each it names; along any it leaves out it's anywhere. A
column is the biome whose ranges it's nearest (outside a range, by how
far; inside all of them, 0), the first listed of those as near. A
biome naming a climate its planet doesn't have is an error, as is a
planet listing a biome that isn't there.

For larger regions, add **`regions`** inside the planet's `biomes`.
Each listed biome gets its own noise field seeded by the world seed and
its qualified ID. The highest score wins, with ties going to the first
listed. The score is twice the region noise plus the biome's optional
`bias`, minus its distance outside its climate ranges times
`climate_weight`. The planet shapes the terrain first and ignores biome
`land` modifiers in this mode. A biome can prefer a range of `elevation`
in blocks and `rugged` from 0 to 1. These describe the broad terrain
including plateaus, before river cuts and cliff steps, with local hill
height subtracted. Both are zero on a `masses` planet. For example,
`climate: { elevation: [-1024, 25], rugged: [0, 0.04] }` favors low,
gentle terrain. Outside those ranges the score falls gradually.

```json5
regions: {
  scale: 815, warp: 75,
  climate_weight: 2.4, elevation_scale: 16.8,
  transition: 0.16,
  bias: { glowing_meadow: 0.25, ancient_valleys: -0.45, stillwater_marsh: 0.44 },
},
```

- `scale` sets the spacing of the broad noise in blocks. Actual regions
  vary in size. `warp` bends the boundaries by up to that many blocks
  per axis (0 to `scale`).
- `elevation_scale` gives the number of blocks per unit of climate distance
  (1 to 1048576). Larger values weaken the effect of elevation.
- `climate_weight` (0 to 16) controls how strongly geography influences
  placement. A positive `bias` makes that biome more frequent. Values
  run from -4 to 4 and default to zero. Each key must name a listed biome.
- `transition` (0 to `blend`) mixes patches of the two leading biomes'
  ground, plants and trees where their scores are close. It leaves the
  region name, music, deposits and large features with the winner.
  A value of zero keeps the ground boundary sharp.

The test planet `regions` uses two fields. Without `regions`, climate
distance alone picks the biome as described above.

A biome's **`features`** use the same placements as a planet's. Each
can have one `cells` placement, one `structures` placement and any number
of `surface`, `depth`, `pools` and `rocks` placements. Biome surface
features get first chance at a column, then the planet's. A tree or
vein belongs to the biome where it stands or starts. A pool or formation
uses its center, a structure the middle of its rotated box. The whole
feature can extend across the border unless a vein requests `contained`. A pool outside its region never
competes with another for space. Where structures would overlap, earlier
candidates reserve their entire footprint, planet first, then biomes in
list order. Keep the order stable to keep the same landscape.

A `surface` placement can set `since_generator: 9` to keep new cover out
of generator 8 worlds. Omit it to scatter the cover in every world. Append
new cover after existing entries to keep their random rolls unchanged.

A positive `clearing` on pools and rocks protects both the origin and the
actual player start, including when the initial column was underwater and
the player starts on the nearest dry land.

```json5
// biomes/desert.json5
features: [
  { feature: "dead_bush", placement: { type: "surface", chance: 0.015 } },
  { feature: "iron_ore", placement: { type: "depth", depth: [4, 20], cell: 16, count: 3 } },
],
```

A biome's **`ground`** gives any of `top`, `soil`, `depth` and `shore`
(as the planet's); those it leaves out are the planet's. The `rock`
under every biome is the planet's. Grass of another colour is a turf
of another material on the top (the base game's Glowing Meadow has
`mint_grass`).

Without `regions`, a biome's **`land`** changes a `land` shape: `height` adds blocks to the
land's height (default 0), `hills` multiplies how high the hills are
(default 1, 0 to 16) and `rugged` how rugged the land is (default 1, 0
to 16; the result is kept within 0 to 1), which is how much of the peaks, overhangs and
cliffs show. `rivers` and `plateaus` (default 1, 0 to 16) change the
planet's rivers and plateaus there: under 1, rivers cut and plateaus
rise only that share of the way (0, none); over 1, rivers are that many
times as wide, banks and all, and plateaus more and wider, sides and
all. Neither makes them steeper. The land isn't one biome's but a blend of every biome
within `blend` (more than 0, at most 4) of the nearest in the climate,
the nearer the more, so it changes gradually across a border and never
steps: a wider `blend` makes the changes slower. Near the start the
biomes' land fades out with the rest of the shape (`calm`). A `masses`
planet's biomes change only its ground, picked by its own climate
(`inland` and `smooth` are 0 there).

The test mods' `varied` planet shows four (`scenarios/biomes.txt`).

### Trees

A `cells` placement splits the world into square cells, each growing at
most one tree, somewhere inside it. Everything about a tree comes from
the world's seed and its cell, so trees cross chunk borders whole.

```json5
{
  feature: [
    { feature: "oak", from: -0.25, to: 0.3 },
    { feature: "birch", to: -0.25 },
    { feature: "spruce", from: 0.3 },
  ],
  placement: {
    type: "cells",
    cell: 6,                        // 2 to 64 blocks
    forests: {
      scale: 160, octaves: 3,
      // The noise to the chance a cell grows a tree.
      chance: [[-0.45, 0, 0], [-0.25, 0.05, 0], [0.05, 0.05, 0], [0.35, 0.85, 0]],
    },
    clearing: { radius: 40, edge: 24 },  // optional: none where players start
    kinds: { scale: 300, octaves: 2, altitude: 80 },
    strays: 8,                      // optional: one in 8 is any of the trees (0, the default: none)
  },
}
```

Trees grow only on the `top`. Which one grows is picked by the `kinds`
noise (-1 to 1) plus 1 for every `altitude` blocks (more than 0) the
ground is above `shape.height`: the first in `feature` whose range holds
the pick (`from` included, `to` not; either can be left out) grows,
and where none does, no tree grows. Each is a tree feature (below).
Where two trees meet, a trunk goes through leaves and the first tree
keeps a voxel they both want; leaves fill only air and the `surface`
feature, and
nothing goes into the ground or the sea.

## Star systems

`systems/<name>.json5`: a star and the orbits round it. While the player
is on one of its planets, the pause menu shows it as a chart, with where
they are, the day and the time.

```json5
// systems/system.json5 (the test mods')
{
  star: "#ffd9a0",
  orbits: [
    { at: 0.6 },
    { planet: "home", at: 0.1 },
    { planet: "masses", at: 0.85, size: 1.5 },
    { at: 0.4, size: 0.5 },
  ],
}
```

- `star`: the star's colour.
- `orbits`: 1 to 12, the nearest the star first. The chart spreads them
  evenly, so there's no distance to give. Each has:
  - `planet`: the [planet](#planets) on it, by id, which has to be there,
    and on no other orbit of the system. Left out, the chart shows a
    dashed ring there and "Not visited": somewhere there's no planet to
    play yet.
  - `at`: how far round the star it's drawn, 0 to 1 clockwise from the
    right (0.25 is under the star). It stays there.
  - `size`: how big it's drawn, 0.5 to 2. Default 1. The planet the player
    is on is drawn larger.

A planet is drawn in the colours of its `ground.top`, `ground.shore` and
`sea.fluid`, from their textures. The one the player is on has its sky's
[moons](#days-and-the-sky) round it, as far round as they are in the sky.
A planet in more than one system is shown in the first loaded. One in none
has only stars behind the pause menu. The chart is all a system is for: it
doesn't change a planet's sky, or how far [ships](#where-ships-go) fly.

## Themes

`themes/<name>.json5`: the interface's colours. Every menu and the HUD are
drawn in the first theme loaded, so the base game's. With none, they're
plain grey.

```json5
// themes/orbit.json5
{
  panel: "#0e1022",
  raised: "#1b1e3b",
  sunk: "#080914",
  picked: "#3a3350",
  line: "#6d709a",
  faint_line: "#4b4f7a",
  text: "#ece7d8",
  faint_text: "#9d9fbb",
  accent: "#ffc45c",
  good: "#8bd48b",
  partly: "#e8a054",
  bad: "#f58076",
  energy: "#ffe08a",
  fire: "#f28c26",
  health: "#e04840",
  grave: "#9999a8",
  waypoints: ["#f2594d", "#fa9e33", "#fae04d"],
}
```

Each is a colour as `#rrggbb`, and all are needed:

- `panel`: behind everything in a menu and on the HUD, and the space
  behind the star chart.
- `raised`: what stands out from a panel: slots and buttons.
- `sunk`: what's sunk into one: text fields. It also dims the world behind
  a menu.
- `picked`: behind what's picked, such as a row of a list.
- `line` and `faint_line`: the lines around panels, and those around slots
  and the star chart's orbits.
- `text` and `faint_text`: words, and those that matter less. What the
  pointer's on has a line in `text`.
- `accent`: the line around what's picked, and the button a menu is mostly
  for (its words are in `panel`, so the two need to differ well).
- `good`, `partly` and `bad`: what's done or there's enough of, what there
  will be once more is made or is worth a second look, and what's missing
  or was refused.
- `energy`, `fire` and `health`: the bars of stored energy, burning fuel
  and the player's health. A [stat](#stats) has a `color` of its own.
- `grave`: the markers of the player's gravestones.
- `waypoints`: the colours a waypoint may have, 1 to 10. Waypoints are
  saved with their colour's place in this list, so add new ones at the end.

Words in `text`, `faint_text`, `good`, `partly` and `bad` go on `panel`,
`raised` and `picked`, so give each a contrast of at least 4.5 to 1 with all
three, or they're hard to read.

To give the base game other colours, [patch](#patches) its theme with those
to change:

```json5
// patches/defaria/themes/orbit.json5
{ accent: "#7fd6ff", line: "#5c8f9a" }
```

Sizes and shapes (the round slots, how thick the lines are) are the
engine's.

## Features

`features/<name>.json5`: something the terrain generator puts in the
world, which a planet places (see [Placing features](#placing-features)),
by its `type`: a `block`, a `tree`, a `structure` (see [Structures](#structures)),
a `vein` (see [Veins](#veins)), a `pool` (see [Pools](#pools)) or a
`rock` (see [Rock formations](#rock-formations)).

```json5
// features/tuft.json5: a block state, as a planet's ground names them
{ type: "block", block: "tuft" }
```

```json5
// features/cinderbloom.json5: `random` properties take any of their values,
// each as likely, wherever it's placed. Here, each flower faces its own way.
{ type: "block", block: "cinderbloom", properties: { color: "red" }, random: ["facing"] }
```

A tree:

```json5
// features/oak.json5
{
  type: "tree",
  log: { block: "log", properties: { wood: "oak", axis: "y" } },  // the trunk, upright
  leaves: { block: "leaves", properties: { wood: "oak" } },
  forms: [
    { weight: 1, trunk: [6, 7], crown: { layers: [[-3, 2], [-2, 3], [-1, 3], [0, 2], [1, 1]] } },
    { weight: 3, trunk: [4, 6], crown: { layers: [[-3, 2], [-2, 2], [-1, 1]] }, top: "cross" },
  ],
}
```

Each tree grows in one of its `forms`, picked by `weight` (1 or more,
1 unless given). A form's trunk is `trunk[0]` to `trunk[1]` blocks tall (1 to
64), picked for each tree, and its crown is one of:

- `layers`: rounded layers of leaves, each `[y, radius]`, `y` blocks
  from the top of the trunk (up or down, at most 64) and `radius` (0 to
  8) blocks out from it. Layers of radius 1 and 2 keep each corner or not at
  random.
- `tiers: { lowest, widest, wider_from }`: a cone of tiers from
  `lowest` (a range, as `trunk`, 0 to 64: the lowest tier's height
  above the ground) up to the top of the trunk, wider and narrower in
  turn going down, at most `widest` blocks out (1 to 8), or one more on
  trunks at least `wider_from` tall (optional; `widest` is then at
  most 7).

`top` is what's on top of the trunk: `none` (the default), `cross`
(five leaves level with the top) or `spire` (the cross and a leaf on
it). The trunk takes the place of leaves in its way.

#### Trees in shapes of their own

A form can take its shape from a [structure](#structures) instead of a
`trunk` and `crown`: branches, a bent trunk, roots, whatever its layers
draw.

```json5
// features/bent_oak.json5
{
  type: "tree",
  log: { block: "log", properties: { wood: "oak", axis: "y" } },
  leaves: { block: "leaves", properties: { wood: "oak" } },
  forms: [{ structure: "bent_oak", root: [5, 2] }],
}
```

| Field | Default | Meaning |
|---|---|---|
| `structure` | needed | The structure, from a mod's `structures/`. |
| `root` | its middle | `[x, z]`, counted from 0: the log in its bottom layer that the tree grows from. |
| `turn` | `true` | Whether each tree is turned one of four ways, picked for it. A log on its side turns with it. |
| `weight` | `1` | How likely the form is, against the others. |

The structure is made of the tree's `log` and `leaves` blocks alone, in any
of their states, so a branch can be a log with `axis: "x"`. Air and what a
layer leaves blank are left out: a tree never clears what's around it. It
may reach 8 blocks sideways from its root. Its bottom layer stands on the
ground's level at the root, and on a slope what would be in the ground
isn't placed.

It's a natural tree like any other: it's felled whole, branches and all,
and its leaves decay (below). In the game, the
`/structure` command ([Structures](#structures)) writes such a file from
what you've built. The forms of one tree can be of several kinds.

Or a [script](#scripts) can shape each tree, so no two are alike:

```json5
forms: [{ script: "crooked_oak" }],
```

| Field | Default | Meaning |
|---|---|---|
| `script` | needed | The script whose `on_shape` says where the logs and leaves of each go. |
| `weight` | `1` | How likely the form is, against the others. |

It's given random numbers from the world's seed, and has limits of its own:
see "Shaping trees" in [scripting.md](scripting.md#shaping-trees). It may
reach as far as a structure, and be 64 blocks tall.

#### Chopping trees

A tree can be felled whole, and its leaves can decay once nothing holds
them, whatever blocks it's made of. It does neither unless it says so,
with these optional fields beside `forms`:

```json5
felling: { tool: "axe", cost: 0.4 },
leaf_decay: 60,
```

| Field | Default | Meaning |
|---|---|---|
| `felling` | not felled | Lets one cut take the whole stem: see below. Normal mining rules and hit scripts still apply. |
| `log_fluid` | none | A finite spill per matching tree log when mined, felled or destroyed. For example, `{ logs: "log", fluid: { block: "water" }, fill: 0.125 }`. `logs` is a block matcher, `fill` is in blocks (above 0 through 1). Only as much as fits flows out. Only terrain trees spill. Placed logs and sapling-grown trees stay dry. |
| `leaf_decay` | `0` | World ticks (20 per second) for unsupported leaves to fall. 0 keeps them. |
| `script` | none | The [script](#scripts) whose `on_fell` has the last word as the tree is felled: which logs come down, what that costs the tool and where they go, or that it stays up. See "Felling trees" in [scripting.md](scripting.md#felling-trees). |

Both terrain and `world.place_feature` record which parts belong
to the tree. Ordinary placement never joins a tree. Items and recipes
see the same blocks either way.

`felling` says how the tree comes down:

| Field | Default | Meaning |
|---|---|---|
| `tool` | needed | The kind of tool that fells it, any but `"hand"`. |
| `cost` | needed | The extra fraction of a log's hardness for each other log coming down, from 0 to 1. At 0.4, four logs take 2.2 times the hardness of one. |
| `sneaking` | `"log"` | What a sneaking player's cut does: `"log"` cuts one log at normal speed, `"tree"` fells the tree as standing does, and `"only"` makes sneaking the one way to fell it (standing cuts one log). |
| `too_worn` | `"log"` | What a tool does that hasn't the [durability](#items) left to pay for every log: `"log"` cuts one log, `"part"` cuts as many as it can pay for, those nearest the cut first, and `"tree"` fells the whole tree and breaks. |
| `logs` | `"all"` | Which logs come down: `"all"` of those left, below the cut and across gaps too, or the one cut and those higher up (`"above"`), leaving a stump. |
| `min_hits` | `2` | The fewest hits it takes from an uncracked log, however good the tool, 1 to 100. |
| `wear` | `1` | What each other log wears the tool, as a share of what mining it on its own would, 0 to 10. |

Chop any trunk log of the tree in survival. Creative, a stem of one log
and a stem reaching an unloaded chunk cut just the one. Logs go to the
player as usual. Extra drops that won't fit land on the ground.

Cracks stay on the aimed log. Each swing uses the current tool, sneak
state and remaining damage. Felling spends the wear of the ordinary
hits it saves on that log, charging the balance for all logs when the
stem breaks. A swing that hasn't saved an ordinary hit yet costs no
wear. Hit scripts run on the aimed log, whose damage per ordinary hit
also prices the other logs. Extra breaks are voxel edits.

Each leaf is held by the closest height of its tree's trunk or one
level either side, or on a tree in a shape of its own, by any of its logs
near enough: a block further than its furthest leaf is from a log. Where
crowns overlap, either can support the leaf.
Once unsupported, leaves drop in the world what they give with no tool
in hand (see [Drops](#drops)), spread from a fifth of `leaf_decay` to its
full duration. Busy forests can take longer. Unloaded support waits for
its chunk. Reloading checks the remaining leaves again and starts their
delay afresh.

A tree in a shape of its own may stand by a slope or a rock formation that
takes the place of some of its logs. The land grows it without the leaves
only those would hold.

### Veins

A `vein` feature is a cluster of one block in the ground, in place of
what it's made of: ore in rock.

```json5
// features/iron_ore.json5
{
  type: "vein",
  block: { block: "stone", properties: { ore: "iron" } },
  size: [4, 10],                                         // blocks in each, 1 to 64
  replaces: { block: "stone", when: { ore: "none" } },   // a matcher of blocks
}
```

A planet places them with a `depth` placement in its `features`:

```json5
{
  feature: "iron_ore",
  placement: {
    type: "depth",
    depth: [12, 64], // under the top of the ground: 0 is the top's own voxel; at most 4096
    cell: 16,        // the world is split into columns of cells this many blocks across, 4 to 256
    count: 2.5,      // veins in each cell, 0 to 64: here 2 in every cell, and a 3rd in half of them
  },
}
```

With `repeat_below: true`, the endpoints are depths below sea level.
The inclusive band must be at least 16 blocks tall. A fresh set of veins
generates in every band below the first, so [100, 131] repeats at
132–163 and so on. With `contained`, the shallow boundary and the biome
still constrain individual blocks. Internal band boundaries do not clip veins.

For ordinary veins, set `contained: true` inside the placement to check **each block** against
the depth range under its own column and, for a regional placement, the
biome. Blocks outside either limit stay as they were. By default only
the start is constrained.

Each vein starts at a column of its cell picked from the world's seed
(the same seed puts the same veins in the same places), `depth[0]` to
`depth[1]` blocks under the top of the ground there, and grows a block
at a time to its size, `size[0]` to `size[1]` blocks, each touching
one before it and none more than 3 blocks from where it started. Its
blocks go only where the ground is one `replaces` matches (see
[Matching blocks and items](#matching-blocks-and-items)): never into
air, the sea or anything else, nor into another vein's ore unless it
matches that too (a `replaces` that matches air or a fluid is an
error). Where veins overlap, those of a placement listed
earlier are placed first, so a later one goes into its ore only if it
replaces that. Trees and structures go over them.

### Pools

A `pool` feature is a body of a fluid in the ground, still from the
moment it's generated: lava or oil in a hollow of the rock, or a pool
sunk into the land.

```json5
// features/lava_pocket.json5
{
  type: "pool",
  fluid: { block: "lava" },    // a fluid block
  size: [2, 6],                // how far each lobe reaches sideways, 1 to 8
  depth: [2, 5],               // how deep each lobe is, 1 to 8
  lobes: [2, 4],               // optional: how many lobes, 1 to 6 (default [1, 3])
  gap: [0, 2],                 // optional: air over a pocket's fluid, 0 to 8 (default none)
  fill: 0.875,                 // optional: how full the voxels at its surface start, up to 1 (the default, to the brim)
  rim: { block: "stone" },     // what closes it where the ground beside it isn't solid
}
```

Each is a few overlapping lobes (squashed balls, a little longer one
way than the other) around its middle, their sizes, number and places
picked from the world's seed, so no two pools look alike. A planet
places them with a `pools` placement in its `features`:

```json5
{
  feature: "lava_pocket",
  placement: {
    type: "pools",
    depth: [50, 150], // optional: under the top of the ground, at most 4096; left out, sunk into the top
    cell: 96,         // the world is split into columns of cells this many blocks across, 16 to 1024
    count: 1,         // pools in each cell, 0 to 16: the whole number in every one, one more in a share of them
    clearing: 96,     // optional: clear this radius around the origin and player start, 0 to 4096
  },
}
```

- **With `depth`**, it's a pocket: its middle is `depth[0]` to
  `depth[1]` blocks under the top of the ground in its column, the
  whole lobes are filled with the fluid but for `gap` blocks of air at
  the top, and it's left out where it would come within 3 blocks of the
  top of the ground.
- **Without**, it's sunk into the top: the lobes' lower halves are
  filled up to the lowest top of the ground over them, and the ground
  above that is cleared to the sky, a basin. It's left out on a slope
  where the ground's top rises more than 4 blocks across it, and where
  its fluid would be under the sea's level. No tree grows in it.

`fill` leaves the pool's surface under its banks, by as much all the way
across it: `0.875`, an eighth of a block. It's only how the pool starts:
filled up by a player, it stays full.

Wherever a pool's fluid would get out (beside it or under it the
ground isn't solid: a cave, air down a slope, a plant; or over it, below
its surface, where it would rise to level with the rest), and wherever
another fluid touches the pool or its air, that voxel is made `rim`
(`rim` can't be air or a fluid), so a pool doesn't flow when its chunks
load. A pool that would come within 2 blocks of one before it (earlier
in `features`, then by cell, whether that one was placed or not), or of
a structure, is left out, so pools never meet. Pools go in after veins, so they take the place of
ore too.

### Rock formations

A `rock` feature is a formation of one block standing on the land: a
boulder, an outcrop, a spire, a column or an arch.

```json5
// features/rock_spire.json5
{
  type: "rock",
  block: { block: "stone" },  // what it's made of: a block, not air or a fluid
  form: "spire",              // "boulder", "outcrop", "spire", "column" or "arch"
  size: [1, 3],               // how wide, 1 to 8
  height: [7, 16],            // how tall, 1 to 24
  rough: 0.3,                 // optional: how much noise roughens it, 0 to 1 (default 0.3)
}
```

- **`boulder`**: a squashed lump `size` across and `height` tall, a
  little longer one way than the other, sunk a sixth of its height into
  the ground.
- **`outcrop`**: a ridge of three to five lumps in a line, which way
  picked at random, tallest in the middle.
- **`spire`**: a column `size` wide at its foot, narrowing to its top
  `height` up, leaning a little.
- **`column`**: a broad pillar of radius `size` at its foot, narrowing
  slightly to a flat top at `height`.
- **`arch`**: two legs and the half ring joining them over an opening,
  about `size` thick and `height` tall, facing any way. Its opening is
  always wide enough that roughening never shuts it, so a thick arch
  asked to be short stands taller.

Each one's sizes, turn and lean are picked from the world's seed, and
3D noise pushes its surface in and out (at `rough` 1, by up to half its
size), so no two look alike. A planet or biome places them with a `rocks`
placement in its `features`:

```json5
{
  feature: "rock_boulder",
  placement: {
    type: "rocks",
    cell: 64,      // the world is split into columns of cells this many blocks across, 16 to 1024
    count: 1.5,    // formations in each cell, 0 to 16: the whole number in every one, one more in a share of them
    clearing: 48,  // optional: clear this radius around the origin and player start, 0 to 4096
  },
}
```

A formation stands on the top of the ground in the column it's placed
in; where the ground falls away under a part that stands on it (a
lump's foot, a leg), that part reaches down to the ground, so nothing
floats, while an arch's span stays up. It's left out where the ground is
at or under the sea's level. Formations go in over the ground, veins
and pools (but never into a fluid), and before trees, none of which
grow out of one. Formations may meet one another.

### Structures

A planet can reserve a structure at an absolute position with
`sites: [{ structure: "cistern", at: [1023, -65, 1023] }]`. The coordinates
are its lowest corner, without rotation or adjustment for the ground.
Fixed sites cannot overlap in plan view. They take precedence over random
structures, even across chunk boundaries. In either kind of structure a
fluid symbol places a full voxel of that fluid in air.

A `structure` feature places a structure (`structures/`, below),
standing on the ground:

```json5
// features/hut.json5
{
  type: "structure",
  structure: "hut",
  sink: 1,      // layers that go below the ground; 0 (the default) stands it on top
  turn: true,   // turned a random number of quarter turns (the default)
}
```

A planet or biome places them with a `structures` placement in its `features`:

```json5
{
  feature: [{ feature: "hut" }, { feature: "ruin" }],  // or one: feature: "hut"
  placement: {
    type: "structures",
    cell: 128,    // the world is split into cells this many blocks across
    chance: 0.25, // the chance a cell has one, 0 to 1
  },
}
```

Each cell has at most one structure, wholly inside it (so `cell` is at
least the widest structure, and at most 1024), picked evenly among
`feature`'s and placed from the world's seed: the same seed puts the
same structures in the same places. It stands on the ground at its
middle column, `sink` layers into it, but only where the ground is the
top: not on bare rock, the shore or under the sea. With optional
`corner_tolerance: 3`, the four corners must also be eligible and
within three blocks of the centre in height. Its blocks replace
whatever was there, the sea's water too. Turning it turns its blocks
with it: an `axis` of `x` or `z` swaps, and any property whose value is
a side (`north`, `east`, `south`, `west`: a `facing`, a vertical slab's
`half`) moves round.

`structures/<name>.json5` is a box of blocks, as layers of characters,
each character naming a block state in `key`:

```json5
// structures/hut.json5
{
  key: {
    ".": "air",
    p: "planks[wood=oak]",
    l: "log[axis=y,wood=oak]",
    c: "crate",
  },
  // Bottom up; each layer's rows run north to south, and each row's
  // characters west to east.
  layers: [
    ["ppp", "ppp", "ppp"],
    ["lpl", "pcp", "l.l"],
  ],
  // Optional: block entities' data, by where in the box.
  block_entities: [
    { at: [1, 1, 1], parts: { data: { version: 1, value: { owner: "nobody" } } } },
  ],
}
```

Block states are named as in a save (`log[axis=y,wood=oak]`; ids and
material values without a mod are the structure's mod's), and `air`
is air. A space leaves the voxel as it was (the ground, say); every
other character must be in `key`. Each side is 1 to 48 blocks. A
block entity's `parts` are as a chunk saves them (each part's `version`
and `value`); a block with a block entity but none here gets a new one,
with its block's defaults, when its chunk loads.

To make one in game, build it and save it with the `structure` server
command: `/structure <x0 y0 z0 x1 y1 z1> <mod> <name>` writes the box
(both corners included, at most 48 a side) to
`structures/<name>.json5` in that mod's folder, air as `.`, with the
block entities' data. A voxel of two halves (a double slab) can't be
saved in a structure yet.

## Kits

`kits/<name>.json5`: what a new player starts with, on a planet that
names it in its `kit`.

```json5
// kits/kit.json5
{
  hotbar: [
    { item: "stone", count: 64 },
    { item: "soil", properties: { soil: "dirt", turf: "fern_grass" }, count: 64 },
  ],
}
```

`hotbar` fills the hotbar from slot 1, at most nine items, and the player
has `count` (default 1) of each. `properties` are the item's, as in a
recipe's outputs.

## Players

`players/<name>.json5`: the rules a player plays by, on a planet that
names it in its `player`. Every planet names one; several can name the
same.

```json5
// players/human.json5
{
  health: { max: 100, regen: { delay: 8, rate: 1 } },
  max_weight: 500,
  reach: 8,
  jump: { height: 2.25, rise: 0.34 },
  pickup: { reach: 1.5, delay: 1 },
  hand: { damage: 0.125, interval: 0.225 },
  fall: { safe: 6, damage: 3, fluid: 0.25, death: "{player} hit the ground too hard" },
  wears: { head: {}, backpack: { name: "Backpack", order: 1 } },
  lays: "laid_item",
}
```

- **`health`**: `max` is the most they have, and what they start and
  respawn with. `regen` is how it comes back on its own: `delay` seconds
  after they were last hurt, `rate` of it a second, once a second (while
  the [stats](#stats) with `heals` let it). Left out, it doesn't. `flash`
  is what the screen flashes as they're hurt, `#rrggbb` (default the
  health bar's red), and `warns` when health's bar warns them, as a
  [stat's](#stats) does.
- **`max_weight`**: the most a survival player carries, on the scale of
  items' [weights](#weight), before what they [wear](#things-to-wear) adds
  to it.
- **`reach`**: how far from their eyes they break, place, use and pick
  things up, in blocks, over 0 to 32.
- **`jump`**: how high they jump, in blocks (`height`, 0.1 to 32),
  and the seconds that takes (`rise`, 0.1 to 3), where the planet's
  [`gravity`](#planets) is 1. Make the height a little more than what
  they should get up: 2.25 for two blocks. Together the two set how hard
  the player is pulled down, `2 × height / rise²` or so, so how quickly
  they fall too: a high jump needs a short rise not to feel floaty, and
  a low hop one not to drift down from every ledge.
  Swimmers climb out of a fluid onto a side as high above it.
- **`step_hop`** (optional, above 1 through 1.5 blocks) sets a lower jump
  peak for forward jumps onto a nearby step with headroom. Never increases
  the normal jump speed. Also preserves forward momentum against a riser
  during ascent. Walking still steps up slabs only.
- **`jump_buffer`** (0 to 0.5 seconds, default 0) remembers a fresh jump
  press while falling, so a tap just before landing jumps once on contact.
- **`pickup`**: collecting dropped items by walking near them: those
  within `reach` blocks of their body (over 0 to 32), with nothing solid
  in between, as much of each as they can carry. What they threw
  themselves, and what's left of a stack that didn't all fit, stays until
  they've been out of its reach and come back; what they threw, for
  `delay` seconds at least. Left out, they pick each item up only by
  aiming at it and using it, which works either way.
- **`hand`**: mining with nothing in hand, or a block that needs no tool
  with anything: how much hardness each hit takes (`damage`), and the
  seconds between hits (`interval`, 0.05 to 5), which is also a
  [tool](#items)'s that doesn't say. `look` is what they see of it (below).
- **`fall`**: how falls hurt a survival player: not at all up to `safe`
  blocks (a jump's fall counts from its top, so keep it well over
  `jump.height`), then `damage` health for each block, or part of one, past it. A
  fall's height counts times the planet's [`gravity`](#planets). A fluid
  breaks a fall once `fluid` of their body is under it, from 0 (any) to 1
  (all). `death` is what everyone is told if one kills them,
  `{player}` their name (default `"{player} died"`). Left out, falls don't
  hurt.
- **`wears`**: where they can [wear](#things-to-wear) things, one in each, by
  the name items' `wear.slots` have for it. Each can have the `name` players
  see (default that one, in title case) and an `order`, the lowest shown
  first (default 0). A mod adds a slot with a [patch](#patches) that has it
  alone: `{ wears: { feet: { order: 5 } } }`. One that no item goes in isn't
  shown. Left out, they wear nothing.
- **`lays`**: what an item they put down (Shift and right click, with one
  that places no block) lies there as: a block with
  [`laid_item`](#items-put-down), by id. Left out, they can't put items down.

A hand's `look` is boxes, each one colour, shaded by which way its faces
face and lit by the light where the player stands:

```json5
hand: {
  damage: 0.2,
  interval: 0.25,
  look: {
    hand: [{ from: [-2, -2, -2], to: [2, 2, 4], color: "#c89a7c" }],
    arm: [{ from: [-1.5, -1.5, 4], to: [1.5, 1.5, 32], color: "#5f7f8c" }],
    empty_only: false,
  },
}
```

They're in pixels of an item the hand holds, from the middle of its grip,
where a tool's handle stands: X to the right, Y up, Z back towards the
player. Each is within -5 to 5 across and up, and -5 to 32 back, which keeps
the hand from reaching into a wall the player faces. The `hand` turns at the
wrist, 4 back from the grip, as it swings, and takes what it holds with it;
the `arm` follows behind, and should be long enough to leave the screen.
With `empty_only` they show only while the player holds nothing. Without a
`look`, the player sees only what they hold. An item with an icon is held by
the end of it nearest the bottom left corner, where a tool's handle is drawn
(see [`flip_in_hand`](#items) for one drawn facing the other way), or by
its bottom if it's `upright_in_hand`.

A player who was saved with more health than their planet's `max` comes
back with `max`. How a player moves is the engine's, but for their `jump`
and the planet's [`gravity`](#planets).

## Cracks

`cracks/<name>.json5`: the images drawn over a block being mined, on a
planet that names them in its `cracks`.

```json5
// cracks/mining.json5
{ images: ["stage_0", "stage_1", "stage_2"] }
```

`images` are 16×16 images in the mod's `images/` (or another mod's, as
`mod:name`), from a hairline crack to one about to break: each
shows for an even share of the damage a block takes. They multiply the block under them:
transparent where there's no crack, and a gray level is how much of the
block's colour is left (they're read as linear values, so level 1 keeps
1/7 and level 5 keeps 5/7). An image that isn't there, or none, is an
error.

## Stats

`stats/<name>.json5`: a survival stat every player has beside health,
such as hunger. Health is the engine's own (dying reads it); each stat a
mod defines is another line left of the hotbar, in survival, and is saved
with the player.

```json5
// stats/hunger.json5
{
  name: "Hunger",
  max: 100,
  color: "#c8873a",
  order: 1,
  rate: -0.05,
  activity: { sprinting: -0.1, jumping: -0.15, mining: -0.05 },
  heals: { above: 50, cost: 0.5 },
  at_none: { damage: 1, death: "{player} starved" },
}
```

- `name`: what its bar is called.
- `max`: the most a player has (more than 0).
- `start`: what a new or respawned player starts with, from 0 to `max`.
  Default `max`: hunger starts full. A stat that builds up, such as
  radiation, starts at 0.
- `color`: its bar's colour, `#rrggbb`.
- `order`: where its bar goes, after health's: lower first, then in load
  order. Default 0.
- `rate`: how much it changes a second on its own, in survival:
  negative drains it, positive brings it back. Default 0. It changes
  once a second, a second's worth at a time, with what
  [hazards](#hazards) changed it by.
- `activity`: how much more it changes for what the player does, in
  survival, beside `rate`: `sprinting` each second sprinting (and
  moving), `jumping` each jump, `mining` each second of hits that damage a block (a
  hit counts for the time to the next).
  Negative drains it. Each is 0 unless given.
- `heals`: health comes back on its own (as the player's
  [`regen`](#players) says) only while this stat is above
  `above`, each point using `cost` of it: the player has to be fed to
  heal. With several such stats, all must be above. With none, health
  comes back for free. Default: the stat has no say in health.
- `at_none`: what happens while it's at none: `damage` is the health it
  takes a second (which, like any hurt, stops health coming back for a
  while), and `death` what everyone is told if that kills the player,
  `{player}` their name (default `"{player} died"`). Default nothing.
- `at_most`: the same while it's at its `max`, for a stat that hurts by
  building up. A stat can have both: a body too cold at none and too hot
  at its most. Its `start` has to be short of whichever it has, or a
  player could start hurting: one with `at_most` needs one below `max`,
  and one with `at_none` one above 0.
- `warns`: when its bar warns the player, by pulsing: while it's under
  `below`, over `above` (for one that builds up), or either. `flash` is
  the colour it and its words pulse, `#rrggbb`, which the whole screen flashes once
  too as the warning starts. Without one the bar dims and brightens, and
  the screen doesn't flash. Default: it doesn't warn. The test mods'
  hunger has `warns: { below: 25, flash: "#ffe08a" }`.

```json5
// stats/radiation.json5: soaked up from the planet, and slowly shed
{
  name: "Radiation",
  max: 100,
  start: 0,
  color: "#9bd64a",
  rate: -0.1,
  warns: { above: 70, flash: "#d8ff7a" },
  at_most: { damage: 2, death: "{player} died of radiation" },
}
```

A player's stats are saved by id; one no loaded mod defines keeps its
value until one does, and a new one starts at its `start`.

### Hazards

What the world does to a survival player is data too: blocks and fluids
that hurt (or change stats) on contact, and a planet's atmosphere
changing stats by where the player is. Contact damage takes half a second’s worth immediately and then every half
second, even across quick exits and returns. Every half second the stats' changes add up and come
with the stats' own once a second, so a stat a hazard drains reaches
none (and its `at_none` hurts) even while its own `rate` brings it
back, as one they fill reaches its most. What a stat's `activity` changes
it by comes with them. Creative players aren't touched.

A block's (or fluid's) **`contact`** is what it does each second to a
survival player in it or touching it: in a fluid when their body reaches
below its surface, touching a block when their body is against its
collision boxes (standing on it, or pressed to its side), or in its
voxel for one they walk through (a plant). Each kind counts once,
however many voxels of it they touch.

```json5
// blocks/lava.json5
{
  // ...
  contact: {
    damage: 20,                         // health a second; default 0
    death: "{player} tried to swim in lava",  // default "{player} died"
    stats: { temperature: 20 },         // a second, by stat (`stats/`); default none
  },
}
```

A contact can also hold a mod stat at zero, even for a brief touch.
For example, oil has `contact: { empties: "recovery" }`. This takes
precedence over rates during contact. The stat refills at its own rate
afterwards. With `max: 10, rate: 1, heals: { above: 9, cost: 0 }` it
blocks natural healing until the tenth dry tick. Direct healing still
works. Like other contact stats, `empties` cannot name health.

A planet's **`atmosphere`** is a list of effects, each a stat (not
health: a stat hurts by its own `at_none` or `at_most`) changing by `rate` a second
while every condition in its `when` holds: `above` (feet at this height
or higher), `below` (feet lower than this: how deep), `sky_light` (the
sky light at their eyes, from the first to the second level, 0 under
cover to 15 in the open, whatever the time), `time` (from the first
time of day to the second, 0 midnight and 0.5 noon; the second before
the first runs through midnight), `rain` (how hard it's raining on the
planet, from the first to the second, 0 dry to 1 the hardest: `[0, 0]`
is dry weather, `[0.01, 1]` any rain; with `sky_light`, whether it falls
on them) and `submerged` (`true` with their eyes in a fluid, `false` out
of any). With no `when`, always.

```json5
// planets/barren.json5
{
  // ...
  atmosphere: [
    // Thin air: breath runs out everywhere, faster up high.
    { stat: "air", rate: -0.5 },
    { stat: "air", rate: -1, when: { above: 150 } },
    // Cold at night in the open, warm under cover.
    { stat: "temperature", rate: -2, when: { time: [0.75, 0.25], sky_light: [8, 15] } },
    { stat: "temperature", rate: 1, when: { sky_light: [0, 7] } },
    // Radiation in full sun by day.
    { stat: "radiation", rate: 0.5, when: { time: [0.25, 0.75], sky_light: [15, 15] } },
    // Breath held under water, and caught again out of it.
    { stat: "breath", rate: -5, when: { submerged: true } },
    { stat: "breath", rate: 20, when: { submerged: false } },
    // Rain in the open soaks.
    { stat: "wet", rate: 3, when: { rain: [0.01, 1], sky_light: [15, 15] } },
  ],
}
```

A block's **`fall_damage`** is how much of a [fall](#players)'s damage
landing on it does: 0 breaks any fall, 0.5 halves it, 2 doubles it (default
1). Landing on several blocks, the softest counts. It's for blocks to stand
on: a plant or a fluid is fallen through (a fluid breaks falls as the
player's `fall.fluid` says).

What protects from a hazard (gear, worn or carried) isn't built yet.

## Patches

A mod changes another mod's definitions with patches:
`patches/<mod>/<kind>/<name>.json5` changes `<mod>:<name>` in that
kind's folder, so `patches/defaria/recipes/smelt_metal_chunk.json5` changes
the base game's `defaria:smelt_metal_chunk` recipe:

```json5
// patches/defaria/materials/brindle.json5: Brindle, harder and conducting less
{ hardness: 6, stats: { conductivity: 0.5 } }
```

A patch is merged into the definition before it bakes: objects key by
key (here only `hardness` and `stats.conductivity` change), lists and
other values replaced whole, and `null` removing a field (it takes its
default, or the definition fails if it needs one). Ids in a patch
without a mod are the patched mod's, as in its own files.

- The patching mod must depend on the patched one (its `dependencies`),
  so it loads after it. Patches to one definition apply in load order,
  each over what the last made.
- A patch naming a definition that isn't there, a mod it doesn't
  depend on, or its own mod's definitions (change those in place) is an
  error, as is a patched definition that no longer reads, naming the
  patches.
- A patch can't remove a definition, only change it.
- A patch changes a definition's file: to change a shaped block (a
  slab), patch its block or its shape; to change a block's item, patch
  the block, or its item file if it has one.
- Patches are definitions: only a `both` mod may have them.

## Quests

`quests/<name>.json5`: something players are guided to do. Quests never
lock anything (every recipe and block is there from the start); they
suggest what to do next, and may reward it.

```json5
// quests/gathering.json5
{
  title: "Gathering",
  text: "Metal and wood are what everything is made of.",
  line: "First Steps",
  after: ["first_light"],
  goals: [
    { have: "ingot", count: 2, text: "Have 2 ingots of any metal" },
    { place: { block: "planks", when: { wood: "oak" } }, count: 4 },
    { reach: { below: 0 } },
    { make: "wrench", text: "Make a wrench" },
    { mine: "#ore", count: 20, text: "Mine 20 ores" },
    { clue: "relay_log" },
    { script: "lit_beacon", text: "Light 3 beacons", count: 3 },
  ],
  rewards: [{ item: "stick", count: 4 }],
}
```

- `title`: what it's called.
- `text`: what it says to the player. Default none.
- `line`: the quest line it's listed under. Default the mod's `name`.
- `after`: the quests it follows, as references. It opens once they're
  all done; with none, it's open from the start. A quest after one that
  isn't there (or failed to load), or in a circle of `after`s, is
  reported and left out.
- `goals`: what finishes it, at least one. Each is exactly one of:
  - `have`: carry `count` of the items a
    [matcher](#matching-blocks-and-items) matches, at once. With
    `same_item: true`, count only the most numerous matching variant, so
    two stones of each of two kinds count as two toward four of one kind;
  - `make`: make `count` of them by hand ([Crafting](#crafting)): the
    item asked for, not those made on the way to it;
  - `place`: place `count` of the blocks a matcher matches (a half
    counts as one);
  - `mine`: mine `count` of the blocks a matcher matches, whoever placed
    them. What breaks with a block (the rest of a felled tree, a plant on
    it) doesn't count;
  - `reach`: have their feet somewhere: within `within` blocks (default
    4) of `near`, a point `[x, y, z]`, `below` a height or `above` one,
    every part given (at least one);
  - `clue`: find a [clue](#clues), however it's found. One found before
    the quest opens counts as soon as it does;
  - `script`: a goal a script moves on by so many with
    [`player:progress`](scripting.md#players-and-items), or completes
    with `player:complete`, by this name, unique in its quest.

  `count` (default 1) is only for `have`, `make`, `place`, `mine` and
  `script`. `text` is what it says on the quest screen; by default it's
  made from the goal (`Place Oak Planks`, `Go below height 0`, `Find The
  Plaque`, a clue's title; the screen shows how many
  beside it), which needs a matcher
  whose blocks or items all have one name: any other, and a `script`
  goal, must give one.
- `rewards`: the items it gives when it's done, each as a kit names one
  (`item`, `properties`, `count`). Default none.

Only an open quest's goals count: what a player carries, makes, places,
mines or where they go before then does nothing for it (but what they
carry, and the clues they've found, count as soon as it opens). A goal once met stays met, even if the items are
put down again. A quest is done once every goal is met: its rewards go
in the player's inventory, whatever their weight limit, a notice says
so at the top of their screen, and mods' main scripts hear of it
([`on_quest_done`](scripting.md#mod-wide-hooks)). Players see their
quests on the quest screen (J): each line's quests, done, open or
later, and the one picked with its goals, what it follows and what it
gives. The HUD shows a quest's next goal at its side: the one the
player tracks (**Track** on the screen) while it's open, or else the
first open one. Progress is per player, kept on the server and saved in their
file (`docs/world-format.md`). The `quests` command says a player's
open quests and their goals; `quest <id>` meets every goal of an open
one (for operators).

## Clues

`clues/<name>.json5`: something a player learns of the world's story: a
log, a note, what they made of a place. Once found, it's in their
journal for good.

```json5
// clues/plaque.json5 (the test mods')
{
  title: "The Plaque",
  text: "Test clue text: found by reading a plaque. It leads to the fragment.",
  thread: "Test Site",
  read: "plaque",
  connects: ["fragment"],
}
```

- `title`: what it's called in the journal.
- `text`: what it says there. Default none.
- `thread`: the place or thread it's listed under in the journal.
  Default the mod's `name`.
- `connects`: the clues it leads to or follows from, as references. The
  journal shows links both ways (those a clue names and those naming
  it), those not found yet as unknown. A clue linked to one that isn't
  there (or failed to load) is reported and left out. Default none.
- `read`: the blocks reading finds it in, as a
  [matcher](#matching-blocks-and-items): using (right click) one finds
  it and opens the journal at it, found before or not; Shift sneaks past
  it, to place. A block with a screen of its own (a machine, a
  gravestone) can't be read; a block's script with `on_use` comes
  before reading. Default none.
- `analyse`: the items analysing finds it in, as a matcher: using one
  in hand finds it, keeping the item (in survival, only one carried).
  As with `teaches` ([Crafting](#crafting)), such an item can't also
  place a block, be eaten, or have a script or an action; one that
  teaches recipes too does both. Default none.

A script finds any clue for a player with
[`player:find_clue`](scripting.md#players-and-items), and asks whether
they have one with `player:knows_clue`; that's how anything else finds
one, such as powering a structure (a machine's `on_tick` finding it
for the players near it). Mods' main scripts hear of every clue a
player finds for the first time
([`on_clue_found`](scripting.md#mod-wide-hooks)). A new clue shows a
notice at the top of the player's screen. Players read what they've
found in their journal (L): the clues by thread, those found since it
was last open marked new, and the one picked with its text and links.
What each player has found is kept on the server and saved in their
file (`docs/world-format.md`). The `clues` command says what a player
has found; `clue <id>` finds one for them (for operators).

The base game's clues and their words are the designer's: the test mods
have a few, with test text, for the engine's tests.

## Tests and the test mods

The engine's tests and most scenarios don't play the base game: they play
the test mods in `assets/test-mods/`, whose `fixture` mod is a frozen copy
of what the base game had when they stopped using it (machines, conduits,
lamps, slabs, plants, tools and their art). So the base game can change
freely without breaking them. The `fixture` mod isn't loaded in play;
`--mods test-mods` plays it, and a scenario whose first line is
`mods test-mods` runs on it. Change it when a test needs something new,
not to follow the base game.

### Trial mods

`assets/trial-mods/` holds content the designer is trying out before it
goes in the base game: each trial is a mod of its own beside a link to the
base game (`defaria`, a symbolic link to `assets/mods/defaria`, so it's
never a copy), which it adds to with new files and `patches/`. The game
loads it only with `--mods trial-mods` (`cargo run -- --mods trial-mods`)
or in a scenario whose first line is `mods trial-mods`. Play a trial in a
new world: opened without the trial, a world shows none of its blocks and
items, though they're kept for when it's back.

- **It follows the base game.** Unlike the test mods, a trial sits on the
  live base game, so renaming or removing something it uses there fails
  the trial's own tests: change the trial too. Once a trial is decided,
  delete it and its tests, or move it into the base game.
- **Editing the base game through the link edits the real one.**

The trials there are now:

- `automation` adds power poles, the Fabricator (a machine that makes what
  you choose of the recipes made by hand) and crates told what to keep,
  marks the base game's wires, pipes and tubes as you look at them, lets
  separators send rock out of their sides, and has solar panels make
  200 W. In a fresh trial world use `/planet automation:works` for a
  working factory, from oil and ore to Machine Casings, a small first setup, a line
  held back by one wire, and crates of parts to build more with. See
  `scenarios/automation-works.txt`. All of it is provisional.
- `ship` adds a sample yard and Far World for testing flight range.
  [Ships](#ships), fuel, Alderra and Eshara are in the base game.
  In a fresh trial world use
  `/planet ship:yard` to reach five sample ships. Use the controls
  beside the westernmost pad, choose Eshara and launch. Mine a
  way out of the cabin after landing. Use `/planet defaria:home` to
  go home. See `scenarios/ship-pad.txt` for the checks and
  `scenarios/ship-flight.txt` for a trip from home.

## Multiplayer

A server sends its mods to the clients that join it, so a player needs
none of a server's mods to play there. On connecting, the server lists
its `both` mods (each one's id, version and a SHA-256 hash of its files),
and the client fetches the ones it doesn't have: a mod of its own with
the same files (the base game, usually) is used as it is, and one it
fetched before is in its cache. It then builds its blocks and items from
exactly the server's mods, plus its own `client` mods, and the two sides
check they number every state the same; if they don't (a different
version of the game), the client is refused, saying so. Leaving the
server, the client has its own mods again.

What's sent, and what's taken:

- Only the manifest, definitions (`.json5`), images (`.png`), sounds
  (`.ogg`, which must be Ogg files) and scripts (`.luau`). Nothing else
  in a mod folder ever leaves it (notes, sources, art files).
- A file at most 4 MiB (a few minutes of music), a mod at most 16 MiB and 4,096 files, a server at
  most 256 mods and 64 MiB of them in all, and a mod's `version` at most
  64 printable characters (its id is checked as any mod's). A server
  whose mods break a limit doesn't start, saying which; a client refuses
  a server whose list breaks one, and a mod that does.
- Paths are lowercase letters, digits, `_`, `-` and `.`, in folders split
  by `/`, none starting with `.` or named as Windows names devices
  (`con`, `nul`, `prn`, `aux`, `com1` to `com9`, `lpt1` to `lpt9`, with
  any extension), at most 128 bytes and 16 folders deep. A server with a
  file named otherwise doesn't start; a client refuses a mod with one.
- JSON5 files may nest arrays and objects at most 64 deep (anywhere, not
  just in multiplayer: deeper is an error naming the file), and an
  image's PNG header must say it's 16 wide and at most 64 frames tall
  before it's decoded.
- What a client receives is untrusted, and checked again before it's
  used or cached: every path, size, nesting and image header, the hash,
  that it's the size the server listed, and that its `mod.json5` names
  the mod the server listed. Its scripts run in the same sandbox, with
  the same limits, as any other (see `docs/scripting.md`, "Limits").

The cache is the data folder's `mod-cache/`, a folder per mod named by
its hash (see `docs/world-format.md`). A cached mod is checked against
its hash each time it's used, and fetched again if it changed. It keeps
at most 256 MiB: past that, the mods used longest ago go (never those
the game is playing with).

## Hot reloading

In dev builds (`cargo run`), the game watches its mods folder while it
runs, and editing a mod takes effect without restarting:

- An image, sound or script that changes reloads on its own: the block
  texture is built again, icons redraw, and every script reloads.
- Anything else (a definition changed, a script that shapes trees, a
  file or a whole mod added or removed) loads every mod again. In single
  player the world restarts with the new content, where you were: it's
  saved, played again with the new mods and loaded again around you,
  which takes as long as joining the world (a few seconds at the default
  render distance). Blocks and items are saved by name, so everything
  comes back under the new content; a block or item no mod defines any
  more is missing, and kept until one does (see `docs/world-format.md`).
  "Mods reloaded" shows in the chat.
- Mods with new errors (a typo mid-edit) aren't used: the errors are
  logged, the first shows in the chat, and the game plays on with the
  content it had until the files are fixed. An error the mods already
  had when the game started doesn't stop other changes reloading.
- Files written again as they were (a branch switched and back) change
  nothing, and the world doesn't restart.
- Mods that no longer define a block or item they did (a mod or a file
  moved away, a branch switched) reload all the same, and the chat
  warns which ones went: the world comes back with them missing (their
  blocks are air, their items checkered "Missing item"s), and has them again
  once they're defined again. Blocks of a deleted material look like the
  property's default until then (plain stone, rather than marble), and
  items of it are missing.

A world kept in memory (a headless run's) has nowhere to come back
from, so it isn't reloaded. Playing on someone else's server, its mods
are in use; your own reloaded content waits until you leave.

## Not yet

- Nothing protects from hazards (`contact`, `atmosphere`) yet: how gear
  is worn is still to be decided.

- A dedicated server doesn't hot reload its mods, and a server's mods
  don't hot reload on its clients.
- A `client` mod can't restyle the server's blocks (a resource pack): it
  holds only scripts. A `server` mod can't add recipes or other content
  only the server needs.
- Vertical slabs are blocks of their own rather than a slab placed
  another way, since a click on a block's side can't tell a top or
  bottom slab from a vertical one.
- A voxel holds at most two halves, both whole halves of one axis: no
  quarter blocks, stairs or small pieces yet, and a half that's
  see-through (a glass slab) or a plant doesn't share its voxel.
- Item data that isn't a fixed list of values, such as durability.
- Variants can't change hardness, weight, stats or `light_filter`.
- A light filter dims every colour alike, so water doesn't tint what's
  under it, and a fluid's is the same however full it is.
- Variants can't add or remove parts; a part's `when` does that.
- Fluids' textures don't move.
- A block's room for fluid is one amount, not a shape: fluid in a slab's
  voxel falls through its solid bottom, and stands on the slab whichever
  half the slab is.
- Fluids that don't react don't float on each other (a lighter one
  spreading over a heavier one).
- Models are block-only so far: no bones or animation for entities.
- Sounds are blocks', a few of the engine's (`plays`), items' eating,
  breaking and overheating, machines'
  running sounds, fluids' flowing, rain and planets' music and ambience:
  no music on the menus,
  and walls don't muffle them (rain is only quieter under cover, not
  muffled). A block that isn't a machine can't loop a sound.
- A wire carrying more than it can doesn't burn out; it caps what the
  network moves. Wires lose nothing over distance, and there are no
  voltages.
- A pump or outlet reaches only the world in front of it, and a machine
  has at most one pump, one outlet and one gauge.
- Item ports can't be told apart by priority beyond inputs before stores.
- A recipe machine with too little power stops and starts rather than
  running slower.
- A kept input isn't worn: with item data (#349) it could be.
- A patch can't remove another mod's definition, only change it; and a
  patched definition is merged as JSON, so it can't hold a number JSON
  can't (`NaN`, `Infinity`).
- Drops can't ask for a tool yet (#299), and they go into the inventory
  rather than falling as items (#301).

### Location readouts and arrivals

A biome's optional `name` works like a planet's, using the id in title case
when omitted. The coordinates show the current column's biome. The sound
event `discovery` plays once for a player's first settled visit to a planet
or to a biome on that planet. The two can share one notice. A return is
silent. Brief crossings near the border don't count.

### Reserve bars

A stat with `warns` can set `walk_when_warned: 0.9` to keep 90% of walking
speed while its warning is active. The fraction must be above zero and at
most one. The lowest active fraction applies to horizontal movement on
foot, including sprinting and jumping, in survival. Flight and swimming
are unchanged. Set `reset_on_travel: true` to restore the starting value
on planet transfer. Rejoining the same planet keeps the saved value.

A stat may set `hide_when_full: true` to show its HUD row only below
maximum. This affects presentation alone. For example, the home planet
drains oxygen by 2 per second with eyes submerged in any fluid and
restores 20 per second in air. The stat's `at_none` deals 2 damage
per second. From full oxygen and health that gives 50 seconds of breath
and about 50 seconds to surface after it runs out. The bar pulses for
the last quarter of the reserve.

## Portable power

Give a unique item the stat `cell_capacity` in joules and `tool_durability`
in kJ delivered over its life. The latter must allow at least one full
discharge. The saved table key `stored_joules` holds charge. Each joule
spent adds one unit of wear and usable capacity falls in proportion to
remaining life. Repairs restore capacity without adding energy. For a
swappable cell, use a part with `wears: true` and match the assembled
item's capacity and durability to that part.

On a machine with energy storage, set `charges` to a slot group name.
The group accepts portable cells and transfers stored energy up to the
buffer's `max_in` rate across all its slots. A tool with `work_watts`
draws from the first worn cell by slot name for each successful survival
hit, based on the hit interval.

Set the optional `charge_warning` stat to the fraction of usable capacity
at which to warn about low power.

A wearable cell can also supply upward thrust. Set `lift_watts` (W),
`lift_acceleration` (blocks/s² before gravity), `lift_speed` (maximum
ascent in blocks/s) and `landing_speed` (descent limit on depletion
after thrust, in blocks/s). Hold Jump in the air to thrust. Only creative
mode allows toggling flight.
