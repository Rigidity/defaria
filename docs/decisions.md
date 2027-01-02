# Decisions to revisit

Choices made deliberately simple for now, with what's wrong with them and
what should replace them. Newest first.

## Automation: cables, local limits, chosen recipes and sorting crates (2027-01-01)

**Context.** Machines worked one at a time, but joining them up didn't
scale: power only went along the ground, one thin wire slowed every machine
on its network, nothing made what the player makes by hand, every crate
took everything, and nothing in the world showed which way a line ran.

**Decision.** The user had all of it put in the base game after seeing it as
a trial mod (2027-01-02), to tune once they've played it. They settled three
things on their own: each wire limits its own stretch; a block built through
a cable leaves it up; and solar panels make 200 W. What a Power Pole and a
Fabricator cost, carry and use is a first guess.

- *Cables* (`conduit.spans`) are edges of the same networks wires make
  (`network/spans.rs`), so merging, splitting, freezing and saving are
  theirs too. Only energy networks have them.
- *Each wire limits what goes through it* (`network/routing.rs`),
  which replaces "capped by its weakest wire" below. While everything
  moved fits through the weakest conduit, which is nearly always, nothing's
  routed and the old rules give the answer; past that, the network is boiled
  down to its joints and runs and solved by augmenting paths, all lines
  together within a fixed amount of work a tick (`routing::WORK`), each at
  most half of what's left. One that would take more goes by its weakest
  wire, as it did before. Nothing tells
  the player that: it takes a floor of hundreds of wires.
- *A machine told what to make* (`recipes.choose`) and *storage told what
  to keep* (`storage`) go by one part, `Orders`, set on the machine's
  screen.
- *What a wrench says of cables* ("Cable strung", "Use the wrench on
  another") is in the engine, as its other words are (`wrench.rs`,
  `looked_at.rs`), so a mod with vines and a pruner says cables and wrench
  too. Names in `spans`, for what it strings, would replace them.
- *Lines are marked* for a player with a wrench or a conduit in hand
  (`server/line_view.rs`, for networks with a `color`), at most four times
  a second and only near them.
- *A separator's rock* comes out of its left and right, and only what was in
  it below, so neither needs sorting. One built before this, emptied only
  from below, stops once it's full of rock, until a tube joins its side.

**What's wrong with it.** The way power takes is the shortest with room,
not what electricity does, and the arrows show one way of several that
would do. A cable is drawn as one thing between two voxels, not the land it
crosses, so nothing notices a block put in its way later. Fluid
networks are still one tank limited by their slowest pipe. A chosen
recipe's own parts aren't made for it: a Fabricator needs another for each
step. Crates keep to kinds they've been shown, not tags.
Tubes still can't be told to go one way, and there's no signal to
turn a machine off. Pumps use no power. Scripts can't read or set what a
machine's told (`Orders`), or string cables: a `machine.orders` table and a
call for cables should come with the first script that wants them. The
numbers a crate's **Up to** steps through (`STEPS` in
`machine_screen/keeping.rs`) are the screen's, the same for every mod; a
field to type one in would do away with them.

**When to revisit.** Once the user has played it, for what things cost and
make, and whether the steps (wire, then poles, then a Fabricator) come at the
right time.

## Crafting asks for a result, which the client splits by recipe (2027-01-01)

**Context.** Several hand recipes can make the same thing: a metal's chunks
come out of its ore in any rock. Players think of the chunks, not of which
ore they have how many of.

**Decision.** An item's page uses every known recipe for exactly that item
together, the one under **Use first** before the others, and says what all
that takes and gives. A click on an ingredient leaves it alone. The client
plans this (`inventory_screen::outcome`, with the server's own planner) and
sends a `ClientMessage::Craft` for each recipe it takes, with the ingredients
to `keep` (at most `MAX_KEEP`).

**What's wrong with it.** Requests sent together aren't one job: if the
second is refused (the queue's full), the first is still made. What an
ingredient that's made first is made of is load order, but for what's kept.

**What should replace it.** One request for a result, planned by the server.

**When to revisit.** When a mod has many ways to make one thing, or players
want the queue to show one job for it.

## An item's page says its numbers in the engine's words (2027-01-01)

**Context.** An item's page in the inventory shows what it's like in
numbers, and beside what it would replace: a tool's speed with another part,
a pipe beside the one that's carried.

**Decision.** `inventory_screen::attributes` lists them in Rust: each is
something the engine itself reads from an item's file (a tool's damage and
heat, food, wear, a conduit's rate), with its name, its unit and which way is
better. So another mod's items have them without saying anything, and none
names a mod's content. A part's are those of the tool it goes on that another
material there would change.

**What's wrong with it.** The names can't be changed or translated by a mod,
as the rest of the interface's words can't. A stat only a mod's scripts read
isn't shown, nor can a mod hide a number or say that less is better. Some of
what the engine reads is left out too: a machine's energy, tanks and speed,
how softly a flight pack lands, and how far a tool's wear goes.

**What should replace it.** A kind of file for stats, which says what one is
called, its unit, which way is better and where it shows, for the engine's own
stats as well.

**When to revisit.** When a mod's item has a number of its own that players
should compare, or with translations.

## Optional longer visual falloff (2026-12-30)

**Decision.** A source can request `extended_light`. A fixed curve
doubles the last seven levels, keeping the largest budget at 22.
Separate placed floods avoid pruning rays whose falloffs cross.
Equipment groups by peak and curve, sharing a shadow box sized for
the longest reach. No existing game source opts in.

**Limits.** The two curves bound the work and storage. Only loaded
chunks transmit light. An opaque fluid's thin fall borrowing mixed
light still dims the combined sample at the ordinary rate, so with
a nonzero filter it can look too dark. Revisit the two curves if
mods need more distances, or the borrowing if a filtered opaque fluid
needs to preserve the extended tail.

## Fade a whole tint over the lamp's reach (2026-12-29)

**Context.** Subtracting one from each level turns amber red and a
blue mix pure blue some distance from a lamp. Giving every tint a
propagation layer would make storage depend on the number of colours.

**Decision.** Keep the authored triple and use its brightest level for
reach. The renderer takes the ratio of the channels in linear light at
the source. Placed lights with weaker channels get a client flood using
the same sides, filters and step costs. It keeps a single colour per
reached cell, and another sample under part-full fluid when necessary.
The server still computes gameplay levels and sky. One shadow map at
a player's eyes serves the lamp and all worn lights, with the server
sending their colours grouped by range. Each range fades independently.

**Limits.** This costs extra client work on edits near coloured lights.
The lighting on a surface also depends on its texture, ambient light
and sky. Scripts still see the original per-channel levels. If gameplay
needs the displayed colour, revisit how that field is computed and
shared before exposing it through the script API.

## Each block lists the light of every color it comes in (2026-12-28)

**Context.** Lamps, powered lamps, torches and light tiles come in every
`#color` material, and give off light of their color.

**Decision.** Each of those blocks has a variant for each of the base game's
12 colors with its `light`, since a `light` is three plain numbers and can't
come from a material.

**What's wrong with it.** A mod that adds a color gets the colored blocks
from its material file alone, but they give off the light of a plain lamp
until the mod patches all four. The same dozen lines are in four files.

**When to revisit.** When a mod adds a color, or a fifth block gives off
colored light. A material could then have a light color, which a block's
`light` refers to and scales.

## Balancing colored light after it spreads (2026-12-28)

**Context.** At the same peak level a saturated lamp could be much harder
to see by than a white one. After a few blocks its weaker channels die
away, and a dim blue sky can hide much of what's left.

**Decision.** Keep levels, filters and reach as authored. The renderer
balances the combined light once, in linear RGB after falloff. In darkness
it aims for at least three quarters of the strongest channel in luminance.
It adds two parts of the light's color and one part neutral. Just scaling
the color clips bright surfaces and leaves a red wall almost black in blue
light. Adding only white washes out the hue. The correction fades with
skylight so a sunny field stays the same. The shader and the CPU copy for
items and particles use the same curve.

**Limits.** Bright texels can still clip, and a surface's own color still
matters. This is one rendering curve for all content, like the level
falloff. If different planets need different responses, put the target
and tint in the planet's sky data and pass them to both paths. The packed
light keeps only the strongest level per channel, so two matching lamps
still don't add up.

## An item put down is one block holding any item, drawn as an entity (2026-12-28)

**Context.** The designer asked for every item to go on the ground, as loose
sticks do, and chose Shift and right click for it. A tool with its wear, a
bucket with its water and other mods' items all have to come back as they
were.

**Decision.** One block (`laid_item`), which a player's `lays` names, holds
the item in its block entity (`defaria_server::laid_item`). A block for each
item would need a state for each pair of a tool's materials, and files for
every item of every mod. The step that puts an item down comes before the
wrench's and the fluid container's (`UseStep::Lay`), and leaves them the uses
Shift already has for them (`keeps_shift`), so the other steps know nothing
of it.

Clients are sent it as they are a dropped item (`replication`), under a kind
of its own that's in no snapshot, as it never moves, and draw it with the
same extrusion as a held item, a block across. Its top faces up before
shading, and opposite quarter turns share a mesh.

**What's wrong with it.** Each is an entity and a material of its own on the
client, however far off, where a loose stick is part of its chunk's
mesh. The server looks through all of them every frame for each player, as
it does everything replicated. It isn't predicted, so on a slow connection
it shows once the server has answered. It only lies flat on the ground, not
on walls or a stand. Where a wrench and a fluid container keep Shift is in
Rust, as what they do with it is; any other item says so itself
(`uses_shift`). A lamp lying there lights the blocks around it and itself,
but not other items: like dropped ones, they're lit by the world's light
alone.

**What should replace it.** Faces of the chunk's mesh, once items' models can
be among the block models that vertices name; until then, not drawing those
far off. A block that shows its item standing or hung is a field saying how
it's held.

**When to revisit.** If players lay out hundreds in one place, or stands and
wall racks are wanted.

## Loose sticks and Velvet Moss have solid edges (2026-12-28)

**Context.** The designer picked overhead images for both. Their first
models stacked eight copies to a pixel high. Viewed along the ground,
the space between them showed.

**Decision.** Generate ordinary models from those images with
`scripts/ground-models.py`. Each opaque pixel stands on the ground,
up to the highest layer that includes it. Walls run from a lower
neighbour to that height. Merge matching faces and cull the bottoms
against solid ground. This keeps the existing block lighting, model
face table and editor preview, with no image processing at mesh time.

**What's wrong with it.** A moss patch on solid ground takes 212 quads,
a stick 124, up from 16 each. A change to the image layers can require
rerunning the generator. The test `solid_ground_models_follow_their_tiles`
checks the resulting models against the coloured tiles.

**When to revisit.** If dense cover costs too much, draw repeated
models as instances. If mods need to change their shape at image reload,
build the models when the client makes its tiles.

## Gear changes the player's rules in one place (2026-12-27)

**Context.** Playtesting asked for packs to carry more and for a light that
leaves both hands free (#703, #439), and space suits, air and power will
want to be worn too. The designer asked for one backpack at a time, apart
from clothes and suits, which can be built up to do several things.

**Decision.** A player's `wears` (in `players/`) names slots, and an item's
`wear` says which it goes in and what it does there: what it adds to the
rules, and light. The engine knows no slot by name, and one item can do
everything any can. What's worn is kept apart from the inventory (`Worn`),
so it weighs nothing against the limit it raises, no recipe uses it up and
no hotbar slot has it. `worn::change` works a change out on copies, for the
client to show and the server to do. `worn::max_weight` and `worn::light`
are the only places that add up what gear does, on both sides.

Nothing falls out of a pack that's taken off: it stays on until what's
carried fits without it, and the player's told how much too much that is.
Someone who carries too much some other way (a mod lowers a pack) keeps it
all and takes in no more until they carry less, as with weight elsewhere. A
gravestone keeps what was worn by its slot, so taking it back puts it on
first and there's room for the rest.

**What's wrong with it.** What gear does is `max_weight` and `light` alone;
air, fluids, power, warmth and protection need fields of their own, and
systems that use them up. Scripts can't see or change what's worn, and
quests that ask a player to have something don't count what they have on.
Other players see the light someone wears, but not the thing itself: there
are no player models to put it on. The slot's names are all that says what
goes in it.

**What should replace it.** More of the player's rules in `adds`, a tank or a
battery as parts of a worn item (as packed blocks keep theirs), and
`player.worn` for scripts.

**When to revisit.** With space suits and oxygen, or the first script that
asks what a player has on.

## Discovery notices

For the first playtest the server uses one set of crossing rules for all
planets. It samples two blocks around the player, waits 1.5 seconds in a
region or six near a border, then suppresses another notice for 12 seconds.
The client uses one centered title layout with separate first-visit and
return timings, fades and emphasis. Names, discovery keys and the cue
already come from mods.

The timings and layout are temporarily in Rust so we can test travel and
border crossings before committing to settings for each kind of place.
Move crossing distance, dwell and cooldown into the planet definition
and presentation into the HUD theme when exposing these settings to mods.

## A tool's parts are its properties, and one number (2026-12-27)

**Context.** Tools are taken apart and their parts swapped in the pack, and
only the part that does the work wears out.

**Decision.** A tool stays one item whose properties say what it's made of,
as it was, rather than a container of other items. Its file's `parts` name
the item each property stands for, and the wear of the one that `wears` is
the tool's own (`defaria_core::tool_parts`). Nothing new is saved, and tools
from before come apart as new ones do. A change is worked out on a copy of
the inventory and put in place whole.

**What's wrong with it.** A part can have nothing of its own but its
material and, for one of them, its wear: not a script's `data`, nor a second
part that wears. A tool's heat is kept by its kind, not its copy, so rather
than carry it over to what the tool becomes, a hot one can't be changed.

**What should replace it.** The parts' own data on the tool (a table by
part, beside `ItemData::wear`), and heat kept by copy.

**When to revisit.** When a part needs to do something of its own (an
enchanted grip), or a tool heats up for so long that waiting to change it
annoys.

## A worn-out tool stays, broken, until it's mended (2026-12-27)

**Context.** A tool that wore through was gone, with all that went into it.
The designer asked that it stay, and be mended ("It should also not
disappear, and instead be repairable even after broken").

**Decision.** Broken is a tool whose wear is at its most
(`durability::is_broken`), and nothing else is kept of it. So it's saved,
sent, thrown and stored as any worn tool is, and any repair makes it work
again. Mining takes a broken tool for a bare hand (`mining::wielded`): it
does no damage to what needs a tool, wears no further, heats up no more and
fells no trees, and the automatic switch passes it over. A hit it would
have been good for says so (`Blocked::Broken`). Scripts are told of it
(`broken` on a carried item) and still hear it break (`on_tool_broke`).

**What's wrong with it.** The words, the red ring and the reddened icon that
say it's broken are the engine's, the same for every tool. A broken tool
keeps its hotbar slot, so a spare in the pack no longer takes it over as it
did when the first was gone: the automatic switch only looks at the hotbar.

**What should replace it.** A picture of its own for a broken tool, in its
item's file. If fetching a spare turns out to be a chore, the automatic
switch (`mining::tool_slot`) can look in the pack for one like it.

**When to revisit.** With art for broken heads, or once weapons wear.

## Blocks keep what they hold as they're broken, in their item (2026-12-27)

**Context.** Players asked to move a crate or a furnace without emptying it
first. Breaking one spilled its slots and lost its fluid, charge, fuel and
the smelt under way.

**Decision.** A block broken into its own item gives it with every part of
its block entity in it, as saved (`inventory::packed::Packed`, in
`ItemData::packed`), and placing it starts the new block entity from that.
Each kind of part says whether it goes along (`BlockEntityPart::taking`):
most do, some only beside something worth keeping (a status, a spent fire),
and what belongs to where the block stood stays. There's no field to turn it
on: a block whose drops don't include itself still spills. So whatever a
mod's blocks keep is kept, and a new kind of part has only to answer
`taking`.

- Taking is one step on the server: hits on blocks with block entities run
  with the world to themselves (`land_hits_on_block_entities`), which reads
  what's in the block, gives it and empties it, so no tube, recipe or other
  player's hit comes between.
- Clients get a summary (`About`: weight, levels, what's inside), never the
  contents.
- A block too heavy to carry with all it holds can't be hit, nor does a hit
  wear the tool. Every hit checks again, as a tube may be filling it.
- Containers go three deep (`MAX_NESTING`), which each slot group checks as
  something goes in; a machine's `nesting` can say less. Empty ones count, so
  that filling one where it is never makes it too deep.

**What's wrong with it.** Only slots spill when a block is replaced, and the
rest is lost. What a recipe under way has taken is in no slot, so it's said
to be there but neither named nor weighed. A loaded item's slot shows one
mark, however full it is. Scripts can't tell a loaded item in `player:items()`
from a plain one, nor see inside it. The tick a block's script asked for
doesn't go with it: its `on_placed` has to ask again. Only blocks can be
taken up so, though what's kept (`BlockEntityData`) names no block entity,
so an entity's item could keep its own the same way.

**What should replace it.** Spilling tanks as fluid in the world where
there's room, a hook for scripts as a block is taken up, and what's inside
on item tables.

**When to revisit.** When vehicles or mobs with inventories come, or a mod
wants a block that empties itself first.

## Hotbar slots and clients name one copy of a unique item (2026-12-27)

**Context.** Items that carry data of their own (worn tools, and soon
crates with things in them and tools built of parts) need to be told
apart: thrown, put away, worn or used, it has to be the one the player
picked. A hotbar slot named only a kind of item and meant the latest copy
of it, and a client asked for a copy by describing it, wear and all, so
what it asked for could be gone or changed by the time the server read it.

**Decision.** Every copy of a unique item has a number (`ItemData::copy`),
given on the server as it first goes in an inventory, sent to clients and
never saved. `ItemStack::is` is the one rule for what a request names: that
number if it has one, whatever's become of the copy since, or else the kind.
A copy that's gone is never swapped for one like it: the request does
nothing. What moves is always the server's own item, never the client's
description of it. Equality ignores the number (`ItemStack::identical`
doesn't), so equal stacks still merge and compare as before.

A hotbar slot names a copy beside its kind and holds to it. When that copy
goes, the slot takes up the latest of its kind that no other slot names
(`Hotbar::held`, the same on both sides; `Hotbar::follow` keeps the names).
A hit wears the copy it was made with, and a script's hook gets the `data`
of the copy used. The binding is saved as the entry's place in the inventory
(player format 15).

**What's wrong with it.** A new tool no longer comes into use by itself
while an older one like it lasts: that's asked for by dragging it onto the
slot. Buckets aren't unique, so a slot still can't name one bucket of
several. A recipe that mends takes the most worn copy, not one picked.

**What should replace it.** Naming the item to mend, with the tools' parts.
Buckets by number, if choosing one turns out to matter.

**When to revisit.** If players are puzzled by which of two tools is in
hand, or numbers are wanted across restarts.

## Wrench settings reuse the ports a machine declares (2026-12-27)

A side can use an existing item or fluid port, keeping its filter and
destination. Restricting a storage port to one direction is safe. Adding
an output to an input-only machine would let a tube take what the mod
never offered. The panel uses the network, tank and group names from the
mod. As on the machine screen, the shared control labels and layout are
in the client until the UI has a translation catalogue and layout data.

The saved source is a face on that kind of network. If a mod repurposes
that face, its new definition applies to copies too. If mods need to
rearrange ports while keeping individual settings tied to the same
filter, give ports stable names.

## The profiler names areas by where systems are, in Rust (2026-12-26)

**Context.** The frame profiler says what a slow frame went on in words a
player knows ("Fluids", "Terrain meshing"), for hundreds of systems, most of
them Bevy's.

**Decision.** A table in Rust (`defaria_core::profile::area`) gives each
system an area by its module's path. Its words are in Rust too. It's a
developer's tool, about the engine and not any mod's content.

**What's wrong with it.** A new module counts as its crate's rest until
it's given a line. All mods' scripts are one area, so it can't say which
mod's are slow. Work on a thread pool shows only where it's timed by hand.
Every system pays for a check of whether it's on, even when it's off.

**What should replace it.** An area said where a plugin adds its systems,
if the table goes out of date, and a script's time told apart by mod.

**When to revisit.** If a frame's time is often under the wrong name, or
mods' scripts turn out to be what's slow.

## What you look at is named by the client, and the server adds how it's doing (2026-12-26)

**Context.** Nothing in the game said how a power line, a battery or a
lamp was doing, and a starved furnace looks like a working one. The user
asked for a panel naming whatever you look at, with what its block entity
has to say, kept short.

**Decision.** The client names what's under its own crosshair at once, from
the content, and draws the panel (`defaria_client::looked_at`). For a
machine or a wire the server says the rest (`LookedAt`,
`defaria_server::server::looked_at`): at once when a player looks at
another block, then at most four times a second and only as it changes, so
nobody's client knows more of the world than the block it looks at. Power
is counted over the last second for each line (`NetworkEnergy`) and each
machine (`EnergyMoved`). A line or machine is *short* when it got less
than it needed and what it held didn't make that up, which leaves out
machines only filling their buffers. A line that carried all it can on most
of the ticks it went short is held back by its wires, rather than wanting
for power; if they differ, it says which is the weakest and where. A
machine whose own `max_in` is too low for what it needs says that, and its
line isn't blamed. A short line with a machine that no player's near
enough for it to run says so, whatever that machine does, since one that
isn't loaded can't be asked.

The panel never reaches the crosshair, in the smallest window either:
the last lines, which matter least, are left out when they don't fit
under the notices there are (`how_many_fit`), and what very long names push
past that is cut off.

Pipes and tubes are counted the same way, a network at a time (`FluidMoved`,
`ItemsSent`). They're never said to be held back, since nobody knows how
much a tank or a crate would like: at their limit, they say which part is
the slowest, which is true whether or not more is wanted. What stops them
is worked out only when a player looks (`FluidState`, `ItemLineState`): pipes
that are full with nothing on them that would ever take it, hold two fluids, or are joined to a
machine with a fluid they don't take or can't stand; and tubes with an item
that has nowhere to go. What a machine has to send that nothing takes is
what the item solver found when it last looked (`ItemRouting::unsent`), so
an item only just made is never named. A line whose machines have enough for
now isn't at fault: pipes just say they're full, and tubes that there's no
room, dimly. Either says so when nothing moves and a machine on it that it
may wait for is too far away to run.

Tubes that carry some items now and then, as a furnace or a crusher makes
them, go by the last few batches and the time between them (`item::Pace`),
or they'd read 1, 0, 0, 0. A line that pauses a good deal longer than it has
before has stopped, and reads 0, until it pauses about as long again, which
makes it a rhythm.

**What's wrong with it.** The words, which numbers show and their order are
the engine's, as on machine screens, so a mod can't hide a machine's
secrets or name its own numbers but through its script's one line
(`m:set_status`). What a machine's script spends (`m.energy:take`) isn't
counted as needed, since the script never says what it wanted, so such a
machine never says it's short. A machine on several lines tells of one, the
one with most to do with what it goes without. Of several fluids or items
that are stopped, only one is named. Tubes' rate is worked out from the last
eight seconds they carried anything in, so one that speeds up a lot takes
about seven to catch up, one that starts, or is split or joined to another,
while its machines send in bursts jumps between its speed and 0 for their
first two rounds, one that carries for more than eight seconds at a time and
then pauses may show its speed and then 0, and a crate loaded by hand two or
three times, about as long apart, looks like a slow machine for up to a
minute and a half. The server answers players who turned the panel off too.

**What should replace it.** For mods, a field of a block that hides the
panel's lines or adds some, once a real machine needs one.

**When to revisit.** When a mod wants to say more, or less, than this
does.

## The star chart doesn't know where players have been (2026-12-25)

**Context.** The pause menu shows the star system as a chart (#631), from
`systems/` in a mod. The base game has one planet of the five planned.

**Decision.** An orbit with no planet is drawn as a dashed ring and says
"Not visited", which is always true. One whose planet is there, but isn't
where the player is, is drawn with nothing beside it.

**What's wrong with it.** Once there's a second planet, it's drawn in full
before anyone's been, and never says whether they have.

**What should replace it.** The planets a player's been to, kept in their
file and sent to their client, with the rest dashed until then.

**When to revisit.** With the second planet (#485).

## A world is locked while it's played (2026-12-25)

**Context.** Nothing stopped two games, or a game and a server, from playing
one world: each saved over what the other had, chunk by chunk and player by
player.

**Decision.** Whoever plays a world has the system lock its `world.lock`
(`save::WorldLock`), from before anything in it is written until its planets
are gone, and its client has left it, which keeps its map there. The lock is
the system's rather than the file's being there, so a crash can't leave a
world locked, and nobody has to delete a file to play.

**What's wrong with it.** A volume that can't lock files, as some network
ones can't, is played without, with only a warning in the log. An older build
of the game doesn't look.

**When to revisit.** When worlds are kept on shared folders, or synced between
computers: two of those don't see each other's locks.

## The interface's shapes and size are the engine's (2026-12-25)

**Context.** The interface was redrawn in one look, Orbit: dark ink, thin
lines, round slots with rings for what they hold (#631). It also stayed the
same number of pixels on every screen, so it was tiny on a big one.

**Decision.** The colours are a theme in a mod's files (`themes/`), which
`UiTheme` (`crates/defaria_client/src/ui/theme.rs`) makes every widget's
from. Corners, line widths and the sizes of slots and text are numbers in
`UiTheme`, and how round a slot or button is, is in the widgets. The
interface grows with the window in half steps (`ui/scale.rs`), so that
screens always have at least 1280×720 of its pixels to lay out in, and the
player may have it smaller.

**What's wrong with it.** A mod can give the interface other colours, but
not square slots or thicker lines, though players see those too. The
colours of a tank with nothing in it and of a tool's wear are still in Rust.

**What should replace it.** Shapes in the theme: how round panels, slots
and buttons are and how thick their lines. Sizes should stay the engine's,
as menus are laid out by them.

**When to revisit.** When a mod wants a look with other shapes, which would
show which numbers it takes.

## The map is the client's own, of the land near the player (2026-12-25)

**Context.** Players asked for a map, a minimap and waypoints. The world
has no edges and may be a server's, and some of what stands on it is meant
to be found by leads in the world, not by looking at a map.

**Decision.**

- *The client makes it from the chunks it's sent anyway*, and keeps it in
  tiles of 128 by 128 columns (`docs/world-format.md`, "The map"), so it
  costs the server and the network nothing but `ServerMessage::ChunksOf`,
  which says which planet the chunks that follow are of.
- *Only land within `EXPLORE_RADIUS` (23) chunks goes on it*, about as
  far as the land is drawn in full: it holds what the player could see up
  close. Distant land starts just inside that, so there's no gap where
  both are shown.
- *Nothing on it is pointed out*: no icons for structures, clues or ores.
- *It's the highest block that covers a third of its square*, by the
  average colour of its texture, with fluids tinting what's under them.
  Faces over one another count once, so a stack of thin slices covers no
  more than one does.
  Nothing in a mod says how it looks on the map.
- *Distant land shows past it*, where the player has it on, fainter and in
  squares of 8 blocks: too coarse to show what stands on it, which can be
  seen from further off in the world anyway. It isn't saved.
- *Waypoints are the player's own*, in a file beside the tiles: the server
  isn't told of them. Two players of one install share a server's.
- *Their gravestones are marked by themselves*, until they're emptied: the
  one thing the game marks, as it's where the player has been and says
  nothing of the world. The server keeps whose each is
  (`graves.json5`), since only it knows when one goes.
- *Up to 4 chunk columns are worked out and 2 tiles painted a frame*, and
  views only move the tiles' images.

**What's wrong with it.** Underground it still shows the land above, and
what's under a wide roof or overhang never shows. What others change while
the player's away stays as it was until they're back. How far it reaches
and how it looks (the relief, the minimap's size) are constants.

**What should replace it.** A layer of its own for caves, by depth. A
planet saying how far its map reaches, once one wants a thick haze or a
survey tool to say so. The look goes with the redesigned UI (#631).

**When to revisit.** With #631, and when a planet is mostly underground.

## A ship is added up on its pad, and tried in a mod of its own (2026-12-24)

**Context.** The first step of ships (#489): a player builds one on a
launch pad and learns whether it would fly, before anything does. The
design is the assistant's proposal with its recommended answers, which the
designer can still change.

**Decision.**

- *Blocks add up.* Weight, lift, fuel and life support are totals, so
  where a part goes doesn't matter, beyond the cabin having to be closed
  in. Nothing has to be piped or wired aboard.
- *The parts are data* (`ship`, `launch_pad`, `launch_control`, a planet's
  `space`). The engine has the rule for what's joined, what closes a cabin
  and what a trip burns, with every number in it from a mod.
- *Both sides find the ship.* The server finds it, weighs what only it
  knows (what crates and tanks hold, and what players carry) and sends a
  small report. The client finds it again, from its own copy of the
  blocks, to outline it, rather than being sent every block. Both look
  again four times a second while they need to, rather than following each
  edit.
- *A pad's controls are a block of their own*, beside it (since the designer
  played it on 2026-12-26, and found that using the pad for the screen meant
  holding Shift to build on it). The seat opens nothing either, which is the
  designer's call too.
- *Only the ship's outside is outlined*, with what's closed in, or would be
  once the cabin's gaps are filled, taken as part of it. Around each block
  that lifts, the lines of what's inside showed through the hull's corners
  and said nothing a player could use.
- *The pilot is whoever has the screen open*, wherever they stand, so a
  ship can be checked from outside with the weight of its pilot's pack.
- *A first flight belongs to survival.* The base game includes the
  workshop recipes, a launch from Home and a return from Near World.
  The sample shipyard and the distant planet for testing fuel limits
  stay in `assets/trial-mods/ship`. The parts still reuse existing art.

**What's wrong with it.** The rule for a trip's fuel is the engine's: a
mod can change its numbers, not its shape. A cabin is closed by sides that
are covered whole, so a door, once there is one, needs a way to count. A
ship over 32 blocks long, wide or high can't be. Words the screen says
("add a thruster") are the engine's, like the rest of the UI's. Which
blocks are outlined in an open cabin is a choice (`ship/cabin.rs`), though
filling them always closes it: the fewest that part the pilot from the
open air, weighed against leaving out what's plainly part of the room, and
then what rests a new roof on the walls. The weights are the engine's,
picked by trying hulls. So an open second room can be closed off at its
doorway, a narrow room can be split beside a pillar in it, and a whole
wall or roof that's missing can be outlined a block further in or out than
its builder meant. A block kept for a mod that isn't loaded is air to the
ship, so its place in a cabin's wall is outlined to be filled, which loses
it. Where a planet is is said twice: its `space.orbit`, which trips go by,
and its place in a star system's `orbits` (`systems/`), which the pause
menu's chart draws, and nothing checks that they agree.

**What should replace it.** A fuel rule in data once a second system
wants another. One place that says where planets are, once ships fly
between those on a chart.

**Flight (#490).** The controls cycle through planets and accept an
optional point until #491 gives the pilot a map. The destination sets
the suggested point, search radius and flight time. Search a loaded
box in three dimensions and require a clear volume with a foothold.
A height map or sky check would exclude caves and worlds with no top.
Keeping the whole box empty also protects existing structures inside
an irregular hull. This can rule out a tight fit and allows overhangs.

Between planet updates, move the ship as saved blocks, machine parts,
pipe contents, items, timers and player files. Normal breaking and
placing hooks would give drops or initialise the machines twice.
Mods can see launch and landing on the planet where each happens.
On the client a copy of the ship rises a short distance above the pad.
Its framing, easing and labels belong to the engine for now, like the
controller screen. Revisit these with a second transition style or
localised UI.

**When to revisit.** When the designer has tried it, and with #491.

## Saves are synced to the disk, off the frame, and failures are told (2026-12-24)

**Context.** Files were written beside the old one and renamed over it, but
never synced, so a power cut could leave the new name on an empty file. A
save that failed was only logged, and a planet with nobody on it was dropped
even if its last save had failed, with what it held.

**Decision.**

- *Every file is synced before it's renamed*, which takes this Mac's disk
  about 6 ms a file. Regions were written in the background already; the
  others go through `WorldFiles`, which the frame only puts text in.
- *A world's planets share one `WorldFiles`*, as each writes the same
  players' files: with a queue each, an older copy could land last.
- *What can't be written waits in memory* for the next save. Players hear of
  it once and once it's over, whichever planet they're on.
- *A planet stops in two steps*: its last frame saves it, and its app is kept,
  not running, until that's written. Writing it in that frame would hold up
  those playing on other planets by its every region.
- *A volume that can't sync is written to all the same*, as before: some
  network ones can't, and their worlds have to stay playable.
- *The folder isn't synced after the rename.* A power cut may then bring back
  the old file, whole, which is the save before.

**What's wrong with it.** Files are written one by one, about 6 ms each, so
a server killed (or a power cut) between two leaves some from this save and
some from the last: what a player moved to or from a crate can then be in
both or in neither. It can too where a region couldn't be written and the
player's file could (holding the players back would lose all they do for one
bad region), where a chunk unloaded while a save was being written, which it
then goes out with, where a machine's `on_catch_up` ran in the frame of the
save, which nothing puts before it, and where a planet was still writing its
last save as another's came, and so is saved after it. Leaving a world that
can't be saved still leaves it: the menu says what's lost, but the player
can't stay and make room on the disk.

**When to revisit.** When a world has so many regions that writing them takes
a good part of the time between autosaves: they could be synced several at a
time. When something's seen doubled or lost after a crash: write every
temporary file of a save first, then rename them together.

## What no mod defines is kept, and a world that can't open isn't played (2026-12-23)

**Context.** A mod with an error loads without the broken files, and the
world opened anyway: every item and block of theirs was dropped as its
file was read, and gone from the save at the next autosave. A world the
game couldn't open was played "without saving", but its players' files
and mods' storage were still written.

**Decision.**

- *Refuse, don't play unsaved.* `save::check_world` runs before a server
  starts and writes nothing. The menu, a dedicated server and a player
  going to another planet are each told why.
- *A missing item is one state, `ItemState::MISSING`,* outside
  `Content::items`, with its saved name in `ItemData::missing`. So the
  content, its fingerprint and the catalog are the same whatever a world
  has in it.
- *A missing block is air, with its name kept beside it* in the chunk
  (`world::KeptVoxel`), on the server only; one of a missing material
  shows as its block's default one. Building there takes its place, but
  scripts' `set`, growing trees and reactions of fluids leave it, and what
  rests on it (a wire, a plant) stays. Missing conduits stay in
  `conduits.json5` and chunk loaders in `loaders.json5` too, so a pipe
  network holds what it held once they're back, and a machine partway
  through a missing recipe goes on with it then. A placeholder block would
  need a state for each name, in content both sides must agree on.
- *Mods' load errors warn, not stop.* The menu lists them before a world is
  opened, and the player may go on, since what's missing is kept.

**What's wrong with it.** A missing block can't be seen, so a player can
build over it (and lose it) without knowing, and water can run through where
a wall was. Breaking what does show in its voxel loses it too: the other
half of a double slab, or a block standing in a missing fluid. A player who
left standing on a missing floor falls as they join, and may die of it
(their things are in a gravestone below). Items in a missing tube hang in
the air where it was. A player whose planet can't be opened as they join is
put on the world's first, and loses where they were (not what they carry).
Hotbar slots that name missing items are emptied. Whatever breaks what shows
in a missing block's voxel (a player, a script's `destroy`, a leaf of a
missing wood decaying) takes it for good. A missing block's damage and
scheduled ticks are lost, and what's in a slot group its block no longer
has. A world opened with a mod taken out, rather than one that failed to
load, says so only in the log. A region file that can't be read is still
played as fresh land, which nothing saves; the player is only told. A
damaged chunk is copied to a `.broken` file and generated again, but nothing
in the game reads the copy back or clears it away.
`--world` in the windowed game opens the world without the warning about
mods' errors, which are in the log.

**When to revisit.** When players swap mods often enough that missing
blocks should show. A placeholder drawn by the client, sent as a flag for
each such voxel, would be enough.

## Machines say their own numbers and what they burn (2026-12-23)

**Context.** How fast a machine runs recipes, how much its slots hold and
how far a pump reaches were the engine's, the same for every machine, and
so were the names of the stats it burns by (`fuel`) and pipes check
(`temperature`, `max_temperature`).

**Decision.**

- *Two factors, not a tier or a recipe per machine.* `recipes` takes
  `speed` and `energy`, which scale a recipe's `time` and what it takes.
  What a recipe makes isn't scaled, so a faster generator gives more watts
  from the same fuel, not more joules. Both are plain numbers rather than
  attributes, so a machine's materials can't change them.
- *A slot group's `size`* is how many of one item a slot holds. A recipe's
  `count` is still at most 64, whatever the machine.
- *A pump's `reach`* is in blocks, and it looks through 8 voxels for each,
  as many as it did (64 for its 8 blocks). That bounds what a pump costs
  each tick, so one with a long reach still doesn't search a wide pond to
  its edges.
- *`burns` names its stat*, with no default, and every stat something
  burns is shared out when a shape cuts a block, so cutting never makes
  more to burn.
- *A fluid's `temperature` and a conduit's `max_temperature`* are fields of
  theirs, so they're no use as a block's stats, to the engine.

**What's wrong with it.** The recipe book shows a recipe's own time and
energy, not what they come to in a machine with a `speed` or `energy`; a
player learns those from its description or by watching it. An upgrade in
a machine can't change its speed, since the numbers belong to the block. A slot shrunk by a mod's change
keeps what it has, over its size.

**When to revisit.** When the base game has two machines that run the
same recipes at different speeds, when machines can be upgraded, or made of materials
that should matter to how fast they work.

## Collecting items fills empty hotbar slots (2026-12-23)

In survival, a kind of item the player starts carrying takes the first
empty slot, unless a slot already names it. A slot at zero stays reserved.
Clearing a slot while carrying the item keeps it off the bar until the
player runs out and collects it again.

The server compares item states at the end of each frame in which the
inventory changes. That covers mining, pickups, crafting and grants in
one place. A change of wear or fluid and a take followed by a return in
the same frame leave the kind unchanged. The kit or saved inventory is
the starting point, so joining never fills a cleared slot.

The client sends only the slots it edits and a selection when it changes
(`ClientMessage::Hand`, protocol 8). A delayed edit to the same slot wins
over an automatic assignment. Other slots keep their changes, even when
the player switches tools before seeing a pickup.

## What a player can do is data, by planet (2026-12-23)

**Context.** A player's health, healing, falls, carry weight, reach and
bare hands were Rust constants, so no mod or planet could change them.

**Decision.** They're a kind of file, `players/<name>.json5`, which every
planet names in its `player`, as it names its kit. A planet must name one:
the engine has no numbers of its own to fall back on. Both sides hold the
same content and know the planet, so nothing new is sent, and everything
reads them through one function, `Content::player_rules`. A tool that
doesn't say how often it hits goes by the hand's `interval`.

**What's wrong with it.** The rules are the planet's, the same for
everyone on it, but for how much they carry, which what they wear adds to
("Gear changes the player's rules in one place"). How a player moves but
for the jump (`FEEL`) and creative's pace are still the engine's, and so is the "{player} died" of a
death with no words of its own.

**What should replace it.** The rest of the rules asked for by player, as
`worn::max_weight` is.

**When to revisit.** With the first thing worn that changes another of the
numbers.

## Blocks say who mines them, what falls on them and what they leave (2026-12-23)

**Context.** Gravestones were the only block nobody could mine, by name in
the engine, and the one used was the first any mod had. Drops took no
account of the tool, falls none of what's landed on, and light in hand
only came from a block.

**Decision.** Each is a field any mod can use: a block's `mineable`,
`fall_damage` and `drops_unsupported`, a drop's `tool`, an item's `light`
and a planet's `grave`. A gravestone has to say `mineable: false` itself.

`drops_unsupported` is off unless a block says otherwise, and none of the
base game's does. With dropped items it could be the rule, but digging
with a full inventory, or a script changing the ground, would leave tufts
and flowers lying about, where they've always gone. What a player mines the
ground from under is still theirs, if it fits, either way.

**What's wrong with it.** A drop can ask for a tool, but not for there
being none ("this with shears, else that"): both come with the shears.
Nothing in the base game uses any of these yet but its gravestone. What a
player is told of their gravestone names it as its block does, but the
rest of the sentence is in Rust, as are the engine's other notices but
for how a player died, which a mod can word.

**When to revisit.** With the first block that should give one thing or
another by the tool, or lamps and signs worth picking up again.

## The drill is a tool that heats up (2026-12-23)

**Context.** The other half of #478: the designer liked the prototype's
drill, and decided on a drill item with a bit and a body of metal, no fuel,
and heat as its only limit: faster hot, then it overheats and vents.

**Decision.**

- *Nothing in the engine knows of a drill.* It's an item whose `tool`
  serves two kinds, hits every tenth of a second, is `steady` (held to the
  block) and has `heat`. Any mod's tool can have any of those.
- *Drilling is quick hits*, by the same rules as every other: the same
  check of kind and level, damage, scripts and switching of tools. So
  holding and clicking still come to the same, and a script's `on_hit` is
  asked ten to twenty times a second.
- *Heat changes only how often it hits*, so a block costs the same wear
  drilled hot or cold. A steady tool's last hit on a block costs only for
  the damage left to do, so that's exact.
- *The player keeps the heat* (`ToolHeats`), by kind of item, not each
  copy's `ItemData`: that would send the inventory again with every hit, and
  every frame it cools. Both sides cool it by the same rule, and the server
  says only what each hit made of it.
- *Numbers* (the base game's iron one): cold, three quarters of an iron
  pickaxe's damage a second; hot, 1.4 times it. On stone, where part of the
  pickaxe's second hit goes to waste, that's as fast as the pickaxe cold and
  1.9 times hot. It overheats after 4.5 seconds from cold. Held on, vents
  and all, it digs stone about as fast as the pickaxe, and minding the heat
  is worth around half as much again. It lasts 360 blocks of stone, to the
  pickaxe's 270, for 8 ingots to its 3 and a stick.

**What stayed in Rust.** How heat goes up and down, that hot is one step
(not a curve), that an overheated tool does nothing, and where it's shown: a
bar and a word under the crosshair, and the hand shaking and glowing. What
those look like and say is the tool's (`heat.look` and `heat.words`).

**What's wrong with it.** Two drills of the same metals share a heat. It's
cold after leaving and joining again. Wear is sent with the whole inventory
at each hit, as every tool's is, which a drill does most often. Its sounds
are the blocks' own hits, thinned out, and the overheating is a tool
breaking, quieter: there's no drill's whirr. Only the player holding a tool
sees it glow and vent.

**What should replace it.** A looped sound a tool names, playing while it
works. Wear sent on its own, if inventories get big enough for it to show.

**When to revisit.** After the designer has played it.

## A stat's warning is a colour and a level; how it pulses is the engine's (2026-12-23)

A stat, and health, say when they warn the player (`warns`) and in what
colour, and a player what the screen flashes as they're hurt
(`health.flash`). How fast a warning's bar pulses, how far it dims with no
colour, and how long and how solidly the screen flashes are constants in
`crates/defaria_client/src/stats_hud.rs`, the same for every stat, so
warnings read alike. Health's own bar colour and name are the UI's too
(`UiTheme::health`), as health is the engine's own stat.

A warning is only seen. If one should be heard, a stat's `warns` could name
a sound, played as the flash starts.

An item's `bar` shows one number of its `data`, along the bottom of its
slot. An item with two worth showing would need a list, which no item
wants yet.

## Blocks' own particles are data; the bits every block throws aren't (2026-12-23)

A block or material names the particle effects it's hit and broken with
(`particles`), and a state one it gives off all the time (`gives_off`).
A block that names none still throws the engine's bits in its texture's
colours, whose numbers are in `block_burst`
(`crates/defaria_client/src/particles.rs`), as are those of the puff a
block makes as it's placed. A mod can replace the bits for each
material, but not for every block at once, nor the puff. If one wants to,
a `particles/` file could say what in the game it's for, as a sound's
`plays` does.

What a block gives off is worked out by each client, for the blocks near
its own player (`particles/emitters.rs`), so the server sends nothing and
players don't see the same puffs. A fluid can't have `gives_off`: it's
kept apart from a voxel's block, and a sea would be thousands of them.

## Mining is hits that leave damage, by the tool a block's material names (2026-12-23)

**Context.** #478 asked how mining should feel, and the designer decided
after playing a prototype: mining stays one steady action, but each hit
damages the block for good, the wrong tool does nothing, and as much of it
as can be is data. Before, holding the button filled a timer that letting
go emptied, any tool broke anything given time, and each block named its
own tool.

**Decision.**

- *Damage is the world's.* A chunk keeps it per voxel
  (`Chunk::damage_at`), a share of the block's hardness for each half,
  saved with the chunk and sent to clients that have it. It mends by
  itself once the block's left alone (see the next entry).
- *Hits, not time.* `Mining` counts down to the next hit whether or not
  the button's held, and a click made meanwhile lands when it's up, so
  clicking and holding are the same hits. Shares are rounded up, so a
  block takes as many hits as its numbers say, never one more.
- *Materials name their tool*, a kind and a level, and a block takes its
  main material's (the most of its `hardness`), at the highest level any of
  its materials asks for. `made_of` says it for blocks whose hardness is a
  number, and a block's own `tool` is over both. A block no item can mine
  doesn't load.
- *Wear is per hit that does damage*, by the tool's `wear`, so changing
  tools for the last hit saves nothing. The durabilities were rescaled so a
  tool lasts about as many blocks as before:

  | Head | Hits on stone | Durability | Blocks of stone |
  |---|---|---|---|
  | wood | 5 | 60 to 300 | 60 as before |
  | stone | 3 | 130 to 390 | 130 as before |
  | copper | 2 | 180 to 420 | 180 to 210 |
  | gold | 2 | 80 to 170 | 80 to 85 |
  | iron | 2 | 250 to 540 | 250 to 270 |

  Axes cost 1.5 and shovels 2.5 a hit, as wood and dirt take fewer hits
  than stone. A repair's still half a tool, so mends as many blocks.
- *A tool that works is switched to.* When what a survival player holds
  can't damage the block they hit, the server puts the first hotbar slot
  whose item can in their hand (`tool_slot`, by the same `hit_rule` hits
  are judged by; a drill that's venting only if nothing else can) and
  lands the hit with that, held or clicked. It never
  switches from one that works, nor back. The player's `switch_tools`
  setting defaults to Tools Only, which requires a tool in hand. Always
  also switches from an empty hand or other item. Never turns switching
  off (`ClientMessage::SwitchTools`). The server
  switches, not the client, so a hit is never judged by or wears the old
  item. Both sides now change the slot, so the client counts its changes
  (`ClientMessage::Hand`) and takes the server's only once the server has
  had them all (`PlayerState::hand`).
- *Scripts have the last word* on each hit (`on_hit`, `on_block_hit`),
  between it being aimed (`strike`) and landing (`land_hits`).

**What stayed in Rust.** Creative's pace, that damage is kept, saved and
shown, and that a hit whose drops don't fit doesn't land. (The hand has
since moved to the planet's player: see "What a player can do is data, by
planet".)

**What's wrong with it.** Hits are whole, so small differences between
heads vanish on soft blocks: every metal takes 2 for stone. Switching
tools goes by what blocks and tools say, not by `on_hit`, so a script that
lets a hit through (or stops it) isn't considered. The hand shows the new
tool a round trip late. The hint under
the crosshair names a tool's kind by its id. A block that changes into
another by a script or a recipe loses its damage, though it may be the same
thing to a player. Damaged blocks more than 3 chunks off, or past 512 near
the player, show no cracks.

**What should replace it.** Names for tool kinds in data, once a mod's
kind doesn't read well. Gloves, or whatever else a player wears, changing
the hand.

**When to revisit.** After the designer has played it, and when the ores'
levels are decided (all are 0 for now).

## Damaged blocks mend by themselves (2026-12-26)

**Context.** Damage used to last until someone used the block's own
material on it. The designer played that and decided against it: damage
should go by itself over time, and mending by material should go. This
replaces that part of the entry above. Tools still wear out and are mended
by recipes.

**Decision.**

- *A planet's `mending` says how*: how long after its last hit a block
  starts to, and how long one about to break takes. It's the planet's, as
  its cracks are, since it's about its ground rather than what a player can
  do. A planet that doesn't say has damage that lasts. The base game's 10
  seconds and a minute are provisional, until the designer has played them.
- *Nothing runs for it.* A chunk keeps each damaged block's damage as it was
  left and the time it mends from, and what's left now is worked out when
  something reads it (`defaria_core::mending`, through `Voxels::damage`). So
  whole chunks cost nothing, a damaged block costs a subtraction when it's
  looked at, and no message is sent but for hits: the client has the
  world's time and works out the same.
- *Time away counts*, for a chunk that's unloaded or frozen or a planet
  nobody's on, since it's the same subtraction. The world's time stops
  while the game's paused, and jumps with the `time` command, and mending
  with it.
- *Steady mining never loses anything.* The delay counts from when that
  player could hit again, so past a slow tool's interval or a drill's vent,
  and it's at least a second, more than a late frame. Of several players'
  hits the latest to be up counts.
- *The chunk format didn't change.* Raising it would have had every chunk
  of every world made again. A chunk saves what's left of its damage by its
  own time, and it loads as if last hit then. That can start the delay again
  as a chunk loads, which only ever keeps damage a few seconds longer.

**What's wrong with it.** Every block on a planet mends alike, glass as
quickly as a machine. No script is told that a block has mended, as nothing
notices it has. A block a script damages for its looks (a ruin's cracked
wall) mends too, unless the script goes on damaging it.

**What should replace it.** A material's own `mending` over the planet's,
once some content wants one that differs, or lasts.

**When to revisit.** After the designer has played the timing.

## The first tools are gathered: loose stones and sticks (2026-12-23)

**Context.** With the wrong tool doing nothing (above), a new player with
bare hands could mine neither wood nor stone. The designer decided on
gathered loose bits, not punching trees.

**Decision.** Loose stones (`loose_stone`) lie on any ground, two or three
in each 16 by 16 columns (five, until the designer halved them on
2026-12-27), and break by hand. As many loose sticks (`loose_stick`) lie
there, of the biome's own wood, and give the ordinary stick. Dead bushes on
the shores give one or two, and leaves are a backup (see the next entry).
Rock tools are made from those: four stones for a pickaxe or an axe, two
for a shovel, and a stick. A stone breaks into four, so a rock head costs half
the stone it did, and mending one takes half of that.
`a_new_player_can_make_their_first_tools` follows what bare hands can
break and craft, so no change can cut a new player off, and
`every_biomes_loose_bits_make_the_rock_tools` holds each biome to rock
tools without its trees. The generator places any number of `surface`
features, each where its block's `support` lets it stand.

The generator's version stays: it makes the same land, and a world made
before gets the stones and sticks in what hasn't been changed or saved, so
nobody in one is left without a first tool. Mixing covers' seeds better
(2026-12-27), so that a biome's second cover doesn't lie a fixed way from
the planet's first, moved the stones and dead bushes of unsaved land too:
lone blocks, which leave no seam.

**What's wrong with it.** Loose stones and sticks are the same everywhere,
placed by chance alone, and don't come back. Each looks like one model,
always turned the same way. A tool-less player in a hole of dirt can't dig
out of it, only jump or build.

**When to revisit.** When the biomes are designed, or stones run out near
where people settle.

## Leaves are kept only when cut with an axe (2026-12-27)

**Context.** Every leaf dropped itself, so felling an oak filled the pack
with about 90 items nobody asked for. The designer chose keeping leaves
only for an axe, over leaves that drop rarely and crowns that vanish.

**Decision.** The leaves' own drop takes an axe in hand (a chainsaw is
one). By hand, and from a felled tree's crown, which falls as if nothing
were in hand, they give only a stick (one time in 20) or a sapling (one in
25). So the first torches and a bedroll wait for an axe. As a player who
has never kept a leaf never sees its description, the panel that names
what's looked at says "Only kept with an axe" while none is in hand, for
any block whose own drop takes a tool (`Content::kept_with`).

**What's wrong with it.** The chances are provisional, and nobody has
played them. An axe cuts leaves no faster than a hand and doesn't wear on
them. Hitting them with another tool in hand doesn't switch to an axe on
the hotbar, as anything breaks them. The panel's words are the engine's,
as the mining hint's are. A loose stick uses the icon of the stick that
places it, in the same wood.

**When to revisit.** After the designer has played it, or if a tool for
leaves alone (shears) comes.

## A world's planets are server apps of their own, one a planet played (2026-12-02)

**Context.** #487: a world holds several planets, each with its own
chunks and saves, and a player on one at a time, the base for ships
(#484) and the second planet. Nearly everything the server keeps (the
chunk map, light, fluids, networks, loaders, the surface record,
distant land, weather) assumed one world.

**Decision.**

- *An app a planet.* Each planet played is a whole server app
  (`ServerPlugin`), playing the planet in its `PlanetToPlay`, with its
  folder in the world's `planets/`. `src/planets.rs` (`Planets`) holds
  them, steps them together and does what's between them, rather than
  keying every resource and system by planet. The planet the world
  starts on always runs; others run while they have players or chunk
  loaders, and stop 10 seconds after (`IDLE_SECONDS`), their machines
  catching up when they're back as unloaded chunks' do.
- *What's the world's is kept in step from outside:* the time (the app
  whose clock moved most from the last shared value wins, so a `time`
  set anywhere is everyone's), mods' `storage` (each mod's table, last
  writer wins), chat (relayed) and pausing in single player. Players'
  files and `ops.json5` are read from disk where needed.
- *Moving a player* is leaving one app and joining another: saved as on
  the new planet with no position (they arrive where new players do),
  their client sent drops for everything of the old planet on the
  streams it came by (so no stale chunk arrives after), and their
  connection handed over with what the client asked there (distant
  land's levels, the buttons it holds). The client only sees the new
  planet's `Planet` message, as it does on joining, and on it starts
  afresh what went by the last planet: the clock replicas are drawn by
  (each planet's app has its own) and an open machine or ship screen. Snapshots
  aren't reliable, so one of the old planet may come after `Planet`; the
  message and snapshots carry which of the connection's visits to a
  planet they're of (`visit`), which can't be told from the id (going
  back to one) or from the clocks.
- *Which planets a world has* is every planet the loaded mods define;
  the first loaded (or the one a new world is asked for) is where it
  starts. A respawn point counts only on its planet.
- *The console and tools* talk to the first planet's app: the console's
  commands run there, and `list`, `say` to a player, `op`'s names and
  `planet <id> <player>` see only its players.

**What's wrong with it.** Each running planet costs a whole app: its
schedules, a copy of the content and its own script runtime, so the
mods' scripts on two planets don't share globals, only `storage`.
Commands and the console are per planet (`list` lists one planet's
players). A world in memory keeps each planet's chunks only while it
runs. Stopping after idle saves and drops the planet's memory, so
going back and forth often starts it again. The region format is
unchanged (only where it's kept moved).

**What should replace it.** If several planets' apps cost too much,
or scripts need to see across planets: one app whose chunk maps,
networks and other per-world state are keyed by planet. A console and
`list` that span the world. Which planets a world has as data of its
own (a star system), and a ship's travel, when ships land (#488–#491).

**When to revisit.** With ships, with a modpack of many planets, or
when a script needs another planet's state.

## Machines alone catch up on missed time, by their own rules, for an hour at most; the world doesn't (2026-12-01)

**Context.** A machine whose chunk unloads stops, and starts again where
it was when the chunk loads (#123). With the world's clock and each
chunk's last-simulated time (#128), a machine can make up the time it
missed when its chunk loads, so a far furnace without a chunk loader
still has its ingots when the player comes back (#129). #129 left open
what catches up, what networked machines do, the cap, and how scripted
machines take part; these are provisional, for the user to confirm.

**Decision.**

- *What catches up: machines alone, on what they hold.* A chunk loaded
  behind the world's time (`SimulatedUntil`) catches its machines up the
  frame after it spawns (`catch_up.rs`), replaying the missed network
  ticks with the rules they run by while loaded, a tick at a time: a
  recipe machine runs its recipes on its inputs, tanks and own buffer
  (`recipe::step`), a generator (`generate`) fills its buffer, and a
  machine that uses energy pays from it. So it comes back exactly as if
  it had run loaded (tested against a loaded run). A recipe that can't
  go on is only tried again once its energy changes, and a machine stops
  once its energy, its fuel and its recipe have all stood still for 1,000
  ticks, since they would from then on: all it does by the clock comes
  round again in that many
  (`catch_up::ROUND`). Rates come round every second; it's 1,000 for a
  machine whose script sets its speed in thousandths (#578). It must grow
  if anything takes longer to come round. So a machine that ran out of
  ore, energy, fuel or room costs little whatever it missed.
  Two cases aren't exact. A finished recipe whose outputs by chance don't
  fit is rolled again every tick while loaded, until a roll fits, but
  here only when its energy changes. It takes something else put in its
  output since the recipe started, as a recipe starts only with room for
  the most it could make.
  And a machine that burns fuel and also has `generate` or `use` (none
  does yet) burns before the tick's energy comes and goes here, but after
  it while loaded, so one with `generate` can come back with less fuel
  than it would have, the more so the longer it was away.
- *Networked machines don't catch up at all*: a machine joined to a
  network on any face resumes where it was. What it would have been
  given or taken depends on other chunks, which may not have run (or
  caught up) either. The other way, catching up a machine only once
  every chunk of its networks has loaded (or is remembered, #127) and
  missed the same time, and then running the network's solver for the
  missed ticks too, would let a far powered factory make its goods; it
  needs the networks to catch up as a whole, in an order, which is a
  design of its own.
- *A cap of an hour of game time* (`CatchUpSettings::max_seconds`), so a
  chunk loaded after weeks doesn't stall a frame or flood a machine's
  outputs. A machine busy the whole hour replays 72,000 ticks; one that
  runs dry stops when it does.
- *Scripted machines only through `on_catch_up(m, seconds)`*: a machine
  whose script acts over time (defines `on_tick`, `on_recipe_finished`
  or `on_catch_up`) doesn't run its recipes or energy for the missed
  time; its script's `on_catch_up` is handed the missed seconds
  (capped), under a block hook's budget, and without it the machine
  resumes unchanged. The engine can't guess what a script would have
  done (#118). A script with only block hooks (`on_use`, say) has
  nothing to guess, so its machine catches up as any does.
- *Not pumps, outlets or item sources*: they act on the world or make
  items from nothing.
- *The world doesn't catch up*: fluid doesn't flow, plants don't get
  their random ticks, and scheduled ticks run once (see "Scheduled ticks
  don't catch up"), however long a chunk was unloaded. Making up random
  ticks or flow would mean simulating a chunk for the missed time, which
  is what a chunk loader is for.

**What's wrong with it.** A networked base far away still stops, which
is the common case for anything powered: only machines with their own
buffer and inputs catch up, so in practice the furnace that runs on a
full battery, or a combustion generator with its fuel. Catching up
happens in one frame per chunk, so a chunk with many busy machines
loaded after an hour can cost a noticeable frame (72,000 recipe steps a
machine at most). Rates that aren't a multiple of 20 a second are
shared out from the start of a second, not where the clock was, so a
part second can differ from a loaded run by a joule. A chunk that
unloads, autosaves or stops before its turn catches up then. A
scripted machine's `on_catch_up` runs later than its chunk's catch-up,
so a chunk unloading (or the game stopping) on that frame, or before a
hook's turn under the budget, is saved as run until then without it:
that machine loses the missed time. Outputs by chance are rolled from the shared drop
generator, so they don't repeat what a loaded run would have rolled.

**What should replace it.** Networks catching up as a whole once all of
their chunks are known, if far bases need it; spreading catch-up over
frames if a chunk's shows in frame times; and a closed form per recipe
(as many recipes as the inputs and energy allow, at once) instead of
replaying ticks, if replaying shows.

**When to revisit.** When players build far powered bases without
loaders, if catch-up shows in frame times, and with the machine script
API settling (#118).

## Networks remember their conduits in unloaded chunks, saved in one file (2026-12-01)

**Context.** Chunk loaders (#125, #126) keep compact bases running, but
a power line or pipe between two loaded areas froze wherever a stretch
of it was unloaded. #123 chose to keep a network's topology beyond the
loaded area, not its machines; #127 does, and had to decide where the
remembered conduits are saved.

**Decision.**

- *Remembered in place.* When a chunk with conduits unloads, they stay
  in `Networks`, unchanged: no merge or split, nothing to the solvers.
  `RememberedConduits` keeps their states by chunk, and the networks
  read a known unloaded chunk from it (a conduit's state, or air)
  instead of seeing nothing there. A chunk with only blocks the
  conduits are joined to (a machine's ports) is known too, with no
  conduits, so the conduit stays joined to it. Its machines take no
  part: a port is on the solvers' index only while its block entity is
  loaded. A network freezes only where a conduit is joined into a chunk
  that isn't known, which now only a world whose networks' file is
  missing a chunk has. A known chunk that loads is evaluated again
  against what it holds: the same conduits change nothing, others are
  edits (a split, say).
- *Saved in one file, `conduits.json5`* (format 1, in
  `docs/world-format.md`), rather than an index per region written as
  its chunks are saved. It's written whenever the loaded chunks are
  saved (autosaves and exits), whole: every conduit, loaded or not,
  each as four numbers into a table of state names, the chunks known
  for their ports alone, and what each fluid network holds. It's read
  as the world opens, and every conduit it lists is remembered until
  its chunk loads, so a line between two loaders' patches runs before
  anyone goes near its middle. One file is simplest to keep in step
  with `Networks`, which is already whole in memory.
- *Fluid keeps its whole pool.* An unloading pipe's share no longer
  leaves its network. Pipes still get a copy of their share in their
  block entity as their chunk is saved; a remembered pipe's copy is
  dropped as its chunk loads (its network has it), and only a pipe the
  file doesn't list (placed since it was written, or the file lost)
  gives its copy back. Each fluid network's pool is saved in the file
  at its first conduit and given back once the network there is known.
- *Solvers read conduits from `Networks`* (`Networks::state`), so
  throughputs and rates count the remembered ones.
- *`network`* says how many of a network's conduits are remembered.

**Cost.** Measured (`network::tests::measure_remembering_a_chunk_of_pipes`,
dev build, Apple M3 Max): unloading a chunk of 4,096 pipes takes about
0.25 ms (the frame, with remembering), and loading it again about 3 ms
(every conduit evaluated against the chunk). A remembered conduit costs
about 19 bytes in the store, on top of what `Networks` keeps for every
conduit, loaded or not (its node, and its place in its network's and
its chunk's sets: about 70 bytes more), so about 90 bytes. In the file
it's four numbers, about 20 bytes of text.

**What's wrong with it.** A network runs between two loaded ends
through a stretch nobody has seen for days, which is the point, but
breaking a wire there (once its chunk loads) is the only way to cut it.
Every conduit the world has ever unloaded stays in memory and in the
file, and the whole file is rewritten on every autosave, so a world
with hundreds of thousands of conduits pays for it in memory, in every
autosave and in rebuilding the networks as it opens. A crash between
autosaves leaves the file older than the chunks unloaded since, which
fixes itself as they load (as edits) but can lose what fluid moved
meanwhile. Fluid moves between a network's pipes as its chunks unload
and load (it's shared out by volume), as it did.

The fluid networks' pools are saved through the networks' own file
(`SavingFluid`, `RememberedConduits::fluid`), so the generic network
core carries the fluid solver's state; energy or items in transit would
each add another handoff.

**What should replace it.** A conduit index per region, written with
its chunks, if the file grows large; networks with no loaded ports
dropped from the solvers' passes; an abstract network kept as a graph
of stretches rather than every conduit, if memory shows; and each
solver saving its own per-network state through a small registry of
savers (or its own file), leaving `conduits.json5` the topology alone,
once a second solver needs to save something.

**When to revisit.** When a world's `conduits.json5` reaches megabytes,
or opening a world spends noticeable time rebuilding networks; with the
server split (#50).

## The content editor: egui in its own window, saving rewrites files (2026-11-30)

**Context.** Mods are JSON5 files written by hand, against a format of
about 75 types, with references between files that nothing checked until
the game loaded them.

**Decision.** The content editor (`crates/defaria_editor`, `cargo
editor`) is drawn with egui (`bevy_egui`), not the game's own UI
toolkit, which has no text editing or layout for forms this deep. It's
one `EditorPlugin` drawn on the primary egui context, opened by `defaria
editor` as an app and window of its own. Forms are built at run time
from the JSON Schema that `schemars` derives from `schema.rs`, so a new
field shows up in the editor with nothing more to write. The game's own
loader (`Content::from_mods`) checks the files as they're edited, unsaved
changes included, in the background. The editor keeps each version's original
JSON5 text alongside its parsed value. Form edits splice into that
text (`write/patch.rs`) and check the result against the JSON5 reader
before accepting it. This supersedes the earlier decision to defer
preserving comments (#280). `defaria_core` depends on `bevy_egui` in
its `dev` feature only so every crate built alone compiles Bevy with the
same features as the workspace.

The 3D preview runs the client's own `MeshingPlugin` and
`VoxelMaterialPlugin` in the editor's app, on a chunk of its own, with
the `Content` of the latest check, whose images are all held in memory
(as a mod a server sent has them, so the material loads them from
there, unsaved edits included); a camera renders it into an image egui
shows.

**What's wrong with it.** The editor can't sit beside the game in one window: the game would need
an egui context on a window or camera of its own, and closing the editor
window exits the app. Nor can it share the game's app as it is: the 3D
preview owns app-wide things the game has its own of (it inserts the
`Content` and `ChunkMap`, swaps `Content` for each check's, spawns its
chunk at the origin and adds `MeshingPlugin` and `VoxelMaterialPlugin`,
which the game adds too), and `EditorPlugin` sets the clear color and
turns off egui's own primary context for the whole app. A loader
that panics on the files being edited is caught in the background
checks (the error says to undo), but not when the editor starts (its
3D preview needs content then), and not at all in `cargo dist` builds,
whose `panic = "abort"` ends the process, unsaved changes with it. Schema field order is alphabetical, since
`serde_json` sorts keys without its `preserve_order` feature, which would
change Bevy's build. Pointer input in headless runs goes straight to
egui (`EguiInputEvent`), not through Bevy's window events. The preview
shows a block's states as they're baked, so connections, corners and
neighbour-drawn parts, which the server sets from the blocks around,
show as their defaults.

**What should replace it.** For the editor in the game, an `EditorPlugin` option
to draw on a second window's egui context and not exit on close, the
app-wide settings moved to the standalone app (`src/editor.rs`), and the
preview's meshing given a world of its own (a sub-app, or its own
`Content` and chunks on a render layer of their own).

**When to revisit.** When the user wants the editor in the game.

## The balance table: columns are listed in Rust, numbers are the loader's (2026-12-28)

**Context.** Tuning means comparing: a pickaxe's speed in each metal, what
each machine draws. The numbers are spread over a file each, and many are
worked out from others.

**Decision.** The editor's Balance view (`crates/defaria_editor/src/balance/`)
is a second way to see the open files, not another store: a cell is a field
of a file, changed by `Editor::edit_value` in the same document its page
edits, so checks, undo histories, conflicts and saving are the ones there
are. What's worked out is read from the `Content` the background check
makes, with the game's own `Content::tool`, `conduit` and
`MachineRecipes::ticks`, never worked out a second way. Which fields are worth comparing,
their short titles and units are listed in `balance/table/groups.rs`; stats, foods,
tanks and slot groups are columns by whatever names the files use. Nothing
there names a mod's content.

An edit checks the file on disk first, and that the number (or the whole
list entry it's in) is what it was when typing began. Rows never move under
an edit: a sort is as it was made until it's asked for again.

**What's wrong with it.** A new number in the formats shows on its page by
itself but in the table only once it's listed. A few of the columns
that are worked out (damage per second, hits until broken, a machine's
hungriest recipe) divide the game's numbers in the editor, as the
game has no such number of its own.

**What should replace it.** Units and a mark for what's worth comparing on
the schema's fields, as `x-ref` marks references, once a second thing
wants them.

**When to revisit.** When fields worth comparing keep being left out of it.

## Chunk loader blocks: 16 a world, past that placed but idle, and free (2026-12-01)

**Context.** #126 adds the block that keeps a far base running, on
#125's patch loaders: `loads_chunks` on a block, its patch around its
voxel, and the world remembering where each one is (`loaders.json5`).
Each patch is simulated in full every tick, though nobody sees it, so a
world needs a cap, and #126 left open what happens past it, and what a
loader costs in survival.

**Decision.**

- *A cap of 16 a world* (`LoaderBlockSettings::max`). A loader placed
  past it is **placed, but doesn't load**: the log says so, and it isn't
  remembered. It loads once its chunk loads again with room under the
  cap. Refusing the placement was the other way, but the client places
  blocks at once on its own prediction (`block_edit::placing_for`),
  which knows nothing of the world's count, so a refused loader would
  flicker in and out, and refusing needs a reason told to the player.
  Placing it inert changes nothing else.
- *Radius as a circle.* `loads_chunks.radius` is a `Reach::round`, the
  same shape as a player's area: radius 1 is 15 chunks (the 3 by 3 by
  3 cube less its four corner columns), not the full 27 #123 sketched.
  At most 4, so a mod can't make one load a player's area.
- *Free, and creative only.* The base game's loader has no recipe and
  costs nothing to run. No fuel or energy cost until survival's
  economy says what one should be; giving it a cost is the machine part
  of the block and `while_active`, not a change to loading.
- *One that costs something keeps its own chunk* (`while_active`,
  2026-12-23). Idle, a loader could keep nothing loaded, but then it
  could never start again by itself: its block entity, the battery beside
  it and the wire to it would all be gone. So its own chunk stays, which
  costs the player nothing (but keeps its planet running, if nobody's on
  it), and idle loaders count towards the cap. It waits ten seconds
  (`IDLE_SECONDS`) before letting go of the rest, or power that flickers
  would load and unload the patch over and over. The ten seconds are the
  engine's for now: a field of `loads_chunks` should replace them if a mod
  wants others.
- *Placeholder look.* The base game's loader is drawn from the stone and
  log-bark images in palettes of its own, until it has art.

**What's wrong with it.** A player can't tell in the game that a loader
past the cap is idle (only the log says so), and nothing shows which
loaders load. Breaking a loading one doesn't wake an idle one until that
one's chunk loads again. A free loader with no recipe means survival has
no way to keep a base running.

**What should replace it.** A loader that shows whether it loads, told
to its placer; a recipe and a running cost (`while_active`) once survival
has machines; and a cap per player on a server (#49) rather than per
world.

**When to revisit.** When the base game gets machines or survival
progression, and with multiplayer permissions (#49).

## Scheduled ticks don't catch up (2026-12-01)

**Decision.** A block's script asks for `on_scheduled` some world ticks
later (`block:schedule`, `defaria_server::script::schedule`). The tick is
saved with its chunk as the world tick it's due at. One that comes due
while its chunk is unloaded runs once, as soon as the chunk loads, with
no account of how late it is.

**What's wrong with it.** A crop that grows a stage every five minutes
grows one stage while the player is away for an hour, not twelve: the
world stops where nobody is. A script can work it out itself
(`world.time().ticks` against when it last ran, kept in `block.data`),
but only blocks with a block entity have `data`.

**What should replace it.** #129 gave machines a hook of their own,
`on_catch_up(m, seconds)`, under an hour's cap; blocks with scheduled
ticks that aren't machines could get the same, or `on_scheduled` could
be handed how late it is.

**When to revisit.** When a block that isn't a machine needs to make up
time.

## Health is the first stat; dying keeps everything (2026-11-30)

**Context.** Survival had no way to fail: falls didn't hurt and nothing
could kill a player. The design wants health, then hunger, temperature,
radiation, air and the like ("Survival" in the design notes), each a
hazard a planet brings and gear protects against.

**Decision.** A player has `Stats` (`defaria_core::stats`): a value and
a most for each `StatKind`, of which there is one, health (100). The
server changes them (`defaria_server::stats`), sends them to the player's
client when they change, and saves them in the player's file; the HUD
draws a line for each kind left of the hotbar, in survival.
Damage is a `Damage` message anything can send; only falls and the
`health` command do now. A fall past 6 blocks takes 3 a block, so about
40 blocks kills, counted from the highest point since the player last
stood, could fly (creative) or was in a fluid at least a quarter of its
height deep. Health comes back by itself, 1 a second after 8 seconds
unhurt. At no health a player dies: everyone is told how, their screen
says so, and **Respawn** brings them back where new players start, full,
with everything they carried. New and respawning players are put on the
ground at the start once it loads (`defaria_server::spawn`): where
their body comes to rest, dropped from the first place with room at or
above the start, or on the top of a fluid on the way down; their falls
don't count until then, and with no ground within reach they wait.
Where the generator puts the start's column under the planet's sea,
they start in the nearest column whose land is above it instead, within
256 columns (`spawn::Start`, worked out as the planet's world opens), and
only with none that near on the water's top.

**What's wrong with it.**
- The numbers (most health, the safe fall, damage a block, regeneration)
  are data now, a `players/` file each planet names (see "What a player
  can do is data, by planet"), but gear can't raise the most or soften a
  landing yet.
- Health comes back for free. With hunger it should cost food.
- Dying costs nothing: what the player carried stays with them, since
  there are no dropped items to leave behind. And they respawn where new
  players start, not at a bed or a base.
- The start is a fixed place, moved only off the generator's sea, and
  its ground is whatever is under it: the top of a tree or a pillar
  someone built, a lake or flooded hole the generator doesn't call sea,
  or what the player's world has changed there since (and in lava, once
  lava hurts, they'd die). The nearest dry column is looked for each
  time the world opens, by the generator's columns, not saved. A
  world should pick a spawn point that suits a new player, and
  remember it.
- A player saved dead is told only that they died, not how: the cause
  isn't saved.
- Only falls hurt. Lava, drowning, creatures and the planets' hazards
  will each send `Damage`.
- A stat is a value from nothing to a most. It can harm at both ends
  (`at_none`, `at_most`), which a temperature could be made of, but its
  bar would still read as something to fill.

**What should replace it.** Stats configured as data (their most and how
they change, per planet where the planet decides, like its gravity),
gear that changes them, health coming back from food once there's
hunger, items dropped on death to go back for, and respawn points.
(Scripts hurt and heal with `player:damage` and `player:change_stat`.)

**When to revisit.** When the second stat (hunger) arrives, or the first
hazard other than falling (lava, a planet's heat).

## Recipes are tagged, and the player crafts the `hand` ones (2026-11-30)

**Context.** Recipes had one `type`, which one kind of machine ran, and
nothing let the player make things by hand. A recipe made both by hand
and by a machine (an assembler) would have needed two files.

**Decision.** A recipe has `tags`, and a machine runs those with any of
the tags its `recipes` names. Energy a recipe uses is one of its inputs,
as energy a generator makes is one of its outputs. The engine names one
tag, `hand`: the player makes those recipes from the inventory screen in
survival, from anything they carry (no grid), each taking its `time`.
Missing ingredients another hand recipe makes are made first, choosing
the first such recipe in load order that the player can make,
backtracking to the next when it can't; a request takes everything it
needs at once and joins the player's queue (`defaria_server::crafting`),
and cancelling gives it back. The screen shows one slot per first output
item, with choices for each property that varies among its known states.
Only recipes producing the same exact state are alternate ways to make
it. A repair stays separate. The variant count and empty material label,
like the queue's weight prompt, cancellation and time labels, live in
the client until the UI has a shared catalogue of translatable strings.

**What's wrong with it.**
- Which recipe makes a missing ingredient is load order: with two ways to
  make sticks, the first that works is used, unless the player keeps its
  ingredients on the page.
- The planner is a depth-first search with a budget (12 deep, 20,000
  recipes tried a plan), not an optimiser: it can miss a plan that
  exists when the first ingredients it picks starve a later input.
- The queue isn't saved; leaving or saving mid-craft keeps what it took,
  given back, and loses the progress. Switching to creative cancels it
  the same way, since creative has no crafting screen to see it on.
- Recipes are open to everyone from the start. The design wants some
  found or unlocked (ruins holding shortcut recipes), which needs a
  per-player list of known recipes.
- Hand recipes are all items; a hand recipe can't need a tool, a
  workbench nearby, or water.
- The base game's torch (a stick and leaves) stands in until the game
  has a fuel to make one from.

**What should replace it.** A preferred recipe for each ingredient, a saved
queue, known
recipes kept per player, and conditions on hand recipes (a block within
reach) once the content needs them.

**When to revisit.** When the base game has two hand recipes for one
item, or recipes to unlock.

## Shapes are block definitions made at load, baked like any block (2026-11-29)

**Context.** Every slab was a file of its own, a copy of its block's
textures, hardness and weight with a slab's model and properties (12 in
the test mods for 6 blocks), and a mod adding a rock or wood had to
write its slabs too, and every other mod's. Stairs would have doubled
that.

**Decision.** A shape (`shapes/` in a mod: a slab, a vertical slab,
stairs) names the blocks it's made from by tag and id, and loading makes
a block definition for each pair, `<shape>(<block>)`, before blocks bake:
the block's properties (but those marked `shaped: false`), textures,
look-only variants and stats, with the shape's own properties, model and
variants; its weight is the block's times the share of the voxel its
boxes fill, and the rest is room for fluid. Then it bakes as any block,
so items, recipes, kits, saves and commands take it by id with nothing
new. Shapes' models are made of boxes, whose faces the engine makes
after turning them, so one model per shape serves every facing and lines
up with the blocks beside it. Stairs turn corners by a `corners`
property the engine sets from the stairs around (a stair across
its back or front turns it), as it sets connections.

**What's wrong with it.** Every shaped block is all its states: stairs
are 40 states in each material, so a shape over many blocks of many
materials eats into the 65,536 block states (each block's 4,096 too) and
fills the model face table, where each facing of each stair is entries
of its own in each texture (the test mods' stairs are most of their
4,300 entries of 65,536). A shape can't be made of a block with parts,
connections, a block entity or a script, and a shape's block has no tags,
so shapes don't stack (no stairs of slabs). A shaped block's name is the
shape's around its block's (`Oak Planks Stairs`, not `Oak Stairs`).

**What should replace it.** A shape kept as a shape: a voxel's block and
its shape stored apart, as two halves now are, so a shape over every
block costs nothing until it's placed, and the face table holds a
shape's faces once with the block's texture applied when drawn. Names
could take a block's short name for its shapes.

**When to revisit.** When shapes' states or face entries near their
limits, or when shapes should apply to blocks with parts or behaviour.

## Two halves in a voxel are kept beside it, with an engine state per axis (2026-11-29)

**Context.** Placing a slab on a slab made two slabs in two voxels, and
there was no double slab (#80). Slabs take a top half too, and each slab
has a vertical slab, its half (north, south, east or west) the side of
its voxel nearest the click (`place: "nearest"`). Vertical slabs are a
shape of their own so that clicking a block's side still places a slab
rather than standing one up. The first double slabs baked a state for
every pair of halves at load, which multiplied: about 1,700 for 24 slab
materials, 30,000 for a hundred, and every block with slabs made from it
(see "Shapes are block definitions made at load") adds more.

**Decision.** A state whose only box is half its voxel, that covers that
side and is a plain opaque block that gives off no light, is a *half*
(`State::half`), worked out from its shape, so a mod's half-height
blocks combine without declaring anything. A voxel of two halves of
opposite sides keeps them in its chunk beside its block state
(`Chunk::halves_at`, a `VoxelBlock::Halves`), and its state is one of
the engine's block `combined`, one per axis (`combined[axis=y]`): a full
opaque block whose two boxes are the halves'. So culling, light,
physics and fluid flow read the state as any full block and needed no
change; meshing draws each half's faces but the two between them;
placing (filling the open half), the crosshair (which half:
`Hit::shape_box`), mining (breaking one half, leaving the other), the
client's prediction, `fill` (`a+b`) and saves read the pair. Chunk format
6 saves the `combined` state and lists each voxel's halves by palette
entry, so saves stay valid when mods change; a half that's gone leaves
the other. Nothing is baked per pair: any number of halves combine.

**What's wrong with it.** Only whole halves of one axis share a voxel:
no quarters, stairs or small pieces, nor three parts. See-through halves
(glass slabs), glowing ones (light reads the voxel's state, which gives
off none) and anything with a block entity, script or connections don't
share a voxel. `VoxelChanged` names the `combined` state, not the halves,
so its readers can't tell a voxel's halves changed (none need to yet).
Scripts see a voxel of two halves as the `combined` block, not its
halves. Fluid can't stay in a voxel of two halves, which is fine while
they fill it but won't be for parts that don't.

**What should replace it.** The same storage holding any parts: a voxel
of several pieces, meshed, culled, lit and collided part by part, which
Chisel & Bits-style small pieces need anyway; the `combined` state per
axis becomes one per arrangement of parts, and light reads each part's.
Multipart states (`State::parts`, see "Multipart states are flattened at
load") and shapes should move to the same storage.

**When to revisit.** When quarter blocks or small pieces come, when a
see-through, glowing or scripted half should share a voxel, or when
scripts need to read a voxel's halves.
## Dynamic lights spread on the client, a box each, every time they move (2026-11-29, changed 2026-12-26)

**Context.** Moving lights (a torch in hand) aren't baked into the
chunks' light: the shader lights each pixel from the nearest
`MAX_DYNAMIC_LIGHTS` directly, a light's level less its distance.
Until now they shone through walls.

**Decision.** The client spreads each drawn light through the voxels
around it by block light's own rules (`LightTable::crossing`, tested
against the server's flood fill's), within a box 32 voxels a side (48 beyond 15 steps), and
keeps each voxel's *detour*: how much more the light lost getting there
than the straight line along the axes, or that it doesn't get there. The
boxes go to the shader in a storage buffer (half a megabyte for 16 ordinary lights,
1.69 MiB for 16 long ones), which takes the detour off the light's level less its
straight distance, blended across a face with its neighbours as the
mesher blends block light, leaving out voxels it doesn't reach.

What a light reaches follows where it is, to a sixteenth of a block, and
detours are kept in sixteenths of a level. At first it was spread from
the middle of its voxel in whole levels, so everything it lit under water
or around a corner jumped by up to two levels each time it crossed into
the next. Now it's spread from the middles of all the voxels around it
that it gets to (up to eight), and its detours are a blend of theirs, by
how near it is to each. That changes evenly, and each of those spreads
does for as long as the light is near its voxel, so most steps only blend
again. (Starting one spread from the light itself jumped where the way
out of its voxel changed, or pulsed once a block along water's surface.)

It all runs on tasks (on the compute pool, from copies of the chunks'
blocks and fluid): what one frame starts the next one shows, with the
light itself drawn where it is. A light that's new, changed its levels,
jumped or came out of rock, or that a chunk changed around, is waited for
in the frame, so nothing it should light is dark for one.

**What's wrong with it.** Every chunk change near a light (water
flowing, say) spreads it again from all eight within the frame, and
while any light moves every light's box is uploaded each frame, so many
lights near flowing water still cost. What's lit still changes by up to
a level at once (a level and a half under water) as a light passes right
under the edge of a roof of slabs: their voxels are open to it only from
beyond the edge. The detour is one a voxel, so the edge of a shadow is
as blocky as block light's, smoothed only across a face. Faces turned
away from a light get none of it, unlike block light, which lights every
face of a voxel it reaches. Lights past the nearest `MAX_DYNAMIC_LIGHTS`
aren't drawn at all.

**What should replace it.** Spreading only the part of the box a chunk
change touches; uploading only the boxes that changed (a buffer with a
slot per light, written in place); and, if shadows need to be sharper,
the detour at the corners of each voxel rather than its middle.

## Day and night: colours through the day, no sun, no relighting (2026-11-29)

**Context.** A planet's `sky` gives its day's length and the sky's and
sky light's colours at times through it (`content::Sky`). The server
keeps the world's time (`day::WorldTime`, 20 ticks a second, saved in
`world.json5`) and sends it to clients every second
(`ServerMessage::Time`); each client counts on from it and draws the sky
at that time of day (`defaria_client::sky`).

**Decision.** Night is only colour: the clear colour (and so the fog)
and sky light's colour, which the shader multiplies the voxels' sky
light levels by. The sky light levels themselves (0 to 15, spread by
the server) don't change with the time, so nothing is relit or resent
as the day goes by. The colours are rounded to 8-bit steps before
they're put in the buffer the chunks are lit from, so it's uploaded a
few times a second at dusk and dawn rather than every frame (the chunk
materials never change: Bevy would prepare every mesh again). There's no sun, moon
or stars, and the sky is one colour from the horizon up. The time only
goes forward: `time set` moves it on to the next such time of day.
What depends on the sun goes by daylight, the luminance of the sky
light colour (`Sky::daylight`): scripts read it from `world.time()`, and
evaporation slows by it.

**What's wrong with it.** No sun moving across the sky, so a player
can't tell the time by looking up, and no direction to the light: faces
are shaded the same at noon and at dusk, and nothing casts a shadow. A
whole dark-blue sky at night with nothing in it looks flat. Daylight is
one number for the whole world, worked out from a colour chosen for
looks; a planet can't give it separately. Scripts must ask for it (a
panel multiplies its sky light by it): the light a block handle reports
is still the level, full at midnight.

**What should replace it.** A sky drawn behind the world: a gradient
from the horizon, and a sun, moon and stars (art from the designer)
whose paths come from the planet's file. A `daylight` per colour key
in the planet, if the luminance stops being a good guess. `WorldTime` only goes forward and is saved, so #128's catching up on
unloaded chunks can count on it rather than a clock of its own.

**When to revisit.** When something in the game should depend on the
time of day, when there's art for the sun and moon, or with the second
planet.

## A planet's land is built in the generator's fixed steps (2026-11-29)

**Decision.** A planet (`planets/`) says what its land is made of and the
numbers and curves that shape it, and the generator in Rust decides which
steps there are and their order. The noises' seeds (the world's, mixed
with fixed constants) stay in Rust, and so does where new players start
(`player::START_POSITION`).

**What's wrong with it.** A planet can't leave out its sea, vary the rock
under its land from place to place or say where players start. A
placement's `clearing` and the land's `calm` are around `x` and `z` 0,
which isn't where players start; only the trees' is.

**What should replace it.** Steps the planet lists, generalised from the
second planet's needs rather than ahead of them, and a start the planet
names, which every clearing is around.

**When to revisit.** With the second planet, or when a planet needs a
step the generator doesn't have.

## Hot reloading mods restarts the world (2026-11-29)

**Context.** Images and scripts already reloaded as they changed, through
the asset server; a mod's definitions needed a restart. Block and item
states are numbered by the content (`BlockState` indexes
`Content::states`), and almost everything on both sides keeps those
numbers: chunks, light, meshes, networks, block entities, machines'
recipes, inventories, the hotbar, scripts' indices, terrain generation.

**Decision.** In dev builds the windowed game looks at its mods folder
twice a second (`content::watch::ModWatcher`: each file's modified time
and size; no new dependency on a file-watching crate). A changed
definition, or any file added or removed, loads the whole `Content`
again (`src/mod_reload.rs`); a changed image, sound or script loads again
by itself, through the asset server. (Bevy's own file watcher isn't
enough: on Linux it misses changes to a mod another mods folder links to,
as the trial mods link the base game.) In single player the new content is
put in place by restarting the world: the server saves it and goes, the
client swaps the content (`content_swap`, as joining a server does) and re-enters
`Playing`, and a new server starts on the same world folder. Chunks and
players are saved by name, so the saved world is the remapping: no
system needs to know the numbering changed. The player's look was added
to the player file for this, so the player comes back facing the same
way. Content with new errors isn't used, so a typo can't drop blocks
from a world (errors the content in use already had don't count).
Content that no longer defines a block or item the old content did (a
mod moved away for a moment, a branch switched) is used, with a warning
in the chat naming what went: the world comes back with them missing,
and kept until they're defined again (see "What no mod defines is
kept"). Watching is only in dev builds, for modders, who'd rather the
game do what their files say than ask (the user's call). A material that
goes leaves its blocks in their default one until it's back,
as after a restart. A world kept in memory
isn't reloaded (it has no save to come back from).

**What's wrong with it.** A reload empties the view and loads the world
again from scratch, as slowly as joining it: about 2 seconds at a
render distance of 8 chunks, 8 at the default 16. What isn't saved
starts afresh (replicated entities, fluid in flight, scripts' state);
open screens and the chat stay. A dedicated server, and its clients,
don't reload. The folder is scanned on the main thread (a few hundred
files: well under a millisecond). Every reload drops the old server
app, and Bevy's file watcher thread panics (harmlessly; play goes on)
if a file under `assets/` changes in the moment its app goes, as it
can when leaving a world on `main` too. A save in the few frames between
a player joining and their client taking the look it's sent saves the
client's default look (two reloads a frame apart can do it).

**Revisit** when reloads need to be seamless (a modder iterating on
something big), or for servers: remap the loaded chunks and every cached
state number in place, keyed by state name, and send clients the new
mods (`mod_transfer`) and a remap rather than a rejoin.

## Multiplayer: a server app and client apps, even in single player (2026-11-27)

**Context.** The game is one app: the world, streaming, saving, the
simulation, input and rendering all run together, around one local
player (#49). Multiplayer (#50, #51, #52) needs a split between what the
world owns and what one player sees. It should do this once, in a shape
that later work (mobs, chunk loaders, public servers, client-side mod
scripts) builds on rather than rewrites. The goals: mods and scripts work
on both sides, it performs well, servers and clients are easy to run,
it's tested headlessly, code is shared rather than duplicated, and
incremental builds stay cheap.

**Decision.**

- *Two apps, always.* The server is its own Bevy app: terrain
  generation, streaming around every player, saving, light, fluids,
  networks, machines, recipes, support, inventories and the gameplay
  script hooks. A client app does input, the camera, meshing, rendering,
  UI and menus. Single player runs the server app on its own thread in
  the game's process (an integrated server) and connects to it through
  an in-memory transport; a dedicated server is the same app on a
  network transport. Every single-player session takes the multiplayer
  path, and the simulation stops competing with the frame. Not a
  "listen server" sharing one world: there the host takes a path remote
  players don't, and multiplayer bugs hide from single player.
- *Crates.* A Cargo workspace: `defaria_core` (content and mod loading,
  `world`, physics and the movement model, the protocol, the script
  runtime, the gameplay rules both sides run), `defaria_server`,
  `defaria_client`, and `defaria`, the one binary (the game, `defaria
  server`, headless mode) and the multiplayer test harness. The split
  came first (#213) as core and client only; #222 moved what only the
  server runs (worldgen, streaming, saving, the simulation) into
  `defaria_server`, once replication had said which types both sides
  share. The crate
  boundaries keep server code off rendering at compile time. Every crate
  takes `bevy = { workspace = true }`, its features declared once, so
  building or testing any crate alone shares the one compiled Bevy; CI
  checks it. One binary, not a second `[[bin]]`, so a change links once.
- *Intents.* Gameplay systems act on components of a player entity,
  never on input. On a client, input fills the local player's
  (`Controls` and `Look`, `UseAction`, mining, the hotbar, inventory and
  machine-slot gestures) and they're sent as requests; on the server,
  each request fills the same component on that player's entity and the
  same systems run. That's how most gameplay code is shared: features
  split into "the client asks" and "the server does", not rewritten.
- *Server authority, client prediction.* The server decides everything.
  Physics already steps at a fixed 60 Hz from `Controls` and `Look`, so
  movement is input-driven: a client sends `(tick, Controls, Look)`
  every step and moves its own player at once; the server steps the same
  systems on those inputs and returns the true state with the last input
  it applied; on a mismatch the client rewinds, replays the inputs after
  it and smooths the correction. Block edits are applied on the client
  at once with a sequence number, and the server acknowledges or sends
  the real block. Every moving entity marked `Replicated` (players now,
  mobs and dropped items later) is sent to clients as snapshots and
  interpolated there: one mechanism, not one per kind. One interest set
  per client decides which chunks and which entities it's sent.
- *What clients are sent.* Chunks whole when they come into range
  (blocks, fluid and light; uniform chunks in a few bytes), then each
  tick a batch of what changed per chunk (blocks, fluid amounts, light),
  the chunk resent whole when most of it changed. Light comes from the
  server, not recomputed by clients: scripts and evaporation read it on
  the server, and sky light depends on which chunks are loaded
  (`light::sky`), which differs between the server and any one client.
  A client is also sent its own inventory and game mode, and a machine's
  slots and tanks while its screen is open.
- *Protocol and transports.* A `protocol` module of serde messages,
  each with a delivery class: reliable and ordered on its own stream
  (edits, inventory, screens), reliable bulk (chunks), or unreliable
  latest-only (entity snapshots), so chunks never hold up movement. A
  `Transport` trait with two implementations: in memory (messages pass
  as Rust values; tests can force encoding through the codec, and add
  delay and drops deterministically) and QUIC through `quinn` (a stream
  per class, datagrams for snapshots, congestion control and encryption
  built in, over UDP). Frames are `postcard`; chunk data is compressed
  with `miniz_oxide` on the task pool, off the main thread. No Bevy
  networking crates: one built against another Bevy version would build
  a second Bevy.
- *Identity.* Each install makes a key pair once and presents it as a
  self-signed TLS client certificate; a player's id is its public key's
  hash, and the name is display only. Worlds keep players by id
  (`players/<id>`). A server's certificate is self-signed too: a client
  trusts it on first connect and remembers its fingerprint with the
  saved server, as SSH does.
- *Mods.* Content bakes deterministically, so the same mods give the
  same state indices on both sides. On connecting, the server sends a
  manifest of its mods (id, version, hash of their files); the client
  fetches the ones it doesn't have into a cache in the game's data
  folder, keyed by hash, and builds `Content` from exactly the server's
  set, then both compare a hash of the baked state table. `mod.json5`
  says each mod's `side`: `both` (the default), `server` (never sent:
  gameplay or admin scripts) or `client` (cosmetic, kept local and
  optional). Only data, images and sandboxed Luau are ever sent, with
  size limits. In single player both apps share one `Arc<Content>`.
- *Scripts on both sides.* Both apps load every `both` mod's `scripts/`
  with the same runtime, so modules are shared. Each hook belongs to a
  side: today's (`on_use`, `on_placed`, `on_tick`, random ticks, ...)
  run only on the server; client hooks (display effects, screens) come
  as features need them. Each side's API is built from shared read-only
  parts (blocks, light, data) and its own writes; on a client the world
  is read-only. A mod's client and server scripts talk through a mod
  message channel (`net.send`, `on_message`).
- *Sessions.* A client has states: the menus, connecting, playing.
  Everything about a world is created on entering playing and removed on
  leaving it, so a client can join and leave worlds over and over; the
  server owns opening and saving the world. Headless runs and tests go
  straight into playing. The integrated server pauses when every client
  connected to it is paused (just you, today; still right once others can
  join); a dedicated one never pauses. Escape closes an open screen, and
  otherwise opens the pause menu and frees the cursor.
- *Testing.* A lockstep harness: one server app and any number of
  client apps on the in-memory transport, stepped together each frame,
  for deterministic end-to-end tests (an edit by one client reaching
  another; prediction under delay and loss). Every message round-trips
  through the codec in a test, and one test runs over a real socket on
  `127.0.0.1`. Headless scenarios gain `--clients N`, a `client <n>`
  command picking which client takes input and screenshots, `inspect
  server|client`, and a `net` report of bytes and messages per second
  per class; the commands that build a scene (`fill`, `pour`, `put`,
  `give`, ...) become server commands sent over the protocol, which a
  server console reuses. `defaria server` and `cargo headless --connect
  <address>` run real processes, for agents as well as people.

*As built in #50*, the first step:

- The integrated server is stepped on the client's thread, at the end of
  each client frame (after the client sends), with the client frame's
  time, so headless runs stay deterministic. (Since #275 that's only
  headless runs and tests; see below.)
- Messages are Rust values over a link in memory (`net::link`); encoding,
  QUIC and a dedicated server are #51.
- A changed chunk is sent whole: on a visible change to its blocks or
  fluid (what redraws it), and on a change to its light. Deltas come with
  encoding, when bandwidth matters.
- The client moves its player and sends its pose; the server takes it
  (#214 makes the server check it). The hotbar and slot in hand are the
  client's too once it has joined: the server's are taken only when the
  server changed them (a command), so a state crossing the client's own
  change doesn't undo it.
- A click shows its result the next frame. A machine's screen opens when
  the server says so, so the mouse can still turn the view on the click's
  own frame; predicting it is #214's.
- Everything that isn't drawing, UI or input is still in `defaria_core`;
  carving out `defaria_server` is #222 (done: see below).

*As built in #275*, the integrated server's own thread:

- The windowed game runs the integrated server on a thread of its own
  (`integrated::ServerThread`), built there and dropped there, at most
  sixty frames a second in real time as a dedicated server is, so
  simulation (a lake draining, terrain) no longer adds to the client's
  frames. Leaving, exiting and reloading mods tell it to save and stop
  and wait for it; a host's `/stop` ends the thread, and the client goes
  to the menu when it sees that; a panic there goes on on the client's
  thread.
- Headless runs and tests keep it stepped at the end of each client
  frame, so they stay deterministic, and so they can reach into the
  server's world (`inspect`, `lookups`, `headless::server`), which a
  server on its own thread doesn't allow. `cargo headless
  --server-thread` runs it the windowed game's way, to measure frame
  times as a player sees them (frames paced to 1/60 s, the sleep left out
  of `timing`); such runs aren't deterministic. A windowed screenshot
  (`cargo shot`) plays in step too.
- A server frame longer than Bevy's 250 ms time clamp loses the rest of
  its time, as a dedicated server's does: the world runs slower than the
  client's clock until the client's sky clock is put right by the next
  `Time` (once a second). Fine while such frames are rare.

*As built in #51*, the network:

- QUIC through `quinn` on async-io (which Bevy already builds), with
  rustls on ring. Each connection's control stream carries the handshake
  (the protocol's version and the content's fingerprint, refused on a
  mismatch; #217 put the server's mods between them) and then the
  messages in order; chunks, their changes and
  drops, and the settled flag go on a stream of their own from the
  server; a client's pose goes as a datagram. Frames are a length, a
  flag and `postcard` bytes, deflated past 512 bytes.
- A background thread at each end moves messages between the network and
  the game's link in memory, checking the link every millisecond: simple,
  at up to a millisecond of latency each way.
- The server's certificate is made afresh at each start, and clients
  accept any (#216 remembers servers and gives players keys: done, see
  below).
- Other players are drawn as boxes where the server's latest positions
  put them, with no smoothing between updates (#214).
- A client that quits without saying so (its process ends) leaves when
  QUIC's idle timeout runs out (30 seconds; each end keeps a quiet
  connection alive every 5). A client whose server goes returns to the
  menu.
- Poses go as datagrams, and are sent again every half second while they
  don't change, in case the last was lost; #214 numbers them.
- One loop writes both of a server's streams, so a client slow to take
  its chunks also slows its control messages, and what waits for it
  isn't bounded. A writer per stream, with bounded queues, and dropping a
  client that falls too far behind, should replace it (#225: done, see
  below).
- `--connect` connects on the main thread before the world starts, which
  can block a few seconds; the connect screen (#52) should connect in the
  background (done: see below).
- A player's inventory is saved only with one player in the world
  (`inventory::player` saves the single `Player`), so a dedicated
  server with several doesn't save theirs; per-player saves come with
  players' keys (#216: done, see below).

**What's wrong with it.** Single player keeps two copies of the loaded
chunks' blocks, fluid and light (about 21 MiB at the default radius
today; keeping meshes only in the render world, #161, saves more than
that). Prediction and reconciliation cost more up front than trusting the
client, and their corrections need tuning in play. Movement checks only
catch what the shared physics rejects; there's no wider anti-cheat. QUIC
brings tokio and rustls into the build (once, not per change). There are
no accounts: losing an install's key loses that player's identity on
every server. A client can't join with different mods from the server's
beyond its `client` ones.

**What should replace it.** Accounts, if ever, map onto the install keys
rather than replace them. Recomputing light on clients if its bandwidth
ever matters more than its consistency. Mod download over a CDN or
mirror for big mods, rather than from the server.

**When to revisit.** When single-player memory matters (the two
copies), when public servers need anti-cheat or accounts, or when
bandwidth for light or chunks shows up in the `net` report.

*As built in #214*, prediction and replication:

- Movement is the server's, from inputs. A client numbers its input each
  physics step and steps its player at once; it sends every input the
  server hasn't confirmed (up to 32, as a datagram), so losing some loses
  nothing. The server steps the player once per input as they arrive,
  with the same function (`player::step`), rather than on its own physics
  steps: a client's clock and the server's never need to agree, and a
  late input is still applied in order. A player with no inputs (paused,
  or its client stalled) stands still, even in the air. (#232 holds them
  a little and steps them a step apart: see below.)
- A client can't step its player faster than time passes: a budget of
  steps refills at the physics rate (5% over, for jitter), with a burst
  of 20. What it does with its inputs isn't checked otherwise: a client
  that sends inputs only ever moves as the physics lets it, but a
  teleport (a scenario's `camera`, sent with the next input) is taken
  as it is. Checking that, by permission, comes with players' keys (#216)
  and server commands.
- The server answers with where its last applied input left the player;
  the client compares that with what it had after the same input, and on
  a difference (beyond 1e-4) puts the player there and steps it again
  through the inputs since, drawing the difference fading out over about
  a tenth of a second (more than 4 blocks is a jump). Same world, same
  steps, same `f64` results: in the tests the client is never put right
  in normal play, through a tenth of a second of delay and a quarter of
  messages lost.
- Only placing is predicted, and conservatively: a client doesn't know
  which hooks scripts have, so it doesn't predict a use on a block with
  any script, or with an item that has a script or an action. Nor does it
  predict placing food in survival without Shift, which the server may
  eat instead. It doesn't go by its copy of the player's stats, which can
  be behind the server's, so a full player's plant shows once the server
  has placed it. (Its copy of the game mode can be behind too: food
  clicked within a round trip of leaving creative is placed and rolled
  back.) It checks its own body, not other players', so a block placed
  into someone is placed and rolled back. Breaking isn't predicted: it takes time the
  server keeps. The server answers a use's edit after the chunks it
  changed, on the same stream, so the client takes what the server has
  once it's answered.
- A use carries the client's last input; the server queues uses and acts
  on one a frame, each once it's stepped the player that far (or two
  seconds have passed), so it checks a placement against the body where
  the client had it, and none is lost when several arrive at once. A
  voxel placed into twice before the server answers (a slab, then its
  other half) is one pending edit: the newest, over what the server had.
- Replicated entities: each client is told (reliably) of those in the
  chunks it has, and sent snapshots of all of them, twenty a second, in
  one message (a datagram when it fits). Clients draw them a tenth of a
  second behind the server's clock, between the snapshots around it,
  easing their clock toward that; past the newest they hold rather than
  extrapolate. (#234 makes the delay follow the connection: see below.) Interest is the chunks a client has, the same set as for
  blocks; entities further than that aren't sent.
- What's lost or late only shows in the tests through the in-memory
  harness's `Conditions`: a fixed delay in frames and a share of the
  unreliable messages dropped, deterministic; not reordering or
  jitter.

*As built in #222*, the server's crate:

- A module that both sides need the types of but only the server runs
  the systems of is split by name: the types stay in core, and the
  server has a module of the same name with the plugin and systems
  (`light`, `streaming`, `save`, `fluid`, `machine`, `recipe`, `mining`,
  `block_edit`, `block_entity`, `game_mode`, `inventory`,
  `fluid_container`). The server's module imports core's items and never
  re-exports them, so every type has one path.
- The script runtime went to the server whole at first, not to core as
  the plan above says: no client hooks existed yet, and it kept Luau out
  of the client's build. #215 moved the shared part back to core (see
  below).
- The client is sent machines' parts, so they and `BlockEntityPart`,
  `Value` and `BlockEntityData` (what a chunk keeps of a block entity)
  are core's; the block entities themselves, a machine's `Ports`, and
  how a value is written in a saved chunk are the server's.
  `RecipeProgress` is core's for the same reason, and the server adds
  the `EnergyNeed` it needs at runtime (`register_required_components`).
- The world list and `world.json5` stay in core, since the client's menu
  lists and creates worlds; the chunk store, regions and the player
  file are the server's.
- A few constants both sides use moved to core with what uses them:
  `network::TICKS_PER_SECOND` (recipes' times are baked in ticks),
  `replication::SNAPSHOT_INTERVAL`, and the fluid constants meshing and
  content read (`fluid::MIN_RIPPLE`), with `FluidAmount`,
  which items keep.
- The client's crate never depends on the server's, but its tests do
  (a dev-dependency): a few run the server's systems beside the
  client's (mining, scripts, the generated test patch, a streamed
  world). `ClientPlugin` and `ServerPlugin` each bring in only their own
  crates' modules, so one reaching into the other's fails to build.

*As built in #215*, scripts on both sides:

- The runtime is core's (`defaria_core::script`): loading, the sandbox,
  budgets, errors, reloading, what every side reads (block handles and
  `world` over a `WorldView`), and the message channel. Each app makes
  its own `ScriptRuntime` for its `Side`, from every mod's `scripts/`
  (every mod counted as `both` until #217 gave mods a `side`), so
  modules are shared and a script is loaded on both. Scripts see which
  with the `side` global. The server's hooks and writes stay in
  `defaria_server::script`; the client's hooks are
  `defaria_client::script`, so the client now builds Luau (through core
  and its own `mlua`, the same compiled crate).
- A hook belongs to a side by who calls it, not by its name or file:
  the server's systems call the gameplay hooks, the client's call
  `on_join` (once a world, when the player's first state arrives) and
  `on_message`, which both sides have. Nothing on a client calls a
  gameplay hook, so a script loaded there never runs one. More client
  hooks (display effects, screens) come as features need them.
- A client's world is read-only by construction: its call
  (`call_read_only`) answers only reads, over the client's chunk copies
  (`ChunkReader`), and every write fails the hook with "the world is
  read-only on a client". `block.data` is nil there: a client isn't sent
  blocks' data (it lives in the server's block entities). Sending it,
  for the blocks in range, is for when a client feature needs it.
- Messages: `net.send(channel, value?)` on a client,
  `net.send(player, channel, value?)` and `net.broadcast(channel,
  value?)` on the server, run the same mod's `on_message(channel, value,
  player)` on the other side (`player` nil on a client). They ride the
  game's protocol as `ClientMessage::Script` and `ServerMessage::Script`
  (reliable, on the control stream over QUIC), the value as a flat list
  of tokens so decoding can't recurse deeper than `MAX_DEPTH`. Limits:
  4 KiB a message encoded, 64 bytes a channel name, 16 messages a hook
  call, and a client's scripts 20 a second in bursts of 40; past the
  budget `net.send` returns false. The server holds each connection to
  the same rate with twice the burst (a client needn't be the game's,
  and a well-behaved one's messages can arrive bunched up, a frame late
  or behind a lost packet), and drops what's over it, so only a client
  that ignores its own limit loses messages. The server's sends aren't
  rate-limited beyond the per-call cap: they're its own mods'.
- A player is named by `player.id`, its entity's bits, as replication
  names it. A Luau number holds it exactly while the entity's
  generation is under 2^21; ids from the players' keys (#216) would be
  steadier, and a script that keeps one across a player leaving and
  another joining could reach the wrong player if the entity is reused.
  (#216 made `player.id` the player's id: see below.)
- The server's `on_message` runs in `Update`, not on the simulation's
  ticks, with no block to change (it reads the world and sends);
  changing the world from a message, within some reach of the player, is
  for when a feature needs it. The rate alone doesn't bound its cost
  (each message runs every matching script under a whole call's
  budget, from every player at once), so messages wait in a queue and
  run a frame at a time within as many steps and as much time as block
  hooks get in a tick (`HookSettings`); the queue holds at most 1,024,
  and 80 of one player's, and drops new ones past that.
- What a player's messages disabled (`Caller::script(id, Some(player))`)
  and what it sent that hasn't run are forgotten when its `Connection`
  goes.
- A client's `on_join` runs again after its scripts reload in play
  (they start afresh), and the server's messages that arrive before it
  has run are held (up to 256) until it has, so `on_join` always comes
  first.
- Both message budgets refill from `Time<Real>`, not the virtual clock:
  the server's virtual clock stops while its players are paused, and
  their clients may still send. Headless runs step real time by the
  fixed frame (`ManualDuration`), so they stay deterministic.

*As built in #216*, players' identity:

- Each install's key pair is `identity.pem` in the game's data folder
  (ECDSA P-256, PKCS#8 PEM, made once, readable only by its owner), with
  the name in `profile.json5` beside it (`"Player"` until changed; the
  file is the setting, there's no screen for it yet) and the servers it
  trusts in `servers.json5`. A player's id is the SHA-256 hash of the
  key's DER `SubjectPublicKeyInfo`, 64 hex digits. The certificate is
  made afresh from the key each connection, so only the key is kept.
  `--data <folder>` points the game (and a dedicated server) at another
  data folder; headless runs get a new one in the temporary folder, and
  tests (and anything without a `DataFolder`) an identity in memory, so
  none of them ever touch the player's.
- The server reads the id from the client's certificate in the TLS
  handshake (any self-signed key may play; the handshake's signature
  proves the client holds it), never from a message. The name rides the
  hello and is cleaned by the server; it's only shown (the player
  entity's `Name`, the player file). The integrated server, with no
  handshake in memory, takes the install's id as the client app hands it
  over, so a world played alone and then hosted keeps its player.
- A player joining while already playing (a game that stopped without
  saying so stays connected for QUIC's 30-second timeout) takes over:
  the old connection goes, saving the player, and the new one loads what
  was saved. Refusing the second would lock a crashed player out for
  that long.
- Players are saved in `players/<id>.json5` (world format 2, player format 3)
  with the chunks, in the same frame (`ChunksSaving`): every autosave and when
  the server stops, for every player, not the single one, and soon after one
  leaves or goes to another planet (`SaveNow`). One planet's save is every
  planet's (`Planets`), as players go between them. Until then the file of the
  one who left is held (`WorldFiles::hold`), so it never says what the chunks
  don't yet. Such saves come at least five seconds apart, or players who come
  and go could have the server do nothing but save; so a server killed just
  after someone leaves can lose their last five seconds. Players who left are
  also kept in memory for the rest of the run, so a world in memory (a
  dedicated server without a folder, the test harness) keeps them too.
  Position is saved (the feet, and flying), since movement is the server's: a
  returning player is put there, and the client learns it from the first
  `Moved` like any correction. Where they look isn't: the client owns its look
  and isn't sent one, so a returning player faces where new ones do. Sending
  it is for when someone minds.
- A server's key is `server.pem` in the world's folder, made the first
  time, so it's the same server after a restart (or a move to another
  machine with its world); a world in memory has a new key each start.
  Clients remember each server's fingerprint by the address they were
  given (`host:port` as typed, so `localhost:25575` and
  `127.0.0.1:25575` are two entries), trust it the first time, and
  refuse a different one with an error saying how to forget it (edit
  `servers.json5`; the server list, #52, should offer that: it does,
  see below). An unreadable
  or newer `servers.json5` refuses to connect rather than trust anyone.
- `player.id` in scripts is now the player's id, a hex string, and
  `net.send` takes it (or the player table) by that: the same across
  reconnects and restarts, so scripts may keep it. A player without one
  (a test's) has a nil id. The server finds the recipient among the
  players playing, one by one: fine for tens of players.
- The key is written to a temporary file of its own, created mode 600
  (on unix; Windows relies on `%APPDATA%`'s per-user permissions), and
  hard-linked into place, which fails if a key is already there: two
  games starting at once both use the one that won. A key that can't be
  read plays single player as a stand-in, but refuses `--connect`.
  `servers.json5` is read again just before a server is added and
  written through a temporary file of its own; two copies adding at the
  very same moment can still lose one entry (there's no file lock),
  which only means trusting that server again next time.
- Names drop control and Unicode format characters (bidi overrides,
  zero-width), so one can't be made to look like another that way;
  look-alike letters from other scripts still can.
- What's still open: teleports a client sends (a scenario's `camera`)
  are still taken as they are; checking them by permission needs
  permissions, which can now be given by id. There are no accounts or key
  backups: a lost `identity.pem` is a new player everywhere.

*As built in #217*, mods from the server:

- The handshake no longer starts with the content's fingerprint: a
  client can't know its content before it has the server's mods. After
  the hello the server lists its `both` mods (id, version, size, SHA-256
  of the files), the client asks for those it lacks, the server sends
  each as one frame on the control stream, and the client builds
  `Content` and says its fingerprint, which the server checks (still the
  hash of every block and item state's name) before welcoming it. The
  protocol is 3. A client has five minutes to fetch and build, past
  the ten seconds connecting has; the server waits ten seconds for each
  of the client's answers (which mods, its content), and keeps at most
  64 clients in their handshake at once, 4 from one address, closing
  others with "the server is busy" (any key may try a handshake, so
  they'd otherwise cost it what anyone liked). The mods come on the
  control stream before play, not on a stream of their own alongside
  it, since nothing can be played without them. Each mod is encoded and
  deflated once, as the server starts listening, and the same frame is
  written to every client that asks, so sending costs the network's
  executor no work.
- `server` and `client` mods may hold only scripts: any definition or
  image is a load error. The other choice, server mods whose content is
  sent as part of the state table, would make a client's content more
  than its mods, and the simple rule covers what's wanted now (admin and
  gameplay scripts, a player's own client scripts). It rules out
  server-only recipes and resource packs; see `docs/modding.md`'s "Not
  yet". A `both` mod can't depend on either, nor one side's on the
  other's.
- A client's own mod with the same hash is used as it is, from its
  folder (so the same game fetches nothing, and its images still load
  through the asset server); a fetched mod's images are decoded from the
  bytes in memory, and its scripts aren't watched for hot reload. A
  fetched mod's asset paths (in errors, too) are `received/<id>`, which
  is no folder, so a server's mod never loads the client's files of the
  same name.
- `Content` now keeps the files it was baked from (`Content::sources`),
  and each side's script runtime loads from them (`both` mods, and its
  own side's) instead of reading the mods folder again, so in-memory
  mods' scripts load too.
- Limits: 4 MiB a file (music), 16 MiB and 4,096 files a mod, 256 mods and 64
  MiB in all (so what a client holds of a server's mods is bounded, a
  few times over while it builds). Paths are lowercase ASCII letters,
  digits, `_`, `-`, `.`, no part starting with `.` or named as a Windows
  device, 128 bytes and 16 folders at most, checked when packing,
  receiving and reading the cache; only `.json5`, `.png` and `.luau` go.
  Ids are checked as local mods' are, and versions are printable ASCII,
  so neither reaches a path, log or error screen as anything else. A
  server whose mod breaks a rule doesn't start.
- Received files are untrusted: hash, sizes (each mod's the size
  listed), paths, the manifest naming the mod listed, JSON5 nesting and
  PNG headers are checked before they're cached or used, and a cached
  mod is checked again each time. JSON5 nests at most 64 deep, for
  every mod (the parser recurses, and a deeply nested file overflowed
  the stack and aborted the game), checked by a scan that skips strings
  and comments before parsing. A PNG must say it's 16 wide and at most
  64 frames tall before it's decoded: Bevy's decoder sets no limits of
  its own, and decoding happens on the main thread as content swaps.
  Scripts from a server run under the same per-mod memory cap (32 MiB)
  as any, on the client as on the server.
- The cache is `mod-cache/<hash>/` in the data folder, the files as
  sent, written beside (a hidden folder unique to the write) and renamed
  into place. Without a data folder (tests) nothing's cached. It keeps
  256 MiB: each use touches a mod's folder, and once a new mod takes it
  past that the folders used longest ago go, never those being played
  with, so a server offering new hashes every time can't fill the disk.
- Swapping content on the client (`content_swap::swap_content`) happens
  as play starts on a server, and the client's own is put back as it
  leaves: the block texture's layers load again (the materials stay),
  icons keep their handles and are drawn again, the client's script
  runtime is made anew, and background meshing drops its copy.
  Everything else reads `Content` live. Fetching and building happen in
  `--connect`'s blocking connect, so the first frame waits for them; the
  connect screen (#52) should show progress (done: see below).
- Single player still copies `Content` into the server app rather than
  sharing one `Arc<Content>`: the copy happens once a world, and sharing
  it means every reader taking it through an `Arc`.

*As built in #52*, the server list and joining in the background:

- The saved servers are `servers.json5`, the known-servers file #216
  made, at format 2: each entry gained a name (optional: the list shows
  the address without one), and the file's order is the list's. The
  address (`host:port`, the default port added when there's none) is
  still what a server is known by, so no two entries share one; a
  server given another address forgets its key, and removing one
  forgets it. A format 1 file reads as unnamed servers with no code for
  it, since the fields are a subset. Addresses are normalized (host in
  lowercase, default port) as the file is read, and a fingerprint that
  isn't 64 hex digits or an address listed twice makes the file
  unreadable, as a corrupt one is: each would otherwise make a server
  count as never seen, trusting any key. It's core's
  (`defaria_core::server_list`), as the world list is, since the
  client's menu reads and writes it; `DataFolder` moved to core's `save`
  with it. Every change rereads the file and writes it through a
  temporary file of its own, as remembering a key did.
- Connecting runs on a thread of its own (`src/connecting.rs`): it
  resolves the address, connects, fetches the mods, builds `Content` and
  remembers the key, while the client stays in `GameState::Menu` and its
  frames go on. A step shared through a mutex (connecting, downloading
  mods n of m, loading them, joining) is what the screen shows, and the
  outcome comes back through another; the client swaps the content in
  and enters `Playing` only once it's done. So the sessions' "connecting"
  state is a page of the menu (`MenuPage::Connecting`) and a resource
  (`ConnectStatus`), not a `GameState` of its own: everything that
  belongs to a world still comes and goes with `Playing`.
- Cancelling (the button, Escape, or asking for another server) drops
  the attempt, and with it the sender of a channel that the network's
  side races against the handshake and the mod transfer: the connection
  is closed at once, and whatever it made is dropped. Resolving a host
  name and building content can't be interrupted, so a cancelled flag is
  checked after building (before the server lets the player in) and
  before the key is saved: a cancelled attempt never joins or remembers
  anything. A panic on the connecting thread comes back as an error
  (and a thread that ends without an outcome, as one too), so the screen
  never waits for ever. A first visit whose key can't be saved fails.
- `--connect` takes the same path: the game starts at the menu
  (`ConnectOnStart`), headless too, where a failure exits with an error
  (nobody's there to read it) and frames spent connecting don't count
  towards the start's settle timeout. Scenarios gain `joined` (wait for
  joining to finish, and print how) and `connect-timeout`.
- Joining puts the `ServerConnection` in place (in `Update`) while the
  client is still in `Menu`; it enters `Playing` at the next frame's
  state transition, after that frame's `PreUpdate`. So for that one
  `PreUpdate` the client is at the menu with a live connection. The
  client's receive systems don't run in `Menu` (#239): what the server
  sent stays queued in the link, and is applied the frame after, when
  the world and the local player exist. Read then, it was lost: the
  player's first state (inventory, hotbar, game mode) found no player
  and the server doesn't send it again unless it changes, and chunks
  spawned at the menu. Waiting that frame loses nothing: nothing else
  reads the link in `PreUpdate`, and what the client sends (its inputs
  and intents, in `FixedUpdate` and `PostUpdate`) comes from the local
  player, which doesn't exist yet, so it sends nothing that frame. A
  client that leaves for the menu drops the connection as it goes, so
  the menu never holds one for longer.
- A server that goes while the player's there returns to the menu saying
  why: the client's network thread keeps the connection's close reason
  (the server's own words, such as "the server stopped", or a time-out),
  read as the client leaves. Leaving on purpose (the pause menu says
  **Disconnect** on a server) returns to the Multiplayer screen.
- A changed key is refused as before, and the error screen shows the new
  key's fingerprint (its first 16 hex digits) and offers **Trust new
  key**: that reconnects expecting exactly the key shown, and replaces
  the saved key only once the server has shown it holds it, and only if
  the saved key is still the old one (`ServerList::replace_key`). A
  retry that fails, times out or is called off keeps the old key;
  forgetting the old key first would have trusted whatever answered
  next.
- What's left: the list can't be reordered on screen (only by editing
  the file), servers aren't pinged for whether they're up, their player
  count or their message of the day, there's no direct connect without
  saving a server first, and a saved key's fingerprint isn't shown until
  it changes.

*As built in #232*, an input buffer on the server:

- The server no longer steps a remote player for each input as it
  arrives: it steps input `tick` once the server's clock reaches `tick *
  STEP + offset` (`server::movement::Playout`), so inputs come out a
  physics step apart, as they were made, however they arrived. An
  input's offset is when it first arrived less when it was made, less
  the wait for the rest of the client's frame; the playout's is the
  biggest of the last 3 seconds, so it holds inputs just long enough for
  the latest of them lately. An input later than the playout's offset is
  stepped as it arrives and raises the offset, so a run of losses stops
  the player once, the first time it's that long. Once the late ones
  are out of the window the offset comes down 4% of the time passing
  (catching up within the budget's 5% slack, never two steps in a frame
  more than once in 25).
- A client's own frames aren't network jitter: one at 20 fps makes three
  inputs a frame and sends them together, and a hitch sends all it made
  at once. So `ClientMessage::Inputs` now says the newest input the
  client sent before (`made_after`; protocol 4), and the inputs after it
  count as made with the message's newest; older ones (their message
  lost) count their wait less this frame's. A remote client on a steady
  connection isn't held at any frame rate, through hitches too, but for
  up to a step when its frames are uneven (its newest input is made up
  to a step before it's sent).
- The integrated server's own client (single player, `Joining::in_process`)
  has no playout: its inputs are stepped as they arrive, as before.
  They arrive within a frame of being made (the frame they're made, in
  step) and nobody else watches the player, so holding them would only
  delay its uses, mining and `Moved`.
- The hold is capped at 0.1 s (six steps) past the earliest arrival
  lately: inputs later than that are stepped at once (as many as the
  budget allows), so a long stall still ends in a burst. A client whose
  newest input is more than the cap later or earlier than expected (it
  paused while the server went on, or its clock runs slow or fast) is
  timed afresh from it. The budget (5% over the physics rate, a burst of
  20) still bounds it all, so no client steps faster than time passes.
- The server's clock is its virtual clock, as before: the integrated
  server, stepped with the client's frames, and its client pause
  together, so a pause doesn't shift the offsets.
- `Moved` names the last input stepped, as before, so prediction only
  sees its answers later, never different: the prediction tests still
  see no corrections. A use waits for its input to be stepped, so it's
  held as long as the inputs are: not at all on a good connection or in
  single player, up to the cap on a bad one.
- The hold delays the server's answers too, so the client's 32 inputs
  resent (`MAX_SENT`) cover losses up to a round trip of about 430 ms
  rather than 530. It stays 32: an input is about 32 bytes, and 32 (about
  1,030 bytes) still fit a QUIC datagram (about 1,200), where 48 would
  go on the reliable stream instead. Sending fewer bytes an input (they
  repeat from step to step) would let it cover more.
- Measured in `another_player_moves_smoothly` (a tenth of a second each
  way, a quarter of datagrams lost), over 40 runs with different losses:
  the walker's server step was off its mean by more than 5% in 26 to 53
  frames of 80 before, and 0 to 2 after (the test allows 4). What the other player sees is
  now even except where snapshots run out: drawn frames that aren't
  holding were up to 112% off the mean before and 31% after. The test
  reseeds the losses once the world has settled, so it doesn't depend
  on how long loading took. The rest is the client's playback (a run of
  two lost snapshots outlasts its fixed tenth of a second, and its clock
  eases toward the newest snapshot, so speed swings about 20%): #234.

*As built in #225*, backpressure:

- Each stream has a writer task of its own (`quic::Outbox`), fed from an
  unbounded channel whose bytes are counted, and the control stream has
  the higher priority, so control messages (inventory, screens, players)
  never wait on chunks. Datagrams go as before (quinn drops the oldest
  when its datagram buffer fills).
- What waits for the writers is bounded by bytes (`quic::Limits`): past
  2 MiB of the world's messages waiting the server holds back new
  chunks; past 32 MiB on the bulk stream (changes to chunks the client
  has still go while new ones are held back) or 2 MiB on the control
  stream, or with something waiting and nothing written for 20 seconds,
  the client is dropped, and told it fell too far behind (the close
  reason #52 shows): first in a last message on its control stream
  (`ServerMessage::Dropped`, which the client's network end keeps and
  the game never sees; protocol 5), since the close itself can be lost
  among the chunks in flight and the client then hears only that the
  server forgot it. The bulk stream is reset first, so what's buffered
  of it doesn't hold the reason up. Unreliable messages too big for a
  datagram are dropped, not queued, once the control stream has half
  its cap waiting.
- The server's chunk sender reads how far behind a connection is from a
  gauge its link carries (`net::Backlog`, against a budget the network
  sets). A world message counts from the moment the game sends it
  (`Link::send` adds its `Weigh::weight`, a rough size: what its blocks,
  fluid and light hold before deflating, which errs high), so what waits
  in the link for the network thread is counted too; the network moves
  it to its real bytes as it queues it (`Backlog::carried`) and the
  writer takes those off once written. So the budget is a real bound,
  overshot by at most the one chunk sent while there was room for less.
  With no room, new chunks in range wait (`Connection::waiting`, never
  those the client has), nearest first, and go as room comes back; the
  client isn't told it's settled until they've gone. A link in memory
  has no budget, and its other end's `receive` takes the weight off, so
  single player never holds anything back or drops anyone.
- Changes to chunks the client has count towards the budget but are
  never held back: a client whose chunks change at or above what its
  connection carries (a big machine or fluid flow in view, on a slow
  link) gets no new chunks, and isn't settled, until the changes ease,
  and is dropped if they fill the bulk cap or stall it for 20 seconds.
  Reserving a share of the budget for new chunks wouldn't help there,
  since the changes alone outrun the link; merging a chunk's changes
  that are still waiting into one would.
- What arrives waits in a bounded channel (256 messages on the server,
  4096 on the client), but the network thread drains it into the game's
  link every millisecond, and that link is unbounded: so QUIC's flow
  control only slows a sender when the network thread itself falls
  behind, not when the game does. What a client can make a server hold
  is bounded by how fast the server's game drains its link (every
  frame) and what a client sends per frame (small frames, at most
  64 KiB each). A client's own control stream has the same writer and
  caps: a server that stops taking its messages closes the connection,
  saying so.
- Left as it was: quinn's own send buffers (its default windows) sit
  under these queues uncounted, so a client can hold a megabyte or so
  more there; the budget isn't tuned to the connection's speed; and the
  game's links are unbounded in the client-to-server direction.

*As built in #218*, chat and server commands:

- T opens the chat line, a text field at the bottom left that's a
  screen (so the cursor's free and keys type), only while playing with
  no other screen and no field typing. Enter sends it: a line starting
  with `/` as `ClientMessage::Command`, anything else as
  `ClientMessage::Chat`; Escape closes it. The client keeps the last 100
  lines it's sent (`ServerMessage::Chat`, and each command's
  `ServerMessage::CommandReply`), shows the newest ten over the game for
  ten seconds, fading over the last, and the last twenty while the line
  is open. Joining and leaving are announced. There's no scrolling back
  through more, no recalling what was sent with the arrow keys and no
  `/` key opening the line with a `/` typed: each is for when someone
  wants it.
- The server checks what clients send, as it does everything: control
  and Unicode format characters go (as from names), lines over 256
  characters are refused with a reason, and each player may send eight
  at once, then one a second (`defaria_core::chat::Allowance`, in real
  time, so a paused game doesn't stop it refilling). Commands from a
  player who may run them aren't limited (they can stop the server
  anyway); a player who may not is held to the same rate, refused or not.
- The commands that build a scene are now server commands
  (`defaria_server::command`), parsed in one place (`command::parse`)
  for chat, the console and scenarios: `fill`, `pour`, `put`, `hotbar`,
  `give`, `random-ticks`, `evaporation`, the `fluids` and `network`
  reports, and new ones: `tp`, `save`, `stop`, `list`, `help`, `say`,
  `op` and `deop`. The headless runner's parser hands any line starting
  with one of their names to that parser, and the runner sends the line
  over the protocol as the player, as typing it would, and waits for
  its reply. Each command carries an id the client picks
  (`ClientMessage::Command { id, line }`), which its reply carries
  back, so the runner and the chat line, both sending, each take their
  own replies (`chat::CommandIds`; the runner's are quiet, out of the
  chat). Chat and replies are reliable and go on the control stream,
  not the bulk one with the chunks; protocol 6 (`defaria/6`). A
  refusal or error fails the run, `fill`'s reply carries how many
  voxels it set and how long that took (for `timing`), and a
  report prints when it arrives, a frame later than before. `hotbar`,
  `give` and `fluids` without a box act on whoever ran them, rather than
  the one player there was. Every scenario runs unchanged.
- Operators are trusted to play, not to crash the server: every
  argument that could overflow, exhaust memory or stall is refused with
  why. A box (`fill`'s, `fluids`') holds at most 256³ voxels, counted
  with saturating maths; `tp` (and a client's teleport, `Input::teleport`,
  which is otherwise ignored) stays within ten million blocks of the
  middle on each axis (`player::WORLD_LIMIT`, far inside where chunk
  coordinates and terrain generation's `i32` maths overflow), finite,
  with a sane speed and eye height; `random-ticks` is at most a chunk's
  4,096 voxels, and `evaporation` at most 1,000 times the rate.
- `camera` and `lookups` stay the runner's. `camera` puts the client's
  own player (with its look, eye height and sway), which the next input
  tells the server (`Input::teleport`), at once, as scenarios rely on;
  the server's `tp` puts a player on the server and lets the client
  follow, as a correction. `lookups` times this process's reads.
- Who may run commands: the console always; the player whose game
  hosts the server (`command::Host`, the install's id, set by
  `integrated`); and on any server the ids in the world's `ops.json5`
  (`command::Operators`), read at start and again before every command
  that needs an operator, so an edit (in or out) counts at once, and a
  file that can't be read allows nobody; the console's `op` and `deop`
  read it first, keep hand edits and won't write over an unreadable
  file, and refuse a name two players share. Nobody else, except for `list` and `help`. A
  refusal says why and where the list is. Permissions are all or
  nothing, not per command: levels are for when there are commands an
  operator shouldn't have.
- `defaria server`'s standard input is the console: each line runs as
  a command (with or without `/`), and what it answers is printed. The
  host's `/stop` in single player stops the server in the game's own
  process, which goes back to the menu, saving, as leaving does.
- What's still open: teleports a client sends (`camera`'s
  `Input::teleport`) are still taken from anyone, within the world;
  now that permissions exist, the server could take them only from
  those allowed to run commands, once scenarios against a dedicated
  server don't need them.

*As built in #239*, joining a server that draws the world:

- What the server sends while the client is still at the menu waits
  for the world (see #52's notes above), so the player's first state
  isn't lost.
- `ServerMessage::Settled` says which chunk it's settled around
  (`Settled(Option<IVec3>)`; protocol 7, `defaria/7`). The server says
  so only once streaming has planned around the player's current chunk
  and nothing in its range is held back, and the client counts as
  settled only while that's the chunk its own player's eyes are in. A
  server's status alone could be about where the player was before a
  `camera` jump reached it, or before it joined, and `settle` ended
  with nothing loaded around the player.
- A client keeps sending its newest teleport the server hasn't applied,
  however many inputs came after it, and the server keeps a waiting
  teleport past its limit of waiting inputs, dropping the newest plain
  one instead. Otherwise a client ahead of the server lost the teleport
  for good.
- A headless run on a server over the network keeps its frames to at
  least 1/60 s of wall-clock time: the server steps players in real
  time, and a run's frames back to back made inputs several times
  faster, which piled up there and were corrected away.

*As built in #234*, a playback delay that follows the connection:

- The client's playback clock is timed from when snapshots arrive, not
  from the newest one. Each snapshot's offset is its arrival on the
  client's clock less its time on the server's; the earliest of the
  last 10 seconds is the server's clock as seen from here
  (`replication::Arrivals`), as the server's input `Playout` does. So
  the clock runs as time does, rather than chasing the newest snapshot
  in 50 ms jumps.
- The delay covers the stalest the newest snapshot got lately: for each
  arrival, how late it was (its offset over the earliest) plus the time
  since the one before it (the snapshots lost in between), the most of
  the window, plus 20 ms for frames and jitter. It's at least 75 ms (a
  snapshot and a half, so on a steady connection, and in single player,
  the next is always there before it's needed) and at most 0.4 s. A run
  of lost snapshots longer than any lately holds replicas once, for the
  frames the delay was short of it, and not again while it's
  remembered; once the window has forgotten it the delay comes back
  down. The maximum rather than a percentile: a percentile would leave
  the runs it doesn't cover to hold every time.
- The delay changes by running the clock up to 5% fast or slow (the
  rate off by the seconds it's off, at most 5%), never by moving it, so
  a change shows only as a slightly faster or slower walk. While
  replicas hold, the clock waits at the newest snapshot, so after a hold
  they go on from where they stopped rather than jumping, and the delay
  has grown by the wait. However far the delay falls (from the cap to
  the floor when the window forgets a long run: about 6.5 s at 5%), it
  comes down that way, so replicas never move much faster than they
  did. The clock is only put where it should be (and only forward) when
  snapshots are timed afresh: at the first, after a gap of more than a
  second between them (the server had nobody to send, not losses), or
  when an arrival is more than 0.1 s earlier than any lately, or later
  by more than the cap, which means the clocks moved apart (a hitch or
  pause on one side) and the window starts afresh.
- The client's own long frames aren't the network's lateness: the
  snapshots taken at the end of a frame longer than usual (an eased
  average of the frames) count as arriving that much earlier, but no
  earlier than the earliest lately, so a hitch that bunches five
  snapshots into one frame doesn't raise the delay. (The lesson #232
  applied to inputs.)
- A replica spawned is stamped with the server's clock now as the
  snapshots say (when a snapshot arriving now was sent), not the
  playback clock, which is the delay behind: so one moving as it comes
  into range doesn't drift back to its spawn pose first.
- No extrapolation past the newest snapshot. With the delay covering
  the runs lately, holds are rare (above), and they're a pause of a
  frame or two; guessing ahead would overshoot every start, stop and
  turn and pull back, which shows more.
- Snapshots were going out every fourth frame at 60 fps (15 a second),
  because the next was due an interval after the frame that sent one,
  and rounding put the third frame a hair short. They now keep to their
  own schedule (`snapshot_due`), twenty a second at any frame rate.
- Measured in `another_player_moves_smoothly`, over 40 seeds: before,
  the other player held in 26 runs, for up to 19 frames of 80, and the
  frames that didn't hold were up to 36% off the mean. After (given
  three seconds of the losses first), it held in 113 of 120 runs not
  at all, and for five frames at most, and every frame that didn't hold
  was within 3% of the mean, but where the server stepped the walker
  unevenly (each such step excuses the frames drawn between the
  snapshots either side of it: 4 to 13). At a quarter lost the delay settles at 0.22 to 0.32
  s; with nothing lost (`a_good_connection_plays_at_the_least_delay`),
  75 ms.
- What's left: the delay is the same for every replica (one clock), and
  it isn't shown anywhere (a network overlay could). Players who lose a
  quarter of their snapshots see others a quarter of a second behind.

## Chunk vertices are packed, and name their faces in a shared table (2026-11-28)

**Context.** A chunk mesh's vertex was 68 bytes: position, normal and
texture coordinates as floats, where it sat on its face, all four of the
face's corners' light and ambient occlusion, its texture and flags, and
a fluid's flow; with 32-bit indices a face took 296 bytes on the GPU.
Most of that is the same wherever a block is, or the same in all four
vertices of a face.

**Decision.** What's the same wherever a block is goes in the model face
table (`meshing::model_faces`): every distinct baked face of every
block state, its corners' positions and texture coordinates as floats,
its normal and texture, built from `Content` (and again when the
content changes) and read by the shader as a storage buffer. The base
game's 25,600 baked faces come to about 1,500 entries, 137 KiB. A vertex
is 20 bytes (`meshing::packed`): its voxel in the chunk (4 bits an
axis), which corner of which table entry it is (2 and 16 bits), its own
corner's light (4 bytes) and ambient occlusion (2 bits), the face's
*twist* (`c0 - c1 + c2 - c3`, 10 bits a light channel and 4 for
occlusion), back, flowing and wrapped flags, a fluid face's corner
height (16 bits, in 3 x 2^14 steps a block, exact for every average of
fluid steps) and its flow (`Snorm16x2`, as before). The GPU interpolates
each vertex's own corner across its triangle, and the fragment stage
subtracts `min(s, t) (1 - max(s, t)) twist`, which gives back the
bilinear blend of the four corners exactly, in either triangle. Indices
are 16-bit when a mesh has 65,536 vertices or fewer (nearly all). A face
is 92 bytes: a third of what it was. Over the mountains, 3.1 million
vertices take 68.8 MiB rather than 221 MiB (48.5 KiB a meshed chunk
rather than 156 KiB). Arbitrary model geometry (rotated pipe arms,
crossed plants) costs nothing: only the voxel is on a grid. Meshes still
keep no CPU copy once drawn, except sorted translucent ones, whose
indices sorting rewrites. Renders match the old layout pixel for pixel
to the eye; single pixels on distant or aliased edges differ by up to
about 10/255, from the GPU rounding the position worked out from the
voxel and the table rather than read whole.

**What's wrong with it.** The twist and the face index are the same in
all four of a face's vertices, so about 9 of each vertex's 20 bytes are
repeated four times. The table can name 65,536 distinct faces; past
that (a mod with very many models and textures), the faces that don't
fit aren't drawn, with an error. A triangle face blends flat between
its three corners, with no made-up fourth (it used to be extended and
clamped). Fluid corner heights other than averages of fluid steps (a
block with a `fluid_room` that isn't a multiple of 1/16) are rounded to
1/49,152 of a block. Faces still aren't merged (no greedy meshing), so
flat ground costs a face per voxel.

**What should replace it.** Per-face data in a storage buffer of our
own, one record per face (voxel, face index, four corners' light and
occlusion, a fluid's heights and flow) found from `vertex_index / 4`,
with the vertex buffer gone or down to nothing: about 24 bytes a face.
That needs each chunk's faces allocated in a shared GPU buffer and its
offset passed per mesh (Bevy's `MeshTag`), outside Bevy's mesh
allocator, and translucent sorting would reorder records rather than
indices. Greedy meshing of flat, evenly lit runs of the same face would
cut the face count itself.

**When to revisit.** When chunk meshes' GPU memory or upload time
matters again (a much larger view distance), when mods near the face
table's limit, or when meshes merge faces.

## Chunks flow redraws are marked within a budget, each at most ten times a second (2026-12-01)

**Context.** #259 (part of the stacks redesign, #257) asked to bound what
moving water remeshes and sends: in the stacks prototype a sea breach
changed 8 million cells and up to 72 chunks in one step. It proposed
keeping flow's amounts apart from the voxels and writing them back within
a budget.

**Decision.** The voxels stay the truth: flow writes its amounts into
them as before, so buckets, pumps, evaporation, saving, swimming and the
`fluids` report read them exactly, with nothing to write back first.
What waits is showing them. Flow already marks a chunk changed only when
a voxel's drawn height moves (amounts inside a body bypass change
detection); now, on the server, `Voxels` notes those chunks in
`FlowRedraws` instead, and `fluid::redraw_flowed_chunks` marks them
(remeshed and sent to clients) at most `redraws_per_frame` (16) a frame,
those that have waited over `REDRAW_PATIENCE` (a second) and then the
nearest a player first, each at most once every `redraw_interval` (0.1
s of real time, so pausing doesn't hold one back); the rest wait. The
remesh `fluid::quiet` gives a chunk once its flow is still goes through
the same budget. Fluid set by anything else (a bucket, `pour`, a block
placed) marks its chunks at once, as does flow on the client. Measured
(headless, `inspect FluidStats`, which now counts `redrawn`,
`most_redrawn`, `redraws_waiting` and `most_flowed_chunks`):

- `scenarios/sea-breach.txt`: flow redraws about 17 to 18 chunks in a
  frame at most (the set's growth, so roughly) since #267 (the prototype's 72 doesn't happen: levelling writes
  only voxels whose drawn height moves). Chunks marked for flow over the
  breach 1,238 before, 975 after; at most 18 in a frame before, 8 after;
  never more than one waiting.
- `scenarios/pond-channel.txt`: 280 before, 152 after; at most 8 in a
  frame before, 6 after; at most 6 waiting.

Frame times didn't change measurably on this machine (noisy, loaded).

**What's wrong with it.** The budget of 16 a frame hardly binds today;
the interval does the work. A chunk shows flow's latest a tenth of a
second late at most near a player, later far away when many wait. The
client copy (swimming, prediction) lags the same.

## Chunks that fluid changes are remeshed at once, uncapped (2026-11-26)

(Superseded for flow by the entry above: they're marked within a budget
now.)

**Context.** Moving fluid remeshes the chunks that show it on the frame
it moves, with no cap of its own, while flow itself is budgeted per tick
(#102, and "Fluid flows sideways by stacks" below). The worry was a flood
across many chunks costing frame time in proportion to them.

Measured with `systems`, on a machine busy with other builds, by CPU
time, which held steady where wall-clock time didn't. Its figure for
`meshing::remesh_changed_chunks` is the main thread's share: the meshes
are built in parallel, and uploads happen in the render world. The
wall-clock time of the busiest frames' remeshing was 4 to 10 ms.

- A 16-block cube of water let go on a walled floor ten chunks across:
  remeshing used about 1.1 ms a frame on average and 4 to 8 ms at worst,
  against 7 to 12 ms at worst for `fluid::run_flow`. Only 6 to 10 chunks
  changed a frame, all on the moving front, and every one of them was
  also relit that frame (water dims light since #172), so it would have
  been remeshed for the light anyway.
- `scenarios/flood.txt`, water two deep over half that floor, its front
  across ten chunk columns, which keeps flow at its `cells_per_tick`
  budget: remeshing used 0.3 to 0.6 ms on average, 3.3 to 4.8 ms at
  worst.
- `scenarios/sea-breach.txt`, the sea pouring into a cut, its surface
  lowering in a cone across the loaded sea: 0.5 to 0.8 ms on average, 2
  to 4.5 ms at worst. At most 19 chunks a frame changed by fluid alone,
  usually fewer than 16.

What one frame changes is what one flow step changes (`finish_step`
writes a step's changes together): the moving front, which advances a
voxel a step, and where a body levels, the voxels whose drawn height
moves. Amounts changing inside a body change no blocks and no light.

**Decision.** No cap. A cap on chunks changed by flow alone (a line of
chunks remeshed at most 16 a frame, nearest the player first, and any
that waited 10 frames before nearer ones) was built and measured. It held
nothing back in the floods, where light marked the same chunks, and
almost nothing in the breach, so it bought nothing for its extra state
and the water it would show at a stale height.

**What's wrong with it.** A step that changes the drawn height across a
wide body at once (a big lake levelling, or faster flow from #96) would
remesh every chunk it shows on one frame. Remeshing for light isn't
capped either.

**What should replace it.** If such a case shows up in `systems`, cap
the chunks remeshed for flow per frame as above, and do the same for
chunks relit by flow. The attempt routed flow's changes through
`Voxels::flow_fluid`, `flow_into` and a new `flow_out` (for emptying)
into a waiting set that `remesh_changed_chunks` drew from. It also
bypassed change detection for those chunks, so they were only compacted
(#167) once something else changed them.

## Chunk crossings: unloads are spread, the rest of the cost is left (2026-11-26)

**Context.** Flying over open sea, the frame that crosses into a new
chunk took about 20 ms against a 16.7 ms budget (#77). Nobody had
measured where it went. The headless runner now has `systems`, which
times every system (render world's too, each without the systems it
runs) by wall clock and by its thread's CPU time, and `--size`, for frames bigger than 1280×720.
`scenarios/ocean-flight.txt` flies north at x 3000 for ten seconds.

The measurements were taken on an M3 Max while seven other agents built
and tested the game on the same machine (load average 35 to 80 on 14
cores). Wall-clock frame times swung from 10 ms to 170 ms between runs of
the same build, so they say little; CPU time per system held steady
between runs and is what the numbers below use.

Before (on the code after #172 and #167), the flight's worst frame for
`light::propagate_light` used 19 ms of CPU, against a mean of 1.6 (35
ms before #172 made light cheaper), and the busiest frame 33 ms across
its systems. A crossing puts a whole row of chunks out of reach (about
a thousand, at radius 16), and they all unloaded on one frame: each
chunk's light leaving its neighbours was taken away by one flood fill.
Loading is spread at 24 chunks a frame, but unloading wasn't.

**Decision.** Unload at most `unloads_per_frame` (16) chunks a frame, or
a `unload_frames` (30) share of those waiting if that's more, the
furthest first, so a crossing's row goes over about 45 frames and
however fast the player moves (sprinting flight, falling) the chunks
waiting to unload stay bounded (about 800 more loaded at a sprint).
`propagate_light`'s worst frame fell to 8 ms of CPU (11 before #172),
its mean about the same, and the busiest frame to 27 ms of CPU across
every thread.

**What's wrong with it.** It isn't verified against the 16.7 ms budget:
that needs an idle machine. The busiest frames left are spread over
several systems, none dominant:

- `fluid::wake_loaded_chunks` (10 to 12 ms, the busiest frame's biggest
  before and after the change): waking the sea's surface in newly loaded
  chunks. Fixed in #185: measured again once `systems` timed the
  integrated server's systems too, it used 53 to 64 ms of CPU at worst
  and 2.6 to 3.1 a frame on average. Each sea surface cell along the
  edge of what's loaded took the unloaded side as open, so asked whether
  the sea would level, looking through a region of it; it's a wall to
  flow, and `might_move` now takes it as one (the cells beside it are
  asked again when it loads). And loaded chunks are woken nearest a
  player first, as many a frame as `FluidSettings::wake_looks_per_frame`
  (100,000 cells looked at) allows, at least one, the rest on the frames
  after (never more than about 40 waiting on the flight), reading the
  cells near each straight from the chunks around it. Now 11 ms at
  worst and 0.55 on average, and `light::propagate_light` is the
  busiest frame's biggest.
- `light::propagate_light` (3 to 8 ms) on frames that spawn chunks,
  settling light across 24 new chunks' borders.
- Bevy's `check_entities_needing_specialization` and `calculate_bounds`
  (about 1.3 ms each every frame, up to 6 ms): both scan every mesh
  entity for `AssetChanged<Mesh3d>`, so they grow with the number of
  chunk entities and parts, quiet frames included.
- The render world's command buffer submission and instance buffers (2
  to 4 ms on its own thread, alongside the main schedules), uploading new
  meshes.

At 2560×1440 the flight measured within the noise of 1280×720.
`systems` doesn't see commands (despawning, inserting meshes), which
Bevy applies between systems, or work a system hands to other threads.

**What should replace it.** Measure the flight on an idle machine
(`cargo headless scenarios/ocean-flight.txt`, and `--size` at the
display's size). If crossings still miss the budget: wake fluid in new
chunks over several frames, spawn fewer chunks a frame or settle their
light borders over frames, and draw cut-out faces in the opaque mesh so
each surface chunk has one entity fewer (the issue's other ideas).

## Buckets: the hotbar names the kind, and a click picks which one (2026-11-26)

**Context.** Fluid containers (#84) keep their fluid in their item data,
so filled and empty buckets are separate inventory entries. The hotbar
names a kind of item (an item state), not one copy, so with a bucket in
hand a click has to pick which bucket acts, and whether it takes or
pours.

**Decision.** `crates/defaria_server/src/fluid_container.rs`: right click takes if it can
(the crosshair is on fluid, or a machine's tank holds fluid, and some
bucket can take it: one part-filled with that fluid first, else an empty
one), and otherwise pours: onto fluid only a bucket of that fluid, onto a
block the fullest bucket, and onto a block that does something when used
(a machine with a screen, a scripted block) not at all, so the click uses
the block. Mining still aims through fluid with a bucket in hand, though
the outline is on the fluid (provisional, for the user: feel).
Shift pours (into the world, or a machine's tanks), never takes, so
pouring where there's already fluid (a pit you've started filling) needs
it. Taking and pouring reuse the pumps' `fluid_network::world::take`
and `pour` on a bucket seen as a one-off `Tank`, so the rules for which
voxels take what stay in one place. Buckets act on the inventory's own
buckets in creative too, so fluid is never made or lost; a fluid block's
item places only in creative (the user decided). The hotbar slot shows
all its buckets' fluid together in a gauge, the inventory each kind's.
The fill shows as a gauge down the slot's left edge in the fluid's fog
color, not in the icon's pixels (provisional, for the user to confirm:
controls and look).

**What's wrong with it.**

- Pouring onto a block picks the fullest bucket, whatever its fluid: with
  buckets of water and lava, a click on the ground may pour lava.
- Shift is also sneak, and fly down while flying, so pouring while flying
  sinks the player a little each click.
- With full and empty buckets both to hand, a click on fluid always
  takes: pouring onto fluid (a pond, a pit already part filled, a
  machine's tank holding fluid) needs Shift. A hotbar that names
  one copy, or an item in hand apart from the hotbar, would let the
  player choose which bucket.
- The icon is the same for an empty and a full bucket; only the gauge
  and the tooltip tell them apart.
- A bucket pours into at most two voxels (the one aimed at, then the one
  in front of the face): what fits in neither stays in the bucket.
- Of equally full buckets, the one poured onto a block is the first in
  the inventory, which the player can't see or choose.
- The gauge is the fluid's fog color, lightened; water's reads slate
  rather than blue (provisional, for the user: look).
- Fluid weight is the fluid block's `weight` per full block; a filled
  bucket can take the inventory over its limit only by rounding.

**What should replace it.** An item in hand that is one copy (a held
stack), so a click uses that bucket, and an icon drawn per fluid and
fill (the fluid's texture inside the bucket's mouth), once item icons
can vary with item data.

## Films evaporate under open sky, visited a share at a time (2026-11-26)

**Context.** Films thinner than their fluid's `film` don't spread, so
they stayed on dry ground for good. #98 chose evaporation over letting
them creep toward a drop (#97).

**Decision.** A fluid's `evaporation` (blocks a second, 0 by default;
water 0.00025, lava none) dries up its films under open sky
(`crates/defaria_server/src/fluid/evaporation.rs`). Open sky is full sky light in the voxel
above the film, which the light already works out. Films are queued as
fluid changes and as chunks load (`Films`), and each fixed tick visits
the share of the queue that sees each film about once every two seconds
(`VISIT_SECONDS`), taking two seconds' worth from it. So the cost is a
few voxel lookups a tick for every hundred films, never every film every
tick. Evaporation thins the voxel's fluid, never its block: a film in a
slab's room dries and leaves the slab. A film under a roof stays queued,
in case the roof goes. Thinning
a film doesn't wake flow (the films around it would only trickle into it
a unit at a time as they all dry); a film drying to nothing does, so the
fluid around can flow in. What
evaporates is a counted loss (`FluidStats::evaporated`, in the headless
`fluids` report), not a water cycle: nothing comes back as rain.

**What's wrong with it.** Glass, and anything else that lets sky light
through at full strength, counts as open sky, so a puddle in a
greenhouse dries (provisional; leaves and water, which dim light, stop
it). It's a fixed rate. It doesn't depend on
weather, biome, heat, or how much water is around (a film beside a lake
dries as fast as one in a desert), and a lit cave with a skylight is
"open sky" only straight under the hole. The queue is rebuilt on load
and isn't saved, so a film's clock restarts. Films that stay put in caves
cost a visit every two seconds forever, which is cheap but not nothing in
a world with many of them.

**What should replace it.** If rain (#99) arrives, a weather-aware rate
and a water cycle. If many cave films ever show up in a profile, drop
roofed films from the queue and requeue them when the sky light above
them changes.

## The player looks with yaw and pitch on itself; the camera only follows (2026-11-26)

**Decision.** The player is its own entity (#67). Its `Transform` is at
its feet and turned by the yaw; both yaw and pitch live in its `Look`,
and gameplay aims from its `Eyes` (feet plus the drawn eye height,
looking along the `Look`). The camera (`FlyCamera`) is a child at eye
height that copies the pitch, with the swaying, widening `EyeView` under
it. The mouse turns the `Look` of the player the camera belongs to, so
first-person look is still the camera module's input. The usual
split, with pitch kept only on the camera, would make aiming depend on
the camera, so a spectator or third-person camera couldn't exist without
the player losing where it looks. Mobs need a head pitch anyway.

Movement reads `Controls` rather than the keys, and only the local
player's come from the keys, so another body walks with the same
physics from its own.

The chunk loader and the held light are children of the player at
`EYE_HEIGHT`, not on the player at its feet: loading from the feet put
the loaded levels one chunk lower whenever the feet and eyes were in
different chunks, which changed what scenarios showed. They don't follow
the eyes down while sneaking (0.35 blocks), which doesn't matter yet.

**Revisit** when there's a second camera mode (third person, spectator)
or other players: a camera that isn't the player's eyes should take its
pitch from wherever it's pointed, not the `Look`, and the mouse input
then belongs to a controller rather than the camera module.

## Chunk storage: uniform chunks hold one value; voxels are still found by hash (2026-11-26)

**Context.** Measured (#71) with `scenarios/chunk-storage.txt` at the default
radius (16 by 12 up and down), headless, the `dev` profile (the game
crate at opt-level 1), on an Apple Silicon Mac that other builds were
loading heavily (load average 40 to 80), so the times are rough:

- 21,519 chunks loaded. 11,083 (52%) are air throughout and 9,015 (42%)
  one other block throughout; 20,299 (94%) have one light level
  throughout.
- With a flat array of block states and one of light (16 KiB a chunk),
  chunk storage was 336 MiB, 316 MiB of it in chunks of one value, and
  the run peaked at 914 MB of memory (unrendered). Chunk meshes keep
  another 101 MiB in the main world (`RenderAssetUsages::default()`).
- Loading the first view takes about 940 frames, 6 s on a quiet machine.
  Idle frames average 3 to 4 ms.
- Reading voxels by world position (`Voxels::get`: `ChunkMap` hash plus
  query, per voxel) costs about 15 ns a voxel; reading the same box a
  chunk at a time costs about 0.9 ns.
- A 344,064-voxel `fill` takes 9 to 19 ms itself (26 to 55 ns a voxel),
  and its frame takes 100 to 400 ms. Sampling those frames (macOS
  `sample`) puts about 46% of the time in light propagation, 23% in fluid
  waking around the edits, 10% in network updates and about 10% in the
  `ChunkMap` hash and query lookups spread across all of them.

**Decision.** Blocks and light are kept in a `ChunkArray`
(`crates/defaria_core/src/world/chunk_array.rs`): one value while a chunk is one value throughout,
a dense array once a voxel differs, compacted back once a frame for the
chunks that changed. Chunk storage at the default radius went from 336
MiB to 21 MiB and peak memory from 914 MB to 416 MB. Frame times around
the big fills came out the same within the noise (best of six runs at
radius 8: pit 300 → 216 ms, roof 341 → 364 ms, refill 1,167 → 1,043 ms).

**What's wrong with it.** Voxels are still found one at a time through
`ChunkMap` (a hash) and a query, in `Voxels::get`, light propagation,
fluid flow and physics. That's 16 times slower than reading a chunk
directly, but about a tenth of a big edit's frame, and nothing in normal
play. Mixed chunks are dense (8 KiB each for blocks and for light), but
they're 6% of chunks and 21 MiB. And chunk meshes keep a copy of their
vertices and indices in the main world (101 MiB), more than all of
chunk storage now.

**What should replace it.**

- Looking a chunk up once per run of voxels: done (#317), see "Voxels
  are found a run at a time" below.
- A palette for dense chunks (4 or 8 bits a voxel): done (#320), see
  "Chunk storage: mixed chunks rest as a palette" below.
- Chunk meshes kept in the render world only (`RENDER_WORLD`), if
  nothing reads them back on the CPU: #161.

**When to revisit.** Any of:

- a profile of real play (fluids, machines, a server's chunks) shows
  voxel lookups (`ChunkMap` hashing and `Query::get`) above about 25% of
  a frame, or a common action (a fluid spreading, an explosion) takes
  more than a frame's budget in lookups: the per-run lookup;
- mixed (dense) chunks pass about 100 MiB (a much larger radius, or a
  server keeping several players' areas): the palette;
- the meshes' main-world copy is already due, and tracked in #161.

## Chunks hidden behind terrain are culled on the CPU, not by Bevy's occlusion culling (2026-12-01)

**Context.** Every loaded chunk in the view frustum was drawn, including
those hidden behind hills or under the ground (#325).

**Decision.** Occlusion culling by a walk through chunks, on the CPU
(`crates/defaria_client/src/culling.rs`): each chunk's openings (which
of its faces see each other through open voxels, worked out when its
blocks change), and a walk from the camera's chunk through them that
never steps back against a direction it's taken; chunks it doesn't
reach are hidden; a chunk entered again through another face is walked
on from that one too. The walk runs over a dense grid of the loaded
chunks, at once when the camera changes chunk or chunks open or close,
and at most 10 frames after chunks load or unload (about 0.13 ms a frame
while streaming in flight, at most 1.8). Bevy's GPU occlusion culling was not tried: it culls
against a depth prepass, and the chunk material has none (Bevy's
prepass shader can't read the packed vertices, so it would need a
prepass shader of our own), and it saves only the GPU's drawing, not
the CPU's work per chunk.

Measured with `scenarios/culling.txt` (`memory`, drawn chunks and
vertices, without culling → with): the valley 378 chunks, 878,692
vertices → 370, 865,796; the open start view unchanged (403); in a cave
415, 1,321,680 → 12, 8,472; looking up a shaft from the cave 504,
1,436,156 → 286, 812,152. Every screenshot the same either way. In the
cave, the render world's busiest system (submitting command buffers)
went from 1.5 to 1.9 ms to 1.1 to 1.3 ms.

**What's wrong with it.** It culls only by chunk, so it does little in
open terrain (a hill hides a chunk only if the chunk is shut off from
the camera's side through solid chunks), and the walk's rule against
stepping back can in principle hide a chunk seen along a path that
winds back; that's rare enough to live with. Underground it's most of what's
loaded.

**When to revisit.** Drawing open terrain at a much larger radius,
where a depth-based occlusion test (Bevy's, with a prepass shader for
the packed vertices) would hide chunks behind hills too.

## Chunk storage: mixed chunks rest as a palette, and are written dense (2026-12-01)

**Context.** After uniform chunks (above), the mixed ones were the rest
of chunk storage: 26.6 MiB at the default radius in
`scenarios/chunk-storage.txt` (blocks 12.2 MiB, light 10.7 MiB, fluid
3.6 MiB), each a dense array of 8 KiB (16 KiB for fluid). Most hold a
handful of values.

**Decision.** A `ChunkArray` that isn't one value throughout is kept as
a palette of its values and 1, 2, 4 or 8 bits a voxel indexing it, if
it has 256 values or fewer (#320). But a palette is only the form an
array rests in: writing a new value to one makes it dense, and an array
is compacted (to uniform, or to the narrowest palette of its values)
only once it has been left alone for a second (`QUIET_FRAMES`), so a
chunk being edited or relit frame after frame stays dense. Writing into
the palette itself (searching up to 256 values a write, widening as
values were added) made light propagation and the big `fill`s take a
quarter more CPU time; written dense, the `fill`s themselves cost the
same as before.

Measured with `scenarios/chunk-storage.txt`, unrendered, on a loaded
machine (CPU times from `systems`, which barely change with load; three
runs of each, interleaved, base then branch):

- Chunk storage after loading: 26.6 MiB → 4.4 MiB (blocks 12.2 → 2.5,
  light 10.7 → 1.9, fluid 3.64 → 0.12). After the edits, with the
  edited chunks still dense: 27.4 → 5.8 MiB.
- `lookups`: by position 10.7 to 11.9 ns → 11.5 to 12.4 ns a voxel, a
  chunk at a time 2.9 to 3.7 → 3.5 to 3.7 ns: within the noise.
- The 344,064-voxel `fill` itself (`command::run_commands`): 80 to 84 ms
  of CPU → 80 to 85 ms.
- Light propagation after the pit `fill`: 99 to 101 ms → 108 to 123 ms
  of CPU; after the roof, 138 to 145 → 142 to 171 ms. Reading a palette
  costs about 0.5 ns more than a dense array (1.3 against 0.8 ns), and
  light reads the blocks of chunks that are at rest.
- Chunks sent to clients are encoded as they're kept, so a palette goes
  over the network as one too, checked as it's decoded. Saves already
  palette-pack their blocks (`docs/world-format.md`).

**What's wrong with it.** Light propagation, which reads blocks a voxel
at a time by world position, pays about 10% more on big edits, and a
chunk being edited holds a dense copy (and pays an unpacking) until it
has been quiet for a second.

**What should replace it.** Looking a chunk up once per run of voxels
(#317) and relighting edits as a batch (#319), which read a chunk's
blocks a run at a time and can unpack or decode a palette once per
chunk rather than per voxel.

**When to revisit.** Light propagation or meshing shows palette reads
(`Palette::entry`) as a large share of a profile, or chunks edited
continuously (flowing fluid over wide areas) keep many chunks dense.

## Voxels are found a run at a time, but writers still query per voxel (2026-12-01)

**Context.** Reading a voxel by world position (`Voxels::get`) hashed its
chunk's coordinate in `ChunkMap` and ran `Query::get` on the entity,
about 11 ns a voxel against 3 ns reading a chunk's array directly. Light
propagation, which the entry above named first, turned out to read a
chunk at a time already: its flood fill queues work per chunk and looks
each chunk up once per turn (`ChunkStore::with_chunk`). The per-voxel
lookups are in `Voxels` (every edit and the flow's writes), `FluidView`
(waking fluid around edits), physics and light's queueing of changed
voxels.

**Decision (#317).** Two ways to look a chunk up once per run of voxels:

- `ChunkReader` (`crates/defaria_core/src/world/reader.rs`) keeps the
  last chunk it read, borrowed, so voxel after voxel in one chunk costs a
  split and a compare. It borrows the chunks, so it's for reading:
  `FluidView::reader` (waking fluid around edits and in loaded chunks)
  and light's `queue_changed_voxels` use it.
- `Voxels` and physics' `WorldShapes`, which write as they go or are
  `SystemParam`s read through `&self`, keep the last chunk's entity in a
  `Local` `ChunkCache`, checked against a count of `ChunkMap`'s changes.
  That saves the hash but not the query.

Measured (`lookups` and three big `fill`s, CPU time from `systems`,
three runs each, interleaved, on a loaded machine):

- `lookups`: by position 11 → 8.5 to 9.5 ns a voxel; through a reader 6
  to 7 ns; a chunk at a time 2.7 to 3.3 ns.
- The 76,773-voxel pit `fill` (`command::run_commands`): 69 to 87 → 48
  to 59 ms; waking fluid around it 41 to 56 → 34 to 40 ms.
- The 344,064-voxel refill: 95 to 104 → 68 to 83 ms; waking fluid 191
  to 224 → 121 to 185 ms.
- Light propagation: unchanged (55 to 63, 127 to 130 and 165 to 204 ms
  for the three fills), as it already read a chunk at a time.

**What's wrong with it.** A system that writes voxels (`Voxels::set`,
fluid flow's `WorldCells`) still runs `Query::get` per voxel, which is
most of what's left: 8.5 against 3 ns. And a single `Voxels::set`
reads a dozen voxels around the one it sets (the fluid lying above and
below, the chunks it touches), each a lookup.

**What should replace it.** Edits applied a chunk at a time (a `fill`
or an explosion setting a chunk's voxels together, then sending its
messages), and fluid flow stepping a chunk's cells through the chunk
itself, as light's flood fill does.

**When to revisit.** `systems` shows `run_commands` or `run_flow` as a
frame's largest share in normal play, or a common edit (an explosion)
takes over a frame's budget in itself.

## Big edits are relit from their border, a budget a frame (2026-12-01)

**Context.** About 46% of a big edit's frame was light propagation
(#71). The flood fill already took an edit's changed voxels in one
removal pass per chunk, but each changed voxel queued its six
neighbours to spread light back into it, through a hash map, even the
neighbours that had changed too and so were cleared themselves. And the
whole edit was relit in its own frame.

**Decision (#319).**

- A removal skips queuing changed neighbours (they're cleared and
  spread from by their own removal), and queues its own chunk's spreads
  once each, together: an edit is relit from its border.
- `LightQueue::run_for` does about `LIGHT_STEPS_PER_FRAME` (250,000)
  voxel steps a frame, the chunks nearest a `ChunkLoader` first, leaving
  the rest for the next frame. Work left over can be out of date by
  then, as edits come in between: light stepping into a chunk from the
  next is worked out again from the voxel it comes from
  (`retake_from_neighbours`, for additions marked `CARRIED`), a source's
  light from the block there now, and sky light from above the loaded
  chunks (`OUTSIDE`) is spread only where the sky still shines.
- A chunk's changed light is sent (marked changed) only once no work is
  queued near it, and only with every unsettled chunk around it, so a
  mesh is never drawn against a neighbour's half-done light. That's
  `UnsettledLight` and `settled` in `light.rs`.

Measured with three big `fill`s from `scenarios/chunk-storage.txt`
(CPU time from `systems`; the light of a frame at most, then over the
31 frames after the edit), on a loaded machine:

- The pit (76,773 voxels): at most 55 to 62 ms in a frame → 14 to 18
  ms; over all, 55 to 62 → 29 to 35 ms.
- The roof (16,384 voxels, taking the sky away from all below): at
  most 121 to 133 → 20 to 29 ms; over all about the same, 120 to 175
  ms, noisy.
- The refill (344,064 voxels): at most 186 to 196 → 12 to 22 ms; over
  all 186 to 196 → 74 to 116 ms.
- The lamp edits of `scenarios/lighting-performance.txt` are small and
  within a frame's budget: the same within the noise.

**What's wrong with it.** A big edit's light arrives over a few frames
after its blocks: the client draws the new blocks with the old light
(an opened pit dark, a covered one bright) until it's settled, then
remeshes once. A chunk sent while work is still queued near it (one
streaming in during a big relight) goes with its light as it is, and
is corrected when it settles. `nearest` scans the queue's chunks for
each chunk it takes, which a very large backlog would make slow.

**When to revisit.** The light visibly lags edits in play (an
explosion leaving a dark crater for noticeable time), or `systems`
shows `propagate_light` over its budget's few milliseconds a frame
with a large queue.
## Fluids react from a table, once, where flow finds them touching (2026-11-26)

**Context.** Different fluids that touched just stopped, as at a wall
(#85). Lava running into water should make stone.

**Decision.** Reactions are data, `reactions/<name>.json5` in a mod, one
per pair of fluids, the same whichever flows onto which: one fluid's
voxel is used up whole, turning into a block (`makes`) if it holds at
least `at_least` and otherwise cooling away to air, and `uses` is taken
from the other's voxel for each block of the first. The base game has
lava and water making stone, at half a block of lava, using a quarter of
the lava's amount of water. Flow already
noted where a step's fluid touched another (`meetings`); once the step's
moves are made, `flow::meet` reacts each pair that's still there,
through the `Cells` trait (`reaction`, `place`), and wakes around both
voxels. Fluid that touches a fluid it reacts with counts as fluid that
might move (`flow::might_move`), so pools that already touch when a chunk
loads, generated or left by a chunk that unloaded under them, react then
too. What reactions use up is counted (`FluidStats::reacted`, shown
by the headless `fluids` report beside what displacement deleted), so
totals plus counted losses stay constant. The block goes in as the
voxel's block, a waterlogged slab's too, once flow has cleared the
voxel's fluid, so it pushes none aside (#175) and isn't counted twice.
Fluid in a block's room (a slab's half) reacts like any other. A boundary turns to stone once and then stops, since
stone doesn't react, and nothing stays active for it. For that to hold,
the fluid a reaction uses up whole (lava) doesn't spread sideways onto a
voxel resting on the fluid it reacts with: otherwise a lava pool whose
surface is above a water channel's creeps out over the water in
slivers, each too thin for stone and cooling away,
and drains the pool without ever making a wall. It still runs off edges
onto it, and water still spreads over lava, crusting it to stone.

**What's wrong with it.** Lava stands at the edge of water below it, a
step of lava beside air, rather than flowing on and crusting over. Lava
that runs off a ledge into water lands in slivers too thin for stone, so a
lava fall into a lake boils away (using a quarter of its amount of water)
for as long as it pours, and never builds stone up. A lava voxel next to
two water voxels reacts with only one of them. Lava in a slab's room
turns the slab itself to stone. Fluids that don't react can't float on each other (#158), and the
water used up vanishes with nothing to show for it (#159, steam). A
reaction always makes the same block, whatever the amounts, and can't
make fluid (obsidian from still lava, cobble from flowing, steam as a
gas).

**What should replace it.** Density, so lighter fluids spread over
heavier ones (#158), and a cosmetic steam effect named in the
reaction (#159). If mods need it, let a reaction pick its block by how
much of each fluid there was, or make a fluid.

## Shale and loam don't generate in the terrain yet (2026-11-26)

**Context.** #39 added shale (a `#rock`) and loam (a `#soil`) to the
base mod. The terrain is made of one rock and one soil: every rock
column is stone and every soil is dirt or, at the shore, sand, chosen in
`TerrainBlocks` (`crates/defaria_server/src/worldgen.rs`). Granite and slate don't generate
either.

**Decision.** Shale and loam are only placeable, like granite and slate.
Generating them means choosing where each rock and soil goes (by noise,
depth or height), which is a terrain feature of its own, not a material.

**When to revisit.** When the terrain gets variety in its rocks and
soils: layers or patches of granite, slate and shale underground, and
loam in lowlands or under forests, with `TerrainBlocks` holding a state
for each.

## Beyond the loaded area: chunk loaders first, then networks that remember unloaded conduits (2026-11-26)

**Context.** Machines run only in loaded chunks, and a network that
reaches into an unloaded chunk freezes (#111), so a factory stops when
the player walks away and a power line to an outpost stops whenever any
stretch of it is out of reach. #123 weighed four ways out: chunk
loaders, a simulation distance apart from the drawn one, abstract
simulation of unloaded networks as numbers, and catching up on load;
and asked how each fits multiplayer (#49, #50, #51), what it costs, and
how scripted machines (#118) would catch up.

What the code has now: streaming already loads the union of cylinders
around every `ChunkLoader` entity (the camera has the only one), each
radius 16 by 12 up and 12 down, and draws them a chunk in. A loaded
chunk without its mesh is about 16 KB (8 KB of block states, 8 KB of
light), so the player's area is about 20,000 chunks and 300 MB before
meshes, and a 3×3×3 patch is 27 chunks and under half a megabyte. Every
solver (energy, fluid, items, recipes, scripts) runs on whatever is
loaded, with no idea of time passing outside it; the world keeps no
clock. Energy networks hold nothing in their wires, fluid networks keep
their fluid in one pool per network (`FluidNet`) with the unloading
pipes' share written to their block entities, and item networks hold
nothing in transit.

**Decision.** Machines run only in loaded chunks, always, and the ways
to keep more running are, in order:

1. **First step: chunk loaders** (#125, #126). A `ChunkLoader` gets its
   own area and a flag for whether what it loads is drawn. A chunk-loader
   block keeps a small patch around it (3×3×3 chunks) loaded and
   simulated but never meshed, unless a drawing loader also reaches it.
   The world remembers where its loader blocks are (a file in the world
   folder), so they load their patches at startup. This needs nothing
   new in the solvers: a loaded patch is simulated exactly as the
   player's area is, so it can't disagree with how things run when
   watched. It's also what a server does anyway: after the split (#50)
   the server's loaded set is the union of every player's area and every
   loader's, and "drawn" becomes "sent to a client", so a loader is one
   more source of wanted chunks and needs no rethinking for #49.
   Built in #125: `ChunkLoader` has an optional `Reach` (none: the
   settings', as a player's) and a `drawn` flag. Since the split, "never
   meshed" needs no marker: the server meshes nothing, and sends a
   client only the chunks in its player's range, so a patch is drawn
   exactly while a player is near. `drawn` only decides what
   `StreamingStatus::settled` waits for.
2. **Next: networks that remember their conduits in unloaded chunks**
   (#127). Loaders keep compact bases running, but a power line or pipe
   between two loaded areas still freezes at the gap. Rather than run
   whole networks as numbers, keep only the *topology* abstract: when a
   chunk unloads, its conduits stay in `Networks` (position, kind,
   capacity, throughput, the links between them) and are saved with the
   world, so a network spanning unloaded stretches keeps running between
   its loaded parts. Its machines in unloaded chunks are simply absent
   (their ports don't take part). A network freezes only where a conduit
   joins a chunk the world has never had loaded. The solvers need no
   change for energy and items (wires and tubes hold nothing); fluid
   networks keep their pool whole instead of handing an unloading pipe's
   share to its block entity.
3. **Later, and only if wanted: catching up on load** (#128, #129). A
   world clock, counted in network ticks and saved, is the prerequisite
   (and day and night will want it). With it, a chunk can record when it
   was last simulated, and a machine whose behaviour is a closed form
   (a recipe machine with its inputs and its own buffer, a battery) can
   be fast-forwarded by the time it missed, capped, when its chunk and
   every chunk of its networks load. Scripted machines don't catch up:
   they resume where they were, unless their script opts in with a hook
   that's handed the seconds missed (to be offered by #118's API, not
   guessed by the engine).

**Not chosen.** A **simulation distance** larger than the drawn one costs
in proportion to its area (two more chunks of radius is a quarter more
chunks, all simulated), keeps running what the player doesn't care about
and still stops a far outpost; a server can have one as a setting after
#50, from the same per-loader area #125 adds. **Abstract simulation of
machines** (a network's machines' rates saved and run as numbers) works
for steady producers and consumers only: recipe machines run in bursts
set by their inputs, item networks route by what's in each slot, and
scripts have no rate at all, so the numbers would disagree with what
happens when loaded, and the disagreement would show the moment the
player returns. Catching up covers the useful part of it, per machine,
with the real rules.

**What's wrong with it.** Loader blocks have known
problems: a player who wants a far base running has to place one, and a
spread-out base needs several. Each loader's patch is simulated in full
(fluid, random ticks, scripts) though nobody sees it, so a world with
many costs CPU every tick; #126 caps how many a world has. A patch is
a separate island of loaded world, lit and flowing as if its edges were
the world's edges, as the edge of the player's area already is. Until
#127, a network crossing the edge of a patch freezes. After #127,
remembered conduits cost memory and save space per conduit (a few dozen
bytes each, far less than a chunk), and a network can run between two
loaded ends through a stretch nobody has seen for days, which is the
point but means breaking a wire there (when a player reaches it) is the
only way to cut it. Nothing catches up until #129, so a far furnace
without a loader simply stops.

**What should replace it.** If loaders feel like chores, a loader could
be a machine with a cost (fuel or energy) and a configurable area, or
bases could be loaded automatically around claimed land, which is a
multiplayer design question (#49). If catching up proves reliable for
recipe machines, it could replace most loaders: a base far away then
needs only its networks remembered (#127) and its machines caught up on
load (#129).

**When to revisit.** With the server split (#50), which moves loaders
and remembered conduits into the server; if loaders show in frame
times; and when #118's machine script API settles what a script would
be told about missed time.

## Machine scripts only move things, and make energy only up to `max_generate` (2026-11-26)

**Context.** Machines' scripts (#118) need hooks at the network tick and
when a recipe finishes, and an API onto the machine's energy buffer,
tanks and slots, without letting a script break the rule the solvers
keep: energy, fluid and items are never made or lost except where a
definition says so (a generator's `generate`, a creative `emits`,
recipes). The issue sketched `fill(fluid, n)`/`drain(n)` on tanks and
`take`/`put` on slots, which as written make and lose things.

**Decision.** A machine's script is its block's `script` (#122), not a
separate `machine.script`: one script per block, which gets every block
hook as well. `on_tick(m, dt)` runs on every network tick, after the
energy, fluid and item solvers and the recipe machines, for every
machine whose script defines it, in order of position, and not while
any network on its ports is frozen. The calls are spread over the
fixed steps between two network ticks (three at 60 Hz), each machine
on the step its position hashes to, so no one frame runs them all; each
still gets the network tick's `dt` and share of `max_generate`, and a
third of them run on the network tick's own step, after the solvers.
They share a pool of steps a tick the size of block hooks' (250,000,
`HookSettings::steps_per_tick`, split evenly between the steps; its
size provisional, for the user to confirm), and of wall clock (4 ms,
`HookSettings::time_per_tick`, split the same way; provisional too):
once a step's share is
spent, the rest of its machines skip the tick, and its next turn starts
with them, so the same machines don't always miss out. `on_recipe_finished(m, recipe)`
runs from a `RecipeFinished` message the recipe machines send, oldest
first, from a pool of steps and time a tick as big as block hooks' (so
furnaces fed together, finishing together, don't all run at once); the
rest wait for the next network tick, in a queue that isn't saved, so
a hook still waiting when the world closes is lost. Past 65,536 waiting,
new ones are dropped with a warning, as block hooks are, and a hook
whose machine was broken (or replaced by another) before it ran is
dropped too, so a new machine never hears of the old one's recipe. In
every hook of a machine (`on_use` too) the handle is a `MachineRef`,
which reaches the machine's own parts through the call's world
function, as block handles do, and only in its own hooks. Every API
call only moves things, through the components' own methods:

- energy: `take(n)` spends what the buffer holds (as `use` does), and
  `generate(n)` makes energy only in `on_tick`, at most the tick's share
  of a new `energy.max_generate` rate (0 unless given). `generate` (the
  creative generator's) stays automatic and apart, so a script can't
  raise it.
- tanks: `move_to` another of its tanks, `pour` into and `draw` from a
  voxel within one step of the machine (through `Voxels`, so flow wakes
  around it). No `fill` or `drain` from nowhere.
- slots: `get`, `count`, and `move` between its own slot groups. No
  `take` that hands a script items to hold, which a failing hook would
  lose.

What a failing hook moved stays moved (each move is whole), while its
`data` is left as it was, and the machine's script is disabled
(`Caller::Block`, as for blocks). Scripts read light (`block.light`) and
materials (`world.material_def`) for machines that depend on their
surroundings; the base game's example is a solar panel.

**What's wrong with it.** A script can't hand anything to another
machine, or to a network, except through its ports and the solvers, or
by dropping items it makes (`world.drop`, not its slots'); a sorter that sends items to a neighbour
needs tubes. Energy a script makes waits a tick in the buffer before the
network sees it. Every scripted machine is a Lua call every tick even
when it has nothing to do, and each call costs: the base game's solar
panel took about 11 µs a call (1,024 panels, 3.7 ms on one frame of
every three) and takes about 7.5 µs now (about 2.6 ms, spread over
three frames), in a dev build on an M3 Max. What's left is mlua's
round trips: an empty `on_tick` costs about 1 µs, reading a handle's
field about 0.3 µs, and each field or method that asks the world
(`data`, `energy`, `light`, `neighbour`) about 0.5 µs more, through
the call's world function (a Lua function the field getter calls); and
reading `data` converts it to a table and back. A script that keeps an
`energy`, `data` or `neighbour` it reads twice in a local pays once. A
script keeping a fraction in its `data`
marks its chunk edited every tick. A machine's script can't make fluid
or items at all, even for a creative or test machine. `set_active` is
overwritten each tick on recipe machines and those with `use`. `on_broken`
still runs after the block entity is gone, so a broken machine's script
can't see what it held (the engine drops what its slots held as dropped
items; what its tanks and energy buffer held is lost). A machine whose tick is skipped,
when the pool runs out, misses it: a script that makes energy by the
tick makes none that tick. Since the pool is time as well as steps,
which machines miss out on a busy tick depends on the computer's speed.

**What should replace it.** Let scripts offer to and ask of the
networks on their ports (through the solvers, as a scripted port role),
and move items from its slots to a neighbouring machine's or out into
the world. Let `on_tick` return how long to sleep. Hand
`on_broken` the block entity's parts before it's despawned. Run machine
hooks before the solvers when the simulation has an ordering of events.
If machine scripts' cost matters, make the handles scoped userdata that
borrow the call's world directly (one Rust call per field, not two and
a Lua call between), and skip converting `data` back when a script
didn't write it.

**When to revisit.** When a mod needs a
scripted sorter or pump, or if scripted machines show up in frame
times.

## Block and item scripts: hooks a tick later, writes within one step, capped random ticks (2026-11-26)

**Context.** Blocks and items name scripts (#122) whose hooks run when
they're used, placed, broken, when a neighbour changes, and on random
ticks. Scripts must change the world only through the engine's own paths,
stay cheap with thousands of scripted blocks loaded, and run with the
simulation so they can move to a server.

**Decision.** Hooks run in `FixedUpdate`, from the `VoxelChanged` and
`PropertiesUpdated` messages and use messages of the frames before, so
a hook runs a tick after its cause, and what it changes runs the next
hooks a tick later again. Scripts reach the world through `ScriptWorld`:
`set_state` goes through `Voxels::update` (so a lamp switching keeps its
block entity and fluid, and isn't an edit that wakes fluid), and `set`
through `Voxels::set`. Both refuse a state with less room than the fluid
in the voxel (which would push it aside, or delete it where there's no
room around). `set` refuses to put fluid in a voxel, to replace
fluid, to replace a block that has a block entity, and to make one (a
different block with a block entity), so no script makes or loses fluid,
a machine (a creative generator), its contents or a block's data (provisional, for
the user to confirm: the conservative reading of "scripts only move
things"). It does make plain blocks from air and turn plain blocks into
others, which moss or a growing crop needs, so a script can make or
remove block items: mining what it set gives an item (provisional, for
the user to confirm; the alternatives are letting `set` only replace a
block with one of the same material, or never fill air, or only make
blocks their definition lists as ones scripts may set). A hook may change only its own block and the six
next to it (an item's, the block looked at and its six), and read any
loaded block. Block handles reach the world through a function the call
puts in the Lua state's app data, made in the call's scope, and carry the call's
serial, so a kept handle fails. A block's `data` is its block entity's
`BlockData`, turned into a Lua table when first read in a call and saved
back when the hook succeeds; out of the hook's reach, it's a read-only
copy, never saved. Random ticks pick one voxel per loaded
chunk per tick, only in chunks known to hold a random-ticking block, and
run at most 64 hooks a tick, chosen at random among those due; other
block hooks run at most 1,024 a tick, and until they've used 250,000
steps between them (each call still gets its own budget, so a tick can
go over by one call's) or taken 4 ms of wall clock
(`HookSettings::time_per_tick`, a safety net for library calls, which do
any amount of work in a step, and for logging; the first hook of a tick
always runs), the rest waiting; a call stopped for running out counts as
its whole step budget. A neighbour hook (for a face)
or random tick already waiting isn't queued again, so blocks that keep
setting each other off faster than their hooks run queue at most one
hook per face rather than more every tick; random ticks aren't picked
while more than a tick's worth (1,024) of hooks is waiting; and past
65,536 waiting hooks new ones are dropped, with a warning (given again
only once the queue has drained below half of that), so scripts
that set off ever more edits can't use up memory. One pool for every
mod, and its size and the tick's 4 ms, are provisional, for the user to
confirm. A block's errors
disable its voxel (`Caller::Block`) until another block is placed there.
Using a scripted block is a step of a right click's use
(`use_action::UseStep`), as machine screens and the wrench are, claiming
the use: after the wrench (an item's action in hand wins) and before a
machine's screen (so a scripted machine's `on_use` replaces its
screen); using a scripted item comes after every block use, so a block
that does something when used (a machine's screen) wins over the item
in hand.
Luau's `math.random` is seeded with 0 when the scripts load, and hooks
are queued in a fixed order (edits, then uses, then random ticks),
after fluid flow and the fluid solver (the other systems that edit
voxels in `FixedUpdate`), so headless runs repeat.

**What's wrong with it.** A tick's delay per step means a chain of
scripted blocks reacting to each other moves a block a tick. The one-step
write limit rules out scripts that build anything bigger than their
neighbourhood (a tree growing from a sapling). `set` can't break a
block with a block entity (`block:destroy` does, as mining would), make one (a machine
growing another), or make a fluid source, even where a mod means it to (a sponge, a spring). `on_broken` comes after
the block entity is gone, so a broken block's script can't read its
data (to drop what it held). Chunks that lose their last random-ticking
block stay on the list until they unload. Every random tick and hook is
a Lua call even when the script returns at once. The tick's pool of
steps is shared by every mod, so one mod's busy blocks slow every mod's
hooks. The tick's time limit makes how many hooks run in a tick depend
on the computer's speed when hooks are slow, so heavy scripted worlds
don't repeat exactly between runs. A call can still run for its own 20
ms past the tick's 4 ms, and a single call may log 100 lines of 4 KiB.
Dropping hooks once the queue is full loses them, `on_placed`
and `on_broken` included, and a backlog delays every block's hooks, in
every mod. Two handles' world
calls go through Lua for each field read, which is slower than a typed
API.

**What should replace it.** Run hooks the same tick when the
simulation has a proper ordering of events; let scripts ask for writes
further away through a budgeted, deferred edit queue (with a check that
the target chunk is loaded and owned); hand `on_broken` the block
entity's parts before it's despawned (machines, #118, will need this to
drop their contents); count random-ticking blocks per chunk to drop
chunks that have none.

**When to revisit.** With machines' scripts (#118), when trees or
structures want to grow from scripts, or if random ticks show up in
frame times.

## Blocked conduit faces: a mask in the block entity, drawn as no arm (2026-11-26)

**Context.** A wrench (#121) blocks a conduit's face so it doesn't join
what's next to it. Where that's kept decides what it costs: as block
state properties it'd be three values per face (open, joined, blocked),
729 states per combination of the block's other properties.

**Decision.** Every conduit has a block entity (`Block::has_block_entity`
is true for blocks that connect by their `conduit`), which while some
face is blocked has a `blocked_faces` part, `BlockedFaces`, a six-bit
mask, defined in `connections.rs` and registered by the wrench's plugin
(the wrench adds it with the first face it blocks and takes it off with
the last it opens). `connect` passes it to `Content::connected_unless`, so
a face blocked on either side is never joined, and every change to it
(and a conduit loading with some blocked, or going with some) brings that
voxel and its neighbours up to date, as an edit does. The networks follow
the connection properties, so they split and join with no code of their
own. The wrench (`crates/defaria_server/src/wrench.rs`, an item with `action: "wrench"`)
toggles the face aimed at: on an arm (a collision box that reaches one
side of the block) that arm's side, otherwise the face clicked. Aimed at
a conduit's open face toward another conduit that has blocked its face
back, it opens that one's instead, so a face blocked between two
conduits opens from either side, as it does from a machine's face
(provisional, for the user to confirm: controls).

**What's wrong with it.**

- A blocked face is drawn only as the arm missing: no cap, and nothing
  shows it's blocked rather than just facing nothing. Drawing one needs
  the mesher to read block entities (or a state property only for
  drawing), which it doesn't.
- With no arm there, there's nothing to aim at where the face was
  blocked: it's opened again by aiming at the core's face on that side,
  which for a thin wire is a small target, or at the face of the block
  the arm reached (a machine's port), which the wrench takes as the
  conduit's. With a wrench in hand, right click on any block is the
  wrench's, so it never opens a machine's screen or uses a scripted
  block (provisional, for the user to confirm: controls).
- Every conduit has a block entity, an entity each in memory, though a
  wire or tube keeps nothing in it until a face is blocked (one with
  nothing to save isn't written to disk). Deferred: giving a voxel a
  block entity only once it has a part needs block entities that come
  and go per voxel rather than per block, and the save and load to
  follow; a long wire run costs an entity a voxel until then.
- The face's change takes effect in `Update` with the other connection
  updates, a frame after a chunk with blocked faces loads at worst,
  while its block entity spawns: the networks may join through the face
  for that frame and split again.

**What should replace it.** A cap model drawn on blocked faces, from a
property the mesher can see or a per-voxel overlay like the crack
overlay, which would also give the face a box to aim at. Saving block
entities per voxel, only while they hold something, would remove the
entity a bare wire or tube has.

## Items travel through tubes as entities, routed on leaving (2026-12-01)

**Context.** The item solver (#120) moved items instantly; #124 makes
them travel visibly through the tubes. It has to decide how they're
drawn, how they find their way, what a tube's `capacity` means, and
what happens to those in a broken tube or a frozen network.

**Decision.** The solver still decides, each network tick (20 Hz), what
moves where, by the rules #120 set: a network sends as many items a
second as the `throughput` of its slowest tube (credit saved up a tick
at a time, at most a tick's worth and one item, and at most 64 a tick);
from givers (`output`, `store`) to takers (`input`, `store`), never
`store` to `store` nor into its own group; inputs before stores;
round-robin, with the cursor in `NetworkMap<ItemRouting>`; through
ports' filters; into a recipe machine's inputs only what one of its
recipes takes. But instead of going straight into the taker's slots,
each item leaves into the tube at its giver's port as an entity of its
own (`network::item::transit::Carried`), replicated to clients as
`Kind::Carried` and drawn as a small copy of its icon. It goes along the
shortest path of tubes (breadth first, round tubes backed up with an
item waiting at their end if there's such a path; not round every full
one, as on a busy line most are for a moment) at each tube's
`throughput` in blocks a second. A tube holds at most its `capacity`
(rounded, at least 1) of items; an item whose next tube is full waits at
the end of its own, and a port sends only into the room its tube has.
What's on its way to a slot group counts against its room when the
solver sends more. At the end it goes into its taker's group; if it
doesn't fit, or its path or its taker no longer holds (checked when
either changes, against the networks and the machines' ports: the face
still joined, and the port there still taking the item), it's routed
again from where it is, to its taker if that still takes it or the first
other one that does and has room, or waits. A taker whose chunk isn't
loaded, or is out of the simulation's reach, still holds while its face
is joined, until an item gets there and can't go in. An item that leaves
a tube carries how far it got into the tick over to the next, and to the
item that next leaves into the tube it freed, so a line keeps its tubes'
rate exactly. Designer's decisions: an item in a broken tube falls out
as a dropped item there; a frozen network holds its items in place.
Since conduits in unloaded chunks stay on their networks (#421), items
don't go into a tube whose chunk isn't loaded: they wait at the edge, so
every item is in a loaded chunk, saved with it as a chunk entity (kind
`carried`: item, tube, where it came from, how far along and where it's
going; its path is worked out again) and despawned when it unloads. The
network state holds no items: rerouting covers merges and splits, and
the items are entities wherever their network goes. A machine broken
drops what its slots held (#307's change), so nothing is lost there
either.

An item with nowhere to go, and a network with nothing it can send, look
again only when something that may help has changed: the networks or the
ports on them, which chunks are loaded or frozen, a slot on that network
(`network::item::changes`), an item another network had on its way to a
machine they share, or, for a network, the items in its tubes. Whatever
else comes to decide where items go must be counted there too, or they'd
wait for good. Measured with `measure_item_networks` (a dev
build, M-series Mac, load about 15), a network tick on one network of
200 chests of nine kinds of item that 200 furnaces don't take went from
4.1 ms to 0.02 ms, or 0.15 ms while one of the furnaces works; one of
500 full tubes backed up from a full chest went from 1.5 ms to 0.11 ms.

**What's wrong with it.** An entity per item, replicated as snapshots,
is fine at the numbers we expect (a tube holds one), but a big factory
with thousands of items moving would want instanced meshes and items
sent as positions along tube segments, not poses. Items never pass
through an unloaded stretch between two loaded areas: they wait at the
edge. Paths are by tube count, not time (a fast tube counts as a slow
one), and an item rerouted picks the first taker that takes it, not the
nearest. An item with nowhere to go stops where it is, and nothing gets
past it (only items both on their way swap), so one whose machine was
removed can hold up a line it shares until it's given somewhere to go or
its tube is broken. A taker's room is counted by item, as if each item
on its way were already there, so a slot group with room for a stack of
what's coming and none of anything else is right but a mixed one may
turn away an item a slot could still take. The speed of a tube is its
`throughput`, so a tube's rate and speed can't be set apart. Two items
waiting for each other's tubes pass, but three or more waiting round a
loop of tubes, each for the next's, jam: a saturated ring can lock up
(it took a contrived setup to fill one).

**What should replace it.** Rotating a whole cycle of waiting items at
once, as the pair swap does two; instanced drawing and segment-based
sync if item counts grow; paths weighed by time and queueing; items passing
through unloaded stretches as a count kept on the network, with the
chunks' saved items.

## Fluid networks are one shared tank of one fluid, and pumps are stats (2026-11-26)

**Context.** The fluid solver (#113) moves fluid between machines on
pipe networks, and pumps and outlets join them to the world's fluid. The
issue left open whether a network holds one fluid, what pipes too cool
for a fluid do, and how a tank shows how full it is.

**Decision.** A network is one shared tank (`FluidNet`), as big as its
pipes' capacities together, with no pressure or flow along the pipes, as
Factorio 2.0 does. Each network tick (20 Hz, as energy's), outputs give
to it, inputs take from it, and stores make up the difference (give when
inputs go short, take what's left otherwise); what goes in and what
comes out are each limited by the slowest pipe's throughput. Inputs that
want more than that between them get equal shares (units that don't
divide go round in turn, by a count that isn't saved), so where an
outlet stands doesn't decide what it gets (but in pipes holding two
fluids, see below, where they're served in order). **One fluid per network**: it
takes in only the fluid it holds. Networks can't be kept from joining
(the connection properties know nothing of what's inside), so two
holding different fluids that join hold both, take nothing in and only
give out, first fluid first, until one is used up. That matches the
world today, where two fluids that meet just stop (#85 is still open);
if #85 makes them react, a mixed network could react the same way.
**Temperature**: a fluid's `temperature` and a pipe's `max_temperature`
(from its metal, #106), in kelvin; a network takes in no fluid hotter
than its coolest pipe, but keeps what it holds if a cooler pipe joins it
later. **Pumps and outlets** are machines with a `pump` or `outlet`,
each naming its rate and tank, working on the voxel their `facing`
property names. A pump reaches through the fluid and air in front of it
(its `reach`, 8 blocks unless it says, not upward), so it drains the
film a pond leaves on its bed, which flow never brings to it. **Tanks**
show how full they are through a machine's `gauge`, which names the tank
and the `level` (and `fluid`) properties the engine sets from it, so the
block draws it with ordinary variants and textures. The `fluid` property
lists its fluids, by tag, rather than taking any that comes: each is a
state of the block, chosen as the game loads, so a mod's fluid joins
with its tag, and a tank of 5 levels has room for some 800 fluids under
the most states a block may have. A fluid with a tag but no material to
color it by is left out, and reported on its own file, so one mod can't
break another's tank.

**What's wrong with it.** Throughput ignores distance: a long thin pipe
carries as much as a short one, and fluid crosses a network in a tick.
Stores drain the pipes every tick, so pipes hold fluid only on the way
through. Marking pumps and gauges by stat and property names is
convention, not schema. A pump can drink from a whole sea, one voxel at
a time, waking flow across it (no reservoir, #96).

**What should replace it.** Throughput falling with distance from the
source, if networks feel too instant. Pump and outlet as a `machine`
field, or scripts (#118, #122), once machines have behaviour in data. A
pump drawing from a settled body's level as a reservoir (#96).

## Pipe contents are written into block entities just before their chunk is saved (2026-11-26)

**Context.** #111 left what conduits held to the solvers: an unloading
chunk's conduits are handed to the solver as lost (`removed`). Fluid in
pipes must survive unloading, quitting and breaking pipes.

**Decision.** A network's fluid lives in its `FluidNet`, not per pipe,
and every conduit now has a block entity (as the wrench will need). Just
before chunks are saved, streaming says which (`ChunksSaving`: those
unloading, and whether an autosave or exit saves the loaded ones), and
systems in `BeforeChunkSave` write into block entities: each unloading
pipe gets its exact share of its network by volume (`PipeFluid`, saved
as `pipe`), taken out of the network; on an autosave or exit every pipe
gets a copy of its share, which the network keeps. A pipe loaded with
fluid gives it back to its network, once that's known, and is emptied.
A broken pipe takes its share out before the network splits and pours it
into its voxel. So a split never has anything to lose, and the solver's
`split` ignores `removed`. A share written as a copy is harmless: a
loaded pipe gives back only what it was loaded with.

**What's wrong with it.** Fluid moves between pipes of the same network
as a chunk unloads and loads (it's shared out by volume, not kept where
it was), which is invisible now there's no pressure. A crash between
autosaves loses what went into networks since the last one, as it does
any edit. Writing every pipe's share on an autosave costs a pass over
every fluid pipe loaded (only changed ones are rewritten). A pipe broken
where a block takes its place, or holding a second fluid, loses that
fluid (counted in `FluidNetworkStats::lost`).

**What should replace it.** Done for unloading by #127: networks
remember their conduits in unloaded chunks and keep their whole pool,
and the copies in block entities are only a fallback for pipes the
networks' file doesn't list. Energy
and items in transit (#112, #120) can use `BeforeChunkSave` the same
way.

## Machine screens are laid out from the definition, and inputs take only what a recipe takes (2026-11-26)

**Context.** Using a machine (#119) opens a screen showing its slots,
tanks, energy and recipe progress, and the player moves items in and
out. Mods' machines need one without writing UI, and later layers add
other things right click does on a block (the wrench, #121; scripted
blocks' `on_use`, #122).

**Decision.** The screen is generated from the `machine` definition: a
row of slot groups (a recipe machine's inputs, its progress bar and
status, then its outputs and the rest), a vertical bar per tank in its
fluid's fog color and one for energy, each under its capitalised name,
and the player's inventory list beside it, as in the inventory screen, in
the frame both share (2026-12-25, #631).
The player's items go into a recipe machine's **input groups, but only
items one of its type's recipes takes** (`Content::slot_group_takes`, the
rule tubes follow too, #120), or any group of another machine; any slot
gives its items back. Taking anything, as the screen first did, let a
player or a tube put glass into a furnace, where it sat for good: two
furnaces chained on a tube line jammed, the second full of the first's
glass. *Provisional, for the user to confirm*: the same rule for hands
and tubes is the conservative pick; the other way is letting hands put
anything in (a player can take it back out) and holding only tubes to
it. Clicks work as in the inventory (one,
all with Shift, half with right click), and an inventory entry dragged
onto the machine moves them all; dropped on a slot, they go into that
slot's group first, so a group no recipe names (one a script reads) can
be filled by hand (any group but a recipe machine's outputs;
provisional, for the user to confirm: the other way is a filter in the
definition saying which groups hands fill). Fluid shows in litres (a
block of fluid is a cubic metre). Using a block is a right click, handled
in a step of its use (`use_action::UseStep::Screen`) before placing,
which claims the use so nothing is placed; **Shift with right click
places** against a machine instead.
Only machines with slots, tanks or recipes have a screen: one with just
an energy buffer (a powered lamp, a battery) would show a single bar, and
taking right click from it would make placing against it need Shift, so
it has none (provisional, for the user to confirm; a battery's charge
shows in the headless `network` command for now, a tooltip later).
The screen closes when the machine's block entity goes (broken,
replaced, or its chunk unloaded). A slot group of more than eight rows
(a slot group can have up to 256 slots) scrolls, eight rows tall, so it
fits in the frame, which is the same size for every machine (2026-12-25).

**What's wrong with it.** An input takes an item if any recipe of the
machine's type takes it, even one this machine can't run, or one whose
other inputs aren't there, so a furnace can still hold something it
never starts on. Machines without recipes take anything in every group.
Dragging between a machine and the pack or hotbar moves the carried
stack, half with the right button. A hotbar shortcut stays bound when
putting items in, even on a refused transfer. Dragging out onto the bar
also binds the item. Dragging between groups on one machine moves all
or half directly, even with a full pack. Only the chosen group can take
the items and output-only groups refuse them. Number keys don't bind
machine slots. Fluid and energy
can't be moved by hand (no buckets or batteries in slots). One generated
row is fine for a few groups but doesn't suit a machine with many (it
wraps onto more lines, and scrolls once those don't fit), and a mod
can't lay one out itself. Other mods' "use"
actions and the screen compete for the same click with no priority
beyond system order.

**What should replace it.** Slot filters in the definition, for
machines without recipes and for inputs narrower than their recipes;
number keys on machine slots; item containers of fluid and energy;
optional UI layouts in mod files (or from scripts, #118) that map onto
the same widgets; and a single "use" event with a priority order once
the wrench and block scripts need it.

**When to revisit.** With the wrench (#121) and block scripts (#122),
when mods add machines with many slot groups, or when fluid containers
arrive.

## Recipes take their inputs when they start, and stop rather than slow down (2026-11-26)

**Context.** Recipe machines (#115) turn what's in their slots and tanks
into other things over time, using energy, and generators turn fuel into
energy. Whatever fills them (a player through a screen, #119; tubes,
#120; pipes, #113; scripts, #118) must work the same, and their state
must save with the chunk.

**Decision.** Recipes are data (`recipes/<name>.json5`), each with
plain `tags` that machines name in `machine.recipes` (originally a
single `type`; see "Recipes are tagged, and the player crafts the
`hand` ones" above): tags aren't namespaced, so any mod's recipes run in
any machine with the tag. A
recipe with `materials` is baked once per combination, and combinations
naming something that isn't there are skipped (so coal, an ore with no
ingot, makes no smelting recipe). A machine tries its type's recipes in
load order on each network tick (20 Hz) and starts the first whose
inputs it holds, whose outputs would fit right now, and whose first tick
it can pay for; it **takes the inputs when it starts**, so a running
recipe can't be starved by something taking its input away, and the
progress part (`RecipeProgress`: recipe id and ticks done) is all that
needs saving. Energy is drawn (or, for a generator, made) a tick's exact
share at a time from the machine's own buffer, so a recipe uses exactly
its energy; without it, or without room, the machine **waits** where it
is rather than running slower. It stays active (lit) while it holds a
recipe and waits for room or fuel, but goes dark while it waits for power,
the designer's call: a dark machine is one to go and power. Only a
machine whose buffer has a `max_in` does, so fuel furnaces and generators
stay as they were (a full generator feeding a small load runs one tick in
fifty, and would blink). So that some power doesn't make it blink either,
it counts up on ticks it runs and down on those it waits, and changes at
10 either way, half a second (`STEADY_TICKS` in
`crates/defaria_server/src/machine/lit.rs`, an engine constant until a
mod needs another): lit on at least half its power, dark on less, though
it still works then, slowly. Machines with `use` (powered lamps) go by
the same count. Outputs go in
when every tick has run, or it waits until they fit. Generators are
recipe machines with an `{ energy }` output, so energy enters the world
at them; the base game's combustion generator burns logs, planks, coal
ore (rock and all, as breaking ore gives the stone item) and lava. The
headless `put` command fills slots and tanks, a fluid going to a tank
and anything else to a slot group when a machine has both by one name.

**What's wrong with it.** Taken inputs are lost if the machine is
broken mid-recipe (as everything in a machine is, for now) or the recipe
disappears from the mods. A machine waiting for room looks the same as
one working: a furnace whose output is full stays lit until it's emptied. Outputs are checked against
the slots at the start and again at the end, so something filling the
output meanwhile leaves the finished recipe waiting. The first recipe
that fits wins, so two recipes with overlapping inputs depend on load
order. Progress changes every tick, so a running machine's chunk is
saved again every frame it's marked edited. Coal ore burning as a block
of stone is a stand-in for a coal item. Recipes have no chances, tools
that aren't used up, or by-products that are optional.

**What should replace it.** Recipe machines that run at a fraction of
their speed on a fraction of their power (with the screen showing it),
dropping their held inputs when broken, a coal item from coal ore, and a
priority or explicit selection (a recipe picked on the machine's screen)
where inputs overlap. Save progress less often than every tick if it
shows up in saving.

**When to revisit.** With machine screens (#119), with item networks
(#120) feeding machines faster than they run, and when mods add
overlapping recipes.

## Power is one pool per network, capped by its weakest wire, in joules and watts (2026-11-26)

Since 2027-01-01 each wire caps only what goes through it: see "Automation"
at the top.

**Context.** Before the energy solver (#112), the spike (#110) had to
decide how much electrical detail the game has: one pool per network,
per-path limits (a max-flow solve), voltage tiers (GregTech,
IndustrialCraft), or loss over distance; what an overloaded wire does;
the units; and the network tick rate.

**Decision.** One pool per network, as the issue recommended. Each
network tick, producers offer (up to their `max_out` and what they
hold), consumers ask (up to their `max_in` and their room), and storage
does both: consumers are served from producers first, then from storage;
what producers have left charges storage (`balance` in
`crates/defaria_server/src/network/energy.rs`). What consumers *need* to run this tick (their
`use`, and an `EnergyNeed` set by whatever runs them: a recipe's share
of its energy), less what its buffer already holds, is served first;
only what's left tops their buffers up, in proportion to the room each
has. A machine that can pay for its tick from its buffer needs nothing,
so one that can't run on its own is served before it, rather than power
going into a furnace holding 5 kJ while an empty one never starts. In a
shortage the needs are served
whole, the one needing least first, until the power runs out
(`serve_smallest_first`): some machines run and the rest wait, dark.
Shared in proportion to what each asked, as the solver first did, a
long line of lamps (20 W) beside furnaces (500 W) on a 1000 W wire got
under a joule a tick each, which rounds to nothing, so every lamp went
dark and the furnaces ran in bursts: a network using all its power
looked dead. Served whole by what each asked rather than what each
needed, as it did next, a machine filling its buffer took the power one
that was working needed: two electric furnaces (#115, 500 W recipes) on
a 1000 W generator, one asking its `max_in` of 1000 W to fill a 10 kJ
buffer, left the other waiting about 20 seconds, then dropping out
between recipes. *Provisional, for the user to decide*: needs first,
served whole and smallest first, then top-ups shared, is the
conservative pick; the other ways are keeping it all proportional (with
fractions carried over ticks so small loads aren't rounded away),
capping a recipe machine's demand at its recipe's rate plus a little
headroom, or a priority set per machine. Everything moved on a network in a tick is
capped by its *throughput*, its weakest conduit's: one iron wire (680 W
in the base game) limits a copper network (4000 W) everywhere. An
overloaded wire caps throughput; nothing burns out. No voltage tiers and
no loss over distance.

Units are **joules and watts**, with game-scaled numbers rather than
realistic ones (as Factorio does): #114's integer energy units are
joules and its per-second rates watts, so nothing changed but the
names. Real names give screens (#119) prefixes for free (kJ, MW) and
need no explaining, and nobody minds that a lamp is 20 W and a battery
holds 100 kJ. Energy is held only in machines' buffers: wires hold none
(capacity 0), so merging and splitting moves no energy and a chunk
unloading takes none with it.

The network tick is fixed at **20 Hz** (`TICKS_PER_SECOND`, in
`crates/defaria_server/src/network/tick.rs`), counted out of `FixedUpdate`'s time by the
network clock (`NetworkClock`), which every solver runs on, fluid and
item networks included. A rate per second is split into whole joules per tick that
add up to exactly that rate over each second (`per_tick`). Energy enters
the world only at machines with `generate` (the creative generator) and
leaves only at machines with `use` (the powered lamp), which are active
exactly while their buffer pays for the tick. A machine on two networks
keeps to its rates over both.

**What's wrong with it.** A thin wire is a bottleneck for the whole
network, not where it is, so a network that's one long copper trunk and
one iron spur is limited to 680 W everywhere. Wires have nothing to do
with distance or layout, so where generators go doesn't matter. Batteries
on one network don't even out between themselves, and a battery between
two networks passes energy through in one tick. In a shortage the
smallest machines always win, whatever matters more to the player, and
which of equal ones run goes by position; the one the power runs out on
gets part of its demand (it doesn't blink: see `machine/lit.rs`).
`use` is all or
nothing: a machine can't run slower on less power. Every buffer that
changes is saved again on that frame (the block entities' way), and the
throughputs are worked out again for every energy network on any frame a
conduit changes. The powered lamp's item icon is drawn from its default,
unlit state, so in the inventory it looks like grey stone; an item can
only swap that for a flat `texture`, not a lit 3D block (deferred: a way
for a block's item to name the state its icon shows).

**What should replace it.** If players want to plan wiring: per-path
limits (a max-flow solve when the network changes, cached), then loss
over distance from `conductivity`. Voltage tiers only if the game grows
into big tiered machines, with burning out as a choice per network kind.
Recipes (#115) that slow down rather than stop.

**When to revisit.** When players build networks big enough that one
thin wire is a surprise even though looking at the line says which it is,
or when power shows in frame times.

## Machine slots limit both count and weight (2026-12-25)

The player carries items by weight. Machines keep named input, fuel and
output groups, so recipes, tubes and scripts can address them separately.
The furnace playtest settled how much fits in each slot (#656).

Each slot holds up to 100 of a kind and up to 100 weight. The group's
`size` overrides both limits. Unique and oversized items take one slot each.
Changing a limit leaves existing stacks intact, even above the limit.

Storage is different: see the next one.

## Crates are limited by weight alone (2026-12-27)

**Context.** A crate had nine slots, so ten odd items filled it with most
of its weight to spare. The player's own inventory has no slots, only a
weight, and playtesting asked for crates to work the same way.

**Decision.** A slot group may have a `max_weight` in place of a `count`
and `size`. It holds any kinds up to that weight, one slot a kind (a unique
or loaded item has one of its own), and its slots are added as they're
needed. Taking a slot's items leaves it empty until something else goes in,
so that another player's click, or an item on its way out by a tube, still
finds what it named by its slot; the empty ones at the end go. The screen
shows them sorted and without gaps, in rows that scroll, and keeps them
where they are while the pointer's over them or something's dragged out of
them. The base game's crate holds
900, what its nine slots of 100 did, and one saved with slots loads with
everything it had.

Recipes and fuel go by slots (which are free, and what's in each), so the
groups they use can't have a `max_weight`, and machines keep their slots.

**The shortcut.** A group holds at most 1,000 kinds (`MAX_KINDS`), so that
no crate gets too big to send to whoever has it open, to save, or for a
tube to look through. Nothing tells the player that's why no more goes in,
and all of an open crate is sent again when anything in it changes: a
client too slow to keep up with one of so many kinds, changing all the
time, could be dropped for the messages waiting for it.

**What should replace it.** Sending only the slots that changed.

**When to revisit.** If anyone fills a crate with that many kinds, or open
crates show in what a server sends.

## Machine ports are worked out from the state, and indexed whole (2026-11-26)

**Context.** Machine definitions (#114) give each block state ports
(faces, network kind, role), an energy buffer, tanks and slot groups.
Solvers (#112, #113, #120) need, for each network, its machine ports and
their roles, cheaply, every tick.

**Decision.** Ports are baked per block state (`Content::machine`), faces
turned by the state's `rotate` and the relative ones resolved from its
`facing` property. `Content::has_port` reads them, so `Content::accepts`
(and so connection properties and networks) join conduits to port faces
only. The `Ports` and `MachineActive` block entity parts aren't saved:
they're made from the voxel's state when the block entity is (parts can
now say `SAVED = false`), and follow the state when it changes. Stored
energy, tanks and slots are saved; their sizes come from the state. The
index of each network's machine ports (`MachinePorts`) is rebuilt whole,
in `Update`, on frames when the networks or block entities change,
reading each network's port faces and the block there. Energy is counted
in whole integer units, rates per second, with no physical meaning yet
(#110 decides the units). A machine with a `facing` faces whoever
places it (`place: { from: "look", values: { north: "south", ... } }`),
so you see its front as you place it. *Provisional, for
the user to confirm*: the other way, facing the way you look, aims a
pump or an outlet at what you're looking at, but shows you every
machine's back.

**What's wrong with it.** Rebuilding the index costs time in proportion
to every port in the loaded world on any frame a conduit or block
entity changes (mining a block anywhere counts). It's small (a lookup per
port) at the scale of a few thousand ports. A machine's ports may
differ between its states (active and idle, or turned by a script's
`set_state`): since #122 a property update that changes what a voxel
offers its sides rechecks its neighbours' connections
(`around_updates`), so conduits follow. A machine facing up or down
takes west as its left.

**What should replace it.** Update the index per network from
`NetworkChanged` and the voxels that changed, once worlds have many
machines.

## Networks follow connection properties, live only in loaded chunks, and split by search (2026-11-26)

**Context.** Conduits (wires, pipes, tubes) form networks (#111) that
the solvers (#112 energy, #113 fluid, #120 items) run. The networks
must stay right as blocks change and chunks load and unload, and what a
network holds (fluid, energy, items) mustn't be made or lost as it
merges and splits.

**Decision.** A conduit is a block with a `conduit` (network kind,
optional group, capacity and throughput as attributes). Its connection
rule is derived from it (`connections: true`): two conduits join when
they're on the same kind and group, decided in `Content::accepts`, with
`Content::has_port` deciding machine ports (filled in by #114). The
`network` module doesn't decide joins itself: a conduit's six edges are
read from its connection properties (joined to a conduit joined back is
a link; joined into an unloaded chunk is open; joined to anything else is
a port), so anything that changes the sides, like a wrench (#121),
changes the networks. `Networks` (a resource) is updated in `Update`
after the connection properties, for the voxels around every edit and
property update and for chunks that load or unload. A new link merges
the two networks, smaller into larger. A lost link or conduit starts a
search from each conduit that lost a link, all in step; a search that
runs dry without meeting another is a separate part and moves to a new
network, and the last search left keeps the id unexplored. A network
with an open face is frozen. Networks are rebuilt from chunks as they
load; nothing is saved. Solvers keep per-network state in a
`NetworkMap<T>`, which applies the `NetworkChanged` messages (merged;
split into parts with each part's share, plus the share of the conduits
lost) right after the networks update; `divide_by_share` divides whole
units exactly, by capacity (or by count where nothing has capacity).

**What's wrong with it.** Breaking the middle of a long line searches
both halves: about 2 ms for a 20,000-pipe line (measured in a test
build), which is fine for anything a player builds by hand but grows
with the network. A whole chunk unloading moves each conduit in it
separately. When a chunk unloads, what its conduits held is handed to
the solvers as the lost share (`removed`), and nothing keeps it for when
the chunk loads again, so a solver that holds amounts in conduits must
save them itself (in block entities, #109) or accept the loss; frozen
networks keep their own share. Every network a new conduit makes is
merged at once, so loading a chunk full of conduits makes and merges a
network per conduit (about 1 µs each). Ports are any joined face that
isn't a link, with nothing about what the machine does there. A
conduit's item icon is drawn from its default state, joined nowhere, so
it's only the core: a wire's is a dot, a pipe's and a tube's a grey
cube. Deferred: an icon state per item (a straight run, say), or icons
drawn from the item's own model.

What a network's conduits allow (`NetworkLimits`: its throughput, its
slowest conduits and its `max_temperature`) is worked out once for all
three solvers. But any change to the networks has it, and the index of
machine ports (`index_ports`, #114), worked out again for every network,
however few changed: a lookup per conduit or port in the loaded world per
change. Deferred: a set of the networks each change touched (from its
`NetworkChanged` messages and the voxels it changed), so each refresh
redoes only those. Systems that read voxels by position each have their
own lookup from a position to its chunk's voxel. Deferred too: one shared.

**What should replace it.** If searches get slow, keep a spanning
forest (a dynamic connectivity structure) so most breaks are found
without a search, or spread a search over frames with the network frozen
meanwhile. Networks now remember their conduits in unloaded chunks
(#127): an unloading chunk changes nothing, and the open face (and a
frozen network) is only where a conduit joins a chunk that isn't
known. Ports get roles and rates from machine definitions (#114).

**When to revisit.** When the solvers land (#112, #113, #120), if a
break or a chunk load shows in frame times, and with #123.

## Connections are block states, matched by rule name (2026-11-26)

**Context.** Pipes and wires join whatever is next to them that they can
connect to (#108), without the player choosing. Network kinds and conduit
groups (#111), machine ports (#114) and a wrench that blocks a face
(#121) build on it.

**Decision.** A `connections` property becomes six boolean properties,
so a joined side is part of the block state, stored in the chunk and
saved with it like any other property, and drawn by multipart models.
The engine derives them: `Content::connected` sets each side from
`Content::accepts`, the one check of whether the neighbour takes the
rule on the facing side, which for now is "it's a block with the same
rule name", on any side. The `connections` plugin runs it for the
voxels around every `VoxelChanged` and for connecting blocks in chunks
that just loaded and the faces of their neighbours, in `Update` after
edits and before remeshing, so a placed pipe is drawn joined on the same
frame. A side facing an unloaded chunk keeps its value, so unloading
changes nothing and loading catches up. Updates go through
`Voxels::update` and send `PropertiesUpdated`, not `VoxelChanged`: they
don't wake fluid, keep any fluid in the voxel, aren't edits to mining
(which now compares blocks, not states), and don't cascade, because a
neighbour's sides depend on which block is next to it, not on that
block's sides. Light relights them only if the two states differ for
light, and the chunk is saved with them.

**What's wrong with it.** Every combination of sides is a separate
state, 64 per combination of the block's other properties. Rules match
by exact name, and every face of a block accepts its rule, so a machine
can't take a pipe on one face only and two kinds of pipe can't share a
network yet. Being derived from the world, the sides can't hold
anything the player chose: a face blocked by a wrench has to live
elsewhere (the block entity) and be read by `accepts`. A chunk saved
before its neighbour changed loads stale and is fixed a frame later.
Placing checks only the placed block's default state against the bodies
around it (`block_edit`), not the arms it grows once joined, nor the
arms its neighbours grow toward it: a pipe placed beside one the player
stands against can push an arm into the player. Deferred: checking the
joined state, and the neighbours' new states, before placing.

**What should replace it.** `accepts` grows into the conduit and port
rules: network kinds and groups (#111), ports accepting a rule on a
face (#114) and faces blocked in the block entity (#121), all in that
one function, so every caller agrees. If states run short, the sides
move out of the state into per-voxel data the mesher reads.

**When to revisit.** With #111, #114 and #121, or when the state limit
is hit.

## Multipart states are flattened at load, and parts don't cull each other (2026-11-26)

**Context.** Blocks have `parts` (#107): models added to a state where
their `when` matches, so a pipe is a core and an arm per joined side
rather than 64 hand-made models.

**Decision.** Each state is baked at load into one list of faces, one
list of collision boxes and one set of covered sides, the union of its
parts', so meshing, culling, light and physics read a state exactly as
before. The parts aren't thrown away: `State::parts` keeps each part's
model, rotation, covered sides and its ranges in those lists. A part's
`rotate` turns only that part; the block's (and its variants') `rotate`
turns only the block's own model. Parts in one voxel don't hide each
other's faces: a model meant to join another leaves out the faces it
would cover (the pipe arm has no face against the core). Every
combination is still a separate state, baked up front, so the six
connection properties of #108 cost 64 states per combination of a
block's other properties.

**What's wrong with it.** Faces that one part hides inside another are
drawn unless the model author leaves them out. A directional block with
parts must repeat its turn on every part. States multiply: a block with
many independent parts and a couple of material properties nears the
4096-state limit, and every state's faces are stored. The parts can only
come from the block's properties, not from data in the voxel, so a wire
and a pipe can't share one voxel and there's no Chisel & Bits-style
building from small pieces.

**What should replace it.** A voxel that holds several parts of its own
(per-voxel data, or a block entity, #109), meshed part by part with
culling between parts in the same voxel, and parts baked once per model
and rotation rather than per state. `State::parts` is the list that work
should start from.

**When to revisit.** When a wire and a pipe should share a voxel, when
the state limit is hit, or when small-part building starts.

## Material stats share one namespace, and their units are loose (2026-11-26)

**Context.** Materials have named stats (#106), which blocks and items
average into their own numbers with attributes: a wire's capacity from its
metal's `conductivity`, a pipe's throughput and the hottest fluid it
carries from its material's `throughput` and `max_temperature`.

**Decision.** Stat names aren't qualified with a mod id, unlike every
other reference: a mod's copper writes `conductivity` and works in the base
game's wires, with nothing to import. A mod's own stats are expected to
start with its id by convention. The base game's are relative numbers:
`conductivity` is 1 for copper, `throughput` 1 for iron, and only
`max_temperature` has a real unit (kelvin, roughly where each material
melts or chars; kelvin so no stat is ever below 0). A material without a
stat an attribute reads is an error unless the attribute gives a
`default`; a stat no material has at all is an error too, as it's most
likely misspelt. Blocks and items have `stats` of their own (per-state
numbers for systems and scripts to read), and an item takes the stats of
the block state it places under its own.

**What's wrong with it.** Two mods can pick the same stat name for
different things and nothing notices. Relative units mean what a
`conductivity` of 0.17 does is up to whatever reads it (#110, #112), so
the numbers may need rescaling once wires carry power. The "no material
has it" check depends on which mods are loaded, so a block reading a stat
only an optional mod's materials define fails without that mod. Variants
can't change stats.

**What should replace it.** Stats declared once (a `stats/<name>.json5`
with a unit, a default and a description), qualified like other ids, so
clashes are errors, a missing stat can fall back to the declared default,
and tools can show units. Real units for power once #110 decides them.

**When to revisit.** When a second mod defines stats, when #110 decides
power units, or when fluids get temperatures (#113).
## Block entities: kind is the block, saved forms kept as parts change (2026-11-26)

**Context.** Block entities (#109) hold per-voxel data beyond the block
state: machines' buffers (#114), a conduit's blocked faces (#121), scripts'
data (#118). Each needs a kind, saved with it, and a way for features to
add data and save it.

**Decision.** A block entity's kind is the id of the block that has it,
and a block has one when its definition has `block_entity`. Features add
*parts*: components implementing `BlockEntityPart` (`crates/defaria_core/src/block_entity.rs`),
registered with `register_block_entity_part`, each saved under a key as a
plain `Value` with its own version. The saved form of every part is
written to a `SavedParts` component whenever the part changes, rather than
read from the components when the chunk saves, because the streaming
systems that save chunks can't take a query over arbitrary components
next to their mutable resources (in Bevy 0.20 resources are components,
and `EntityRef` conflicts with them). Lifecycle follows `VoxelChanged`:
a different block removes the old one and makes a new one. The base game
has no block with a block entity yet; the tests use a test mod.

**What's wrong with it.** A part that changes every tick is re-serialised
every frame it changes, and its saved form is kept in memory twice. A part
changed after `BlockEntitySystems` on the frame the game exits isn't in
that save. Kinds can't be shared between blocks, and data for a block
that changes into another block (a furnace becoming a different furnace)
is lost.

**What should replace it.** Saving that reads parts directly when the
chunk is saved (an exclusive save step, or queries built for the
registered parts), so nothing is serialised until it's needed. Named kinds
separate from blocks if blocks ever need to hand data on to each other.

**When to revisit.** When machine simulation (#114, #112) shows up in
frame times, or when a feature needs data to survive a block swap.

## Mod scripts are Luau, run through mlua (2026-11-26)

**Context.** Mods need scripts for what data can't describe (#105).
The spike (#116) prototyped three runtimes outside the repo, each running
the same `on_tick` (read a machine's stored energy, give some, set a
state) for 1,000 machines, 200 ticks, release build, Apple M3 Max:

| | 1,000 `on_tick`s | per engine call | clean build added | binary added |
|---|---|---|---|---|
| Luau (mlua 0.12) | 0.38 ms mean, 0.41 worst | 35 ns | 14 s wall, 31 s CPU | ~2 MB |
| Rhai 1.27 | 0.95 ms mean, 2.4 worst | 94 ns | 13 s wall, 39 s CPU | ~4 MB |
| wasmtime 40 (hand-written WAT guest) | 0.03 ms mean | 4 ns | 36 s wall, 290 s CPU | ~9 MB |

Luau's figures are with the instruction-budget interrupt on and the
machine passed as userdata borrowed for the call (`Lua::scope`), as the
engine will; 'static userdata made once is 0.22 ms. At 20 Hz that's
under 1% of a core for 1,000 scripted machines. A Luau state with the
script and 1,000 userdata uses about 650 KiB. The runtime as built
(`crates/defaria_core/src/script/`: a scope and a budget per call, a globals table per
script, in a dev build) takes 0.58 ms mean and 1.0 ms worst for 1,000
calls of a hook that fills a tank.

**Decision.** Luau through `mlua` (`features = ["luau", "send"]`). It has
a sandbox built in (read-only globals and libraries), an interrupt for
budgets and a per-state memory limit; scripts reload by just loading the
new text; modders need no toolchain, and Lua is what game modders know.
Errors read well: `mods/m/scripts/broken.luau:3: Expected identifier when
parsing expression, got ')'`. Luau's C++ is compiled by `luau-src` once
(it's a dependency, so it never rebuilds Bevy) and linked statically,
so `cargo dist` still makes one binary: on macOS it needs only
`libc++`, which every Mac has (checked with `otool -L` on the
prototype), on Linux `libstdc++` like any C++ program, and on Windows
the MSVC runtime the Rust binary already uses. Each mod gets its own
Luau state (own globals, own memory cap) and each script its own
globals table within it. The runtime is `crates/defaria_core/src/script/` (the server's hooks
`crates/defaria_server/src/script/`); how it looks to
modders is `docs/scripting.md`.

Rhai is pure Rust but 2.5 times slower per tick and per call, with worse
worst cases, and few modders know it. Wasmtime is ten times faster than
Luau, but that's a hand-written WAT guest with no strings or tables; a
real guest pays for marshalling. It costs 290 s of CPU to build, 9 MB,
and every modder a compiler toolchain, and hot reloading means
rebuilding the module.

**What's wrong with it.** The budget counts Luau's interrupts (loop back
edges and calls), not instructions, so a step is a rough unit: a long
straight run of code with no loops or calls costs one step, and a
library call such as `string.rep` with a huge count can take far longer
than its one step. The rule is that what one does between two steps goes
with the size of what it's given or makes, which the memory cap holds.
The library functions that broke it cost steps for their work
(`script/library.luau`: searches, sorting, sparse `table.move`s, numbers
read from thousands of long texts), at rates measured with
`measure_searches`. A library function added to the sandbox, or a new
version of Luau, has to be checked against it. One case is known to get
past it: Luau finds a text it has already through a hash that anyone can
work out, so a script made to can build pieces of text whose hashes are
all the same, and a `string.split` into them (or a `string.unpack`) looks
through all of those so far for each. 97,000 took 11 s in a review's test
of Luau alone. It takes a mod that means harm. Luau's flag for a secret
in that table (`LuauSaltedInterningTable`) wouldn't stop it, as it mixes
the secret into the same hash, and charging a step a piece would make
splitting long text cost far more than it takes.

Each call also has a wall-clock limit (`ScriptSettings::time_limit`,
20 ms), read every 16 steps; it's a safety net, not deterministic, and
one library call between two reads can still overrun it (bounded by what
the memory cap lets it build).
Memory is capped per mod, not per script, so one
script can use up its mod's share. Determinism across platforms is
likely but unproven: Luau numbers are doubles and `math.sin` and friends
come from the platform's C library, which can differ in the last bit;
`math.random` is seeded the same everywhere. Each mod's state starts with
Luau's libraries (about 400 KiB), so a hundred scripted mods cost 40 MB.

**What should replace it.** If the server needs bit-identical results,
replace the transcendental math functions with Rust implementations. If
step counts turn out too coarse, charge the rest of the library steps
for the work they do too (`string.rep`, `table.clone` and the like), as
`library.luau` does for those that needed it. WASM stays an option
for heavy, performance-critical mods later, beside Luau rather than
instead of it.

**When to revisit.** With the server split (#50), if mods' scripts show
up in frame times, or if modders ask for another language.

## Inventories count items, limited by weight on a gameplay scale (2026-11-25, scale 2026-12-01)

**Context.** The inventory (#28) is limited by weight rather than slots
or stack sizes: there are no stacks to arrange, any number of an item fits
as long as the total weight does, and screens sort and filter what's
there. At first items weighed their real mass (a block of stone 2,600 kg)
and the player carried a provisional 10,000 tonnes; #87 decided the scale.

**Decision.** An `Inventory` (`crates/defaria_core/src/inventory/model.rs`) is a list of
entries, each an item state, its `ItemData` and a count, with an
optional weight limit. Equal entries merge; a `unique` item gets an
entry per copy. It's a component, so it lives on an entity: the player's
is on the player. The hotbar (`Hotbar`) names kinds of items, persisting
at 0 when they run out.

Weights are on a gameplay scale, unitless, not real masses (the
designer's call on #87): a block of wood or water 1, earth 1.5, stone 2,
metal and machines 3 or 4, a tool about 1 to 2, a stick 0.1. The range is
squeezed (gold isn't eight times stone) and small things weigh more than
their size would say, so carrying is about how many kinds and how much,
not about density. The player carries 500 (`max_weight` in
`players/human.json5`) in survival: about 250
stone, or a few kinds of block and their tools. Creative has no limit.
The limit is hard: what doesn't fit is refused (a mined block that won't
fit stays put; crafting's outputs and quest rewards go in whatever the
limit, as made things always have). The scale's table is in "Weight" in
`docs/modding.md`; the test mods follow it too.

**What's wrong with it.** The numbers (500, and each material's weight)
are a first pass, picked so a few kinds of building block and the tools
fit, not tuned against play. The Ribbon Pack's 150 more is a first guess
too.

**What should replace it.** Numbers tuned once there's a tier of content to
play through.

**When to revisit.** When playtests show carrying
too much or too little, or when a mod's content needs a different scale.

## Fluid flows downhill by stacks, and bodies level as one (2026-11-29)

**Context.** Flow used to give each lower neighbour an eighth of the
difference a step. Sideways that's diffusion: the time to fill grows
with the square of the distance, so a pond never filled a 40-long
channel, and a sea breached into a cut filled a few percent of it in 20
seconds. Keeping a body level as one reservoir (#202, closed) made it
instant through any opening, and missed small and stacked bodies. A
first version of this (#262, closed) gave links momentum, so a front ran
down a channel; but water then overshot, and keeping it off the shore
took rule after rule (a brim, columns counted as moving, stirred links,
a cap on climbing), and the user still saw it spill in play. This game
isn't a fluid simulator: water needs to fill what it should, stay where
it's put and serve machines, so momentum went.

**Decision.** Falling stays a voxel at a time. Sideways, flow works on
stacks (a column's run of one fluid resting on its floor, full but its
top) joined by links (openings: runs of cells open in both columns,
keyed by their bottom cell, so the same from either side), in
`crates/defaria_server/src/fluid/flow/stack.rs`. A link carries fluid
only downhill: a quarter of the difference a step (`SHARE`), at most the
fluid's `speed` times the wetted part of the opening (to `MAX_DEPTH`, 4
cells), and never more than its source has above the opening; a source
short of what its links take shares it by largest remainder. Nothing
overshoots, so nothing climbs a shore. Lips get at least a quarter of
what's above them, so films run off edges; a film doesn't spread onto
dry ground, but a film on the ground does onto a cell beside a drop (so
water runs down steps), while one lying on more of its fluid never does:
a pond a little over its brim holds the extra as a layer drawn as
nothing, and the user saw it run off into a hole dug a block from the
shore. Within a `ripple`, two stacks don't flow through their link.

Then each body a step touched levels as one
(`crates/defaria_server/src/fluid/flow/pool.rs`): the stacks joined
through openings with the fluid above where they meet on both sides
(above the higher of the two cells' blocks, so not through a slab whose
top is above both). The flat level they'd hold their fluid at is found
by bisection, and every column moves a share of the way to it a step (a
quarter of `speed` / `rate`, so 0.25 for water), in whole units, donors
giving at least a unit and receivers sharing by largest remainder, down
to the unit, so a body ends flat. A column is narrow if it isn't a
corner of any two by two square of the body's columns, and a run of
narrow columns is a gap if it's at most `SHORT` (3) long: gaps level
among themselves, and between a gap and the bodies it joins fluid goes
only through the links, so a one-wide gap in a wall pours (straight or
turning a corner), while a breach makes one body, and a longer narrow
run (a trench or tunnel, winding or widened here and there) levels with
what it joins. Telling a long tunnel between two ponds from a trench
was tried (a run joining two wide parts, each of at least nine columns,
was a gap), but every version cut some widened trench or moat into slow
tunnels. (Counting neighbours
along each axis instead cut winding trenches into gaps and made a gap
turning a corner wide.) A body of more than `REACH` (32,768) cells, each
column counting as at least two, levels a region of about that many at a
time, the nearest to where the step touched it, at most `MOST_A_STEP`
(one region's worth) of big bodies' regions a step; past it, bodies are
looked for only a short way (`SMALL`) and level if they fit and touch no
region taken already, while big ones wait, and the step starts from a
different place each time, so big regions take turns (counting small
bodies let a sea breach stop every pond elsewhere levelling; looking for
big ones in full past the limit made steps three times slower; and
always starting in one place let one busy opening into the sea keep a
basin at another from ever filling): cells, not columns, since a column costs as
much as it's deep, so a lake 100 across and 3 deep levels whole. If the
body is the world's sea (the planet's sea fluid, standing at the
planet's sea level just past the region, where it's undisturbed), its
group in the region (the one with the most columns where the sea
stands, or full to a ceiling below it) moves toward the sea's level, the
fluid to raise a column coming from the sea and what's poured in over it
going into it, both counted (`FluidStats::from_seas`, `into_seas`, and
the `fluids` report). The sea is finite (the user's choice): it keeps
what it gives and takes in (`fluid::SeaBalance`, saved in
`world.json5`), and its level moves by that spread over its planet's
`sea.area`, so fluid is never made or lost. (It was infinite first,
keeping its level; the user chose a finite sea.) A basin reached through a gap from it,
a lower body the region reaches into, and the gap level as bodies of
their own; a lake bigger than a region anywhere else (on a plateau) keeps
what it has. Working the sea's level out from the water was tried
first, and every way of doing it went wrong somewhere: a vote of the
region let a deck over the sea, or a lagoon dug beside it, set its
level; remembering levels let a lower body's spread into the sea, or a
higher one's (a lake joined to it, a deck's displaced water) raise the
whole ocean; and taking any big body as a sea made a lake on a plateau an
endless spring. Levelling a sea's regions while conserving left a basin
4 blocks deep with cliffs by a breach for minutes. A
column with open space beside its bottom, below its top, joined to a
column whose floor is two or more higher (the lake it fell from; a
lake's edge by a channel stands on the same bed) is a heap of fallen
fluid, not part of a body (but the sea's own group: a sea fills
what's below its level, so a cut dug below the sea's bed fills as fast
as the sea levels, where leaving the heaps out slowed a breach six
times): a pool joined to the lake a waterfall came from poured the lake
into the heap under it, which piled seven high over its basin's rim. A narrow run with a drop beside its
top (a wall's top) is a gap however long: what runs along it falls off
it. A big
body (over `SMALL`) found level or nearly, no more than `CALM_BUSY` (4)
of its columns more than an eighth of a block (or half a `film`) from its level (as when it only
feeds a leak, or a leak was just stopped, or a waterfall stirs the mound
where it lands, tens of units a column; judged by how far each is, its
move over the share, since judged by the move a slow fluid's body half a
block tilted counted as level and stayed so for half a minute; judged
by half a film, a waterfall's landing kept a water lake busy, at 1.7
times the cost), is left alone `CALM_STEPS` (8) steps (fewer for a
slower fluid, in proportion to how much of the way it moves a step: a
lava lake left alone as long as water stayed tilted eight times as long
as levelled every step, now twice)
with the stacks just past it, its stacks waiting (a share of its columns
instead let a lake filling a channel count as nearly level, and filled
it half as fast); each eighth step it's levelled again, a frame of
about 50 ms for a lake bigger than a region: a one-wide
leak from a lake or the sea touched it every step, and levelling all of
it each time cost as much as it's big (285 ms of flow a second for a
lake 60 across, now 117; `main`: 25). Found so again, with the columns
more than half as far off all in a patch `STIRRED_PATCH` (16) across
(a fall's mound, an outflow), the time it's left alone doubles, up to
`CALM_DOUBLINGS` (2) times (32 steps for water, 1.6 s); found with none
that far off, it keeps what it had (a stream's mound comes and goes); and
found with them spread, it starts over (a tilted body settling, whose
columns off are along its sides: doubling for any body found calm left a
slow fluid's tilt five times as long) (#273). Grid tuning tests
(`flow::tuning`), over 40 s, `main` then this: a lake 200 across draining
through a one-wide hole, 6.3 then 2.7 million columns levelling looked
at, 0.8 then 1.6 million cells stepped (the stacks round the hole step
while the lake waits), its cave filling as fast; a stream of a block a
second onto it, 3.7 then 1.3 million columns, 1.0 then 1.4 million cells,
the mound under it at most 0.11 of a block over the lake against 0.08;
through a hole ten wide, 7.2 then 5.4 million columns. Wall clock on a
loaded machine fell from 53 to 4 s and 38 to 2.5 s for the first two.
A channel off a lake fills exactly as fast, to nine tenths and to 99%.
(Letting a big body be calm with up to one in 256 of its columns busy,
as #273 suggested, slowed the last stretch of a channel off a lake 200
across, 99% full at 10.3 s against 5.6, and saved little more.) A
column rises at most `MOST_ROOM` (4) cells over its top in a step. Levelling writes only the column's own fluid and open
cells, and a column's room stops at fluid falling into it. A step spread over ticks whose cells change meanwhile (a film drying up)
makes its change on top of theirs, keeping both, and is dropped only if
it can't (a block placed, a chunk unloaded): dropping it for any change
starved a sea's breach, where some film always dried. Ties break by
position, not by the order cells were woken in, and `might_move` asks
whether a stack's body would level (once per body a chunk load), so a
loaded chunk wakes exactly what would move.

**What it does** (grid tests, water at speed 20, rate 20):

- A 40-long channel off a pond holds 276 of its 369 blocks at 2 s and
  settles by 3.5 s (`main`: 10 at 2 s, 66 at 40 s; #262: 60 at 2 s). A
  trench one wide fills about as fast as one two wide, winding or not.
- A lake 100 by 100, 2 deep, fills a 40×3 channel off it (237 blocks) by
  10 s: 48 at 2 s, 119 at 5 s.
- A basin fed through a gap five wide holds 1,295 blocks at 2 s and is
  level by 3 s; through a gap a block wide, 12 / 33 / 67 / 131 blocks at
  2 / 5 / 10 / 20 s.
- `sea-breach.txt` (headless, the same machine): the cut fills, 23,808
  blocks, in about 10 s and goes still (`main`: 1,251 blocks at 20 s);
  mean frame about 7 ms while it fills (`main`: 5 to 7), worst flow tick
  15 ms (`main`: 6 to 8 ms).
- A pond draining through a hole into a cave below never rises in the
  cave, and settles in 2 s.

Speed changes the channel and the wide gap but hardly the gap a block
wide (about 6 blocks a second), which the quarter of the difference a
step caps. Every shore, notch, pit,
shaft and slot probe that #262 spilled stays dry, and a fuzz of 6,000
random scenes (edits, budgets and step lengths) conserves fluid,
settles, and agrees with `might_move`.

**What's wrong with it.**
- **Big bodies cost CPU, not time.** A channel fills as fast off a lake
  200 across as off a pond 30 across (about 4.5 s for one 60 long; 5.6 s
  off one 4 deep, three regions big): what levelling sets inside a body
  wakes nothing, and one stack of each body that moved (the one it was
  found from and its deepest: the first may be a film that's gone) is
  carried to the next step to level it on, without being visited. Inside
  means no drop, open space or heap, and on each side, from its floor to
  its top, only walls and stacks of its group (or of the body past its
  region), with no fluid but those a cell higher beside it or above it,
  which might flow onto it once it's lower: a column of the group beside
  it isn't enough, since a slab can start another stack above it. A
  body left alone a few steps (calm) has its stacks carried the same way
  (visited, they planned their neighbours' stacks, which became stacks
  to carry in turn, and small regions kept each other calm for ever).
  The body past a region is levelled on only when the region's edge
  moved: two columns that stay apart, as under a bridge across a lake
  and beside it, had the regions either side wake each other for ever.
  (Waking every column levelling set filled the next step with the whole
  surface and a lake 130 across filled the channel in 16 s; waking each
  region's edge kept one 200 across and 4 deep at 10 s.) But levelling
  still looks at the whole body (up to a region) each step it moves: a
  lake 130 across feeding a channel costs about 1 s of flow over those
  5 s, in steps of 10 to 50 ms, against 0.1 s for the pond. A pond fills
  a channel a little slower than when links inside it ran too (4.7 s
  against 3.6). A body's search is spread over ticks
  (`pool::LevelJob`, at most `LEVEL_PER_VISIT` columns for each cell
  visit a tick's budget allows), and a step that's taken longer than its
  interval moves its bodies as far as that many steps would, so no frame
  carries a whole region's search: a lake 200 across draining through a
  hole in its bed has flow ticks of at most about 40 ms (130 when each
  region was searched in one tick) and costs half the flow it did. A
  body found before the job stopped for a later tick, any of whose
  columns changed meanwhile (its fluid, or its room: a slab put in it or
  over it), is left to level the next step. A levelling that comes later
  than a step's interval after the last moves as far as that many steps
  would (at most four). A channel
  off a lake 200 across fills in about 5 s, a tenth slower than off a
  pond. (Levelling big bodies only every other step halved the drain's
  cost too, but slowed that channel to 8 s.) A body bigger than a region settles a region at a time,
  each level within itself, so the fuzz (`flow::fuzz`, which levels bodies
  a region of a few cells at a time in half its scenes) checks only that
  those settle and keep their fluid. Making regions level toward the body
  past them, paid for from there, was tried and was slower.
- **The sea is one reservoir.** It's finite, but what it gives and takes
  in is kept as one number for the whole world (`SeaBalance`), not taken
  from the voxels near where it was drawn, and its level moves by it
  spread over `sea.area`: 4096 by 4096 columns, so a cut drawing 24,000
  blocks lowers it about a seven-hundredth of a block, and it takes
  millions to show. The sea in voxels isn't moved to its level as that
  moves: it stands anywhere between its level and the planet's
  (`SeaLevel::band`), where it was generated; only fluid below that rises
  (a cut fills to the sea's level now) and fluid above falls. Moving
  every loaded voxel of it to each new level was tried: the whole loaded
  ocean levelled region by region, what it gave moved the level again,
  and it never settled (ticks of 170 ms). So a cut drawing more than the
  sea's area holds a sixteenth of stands visibly lower than the sea
  beside it. A big lake walled off from the sea but standing at sea level
  counts as the sea (it trades with the reservoir, though nothing joins
  them), where one a block lower doesn't; telling them apart means
  searching for the sea itself.
- **Wide heaps.** A heap more than a column wide under a fall off a low
  cliff isn't all caught (only columns with open space beside their own
  bottom are), so a lake bigger than a region pouring off a whole edge
  piles about a block more there than it should.
- **Big shallow bodies cost.** A flooded field 200 across, levelling a
  region of 16,000 columns a step, has a worst flow tick of about 60 ms
  (`main`: 10), though it drains into a pit 25 times as fast.
- **One-wide gaps.** Their rate is set by `SHARE`, not `speed`: about 6
  blocks a second for water. Provisional, for the user to judge in play.
- **Gaps by shape.** Whether a column is part of a gap is decided by its
  neighbours and how long its run is, so a gap two wide levels with what
  it joins, and a one-wide tunnel through a wall four or more thick
  levels the two sides as one body, pouring 25 times faster than through
  a wall three thick. Provisional, for the user.
- **A layer on a body that isn't levelled.** Big bodies touched in many
  places level only as far as `MOST_A_STEP` cells a step, and which
  depends on which stacks were woken; for water that's a ripple's
  difference at most, for lava up to its `ripple`.
- **A busy area slows itself, a share at a time** (#274). When a fluid's
  active cells are more than its budget lets a step visit in its interval
  (`cells_per_tick` times the ticks a step has, over what a cell of its
  steps has cost lately), each area of 32 by 32 columns
  (`flow::AREA`) steps an even share of them, an area with fewer all of
  its own, and a busy area's other cells wait for the next step (which
  of them goes turns over). Before, every step took them all, so one
  busy area made every step longer and slowed every body of that fluid.
  A pond's channel (3 wide, 40 long) fills to nine tenths in 3.2 s
  alone; beside a lake 200 across draining into a cave through a hole
  10, 30 or 50 wide (8,000 to 30,000 cells active), it took 4.8, 8.3
  and 11.3 s, and now 4.6, 5.5 and 5.3 s; beside water falling down a
  shaft 20 across, on a budget of 512, 23 s against 1.6, now 2.2
  (`flow::tuning::a_busy_lake_elsewhere_and_a_ponds_channel`,
  `a_busy_area_doesnt_slow_a_pond_elsewhere`). The draining lake's cave
  fills as fast, and a sea breach (about 1,850 cells active) never
  reaches the share. What was left, the 1.5 times or so: a step's bodies
  all levelled before any of its changes were made, so a busy area's
  levelling (a lake's region searched over a tick or two, a cave filling)
  still delayed the rest (#383, next); and the share is by cells, not by
  what each area's links look at.
- **A big body's search goes on apart from its step** (#383). When a
  tick's levelling budget runs out part way through looking for a body,
  the step finishes with everything else it did (its cells' moves and
  the bodies levelled so far), the bodies it was yet to start from wait
  for the next step, and that one body's search is carried on its own
  (`flow::Carried`), with the levelling budget the steps leave, moving
  the body once it's found, if every column is still as found (as a
  search stopped for a later tick checks). Meanwhile the cells and the
  bodies starting in the areas it has looked through wait, as the whole
  step used to, and other searches leave its columns alone. The pond's
  channel beside the lake now fills in 3.6, 4.3 and 4.1 s (holes 10, 30
  and 50 across, the cave 40 below; 3.2 alone), and the cave holds as
  much or more at 10 s (1,403, 3,261 and 1,986 blocks, against 1,370,
  1,956 and 1,112). Handing a body off as soon as it outgrew `SMALL`,
  rather than when the budget ran out, filled the channel as fast as
  alone but starved the cave (930, 956 and 225 blocks): so many lake
  regions were carried that the hole's areas mostly waited. What's left
  of the slowdown: a body after a big one in a step's order levels a step
  later, and a search's columns changed at its areas' edges meanwhile
  drop that levelling for a later one.
- **Spills spread thin.** Water on flat ground spreads until it's a
  `film` thick (a sixteenth of a block for water) and stops: a tank of
  400 blocks emptied onto a yard 61 across covers all of it, and a
  waterfall off a lake floods the ground below. `main` left a round
  puddle, its diffusion stalling at ripple-sized slopes. A thicker film
  keeps spills tighter. Provisional, for the user.
- **Thin sheets ooze.** A sheet of lava thinner than its `film` on a
  ledge runs over the edge at a quarter of what's above the lip a step,
  and stays active for a minute or so as it thins.
- **Jumps.** A column's drawn height moves a sixteenth at a time as it
  levels; nothing smooths it between steps.

## Fluid on a full voxel of itself is drawn at its nearest height (2026-11-29)

**Context.** Any fluid is drawn at least a sixteenth high, so a few units
show. With flow by stacks (#258), a bucket poured onto a pond spreads over
it a few units a column, and those columns were drawn a sixteenth above
the rest: a raised patch, looking like a separate layer and like more
water than was poured.

**Decision.** Fluid lying on a full voxel of its own fluid, both with a
whole block's room, is drawn at its nearest height, 0 for a sliver
(`sticky_nearest`, holding a height while within six tenths of a step,
so it doesn't blink). The server works it out when a voxel's fluid is
set (`Voxels::change_fluid` redraws the voxel and the one above it, which
now lies on something else), across chunk borders, and so does setting
a block (`Voxels::set`). A chunk loaded from a save redraws what lies on
its own fluid within it, and on loading, the server redraws its bottom
layer and the bottom layer of the chunk above (`redraw_loaded_faces`).
Fluid that has just arrived, or just loaded, or whose voxel below has
just become (or stopped being) a full voxel of it, is drawn at its
nearest height outright, with nothing earlier to stick to. Chunks go to
clients whole, drawn heights included, so the client draws the same.
Meshing and swimming read the drawn height, so a sliver drawn at 0 is
the surface of the voxel under it for both.

**What's wrong with it.** A layer of fluid on its own fluid, drawn as
nothing, is still there: a pond a little over its brim holds it, and a
bucket scooping where it lies may take a sliver.

## Placing a block pushes fluid aside, sideways first within a bounded reach (2026-11-26)

**Context.** A block placed into fluid used to delete the fluid in its
voxel: the one way, besides water meeting lava, that fluid disappeared
(spike #83). Building in water drained it, and filling a pond with dirt
lowered the water rather than raising it.

**Decision.** What a block takes the place of is pushed aside: the
amount that no longer fits (all of it for stone, half a block for a slab,
see `fluid_room`) is handed to flow on its next tick and put where
there's room (`flow::push_aside`), sideways wherever it can (the user's
call, after playing the first version, which went up whenever the four
voxels beside the block were full):

1. Sideways, on the block's level: the nearest voxels with room, found by
   searching outward from it through voxels of the same fluid (a voxel
   with room but none of it, or another fluid, ends that way). Voxels the
   same distance away share what's pushed. The search looks at no more
   than `PUSH_REACH` (64) voxels, about 20 steps along a one-wide
   channel, and fewer across open water.
2. Only what nothing within that reach has room for goes up the stack the
   block was placed in (#177): through the voxels of the fluid above it
   (and blocks placed into the same fluid the same frame, as a pillar
   set at once), at most `STACK_REACH` (64), to the stack's top, a stone
   dropped in a full glass pushing the water over the rim. At the top it
   goes sideways first, as in 1, on the top's level, then into the open
   voxel over it and sideways from there, so what a pillar set at once
   pushes up spreads rather than piling into one column; a stack capped
   by a block (the pillar's own, out of the water, or a ledge under
   water) climbs the stacks beside it instead, reached through the fluid
   on its level (and through the pillar's blocks, so a wide pillar's
   inner columns reach the pond around it), to the body's surface,
   `STACK_REACH` twice over in all. Only whole voxels are climbed
   through: a slab, even full of water, caps a stack (flow never moves
   fluid up through one), so a waterlogged slab roof holds what's under
   it. Never through a wall: a sealed room's water
   doesn't come out through its roof, even one changed the same frame
   (climbing through every block edited that frame let it), and none
   goes up into a slab over a full stack (only into voxels with a whole
   block's room). So a block costs a few searches of a bounded size and
   a climb. Levelling then
   spreads it over the body: a block placed deep in a pond raises its
   surface by what it took. Then the voxel below.
3. What none of those has room for (a full, sealed shaft, or a stack
   deeper than the reach) is deleted and counted
   (`FluidStats::deleted`), rather than the block being refused: placing
   a block never fails because of fluid.

It's pushed the frame the block is placed (`fluid::push_displaced_fluid`,
in `Update`), not on flow's next tick: blocks placed on the frames
between would otherwise stand in the way of the climb, so a pillar built
up through a pond a block a frame deleted the water of all but its first.

Flow spreads it from there over the steps after. So a block dropped into
a pond that isn't full raises the pond around it, with nothing piled on
top, and one dropped into a trench raises the trench. The bound keeps the
cost per block constant however big the body is, so placing many blocks
at once (a fill tool) costs a constant amount each. In play
(`scenarios/fluid-displacement.txt`): dirt dropped into a pond that isn't
full raises its surface evenly; dirt dropped into one full to the brim,
with no room on its level, raises it and runs out over the bank as a
film; blocks placed deep in a full, sealed pool delete their water; a
layer of 480 blocks placed across a deep pool at once doesn't change the
frame time.

Mining a block under water, or digging out a lake's floor, needed
nothing new: the voxel opens, the fluid above falls into it, and the
body levels, lowering its surface by what it took; a hole onto a cave
below drains the lake through it (`fluid::tests::
mining_under_water_lowers_the_surface`, `flow::tuning::a_big_lake_drains`).
`scenarios/pillar-in-a-lake.txt` builds a pillar up from a lake's floor:
the lake rises a quarter of a block, and none is deleted.

**What's wrong with it.** A stack deeper than `STACK_REACH` (or under a
ceiling, as in a flooded cave) has nowhere for a block's fluid, so it's
deleted, as everything below the top was before. What goes up a stack
lands at its top, beside the block, and levelling spreads it over the
body from there over the steps after, so for a moment there's a mound.

## A voxel's fluid is a layer beside its block, and room is one number (2026-11-26)

**Context.** A slab placed in a pond replaced the water in its voxel,
leaving a square hole in the surface (waterlogging, #75). A voxel held one
block, and a fluid was that block.

**Decision.** Each voxel holds a fluid, its kind and amount, in a layer
of its own next to its block state (`Chunk::fluid_at`), rather than a
"waterlogged" property on blocks: that would multiply every such block's
states by the number of fluids, flow would have to rewrite blocks to
move fluid, and it leaves no room for voxels made of parts (double slabs
#80, Chisel & Bits). A voxel of water is air with water in it. Blocks say
how much of their voxel fluid can share with them, `fluid_room` in the
mod format (a slab 0.5, a plant 1, a full block 0); flow sees that room
as the cell's capacity and compares levels by how high the fluid stands,
the block's share of the voxel counting as filled. Sloped tops
(`FluidTop`) count a voxel's fluid by how high it stands up the room its
block leaves, so a slab in a pond slopes and meets the water around it
like any voxel. The layer is a `ChunkArray`, so a chunk with no fluid,
or full of one (the sea), keeps one value; a mixed one keeps 4 bytes a
voxel. It's saved as a palette of fluids with an index per voxel (chunk
format 4).

**What's wrong with it.** Room is one number, not a shape: fluid in a
slab's voxel falls out of its bottom into the voxel below as if the slab
weren't there, and it's drawn standing on the slab whichever half the
slab is in. A chunk with a puddle in it keeps the whole layer.

**What should replace it.** When blocks have shapes the fluid can't pass
(a slab's solid side, a fence's posts), let `fluid_room` name the faces
fluid can't cross, and have flow and the mesh read them. If memory gets
tight in fluid-heavy worlds, store the layer sparsely or as runs.

## Fluid surfaces slope between corners averaged from the same fluid (2026-11-26)

**Context.** A voxel's fluid is drawn at one of 16 heights by its amount.
Its top slopes: each corner is at the average height of the voxels of the
same fluid around it, or a full block beside a standing column (`FluidTop`, in
`crates/defaria_core/src/world/fluid_top.rs`). Swimming and the fog inside fluid use the same
corners.

**Decision.** Only the same fluid counts toward a corner; air and other
blocks around it are left out. The top is drawn as two triangles, but
swimming and fog blend the four corners (bilinear), which can differ from
the drawn triangles by up to the slope inside one voxel. The sloped top
keeps a straight-up normal, so its lighting doesn't see the slope.

**What's wrong with it.** Water at the edge of a drop doesn't dip toward
it, as it would if air beside a corner pulled it down. And when a thin
voxel empties, it stops counting toward its corners, so they jump up to
the average of what's left: a draining edge can step up a little before
going on down. Counting air as empty (height 0) would fix both, but on
its own it turns a lone block of water into a low tent; weighting
nearly full voxels far more heavily would avoid that. The eyes can be a hair
above or below the drawn surface right at it. A slope isn't shaded as
one.

**What should replace it.** Count open air beside a corner as an empty
voxel, weighted so a lone full block stays nearly full and flat pools
against walls stay flat; follow the drawn triangles exactly in
`FluidTop::at`; give a sloped top its real normal.

## Falling fluid is a sheet, shaped from the voxels around it (2026-12-26)

**Context.** A voxel fluid falls through was drawn as standing fluid is:
as wide as the voxel, so a trickle over a ledge was a block thick, wider
than what fed it, and you could swim up it. What lands in a pool raised
the pool's corners around it to a full block too.

**Decision.** The user chose how it looks, from pictures of a thin sheet, a
narrow stream and what it was: as wide as the ledge and as thick as what's
falling. A waterfall can't be climbed: only standing fluid holds a player
up or slows them, so one falls past the water to what it lands in, and
that's what breaks the fall.
The world keeps no more than it did. `world::fluid_fall` works the shape
out from the voxels around: fluid falls where the voxel below has room for
it, its thickness is the step it's drawn at, and it keeps to the side it
came over, which is found by following the column up. Falls that meet
share their corners, so the sheet runs on without steps though what falls
comes in lumps. Drawing, the fog and what burns all read it.
Fluid pouring in from opposite sides fills the voxel, and goes on down as a
column in its middle, as does fluid with nothing to keep to. So does fluid
that joins a fall partway down, over a ledge across from the one it came
over, or beside one with nothing to keep to: it fills the voxel where they
meet. A single voxel of it falling alone fills its voxel too.

A fall's corners are packed in the vertex's height, in the values no
height uses: sixteenths of a block across, and up it in 192nds, which
the averages that a surface's corners are at come out even in.

**What's wrong with it.**

- A fall is followed up 64 blocks (`REACH`) past its chunk's top. Further
  below its ledge it keeps to the wall behind it instead, which is the
  same thing but down an overhang, where it turns into a column there.
- A chunk is meshed again when what's in it or beside it changes, so a
  fall whose ledge changes or loads later, two chunks up or more, keeps
  its shape further down until what falls there changes.
- What stands is told from a fall that fills its voxels by what's around
  it: ground under it, or more of it behind. The inside of a fall two
  voxels thick or more behind its faces looks like deep water, and can be
  swum up.
- What comes over a deep ledge comes in surges, which pile up a few blocks
  deep where they land before they spread, and hold a player up that high
  for a moment.
- Two trickles that meet fill a voxel, thin as each is.
- What falls changes thickness as it goes, a step at a time, so more of
  the chunk's faces change than when it filled the voxel.
- Aiming (a bucket's, say) still takes the whole voxel, up to the height
  it's drawn at, and so does light: a fall of lava or oil darkens the
  voxel it's in as standing fluid does.

**What should replace it.** The side a fall came over, kept with the fluid
as it falls, if any of this shows in play.

## Materials override a texture's images (2026-12-28)

**Context.** Ores, bark, leaves and soils look better with a shape of
their own than recoloured. They used to be found by name (`{soil}` in a
layer's `image`), so a mod adding a wood or an ore had to draw every image
of one, or it showed the placeholder: images for every material times
every texture, which palettes are there to avoid.

**Decision.** A texture's own images suit any material, and a material
says which of its own replace them, by texture (`images` in a material
file). Nothing requires them.

**What's wrong with it.** They're by texture, so a material with one image
for several textures names it for each (sand's `soil` and `soil_turf`),
and a new texture that shares an image shows its own until the materials
name it too. A connected texture's `pieces` can't be replaced.

**What should replace it.** Nothing yet. If the repeating grows, a
material could replace an image wherever it colors it.

## Light filters are per block and dim every colour alike (2026-11-26)

**Context.** Leaves, glass, water and plants are drawn see-through
(`render` in `docs/modding.md`) and light ignores their covered sides
(`State::blocks_light` in `crates/defaria_core/src/content.rs`). Without anything more, under
a tree was as bright as open ground and a deep lake's floor was in full
sky light.

**Decision.** A block's `light_filter` (water 2, leaves 1, glass and
plants 0) is how many levels light loses coming into it, on top of the
level per block, for block and sky light (`LightTable::entering` in
`crates/defaria_server/src/light/propagate.rs`). Sky light straight down keeps full strength
only through unfiltered blocks. The sky that comes into
the loaded chunks from above (`OutsideSky`) is full strength; only loaded
voxels filter it.

**What's wrong with it.** The filter is the block's, not the state's. It
dims red, green, blue and sky alike, so water doesn't tint what's
under it blue. And a lake or forest above the loaded chunks doesn't shade
what's below them, since the sky from outside doesn't know about it.

**What should replace it.** A filter per channel (a tinted filter, so
water passes more blue), and an `OutsideSky` that knows the columns above
the loaded area (see "Sky light comes in where nothing above stops it, loaded or not").

## Part-full fluid dims the light it passes on, not its own voxel's (2026-11-27)

**Context.** Any fluid in a voxel took its whole filter off the light
coming in, so a film of water dimmed light as much as a full block
(#199). A plant standing in a puddle was lit as if under water, and so
was the floor of a drained pool and the bottom of its walls. Once plants
took in water at any depth (#203), every plant water spread through
went dark.

**Decision.** Fluid that doesn't fill the room its block leaves doesn't
dim the light coming into its voxel, so what sticks out of it is lit as
the air. It dims the light the voxel passes on instead, by its filter in
proportion to how full the voxel is, rounded (`part_full_dim`; for water,
none below a quarter full, one level to three quarters, two above), so
beyond a voxel nearly full light is what a full one leaves, and beyond a
film it's as if there were none (`LightTable::entering`, `spreading` and
`offered` in `crates/defaria_server/src/light/propagate.rs`). Meshing shades a block face from
a part-full voxel (the floor under it, a wall beside it, a slab in it) by
the voxel's light less the same proportion of the filter, by the height
the fluid is drawn at (`Neighborhood::face_light`), while faces at an
angle inside the voxel, a plant's quads, take its light as it is. So a
pool dropping from full to a step below doesn't brighten its floor, and a
film doesn't darken it. Light only reruns when fluid fills its voxel,
stops filling it, or crosses one of those steps, not on every unit flow
moves (`LightTable::same_fluid_light`); the sea breach measured the same
before and after (worst frame 12.6 ms against 11.9 ms, mean 5.7 against
5.8).

**What's wrong with it.** It's in steps: water dims what it passes on
by 0, 1 or 2 levels, and the floor under water brightens a level at a
time as it drains, not smoothly. Everything in a part-full voxel is lit as
the air above the water, the part under the surface too (a plant's stem
in a half-full voxel). The mesh's dimming follows the drawn height and
light's the amount, so at a step's edge they can disagree by a level for
a moment.

It also gives up a rule the flood fill was built on: a voxel's stored
light is the light it spreads. A part-full voxel stores more than it
passes on, so every part of the fill that reads a voxel's stored level to
judge its neighbours has to go through `LightTable::offered` instead, or
leave stale light: the sky coming straight down (`cover`, the sky-column
rule in removals), chunks loading and unloading, and anything added to the
fill later. Removals still compare stored levels, which only clears more
than it must and spreads it back, so it's safe but does extra work around
part-full voxels. The tests check every incremental change against light
worked out from scratch (`TestWorld::reference`, which uses `offered` too),
part-full voxels included; that's what guards the rule, not the rule
itself. A special case light features have to keep in mind, kept because
the alternatives below are far bigger.

**What should replace it.** Light at a finer resolution than a level a
voxel, or lighting the parts of a voxel above and below its fluid's
surface apart: either keeps stored and spread light the same, but changes
the light layout and the save format.

## Translucent faces cull by the texture where they meet (2026-11-26)

**Context.** A translucent block hid every translucent face of the same
block next to it, so with stained glass as one block whose color is a
property, red glass beside blue lost the seam between them (#82). The
options were to compare states, to compare the faces' textures, or to let
a block name the property that splits it (`cull_by`).

**Decision.** Compare textures: two faces of the same translucent block
that meet hide each other only when they have the same baked tile. It
needs nothing in the mod format and works whether a material or a plain
property picks the color, while states that only differ in something
invisible there (a connection, a rotation that keeps the texture) still
join into one pane. It's decided per side of a state, not per face: each
state bakes, for each side, the one tile of every face it culls against
that side (`SideTexture`). A side whose faces have different tiles
matches nothing, and a covered side with no faces matches anything.

**What's wrong with it.** Connected textures (a frame that opens toward a
neighbour) would give the two faces different tiles, and their seam would
show. Two different blocks with the same texture (glass and a future
glass slab) never hide each other. A side made of several faces with
different tiles draws them all against the same block.

**What should replace it.** If connected textures come, let a block say
what splits it (`cull_by: "color"`), or compare a per-state "look" key
that ignores connection properties, beside the texture rule.

**When to revisit.** Connected glass, or translucent blocks whose sides
mix textures.

## Translucent faces are sorted per chunk, on the CPU (2026-11-25)

**Context.** Translucent faces (glass, water) blend with what's behind
them, so they must be drawn back to front.

**Decision.** Each chunk's translucent faces are one mesh on a child
entity. The meshes are drawn in the order of the cubes they're in, the
farthest from the eyes first (`meshing/draw_order.rs`, #81), which is
right for any two chunks whatever is in them: Bevy's own order, by how
deep the middle of each mesh is in the view, isn't, and drew hard-edged
bands along chunk borders. Distant land's cubes, of several sizes, are
compared at the biggest size at which they differ. A ship lifting off
has cubes of its own that move with it, and goes among the land as one.
Raindrops, cracks and items go with the cube they're in, and Bevy's
order holds within one. Inside a mesh, `sort_translucent_faces`
(`crates/defaria_client/src/meshing.rs`) orders the faces farthest first
from the camera by their centres, rewriting the index buffer when the
camera has moved a block (near chunks) or a chunk (far ones).

**What's wrong with it.** Sorting by face centres is an approximation:
big faces at grazing angles can blend in the wrong order. Each re-sort
uploads the chunk's mesh again. To keep that cheap, a mesh whose faces
all lie in one plane (open water) is never sorted, and far chunks
re-sort at staggered places (`sort_position`).
There's no tint or fog underwater.

Double-sided faces' backs are flagged, and the shader draws them a hair
farther away than they are (a depth bias of 2e-5 of their distance), so
a neighbour's face in the same plane that only covers part of it (a
slab's side against water or lava) wins the depth test instead of
flickering. Fluids' faces are all drawn a little farther still (1e-4 of
their distance and 0.002 blocks, more than positions are rounded by up to
some tens of thousands of blocks out): a fluid's surface stands at a sixteenth of a block, as
flat models' tops do (a stone lying in a film of oil), and its sides are
in the plane of its block's own. Moving the backs themselves left hairline gaps or overlaps
at block edges. A back sorts as if a little inside its block, so water
blends over the glass it touches.

See-through items (glass lying in the world, or in a tube) are meshes of
their own, so they're sorted against a whole chunk's faces by its centre
when they're in that chunk, as cracks are: behind a tube's glass or a
pond's surface, one can be drawn over it. Rain, which never falls
through water, is drawn after all of its chunk's faces instead, or
before them while the camera's under a roof (glass too) or water,
looking out through a window or the water's surface (`LandSide`). So
from the open, a drop behind glass, a waterfall or the side of a raised
pool in the same chunk isn't tinted by it, and from under a roof or a
tree, a drop in front of a pond is drawn as if behind it. A ship lifting
off is drawn after the see-through land in the chunk its middle is in
(`MovingCube`), since what's there is mostly behind it or below: a low
pane in front of it in that chunk looks to be behind it until all of it
has risen out of the chunk. Where it reaches into another chunk, it can
be on the wrong side of the glass or water there: one crossing a chunk
border can have a wall behind it drawn over part of it.

**What should replace it.** Order-independent transparency (Bevy has an
OIT pass), or sorting only the index buffer on the GPU. For water, add an
underwater view when fluids get physics (#63).

## Every material combination is its own tile and state (2026-11-25)

**Context.** Blocks and items can be made of materials
(`docs/modding.md`): a log of any wood, stone with any ore. A material is a
property value like any other, so every combination is its own block or
item state, and every combination of materials a texture is used with is
baked on the CPU into its own layer of the block texture array.

**Decision.** Keep expanding combinations up front, and keep baking each
texture's combinations into finished tiles. The base game has 733 block
states, 232 item states and 239 tiles. Baking stays even when tiles run
short: coloring in the shader instead (gray layers plus a palette per
face) doesn't fit layered textures. Each face would need a variable-length
list of layers to color and blend per pixel, and filtering breaks: mips
and linear filtering average gray levels and alpha before the palette
lookup, giving the wrong colors at a distance, where the baked tiles' mips
are averaged in linear color (`crates/defaria_client/src/block_texture.rs`).

**What's wrong with it.** It multiplies. A block's states are the product
of its properties' values (4096 at most per block, 65536 block states in
all), and the tiles are the product of the materials each texture is used
with. Metal allows 2048 array layers; a few mods adding woods, rocks and
ores, with stairs, walls and tools for each, would get there. Item states
only carry values from fixed lists, so nothing like durability yet.

**What should replace it.** Room for more baked tiles, by either:

- **Several texture arrays.** Bind more than one 2048-layer array (or a
  binding array of them) and give each face an array index beside its
  layer. Filtering and mips stay exactly as they are.
- **Atlases.** Pack tiles into one or more large 2D textures. Far more
  tiles per texture, but smaller mips blend neighbouring tiles, so each
  tile needs padding (or a mip chain cut short) and the shader has to
  clamp and wrap within its tile.

If block states run short, store materials beside the state (a per-chunk
palette of material ids) instead of in it. Items get a data field next to
their state for values that aren't a fixed list.

**When to revisit.** When the tile count nears the GPU's array layer limit,
or block states near the 16-bit limit, or items need open-ended data.

## The fog's cylinder rides in Bevy's atmospheric fog (2026-11-24)

**Context.** The fog (`crates/defaria_client/src/fog.rs`) is a cylinder: how far it reaches
sideways, up and down. Bevy's `DistanceFog` reaches every material's shader
in the view's bindings, which is cheap to change every frame, but none of
its falloffs is a cylinder.

**Decision.** Put the cylinder's three reaches in
`FogFalloff::Atmospheric`'s `extinction` and where it starts thickening in
`inscattering`, which Bevy passes to shaders unchanged, and read them in
our chunk shader (`assets/shaders/voxel.wesl`).

**What's wrong with it.** Anything drawn with Bevy's own PBR shader
(`StandardMaterial`) on this camera would read those numbers as real
atmospheric fog, hundreds of times too thick, and come out solid sky
colour. Nothing uses it in the world today.

**What should replace it.** A fog uniform of our own that every material
in the world reads, or the cylinder written into Bevy's fog in a form its
shader understands.

**When to revisit.** With the first thing in the world not drawn by the
chunk shader (held items, dropped items, mobs).

## The fog is the sky's colour everywhere (2026-11-24)

**Context.** Distance fog (`crates/defaria_client/src/fog.rs`) hides the edge of the drawn
world: a cylinder around the camera, sized to fit inside what's loaded,
that shrinks while chunks inside it are missing. It fades into the sky
colour (`ClearColor`).

**Decision.** One fog colour, the sky's, wherever the camera is.

**What's wrong with it.** Underground, far cave walls fade to bright sky
blue rather than darkness, and a day-night cycle would leave the fog
behind. The cylinder's bottom is 160 blocks below the camera and its top
160 above (ten chunks: the world loads twelve each way, less one that's
never drawn and one to spare). Mountains rise nearly 300 blocks above
their valleys, so from a summit the valleys are lost in the fog, and
from a valley so are the tops of the peaks.

**What should replace it.** Fog coloured by the sky light where the camera
is (dark in caves), following the sky colour once it changes over the
day. Loading chunks around the ground's surface rather than a fixed
number of levels around the camera, so whole mountainsides are loaded
(and buried stone and empty sky aren't).

**When to revisit.** With a day-night cycle, when caves get big enough
to see far across, or if flying high should keep the ground in view
(load further down, `StreamingSettings::below`).

## The player's feel is provisional, in one place (2026-12-02)

**Context.** The player's movement and camera were first tuned to
another game's numbers, written per 50 ms tick and converted. #477 gave
the player its own: a body 0.7 wide and 1.75 tall with eyes at 1.56,
walking at 4.6 blocks a second with a little more momentum (a response
of 0.12 s), sprinting ×1.4, sneaking ×0.35, falling at up to 60 blocks a
second, a
view bob that dips smoothly each step, and a subtler widening of the
view when sprinting (×1.08) and flying (×1.06).

**Decision.** Every number is in `FEEL`
(`crates/defaria_core/src/feel.rs`), with its constraints checked as the
code builds and by tests: a one-block gap fits, and a two-high room
standing on a bedroll; a slab steps up and a block doesn't; the hand has
room above the eyes. The jump is the player's rules instead
(`players/`'s `jump`): its height and how long it takes, which the engine
works out the speed and gravity from. The base game's went from 1.3
blocks to 2.25 after a playtest (#627), and takes 0.34 s to the top, so
it's barely longer in the air than before; gravity went from 27 to 36
blocks a second a second for that, in falls too. The designer played that
jump and kept it. Movement is smooth, a top speed and a
response time per situation (`Rule`), so it works the same at any
physics step rate. Values are provisional until the designer playtests
them.

**What's wrong with it.** Sneaking only lowers the eyes (to 1.3); the
box stays 1.75 tall, so the player can't sneak under a gap a block and
a half high. But for the jump, which is the rules' of the
player a planet names, and gravity, a multiplier each planet can set (and
falls hurt by), the numbers are the same on every planet.

**What should replace it.** Shrink the player's box while sneaking, when
there's room to stand back up. If more of how the player moves should
differ by planet or mod than its gravity and the jump, move `MoveTuning`
into the player's rules too.

**When to revisit.** After the designer's playtest, when sneaking under
low gaps matters, or when a planet should move the player in some way
gravity alone doesn't.

## Keep world positions precise and draw around a nearby origin (2026-12-28)

**Context.** A single-precision position advances in steps of 1/128 block
at 100,000 blocks, and 1/16 at a million. Physics already uses doubles.
Converting the interpolated feet to a Bevy transform in world coordinates
lost the fraction before the camera, outlines and aiming could use it.

**Decision.** Keep the world grid integral and positions in doubles. Each
client draws relative to its own whole-block origin (see
`crates/defaria_client/src/origin.rs`). A shift moves the view and the
scene together before transform propagation. Between shifts stationary
chunks stay put. The camera's children and the meshes under a chunk
inherit their parent's move once. In Update, read the previous origin
with a GlobalTransform, and the current one with a Transform. After
propagation both use the current origin.

Aiming starts at the absolute eyes, including interpolation and prediction
smoothing on the client. Step the ray in doubles and only convert to floats
inside each block for its model boxes. Clicks, particle effects and sounds
carry absolute positions. Each server loader follows its own player.

**Alternatives.** Doubles alone would still round at Bevy's transforms
and the GPU. Shifting the simulation would make two distant players,
persistent chunks and shared voxel lookups need different coordinate
systems. Moving every mesh every frame would also make stationary
terrain look changed to the renderer.

**Limits.** This keeps the existing ten-million-block teleport limit on
each axis. Terrain noise and Luau vectors still use single precision.
Revisit those separately if finer procedural detail or sub-block script
coordinates are needed there.

## Sky light comes in where nothing above stops it, loaded or not (2026-11-24, 2026-12-01)

**Context.** The world has no top or bottom: chunks are cubes, loaded in a
cylinder around each player (`crates/defaria_server/src/streaming.rs`). Sky
light falls straight down at full strength until it hits a voxel that stops
it, then spreads and fades like block light (`crates/defaria_server/src/light.rs`).
Something has to say where sky light comes into the loaded chunks from
above.

**Decision.** `OutsideSky::shines_into(chunk, x, z)` in
`crates/defaria_server/src/light/sky.rs` decides it, asked only when the
chunk above isn't loaded. Until #322 the answer was always yes (open sky
above whatever's loaded), so a shaft reaching the top of the loaded chunks
was lit all the way down, high builds cast no shadow until they loaded, and
the light changed as the player flew up and down. Now a world being played
answers from the surface tracker (`crates/defaria_server/src/light/surface.rs`):
each chunk a leaf of where the sky stops in its 16×16 columns (the highest
voxel that doesn't pass full sky light straight down), and each chunk column
its leaves by height with the highest stop of each column over them all. The
leaves come from the loaded chunks as they spawn and change, from region
files, which keep each saved chunk's leaf beside its blob (region format
2), and from the generator: above the highest it puts anything in a chunk
column (`Terrain::span`) chunks are air and below its lowest rock they're
solid, so only the chunks between are generated (and dropped) to read
them. A chunk column is filled in from the top down only as far as a
question needs, on the loading tasks that light chunks. When a leaf of a
loaded chunk changes and a column's highest stop moves, the light is
queued for the loaded chunks below whose top layer takes the sky
(`light::track_surface`), and a chunk lit on a task with answers that
changed before it spawned is put right as it spawns (`SkyAtLoad`).

**What's wrong with it.**

- It's one level of tree, not CubicChunks2's sixteen-way one: a chunk
  column's leaves in a sorted map, with the tops over them all. A column's
  top going finds the next one down by walking its leaves from the top,
  which is short while a column holds a few chunks that stop the sky, as
  terrain does, but a column mined out through hundreds of saved chunks
  walks them all, once per edit that takes its top away.
- The tracker keeps everything it's learned until the world closes: for
  each chunk column it's touched about 1 KiB of tops and a sorted map, and
  a leaf for every chunk loaded there (empty ones too), a few bytes each
  for most and 256 for those at the surface. A long session flying far
  keeps all of it.
- Generated chunks it reads leaves from aren't saved or kept, so a chunk
  at the surface is generated once for the tracker and again when it
  loads. Only when a chunk column is first asked about above what's
  loaded: from the ground, what's loaded reaches above the terrain.
- There's no atmosphere top: what the generator puts in each chunk column
  bounds it, and what players built is in the save, so nothing above
  needs generating.

**When to revisit.** When mining out deep columns or long sessions show up
in timings or memory, or the generator gets expensive enough that
generating the surface twice matters.

## Trees are planted from cells of the seed (2026-11-26)

**Context.** The terrain grows trees (`crates/defaria_server/src/worldgen/trees.rs`). A tree
near a chunk's edge reaches into the chunks around it, but chunks are
generated one at a time, in any order, on loading tasks.

**Decision.** The world is split into square cells (6×6 blocks on the
first planet), each growing at
most one tree with a chance from a forest noise. Everything about a tree
comes from the seed and its cell, so a chunk works out every tree that
reaches it (from the cells within the furthest any tree reaches) by
itself, and
places only its own share. Where trees overlap each other, a trunk beats
leaves and the first tree in cell order keeps a contested voxel; leaves
fill only air and the cover. Trees are features (`features/`): a log,
leaves and forms, each a trunk height and a crown of rounded layers or
a cone of tiers; the planet (`planets/`) says the cells, the forest
noise and its chance curve, the clearing around the start, and which
tree grows for which pick of a noise and the height. (Until 2026-11-29
the shapes and placement were Rust; moving them changed no tree.)
Since 2026-12-23 a form can also be a structure's blocks, with branches
and bends. Its chunks remember which of its blocks are logs
(`TreePiece::logs`), as no rule about a column tells; a tree with a trunk
is recorded and saved as before.
Where two such trees' branches cross, the first keeps the block, and a
leaf only the other's log would have held falls soon after it loads.
Or a script shapes each tree (`defaria_core::script::shape`). As every
chunk a tree reaches works it out again, on any thread, those scripts run
in Luau states of their own, with nothing kept between trees and nothing
to tell one run from another, limited by steps and memory but never time
(a time limit would make the land depend on the computer). What one may
use is part of what the land is: raising the budgets grows trees that
failed before, and lowering them removes some. A script made to be slow
can still hold a thread for some seconds a tree, by comparing long texts
or setting thousands of gaps in a table in a loop, or passing on thousands
of arguments, which cost only the loop's steps.

**What's wrong with it.** Which tree grows
where is a stand-in for biomes. A chunk recomputes the trees it shares with its neighbours,
and the trees reaching a column are worked out again for every chunk in
it (cheap next to the terrain noise, but repeated). A tree can't be
bigger than the reach every chunk looks within, and nothing can grow
from more than one cell (no giant trees spanning cells). Leaves are cut-out, and cut-out blocks don't hide each other's
faces, so a forest chunk meshes every face of every leaf. Measured on
the combined content stack (a flight from the start through the spruce
forest and high over it, headless): chunk meshes hold about 265 to
275 MiB against 120 to 140 MiB without trees, with about 270 more
meshes. Frame times showed no clear change, but the machine was heavily
loaded, so that's unconfirmed.

**What should replace it.** Trees placed by biomes with per-biome
densities and kinds, through a general feature step that any structure
(boulders, ruins, small templates) can use with its reach.

**When to revisit.** With biomes, when bigger structures than trees need placing across chunks, or when
forests' leaf faces show up in meshing or drawing times or in memory.
Culling a leaf face against a leaf of the same wood, as translucent
faces now cull by texture, would remove most of them.

## Terrain is a density function: a surface with 3D noise around it, or 3D masses (2026-11-25, 2026-12-01)

**Context.** The ground's height in each column comes from
continentalness, erosion and ridged peaks noise, each mapped through a
spline, with the old rolling hills on top
(`crates/defaria_server/src/worldgen/shape.rs`). The land near the
origin is kept to the old hills. Until #327 that height was all there
was: a heightmap, with no overhangs, arches or floating land, and
cliffs as steep stairs.

**Decision.** A voxel is solid where a density is above 0
(`crates/defaria_server/src/worldgen/density.rs`), and a planet's
`shape` picks the generator:

- `land`: the spline surface less the height, so a heightmap where
  nothing else moves it, plus 3D noise squashed upwards (`overhangs`)
  as much as the land is rugged, and terraced steps of ledge and sheer
  cliff (`cliffs`), also as much as it's rugged. The base game's planet
  uses neither, so it generates voxel for voxel as it did.
- `masses`: 3D noise plus a curve by height, solid below the curve's
  first knot and air above its last, for the farther planets.

3D noise is sampled every 4 voxels at points fixed in the world and
blended between (`Lattice`), so a voxel is the same whichever chunk
asks. The ground's layers go by how deep a voxel is under the air above
it, so overhangs' undersides are rock and every ledge has its top. Each
chunk column's ground (heights, tops) and plan (trees, structures) are
worked out once and kept a while, in caches of a fixed size cleared when
full; this made the base planet's chunks about 2.5 times quicker to
generate than the heightmap was.

**What's wrong with it.** Trees, structures and the cover's columns go
by each column's highest solid voxel: trees grow only on the top of the
highest mass or ledge, never under an overhang or on a lower mass.
Bare rock is by the column's slope and the rock line, so a grassy
ledge's underside is rock but a lip of overhang on a grassy slope is
grassy. `masses` has no bare rock at all. The caches are cleared all at
once when full. Spans (`Terrain::span`) are conservative by the
overhangs' depth, so the surface tracker generates a few more chunks to
read than it needs to on rugged land.

**What should replace it.** Features placed by a surface rule that sees
every top (ledges, masses), surface rules for rock by the density's
slope, and an LRU cache, when a planet needs them.

**When to revisit.** With caves (#329), biomes, or a planet whose
features should grow on lower masses.

## Caves: carved by noise under the surface, the sea kept from dry ones by a solid column (2026-12-01)

**Context.** The first planet should have caves: mostly winding
tunnels, now and then a large cavern deeper down, dry above the sea's
level and flooded below it only where they open to the sea (designer,
#329). Flooding a cave connected to the sea needs to know what it
connects to, which a chunk generated on its own can't.

**Decision.** `land`'s `caves` carve tunnels (two noises both near 0)
and caverns (a noise over a threshold, deeper down) out of the ground
down to their `depth` under the surface
(`crates/defaria_server/src/worldgen/caves.rs`), sampled on the same
world-fixed lattice as the overhangs. Layers are worked out as if
nothing were carved, so cave floors are rock. Below the sea's level a
column under the sea floods its caves and a column under land leaves
them dry, and a column whose neighbours aren't all its kind carves
nothing below the sea's level (and a column under the sea carves
nothing there unless it and its neighbours are 3 blocks under, so no
flooded pit opens in a beach): a wall of ground always stands between
the sea and a dry cave, so no water sits beside air and nothing flows
or wakes as chunks load. Underground only the box around the player is
loaded below the land, so a cave running past it would open onto the
sky colour: where no sky light reaches the eyes (or, in water, the
first voxel over it), the fog closes in to the box and darkens, the
background with it, and the sun and moons are hidden
(`defaria_client::fog`, `ChunkFog::under`). Spans keep two floors: `full_below` (all rock,
under the caves) for skipping generation, and `surface_below` (under
the soil, as before) for how deep the land is loaded, so caves don't
make streaming load any deeper. Measured with the start, summit and far
views (`memory`, the same chunks loaded): chunk storage 4.4 → 5.0 MiB,
10.4 → 16.8 MiB and 7.3 → 10.9 MiB, settle frames about the same.

**What's wrong with it.** "Open to the sea" is decided per column, not
by what a cave connects to: a cave under the sea is flooded even where
it doesn't reach the sea bed, and one under land is dry even where it
runs out under the sea (it stops a column short). A cave carved into
water left by overhangs below the sea's level could meet it; no planet
has both. A tunnel's mouth is decided by its top voxel: trees don't
grow over it, but a column whose top is carved deeper than that counts
its top where the ground was (new players dropped there fall in).
Deep caves are dark: nothing but a player's light lights them. The
fog's darkening underground goes by the sky light at the eyes (or, in
water, anywhere up through it and just over it), so in a cave's mouth,
still lit by the sky, the fog stays open and a long cave beyond can
still show its end at the box's edge; and under a raft or dock more
than about 9 blocks wide on the sea, where water dims the light coming
in from the side to nothing, the open sea counts as underground and the
sky past it darkens. Whether a place is under the land would be better
told by the surface tracker than by light; the client doesn't have it.

**What should replace it.** Aquifers: water levels
picked per region of the underground, so caves flood by where they
are, with the sea's where they connect to it.

**When to revisit.** When caves need water of their own (aquifers,
lava), or a planet has caves and overhangs under its sea.

## Keep generator 8 worlds playable (2026-12-31)

The cave redesign explicitly requires keeping existing land and saves.
New worlds record 9. Keep the existing bounded carver and skip new cover
marked `since_generator: 9` in generator 8 worlds, including on other
planet servers. No copy of a planet and no migration. Older unsupported
versions stay refused. This exception supersedes the rule below for 8.

## The generator's version is saved with the world, and older worlds are refused (2026-12-01, changed 2026-12-28)

**Context.** Changing how planets generate changes every chunk not yet
saved, so a world saved before the change has seams where saved land
meets newly generated land. At first each world kept generating as the
version that made it did: the engine had a switch for each version, and
the first planet kept copies of its old biomes and features. That's the
backwards compatibility `AGENTS.md` says not to add, and it had content
authors choosing between two of every biome.

**Decision.** There's one generator, and mods hold only today's content.
`world.json5` records the version of the generator that made the world
(`generator`, `defaria_core::save::GENERATOR`), and a build opens only
worlds of its own, and of its own world format: any other is refused, its
folder untouched, and the menu says why. A change to generation leaves the
version as it is unless old worlds shouldn't go on with the new land, so
tuning a planet costs its worlds only seams.

**What's wrong with it.** A bump ends every world made before it.

**When to revisit.** When players have worlds they'd mind losing.

## Seas and pools start short of the brim (2026-12-28)

**Context.** Generated lakes and pools of lava and oil were full to the
top of the ground around them, so they had no shore to speak of.

**Decision.** A planet's `sea` and a `pool` feature have a `fill`: how much
of the fluid each voxel at the surface is generated with. The base game's
are 0.875, two pixels under the banks (the designer's choice). It's real
fluid, not a way of drawing it, so buckets, pumps, swimming and flow
treat it as any part-full voxel. Pools just hold less: nothing keeps
them there, so one filled up stays full. The sea does have a level,
which flow moves every lake and channel joined to it towards, so that
level is where the generator puts the surface (`Sea::surface`), not the
top of the voxel.

It came with generator 8, so worlds made before it, whose seas are full,
aren't opened.

**What's wrong with it.** A scoop from a pool's surface takes the 0.875
that's in that voxel, so a one-block bucket takes a second click to fill.
Water a player adds to a lake goes into the sea, as it always has, so a
lake can't be raised to its brim. Rain fills a shallow lake that's no
deeper than a block and no bigger than a puddle. Distant land draws
fluid at sixteenths of its cells, rounded down (`far::cell_fluid`) so no
level's sea is above a finer one's, which would show as a line across it.
So the sea is drawn a little low from the second level of detail out: an
eighth of a block there, and nearly two blocks at the furthest (level 5).
After a teleport, a finer tile kept from before can be further off than a
coarser one, and then the line does show until the player moves on.

`flow::might_move` tells a still surface by its neighbours only if it's
full, so loading a sea short of its brim would look through a region of
it for each chunk. `sea_at_rest` in the server's `fluid.rs` rules its
surface out first. It's apart from the flow code because that was being
changed at the time (#399); the check belongs in `might_move`.

**When to revisit.** Once #399 is in, or if a bucket should
draw its fill from the voxels around the one it's aimed at.

## Distant land: coarse tiles from the generator, drawn whole or by eighths (2026-12-01)

**Context.** Beyond the loaded chunks there was only fog (#326). The
designer decided distant land is coarse voxel meshes, each level merging
2×2×2 voxels, sent by the server, so overhangs and cliffs survive.

**Decision.** Distant land is cut into tiles, a chunk's 16³ cells at a
level of detail (`defaria_core::far`): level 1's cells are 2 blocks,
level 2's 4 and so on, each level reaching twice as far as the one
before, from the land's own radius out (3 levels by default,
`StreamingSettings::far`, so 2048 blocks for the default 16 chunks). The
server makes each cell from the density at its middle, layered as the
voxels are, with trees at level 1 (`worldgen/far.rs`), a column of tiles
at a time on the task pool, and sends them after the client has its
chunks (`far.rs`); tiles all of one thing aren't sent, since the coarser
level draws them the same. Each tile comes with which cells just
outside its faces are solid, so a cliff dropping away past its edge is
drawn, and a column's tiles come together and are shown together once
all are meshed. Sea cells are filled up to the sea's level, so the sea's
surface is level at every level of detail. A tile the server drops is
still drawn until finer land covers it (at most two seconds), and
columns are kept a margin (the chunks' `unload_margin`) past their
reach. The client draws a tile whole until finer
land covers any of its eighths, then meshes it again by eighths and
hides each eighth while it's covered (a drawn chunk, or a meshed finer
tile), so finer land replaces coarser an eighth at a time with nothing
drawn twice and no gap. Each piece's sides are drawn down to two cells
under the surface whatever's beside it (skirts), which closes the step
where neighbouring land is at another level. Cells are lit by full sky
light but in the sea, dimmed by depth. The fog moves out to the furthest
level, and `settle` waits for the distant land. It's off unless the
player turns it on (#448): the setting (`settings.json5`'s
`distant_land`, on the Settings screen) says how many levels the client asks
the server for, which makes at most `StreamingSettings::far` (3 on a
dedicated server, every level in single player) and says how many it
sends (`ServerMessage::FarLevels`), and off it makes, sends and draws
none, and the fog is as it was before. Far water (#449) is flat at the
sea's level at every level, its texture wraps every block of the world
whatever the cells' size, and its sea bed is lit as deep as the cell's
bottom, as the real bed is. Past the loaded land it turns opaque with
distance (from 1.25 to 2 times the loaded land's reach, in the shader),
drawn as deep water over nothing, since a sea bed of coarse cells seen
through it showed as big pale steps; level 1 starts translucent, so it
meets the loaded water without a seam. Far off, shallows and beaches'
pale fringe go with it. The reach comes from the client's own streaming
settings, which a remote server doesn't send (the fog assumes the same),
so on a server loading less than the client's default, far water near
the loaded edge stays translucent further out. Measured at the
mountains' summit (`memory`, the same chunks loaded): 4187 tiles, 6975
meshes, 10.4 million vertices and 229 MiB on the GPU beside the chunks'
113 MiB; `scenarios/mountains.txt` against `--far 0` (as before it):
flying across the range 8.0 ms a frame against 7.0, hovering 4.4
against 3.7, and the first view settling in 516 frames against 238.

Where blocks have changed (#450: the chunks in the world's
`built.json5`, loaded or saved), a tile's cells come from the chunks:
each solid where the voxel at its middle is a full block, showing the
highest full block of its middle column, otherwise air with as much
fluid as its middle column holds (`far::from_chunks`). Only those
chunks are read, not every chunk a player has been near (all are saved
as they unload), which doubled the time to settle on an explored world.
Elsewhere the generator's cells have the trees and structures in them at
levels 1 and 2 (a cell takes them where they fill an eighth of it, past
level 1), and caves carved where they open to the sky. At level 3
the cell above exposed dry ground can show a crown. It samples the
planting cell at its centre, keeping a tree whose root falls within
the distant cell and whose maximum crown radius is at least two blocks.
It uses the forest seed and species rules with the coarse ground height
and biome, without growing the tree or running its shape script. When a block
changes in a column a client has (or one on its way to it), the column
is made again once changes there have stopped for two seconds, and sent
again; the client keeps drawing the old tile until the new one is
meshed (`Replaced`).

Finer land comes in over coarser with a dithered cross-fade (#451,
`defaria_client::far::fade`): a chunk drawn for the first time over a
tile's eighth that's drawn, a tile shown over its coarser parent's
eighth, and a tile sent again over the old one fade in over half a
second while what they cover fades out in step, by the same 4×4 ordered
dither, so between them every pixel is drawn once (the mesh's `MeshTag`
carries where it is in its fade). A tile drawn whole that finer land
starts covering is meshed again by eighths meanwhile, and its new eighth
picks up the fade where the finer land is in its own. Only the fading
copies of the chunk materials dither (`VoxelMaterial::fading`, swapped
onto a mesh while it fades), since a `discard` in a shader costs every
pixel drawn with it on some GPUs. Uncovered land (finer land unloading)
shows at once: what covered it is already gone.

**What's wrong with it.** A cell is the voxel at its middle, so a build
thinner than a cell shows only where it crosses a cell's middle, and
anything that isn't a full block (slabs, torches, plants) not at all.
Builds higher than the generated land's top plus 32 blocks are cut off
from afar, as the tiles of a column are only made over the generated
band. A fluid moving doesn't remake a column, so a lake drained shows
from afar once a block changes there. Ore, the cover and caves that don't open to the sky aren't drawn
far off, nor individual trees and structures past level 2 (working them out for a
level 3 tile's 64 chunk columns took longer than the rest of the tile).
Reading a built chunk that isn't loaded decodes it from its region, for
each column of each level over it. A tile's
cells are lit as if under open sky (but the sea), so overhangs aren't
shaded. The client keeps every tile's cells (for meshing again with
other content). Uniform tiles not sent means a coarser tile's piece
draws them, a little differently from what a finer tile would. Settling
waits longer: about twice the frames at the start.

The cross-fade shows as a dither pattern for its half second, and
nothing morphs the coarse land's shape into the fine one's (geomorphing
would need each vertex's height at both levels in the meshes).

**What should replace it.** A downsampling that keeps thin builds (any
solid voxel on a cell's top face) if they matter; the save's surface
record to bound tall builds; shading from a coarse sky light; and, if the
GPU's memory matters, greedy meshing of the coarse tiles, which are
mostly flat runs of the same cell.

**When to revisit.** When players build things meant to be seen from
afar, or when the GPU memory or frame time matters.

## The land is loaded down to its surface, and a box around the player (2026-11-24, 2026-12-01)

**Context.** Until #324, chunks within 16 sideways and 12 above and
below the player's chunk were loaded wherever the player was. The
mountains stand about 350 blocks from valley to peak, more than the 176
drawn above or below the camera, so from a summit the valleys weren't
there, from a valley the peaks were cut off, and flying high lost the
ground; and most of the box was solid rock or empty sky.

**Decision.** Each player loads two things (`StreamingSettings` in
`crates/defaria_core/src/streaming.rs`, `crates/defaria_server/src/streaming.rs`):

- A box around the player: 4 chunks sideways (a circle), 4 up and 4 down,
  so caves and builds nearby are there wherever the player is.
- The land, in every column within 16 chunks sideways (`surface`): from
  the chunk under its lowest surface to the chunk over the top of what's
  on it, from the surface tracker (`SurfaceTracker::band`: the
  generator's span, so the sea's bottom and what stands on the ground,
  and the stops it knows of in the save and the loaded chunks), widened to
  take in the columns around it so every chunk holding land has all its
  neighbours and is drawn. Bands are worked out on tasks, and streaming
  isn't settled until those around the players are.

The fog doesn't close in up or down with the land loaded (`FogShape`),
and waits only on the box's chunks; chunk culling walks through chunks
that aren't loaded as open (the sky between the camera and distant land
isn't loaded). The server sends each client its player's box and land
(`Chunks::player_reaches`). The `fluids` report's window is the box.

**What's wrong with it.**

- The land's radius stays at 16, today's: with every column's land drawn
  wherever it is, a summit draws its valleys too, and meshes hold about
  three times the vertices they did there (98 MiB on the GPU against 30 on
  the highest peak in `scenarios/mountains.txt`; about the same in the
  foothills, 71 against 69). Loading and settling are much quicker (about
  230 frames against 930), and frames no slower. Raising the radius
  waits for fewer vertices a chunk (greedy meshing, #396) or distant
  land at a lower level of detail.
- A column's band is the generator's span and what the tracker knows. A
  pit dug far below the generated ground in a chunk that's saved but
  wasn't loaded this session isn't known, so from afar its bottom isn't
  loaded; a glass tower over the top of what's generated isn't either,
  since glass doesn't stop the sky.
- A band is asked again whenever the highest stop of a column in it
  moves (`light::SurfaceMoved`), so a tower built up or a pit dug down
  stays loaded as the player walks off; but only what stops the sky moves
  it (see above).
- Underground, the land far above is loaded and drawn, hidden by the
  rock; culling sees through what isn't loaded, so it doesn't hide it.

**When to revisit.** With greedy meshing or level of detail, to raise the
radius; when caves make what's under the land worth drawing from afar.

## Item icons are drawn on the CPU, unlit (2026-11-24)

**Decision.** Each item's icon is drawn once on the CPU
(`crates/defaria_client/src/ui/icon/raster.rs`): a block's model in isometric view, each face
shaded by a fixed amount, or an item's own tile, flat. They redraw only
when the block texture is rebuilt.

**What's wrong with it.** Icons don't go through the world's shader, so
they don't match its lighting exactly, and lamps don't glow. Anything the
shader learns later (animated or emissive textures, tinting) won't show in
icons. The block icons are drawn at 128 pixels (enough for a scale-2
window) and scaled down to the slot, which softens them slightly.

**What should replace it.** Rendering icons on the GPU with the voxel
material: an offscreen camera drawing each block's mesh into an atlas,
lit the same way as the world, redrawn when the texture or shader changes.

**When to revisit.** When icons need to match the world (emissive blocks,
animated textures), or for entity or held-item models, which will need a
3D renderer for items anyway.

## The HUD is kept from picking by a camera marker (2026-11-25)

**Decision.** The UI uses `bevy_picking` (`crates/defaria_client/src/ui/pointer.rs`). While no
screen is open, `UiPickingSettings::require_markers` is turned on, and no
camera carries `UiPickingCamera`, so the UI backend finds nothing under the
pointer and the HUD can't be hovered or clicked through a locked cursor.

**What's wrong with it.** It leans on a setting meant for something else
(opting nodes and cameras into picking), so a camera that ever gets
`UiPickingCamera` would make the HUD clickable while playing.

**What should replace it.** One owner of the cursor (see the next entry)
that also says whether the UI has the pointer, and a picking input filter
there: while the game has the mouse, the mouse pointer gets no input at all.

**When to revisit.** With the cursor's single owner, or when anything needs
`UiPickingCamera`.

## The cursor has two owners (2026-11-24)

**Decision.** `fly_camera` locks the cursor on a click and frees it on
Escape while playing; `ui::screen` frees it when a screen opens and locks
it when the last one closes. Gameplay input checks `ui::playing` (no screen
open), and some of it (looking, breaking, placing) also checks that the
cursor is locked.

**What's wrong with it.** "The game has the input" is decided two ways.
With no screen open but the cursor freed by Escape, the mouse wheel still
steps through the hotbar, while the pointer doesn't hover the hotbar
either, since the UI only takes the mouse while a screen is open. Escape is
handled in two places, which only works because those systems don't run on
the same frames.

**What should replace it.** One owner of `CursorOptions` in `ui::screen`:
the free-cursor state after Escape becomes a screen (a pause menu), so
`playing` alone says whether the game has the input, and `fly_camera` only
reads the cursor.

**When to revisit.** With the first pause or settings menu.

## Cracks are drawn apart from the block's own texture (2026-11-25)

**Decision.** A planet names its crack images (`cracks/`), and `cracks`
draws them with Bevy's `StandardMaterial` (unlit, multiply blending) on a
mesh of the mined block's faces, not through the block texture array or
the voxel shader.

**What's wrong with it.** A block can't have its own cracks, and the
overlay doesn't share the block texture's filtering: its 16×16 images are
sampled nearest with no mips, so far away or at a grazing angle the cracks
shimmer where the block under them doesn't.

**What should replace it.** Cracks built into the block texture array (or
an array of their own with mips), drawn by the voxel material's shader
over the block's own layers.

**When to revisit.** When a block needs cracks of its own, or if the
shimmer shows in play.

## Plants say what they stand on in data; losing support drops nothing, and loading checks nothing (2026-11-26)

**Decision.** A block's `support` (in its JSON5) lists what it can stand
on, and the engine enforces it (`crates/defaria_server/src/support.rs`, with the placement check
in `block_edit` and the harvest in `mining`), rather than plant scripts
(`on_placed`, `on_neighbour_changed`). A script can't refuse a placement:
the item would be used up and the plant vanish a tick later. A plant that
loses its support gives its item only to a player mining the block under
it in survival; broken any other way (a script, a `fill`, an inventory
too full) it gives nothing. Nothing is checked when chunks load.

**What's wrong with it.** There are no dropped items, so a plant knocked
off by a script or a machine is lost. A plant whose support was edited
while the plant's chunk wasn't loaded (only possible at the edge of the
loaded area) keeps standing when it loads. Support is only ever the block
below: nothing hangs from a ceiling or clings to a wall.

**What should replace it.** Dropped item entities, so every break drops
what it gives, wherever it comes from; a support check on chunks as they
load, next to the connection check; and `support` naming a side, for
hanging and climbing plants.

**When to revisit.** With dropped items, or with the first plant that
hangs or climbs. (Since then, a block can leave its drops with
`drops_unsupported`: see "Blocks say who mines them".)

## Fluid flow on faces is a flow map from the amounts (2026-11-26)

**Decision.** How a fluid face moves its texture (`fluid::scroll`) is a
flow map worked out by the mesher. Each voxel's flow comes from the
amounts of fluid around it: down a side while the voxel below is air or
the same fluid with room, otherwise across, toward neighbours of the same
fluid holding less by as much as flow moves sideways (a `ripple`, and at
least an eighth's worth), down its drawn slope. Not from the heights
drawn alone: those are sticky, so a settled pool can be drawn a step or
two uneven for good, and a spreading sheet can be drawn level. Each
corner of a face averages the unit flows of the voxels around it in the
face's plane, as `FluidTop` averages heights, and the shader blends the
corners with Valve's two-phase flow map (a one-second cycle) over texture
coordinates taken from the world, so the flow is continuous from tile to
tile. Every flowing face moves at its texture's one `scroll` speed,
however steep, and the neighbourhood meshing reads is two voxels wide
around the chunk (not one) so corners agree across chunk edges. The time
is Bevy's `globals.time`, which wraps every hour.

**What's wrong with it.** It's a guess at how the fluid moves, from a
snapshot: a voxel trickling single units shows still, and a steep fall
moves no faster than a gentle slope. Faces only change their flow when
their chunk is remeshed: when a drawn height changes, and once more when
flow in the chunk has been quiet for a second and a half (so fluid that
settled without its heights changing stops moving, a little late). The
thin rim of a sheet spreading by single units shows still. The flow map
stretches the texture a little where the flow turns within a face, which
the cross-fade hides but doesn't remove. And a loop or scroll that
doesn't fit an hour a whole number of times jumps once an hour.

**What should replace it.** The flow solver's own per-voxel flux (what
moved last step, and which way), kept with the fluid and fed to the
mesher, with the speed scaled by it; and a clock of our own in the
lighting buffer that wraps at a multiple of every animation's loop.

**When to revisit.** If flowing water looks wrong in play, or meshing's
wider neighbourhood shows up in remesh times.

## Parts drawn by their neighbours cover no sides (2026-11-28)

**Decision.** A part's `next` (`crates/defaria_core/src/content/next.rs`)
makes it depend on the blocks around it, so a wire bends to meet a wire
resting on another side. The neighbours are read where they're needed,
not stored in the state: the bends would multiply the wire's states far
past the 4096 a block may have. Meshing reads them for the faces
(`Content::next_faces`), physics for the collision boxes
(`Content::collision`, through `physics::WorldShapes`), and the
crosshair, the wrench and the outline for the target boxes
(`Content::target`, through `block_edit::target_at`), so a bend looks,
collides and is aimed at as drawn. Such parts cover no sides: light and
face culling see only the state.

The wrench takes the side to work on from the part aimed at, not from
the boxes' shapes: a part whose `when` needs exactly one connection side
joined reaches that side (`bake::parts::reaches`). A `joined_conduits_meet`
test checks every pair of joined base conduit states draws one piece
each, meeting at the side between them, since the wire's bends are
generated per wire by `scripts/wire-models.py`.

**What's wrong with it.** A part that ought to change what light passes
or what hides a neighbour's faces can't use `next`. Each voxel with such
parts checks their rules whenever it's meshed, bumped into or aimed at
(a binary search per side named, and its boxes copied), which is cheap
for the 5 to 49 such parts a wire has on each side it can rest on, but
grows with the parts a block has. The rules see only the six blocks
touching the voxel, not diagonal ones, and match blocks by id and
properties, not by what they are (solid, say).

**What should replace it.** If a block needs neighbour-dependent light
or culling, store what the neighbours decide in the voxel (a property
the engine sets, as connections are) rather than reading them each
time. If the rules get costly, bake each block's rules into one lookup
by the neighbours' states.

**When to revisit.** When a block needs a neighbour-dependent shape for
light or culling, a rule needs more than the six blocks touching it, or
meshing, physics or crosshair times show the rules.

## A `#tag` recipe input is named after its items, not its tag

The crafting screen names an item input by what its items' names share
(`crafting::input_name`), so `{ item: "#fuel" }` reads as its first
item's name "or similar". Keeping the tag on `RecipeInput::Item` would
let it say "any fuel"; revisit with #351's matcher, which reshapes inputs.

## A `not` inside a matcher doesn't reach double slabs

Matchers in `support` and parts' `next` are worked out to block states
before the engine adds the `combined` block (a double slab's voxel),
which needs supports baked first (`content::combine`). A `{ not }` at
the top of a `support` or a `next` side is kept as what it doesn't
match, so it covers double slabs; one nested in a list or a `block`
doesn't. Baking matchers lazily, or adding the combined states before
matchers without depending on supports, would fix it.

## New worlds go on the first planet loaded

A world names its planet in `world.json5` (#354), but the new world
screen doesn't offer a choice yet: a new world, one in memory, and one
saved before worlds named their planet all go on the first planet
loaded, the base game's. A planet picker on the new world screen (and a
`--planet` flag for headless runs and dedicated servers) replaces this
once there's a second planet to pick.

## Patches can't remove a definition

A mod's patches (`patches/<mod>/<kind>/<name>.json5`, #355) change
another mod's definitions, merged as JSON before they bake, but can't
remove one: a mod that wants a block gone has to replace what uses it.
Removing would need every reference to the removed definition reported
or dropped, which no loader step does yet. Patches also go through JSON,
so a patched definition can't hold `NaN` or `Infinity`. The content
editor (#278) doesn't show patches yet; it edits each mod's own files.

## Quests: scripts complete goals and hear quests done, but can't read progress (2026-12-01)

Scripts reach quests three ways: `player:complete(quest, goal)` meets a
`script` goal, `player:progress(quest, goal, count)` moves one on, and a
main script's `on_quest_done(player, quest)` hears one finish
(`player:quest_done` asks). A script can't read a player's quests (what's
open, how far a goal is), nor hear one open; add `player.quests` and
`on_quest_opened` when a mod needs them.

Rewards go straight into the inventory when a quest finishes, whatever
the weight limit, as crafting's outputs do. A reward screen the player
claims from (and could leave until there's room) is the alternative.

Goals only count while their quest is open, and a met goal stays met,
so a `have` goal isn't undone by putting the items down. `make` counts
only what's crafted by hand: machines' outputs have no player to credit.

A player's progress on a quest's goals is saved by position (a count per
goal, in the quest's order), so a mod that reorders or inserts goals in
a quest moves saved progress onto other goals. Keying counts by an `id`
on each goal (or a fingerprint of it) would fix that, at the cost of a
field modders write; worth it once the base game's quest line changes
between releases while worlds keep playing.

## Trash asks first, and there's no taking it back (2026-12-27)

**Context.** The only way to be rid of an item in survival was to throw
it on the ground, where it lies for five minutes and is collected again
by walking past.

**Decision (provisional, for the designer).** A carried item's page on
the inventory screen has a **Trash** button, apart from the ones that
drop. It opens a prompt over the inventory
(`defaria_client::inventory_screen::trash`) that shows the exact copies,
what goes with them, and buttons for one, half and all with their
numbers. **Keep**, Escape and closing the inventory lose nothing. Only
the prompt's buttons send `ClientMessage::Trash`, which names the item,
its data, how many, and how many the player had when asked.

- **The count is of when the prompt opened,** so what arrives since is
  kept. If there are fewer by then, or their data changed, the prompt
  closes, and the server (`defaria_server::inventory::trash`) destroys
  none: on a slow connection the client may not know yet.
- **A second click does nothing.** Once the prompt closes, by a button or
  by itself, what was under it can't be clicked for half a second.
- **No undo.** A bin that holds the last thing trashed would need saving,
  or lose it on leaving, and would weigh something or nothing. The prompt
  is protection enough without state of its own.
- **Not in a machine's menu,** where the picked item's buttons put it in
  the machine, nor by dragging or a key, which are easy to do by mistake.
- **Scripts aren't told,** as they aren't when an item's thrown.

- **What's inside goes too, and is listed** (the designer's call,
  2026-12-27): everything in a crate that was taken up, those in crates in
  it and their fluids. The client knows only that summary
  (`packed::About`), so the message names the crate by its number, and the
  server refuses unless the summary's the same (`ItemStack::looks_like`).

`also_lost`, which says what else goes with an item, names every field of
`ItemData`, so it won't compile until it says something of a new one. What
a mod's script keeps in an item's own table (`item.data`) isn't mentioned,
as only the mod knows what it means.

## Dropped items: breaking a block still fills the inventory (2026-12-01)

**Context.** #301 added dropped items: entities that fall, merge with
their kind, are picked up by walking near them and are saved with their
chunk. It left open whether breaking a block should drop it into the
world or still put it straight into the inventory.

**Decision (provisional, for the designer).** Breaking still puts the
block in the inventory. Dropped items come from throwing (Q, Ctrl+Q,
or dragging out of the inventory screen), the `drop` command, broken
machines' slots and tubes, decaying leaves, felled logs that don't fit,
and scripts (`world.drop`, and `block:destroy`, which leaves its block's
drops lying there). That keeps survival mining as it was.

**Revisit when** machines that break blocks arrive: they'll want to drop
what they break, and mining could then do the same through
`dropped_item::drop_item` in place of the inventory insert in
`defaria_server::mining`.

**Also provisional.** A dropped item lies flat on the ground, a block as
a small copy of its model and an item as its tile extruded (#460),
turned its own way. It lasts five minutes of loaded time (`LIFETIME`).
It's picked up by right clicking it, and, where the player's rules have
`pickup` (the base game's do), by walking near it. #460 had settled on
right clicking alone; a playtest found that a chore after felling a tree
(#625). A player doesn't collect what they threw, or what's left of what
they couldn't carry, until they've been out of its reach
(`dropped_item::LeftBy`, which isn't saved: someone who rejoins beside
what they threw away collects it). It's lit by the block and sky light where it lies, as blocks are, but
not by dynamic lights (a lamp in a player's hand), and it ignores the
fog (whose falloff tinted it red).
It isn't in the way of placing a block, as players are: the block goes
where it lies, and it comes out on top of that, or of what's stacked on
it, so filling a tunnel sends what lay in it up through the rock. Putting
it out at the nearest open side instead would keep it at hand. (A block
beside it that only its edge is in does push it aside.) One
reaching into a chunk that isn't loaded holds still until it is.

**Shortcut.** Every replicated entity goes in every snapshot, twenty a
second, moving or not, so a floor of resting items costs bandwidth, and
past a few dozen a snapshot no longer fits a datagram and goes on the
reliable stream. Snapshots should leave out entities that haven't moved
(sending a pose when it changes), or be split, once items pile up in
multiplayer.

## Tools wear out and break, and are mended by hand recipes (2026-12-01)

**Context.** The designer decided on #300: durability with repair. Tools
wear with use and are repaired with their material, as a sink that makes
tool production worth automating without making it a chore.

**Decision.** A tool's `tool.durability` is an attribute of its
materials' `tool_durability`, so it's data like damage and level. What
a copy has spent is its `ItemData::wear` (only `unique` tools can wear,
so each copy is its own entry), saved in the player's file and sent
with the inventory. Each hit of a survival player's that damages a
block needing the tool wears the copy in hand by the tool's `wear`
(`defaria_server::durability`, on `HitLanded`; until #478 it was each block
mined, see "Mining is hits that leave damage"); at its durability it breaks (and
stays, since "A worn-out tool stays, broken, until it's mended"). The copy in hand is the one the hotbar slot names (`Hotbar::held`). A
hand recipe with `repair` mends the most worn copy of the tools it
matches by a `share` of its durability. In the base game a matching
loose stone restores 30% of a rock pickaxe head's durability. A matching
ingot restores 35% of a metal pickaxe head's durability. The
tooltip says what's left, and a worn tool's slot shows a bar.

**What's wrong with it.** Only
mining wears a tool: a kept tool in a recipe (`keep`) doesn't, and a
worn tool can't be used as one, since recipes only take items with no
data of their own. Repairs are hand recipes only, so no machine mends
tools yet, and a repair's cost doesn't scale with how worn the tool is.
Nothing is shown or played when a tool breaks.

**What should replace it.** Wear on kept recipe tools, and repairs in
machines, when automation reaches tools. A notice or sound on breaking,
with sounds.

**When to revisit.** With weapons and combat (hits wearing weapons), or with
machines that make or mend tools.

## Recipes are known from what a player has carried (2026-12-01)

**Context.** #332 decided recipes are shown in a recipe book that fills
in as the player gains ingredients, and that analysing items teaches
more ("most are open once you can make their ingredients; ruins and
wrecks hold extra or shortcut recipes, never required ones"). #431 is
the knowing.

**Decision.** A player's `RecipeKnowledge` is every item state they've
carried (by saved name) and the recipes they've learned otherwise. A
recipe is known when each of its item inputs is carried or made by a
known recipe, worked out to a fixpoint over every recipe, machines'
included; fluid and energy inputs don't count. The server works it out
again when something new arrives in their inventory, and sends the
client the ids. Hand crafting offers and plans only known recipes (the
grid, intermediates and the server's check); creative, and a client
that hasn't heard yet, use all.

**What's wrong with it.** "Carried" is the inventory only, in survival
(what a creative player takes from the catalog teaches nothing, though
what they still hold counts once they're back in survival): what a
player sees in a machine or a chest, or walks past in the world, teaches
nothing. Fluid inputs are treated as always available, so a recipe
needing only a fluid is known from the start. The whole set is
recomputed and resent on each new item, which is fine for hundreds of
recipes, not for tens of thousands. Machines still run unknown recipes.

**What should replace it.** If it matters in play, carrying fluids in
containers counting the fluid, and seeing things counting too. An
incremental update if the recipe count grows a lot.

**When to revisit.** With the recipe book (#432), or when a mod has
thousands of recipes.

## Analysing an item is using it, at once, by hand (2026-12-01)

**Context.** #332 decided that analysing items (such as those found in
ruins) teaches recipes, by hand or in a machine. #433 made what an item
teaches data (`teaches`, and `hidden` recipes only learned so); #434 is
the analysing.

**Decision.** Using (right click) an item whose `teaches` names recipes
learns them all, at once, and keeps the item; chat says what was
learned, or that there's nothing new. It's a step of a use after every
block's, so a machine's screen opens first when one is aimed at.

**What's wrong with it.** It takes no time and costs nothing, so
there's no moment of studying something, and a found item is never used
up: one copy can teach a whole server's players in turn. No machine
analyses yet.

**What should replace it.** If analysing should feel like work: a hold
to analyse, as eating is, or an analysis machine that takes the item
and time (and energy), with `teaches` unchanged.

**When to revisit.** With the first ruins content, or a research
machine.

## What rain leaves is worked out, not dropped, and no water cycle (2026-12-01, 2026-12-25)

**Decision.** What rain (#99) leaves lying isn't drops that ran together.
It's worked out from how much rain the planet's whole land has had
(`weather::Soaked`, saved in `planet.json5`), so it's the same wherever
anyone stood as it rained, near or far, simulated or not
(`fluid::soak`, #617):

- **Puddles** lie on level ground, nothing lower within two steps, where
  a noise over the land is highest: a film just too thin to spread, more
  of them the wetter the land is, up to the share the planet's
  `weather.puddles` says. They're the same ones every time it rains.
- **Hollows** (floors of at most `weather.hollows.floor` voxels, walled
  in by whole blocks: rain would run over a slab) rise by what has fallen, up
  to a `depth`.
- Everything else (a slope, by an edge, a pond, the sea) keeps nothing:
  the rain soaks into the ground, neither made nor counted.

Each chunk remembers how much of the rain it's had (`Chunk::rain`, saved
with it) and is given the rest when it's gone over: as it loads, and in a
pass over every loaded chunk, spread over 20 seconds, each time the land
is a step (a film's depth, or an eighth of the puddles) wetter or drier.
So what somebody bails out of a hollow comes back only with more rain.
A chunk with a hollow that may reach into land not loaded yet waits for it.
The land dries as a film of the rain's fluid would, slower at night and
in the rain, and its puddles shrink with it rather than thinning one by
one. What's left and what dries is counted (`FluidStats::rained`,
`evaporated`). It isn't an edit: a chunk nothing else touched isn't saved
again for it, and is given it again when it loads, so those two counts can
hold it twice.

Before #616 rain was drops of a twentieth of a block that landed on every
column within 48 blocks of a player and flowed. They ran down every slope
a ledge at a time in ever thinner films, about 730 voxel steps each,
which kept flow at its budget and redrew chunks for as long as it rained;
they covered the land near players in films and filled its hollows to
the brim, and left the land further off dry. Drops still fall there, but
only those that touch a fluid the rain reacts with (lava) land
(`fluid::rain`).

The weather is one state for the whole world (dry, or raining at a
strength), its spells picked from the world's seed and the time each was
due (a jump in the time, `time set`, changes it once, from where it
lands). The client eases the sky's grey in and out over 8 seconds and
draws streaks around the camera, as the planet's `look` has them.
Gameplay daylight (`day::daylight`, solar panels) doesn't dim in the
rain; only how the sky looks does.

**What's wrong with it.** Rain never runs off: a gutter, or a pond bigger
than a hollow, gets nothing from the slopes over it, and hollows keep what
they've gathered for good. The distant land drawn past the loaded chunks
shows no puddles. Lava far from every player doesn't react with the rain.
A planet nobody is on doesn't get wetter or drier. Glass counts as a roof.
One weather per planet, with no local fronts. Seasonal snow and hail
contribute water directly. There is no frozen layer on the ground.

**What should replace it.** Weather by region (fronts that move, a
biome's own climate) when biomes have it, with a `Soaked` for each region;
a water cycle (evaporation feeding clouds) if it's ever worth it.

## Seasonal weather presentation (2026-12-31)

Calendars use whole days of the existing planet clock. A wet spell
selects a variant once, so a season change at midnight never cuts an
existing spell short. A variant changes how the fluid looks and sounds.
The amount that falls still goes through the same water accounting.

Until the game has a shared wind field, the renderer modulates the
authored wind with slow gusts and varies the phase of each flake. The
same gust timing and flutter frequencies work across particle types.
Replace these with that field when leaves and other effects need it.
Particles catch light from above the clouds to stay visible against
the darker sky. Like the coordinates, the date uses the HUD theme and
engine formatting. Season names come from the planet. Move “Day” and
the clock and date order into the shared UI localization data when it
exists.

## Flying through blocks isn't saved, and draws every chunk (2026-12-01)

**What we did.** N, while flying in creative, flies through blocks
(`Player::noclip`): the physics step moves the body with nothing in
its way, and it stops when flying does. It's part of the `Motion` the
client predicts and the server checks, but it isn't saved with the
player: a player who leaves inside rock comes back flying there, and
the rock holds them until they press N again. While it's on, chunk
culling (`culling`) is off, since from inside rock no opening leads
anywhere and the walk from the camera's chunk would hide everything.

**What's wrong with it.** Drawing every loaded chunk costs frame time
underground. Nothing shows the player they're inside a block (no
overlay), and nothing pushes a player out of rock when they turn it
off.

**What should replace it.** Culling that starts its walk from the
nearest open voxel, so it stays on while flying through blocks; saving
the flag with the player (a player format bump) if rejoining in rock
is a nuisance.

## Biomes: boxes in a climate, blended land, the planet's rock (2026-12-02)

**Decision.** A planet's biomes (`biomes/`) each sit in a box in its
climate (a range along each noise they name: the planet's own noises,
named by the planet, and the land's `inland` and `smooth`), and a
column is the nearest box's biome. Its land is a blend of the biomes
within `blend` of the nearest, so the ground's height, hills and
ruggedness change continuously across borders; its ground (top, soil,
depth, shore) is the nearest biome's alone, so a border is a sharp line
of blocks. The rock under everything stays the planet's, since the
generator fills whole chunks of it without looking at their columns
(`Span::rock`, the surface tracker). A biome places its own features
beside the planet's, which go everywhere: cover, trees, veins, pools, rock
formations and structures. A landmark belongs
to the biome at its center and can extend into a neighboring biome. Where both have a cover, the biome's rolls first. A
biome's grass colour is a turf material on its top, not a tint.

**What's wrong with it.** A border between two grounds is a straight
change of blocks, with no dithering. Rock can't differ by biome, and
neither can the sea, caves or the land's curves beyond the factors and
the height. Placement rates change abruptly at a biome border.

**When to revisit.** When the designer's biomes need more than the
three factors, rock of their own, or softer borders.

## Pools are closed with a rim, and only their chunks know they're there (2026-12-01)

**Decision.** A generated pool of fluid (a `pool` feature, `worldgen::pools`)
is made still by closing it: every voxel beside or under its fluid that
isn't solid ground, and every voxel with another fluid touching it or its
air, becomes the pool's `rim` block. Each chunk decides this for its own
voxels from the pool's shape, which comes from the seed and its cell
alone, so a pool split across chunks closes the same way in each. Pools
that would come near an earlier one or a structure are left out rather
than merged; a basin (a pool sunk into the top) is left out on a slope
steeper than 4 blocks, or under the sea's level, and no tree grows in it.

**What's wrong with it.** The rim shows: a pool by a cave or down a
slope has a wall of stone where the ground fell away, rather than the
ground shaped around it. Only a chunk's own generation knows about a
basin: the surface tracker (`light::surface`) and distant land
(`worldgen::far`) take the generator's tops, so an unloaded column over
a basin is lit and drawn as if it were full until its chunks load
(#450 covers features in distant land). Basins are a pool's lobes' lower
halves cut to the lowest top over them, not shaped by the land's noise.
The rim goes where the ground isn't solid by the generator's reckoning
(air, the cover, another fluid): a mod's ground or vein block that
leaves room for fluid (a porous gravel) counts as closed, and a pocket
beside it would seep into it.

**What would replace it.** Pools shaped with the land: the density
noise hollowing a basin and the rim made of the ground around it (soil
by the soil, rock under it), and the surface tracker and distant land
asking the plan, pools and all, as they would for structures and trees.
## The simulation distance freezes chunks as if unloaded (2026-12-02)

Past `StreamingSettings::simulation` from every player (8 chunks by
default; the land loads out to 24), chunks stay loaded and drawn but are
`Frozen` (`defaria_server::simulation`), and do what an unloaded chunk
does: fluid stops at their edge, their machines and their share of
networks stop, their random and scheduled ticks wait. Thawing reuses
loading's machinery: the chunk catches up from when it froze
(`SimulatedUntil`, `catch_up`), with catch-up's limits (machines on a
network, and fluid, random and scheduled ticks, don't make up the time),
and its fluid is woken.

Shortcuts to revisit:

- Only chunks and their block entities freeze. Dropped items and other
  entities in a frozen chunk still move and expire, and fluid already
  flowing toward a frozen chunk waits at its edge as at an unloaded one.
- The distances are global on a server (`--radius`, `--simulation`); a
  player's `settings.json5` sets them only in single player (on the
  Settings screen, "View distance" and "Active distance"), passed on to
  the running server as they change. Per-player distances would need each
  player's reach on the server, as distant land's levels are.
- Whether a chunk is simulated is worked out for every loaded chunk
  each time a player crosses into another chunk: a few thousand checks,
  cheap now, but a spatial index would do it for the changed ring only.


## The hand is drawn close, inside the body, not in a pass of its own (2026-12-01)

**What we did.** The first-person hand and what it holds (`hand`) are
drawn by the same camera as the world, but small and close, and from the
eyes rather than from where they are in the world (`hand/material.rs`; see
"Physics is precise far away, but drawing isn't"): everything within `hand::MAX_REACH` (0.17 blocks) of the
eyes, which is inside the player's own body: the body reaches 0.18 above
the eyes standing (0.2 swimming flat) and 0.3 to each side, and keeps
walls and ceilings that far away, so the hand never reaches into one. A
test holds the pose to it. It's lit by the light
of the voxel the eyes are in (and the light the item in hand gives off),
not per face by the world's light. What the hand and arm look like is the
planet's player's `look` (boxes of one colour each), kept to a room the
test holds inside the body whatever a mod draws. How it's posed and swings
(`POSE`) is the engine's, the same for every player.

**What's wrong with it.** The view's field of view (sprinting widens
it) changes how big the hand looks. A pose that reached further out
would clip; `POSE` has to stay inside the body. Flying through blocks,
the hand is inside them like the eyes. Another mod's player can't swing or
hold things differently, and boxes have no texture.

**What should replace it.** A second camera drawing only the hand over
the world with its own depth, if the hand needs to reach further. A
projection of its own in the hand's shader, if it should look the same at
every field of view. The
pose as part of the `look`, once a second player needs its own; a textured
model for the hand, once there's art for one.

## Rock formations are shapes roughened by noise, and only their chunks know they're there (2026-12-02)

**Decision.** A `rock` feature (`worldgen::rocks`) is one of five forms
(boulder, outcrop, spire, column, arch), each a shape worked out voxel by voxel
from a few numbers picked from the seed, its surface pushed in and out
by 3D noise. It stands on the ground's top in the column it's placed in,
and parts on the ground reach down to it where it falls away. Formations
may overlap one another and go over anything that isn't a fluid, but
none is placed where it would rest on a pool's basin or the sea, stand
over a cave's mouth or through a structure. A placement can cover the whole
planet or belong to a biome.

**What's wrong with it.** The forms are fixed in code: a mod can size and
roughen them, not draw new ones (a structure can, but can't vary). Like
basins, the surface tracker (`light::surface`) and distant land
(`worldgen::far`) don't know about them, so an unloaded column under an
arch or beside a spire takes the sky as the generator's ground has it
until it loads. Distant land draws trees and structures where no chunk
has been changed, but no formations or pools, and its trees aren't kept
off them as the chunks' are.

**What would replace it.** Forms as data (a list of lumps, columns and
rings in a feature file), and the surface tracker and distant land
asking the plan, formations and all.

## Looped sounds are worked out by each client, from what it's sent (2026-12-02)

**Decision.** Machines' running sounds, flowing fluid, rain and a
planet's ambience (#336) loop on the client
(`defaria_client::ambience`), from what it already has: a machine is
heard while its voxel is in its active state, so a machine's `sound`
needs an `active_state` (pumps and outlets gained a `running` property
for it, and are active while they move fluid); fluid is heard where the
amounts say it falls or runs (by the mesher's threshold for drawing a
surface flowing, and also where it spreads onto dry ground),
each chunk's flowing voxels of a fluid as one loop from their middle,
found again whenever the chunk changes; rain is as loud as the client's
eased rain, and quieter by the sky light at the eyes (at least 0.3 with
open sky within 12 blocks above, silent deeper); ambience goes by the
same `when` as music. Only the 8 nearest machine and fluid loops within
24 blocks play. Each loop plays its sound's first file, faded in and out
over a second.

**What's wrong with it.** Nothing muffles: rain under a roof and a
machine behind a wall are only quieter (rain) or not at all (machines),
with no filtering. A machine without an `active_state` can't sound,
and a block that isn't a machine can't loop. Fluid flow is judged from
the amounts the client was last sent, so water that has nearly levelled
can sound for a moment after it looks still, and flowing water across a
chunk's edge into one not loaded is still there. The chunks within
hearing are scanned whole each time they change, which in heavy rain is
some of the surface chunks within two chunks of the player, several
times a second.

**What should replace it.** A low-pass filter for muffling (walls
between the sound and the listener, cover over rain) once the audio
backend has one; the server saying where fluid flows, if the client's
guess proves wrong; and a block's own `loop` sound, beside a machine's,
if blocks other than machines need one.

## Above ground, the fog doesn't wait for what's under the land (2026-12-02)

**Context.** The server loads the land in every column (from a chunk
under its lowest surface up) and a box of chunks around the player,
under the land too. The fog (`crates/defaria_client/src/fog.rs`) closes
in to the nearest chunk the client has that could be drawn but isn't
yet, and to how far the server says everything has come; above ground
it's open up and down, so a chunk counts by how far it is sideways.
Each chunk the player crossed into moved the box and loaded a slice of
rock under the land a few chunks off, and made the land's lowest chunks
there drawable, which closed the fog in and let it ease back over a
second or two, again and again while walking.

**Decision.** The server says which chunks are under the land
(`ServerMessage::Chunk`'s `under_the_land`, `ServerMessage::UnderTheLand`
for those sent before the land around them was known, from
`streaming::Chunks::under_the_land`): those that aren't drawn without
the box, because a chunk around them is below the land of its column.
It also says how far out it has the land alone (`Loaded`'s `land`).
While the eyes are under the sky (`ChunkFog::under` is 0), the fog
waits for neither: beyond the box those chunks are never drawn, so it
treats them the same inside it. Underground it waits for the whole box,
as before.

**What's wrong with it.** The land's band is where the sky stops in each
column, so a cave under the land seen through its mouth, or the foot of
a cliff whose neighbours' land starts higher, can show missing for the
few frames it takes to mesh when the box reaches it, rather than behind
the fog; beyond the box they aren't drawn at all (but caves the sky
lights: see "Caves seen from the land load with it"). The flag is set when a
chunk is sent and when the land around it first becomes known; if the
land later moves (a pit dug down), it isn't sent again. Separately, while
walking, the land's radius at its far edge sometimes trails the fog's
reach by a chunk or so, which trims the fog by up to about 2% there.

**What should replace it.** Loading what can be seen (caves open to the
sky, cliff feet) with the land, and the server telling the client where
the land starts in each column as it changes, rather than a flag on
each chunk.

**When to revisit.** When caves open to the surface get big, or cliffs
show gaps at their feet.

## The box around a player widens underground (2026-12-02)

**Context.** Below the land only the box of chunks around the player is
loaded (`StreamingSettings::radius`, 4 chunks), and underground the fog
closes in to it: about 25 blocks sideways, so a cavern's far side, or a
tunnel a little way on, was lost in the fog.

**Decision.** While a player's eyes are underground (no sky light there,
`light::underground`, the fog's own rule), the server widens their box
sideways to `StreamingSettings::underground` (8 chunks; the fog then
reaches about 90 blocks), and narrows it again once the eyes have been
under the sky for five seconds
(`defaria_server::streaming::underground`), so walking in and out of a
cave's mouth doesn't load and unload the ring between each time. Up and
down it stays as it was. The server's `Loaded` says the box it was
worked out for (`box_radius`); the client sizes the underground fog by
it, and keeps the narrow box's word (or the one before it, if better)
while the wide one's catches up, so the fog narrows smoothly going under
rather than snapping in. The rock under the land counts against the fog
only once the eyes are all the way under (the fog no longer open up and
down). The land's
unload margin reaches sideways and up but not down, so a narrowed box's
ring under the land goes rather than staying while the player is near.

**What's wrong with it.** Going underground loads about four times the
chunks around the player at once, nearest first, while the fog closes in
and opens as they come; and the wider box is rock as much as cave.

**What should replace it.** Loading the caves themselves (what's open
around the player) rather than a box of rock.

**When to revisit.** If going underground hitches, or caves get bigger
than the box.

## Caves seen from the land load with it (2026-12-03)

**Context.** Beyond the box around a player only the land loads, each
column's band, from a chunk under the lowest surface around it. A cave
mouth in a hillside or a pit wall is in the land, but the tunnel behind
it runs on under the ground, below the band: the tunnel's chunk in the
band had a neighbour that wasn't loaded, so it wasn't drawn (a chunk is
drawn once all 26 around it are loaded), and from outside the sky showed
through the mouth until the box came near.

**Decision.** The sky's light says what's seen from outside
(`defaria_server::streaming::caves`): a loaded chunk with any sky light
in it and a neighbour under the land is the lit edge of a cave, and every
chunk under the land within `CAVE_REACH` (2) chunks of it loads with the
land, out to `CAVE_DEPTH` (4) chunks under it. So the lit chunk is drawn,
and the dark stretch after it too; as those load, their light says
whether the cave goes on lit (a shaft straight down stays lit). Chunks
that hold the surface never count, as the band has everything around
them, so it costs only where caves open: about 5% more chunks around the
base game's start.

**What's wrong with it.** A cave is loaded only as far as two chunks past
its light: a long tunnel still shows the sky through its far end from
outside, a small spot of it (a straight one, or one sloping on down, as
generated tunnels do, even from near its mouth). It's worked out from the light, so it
follows the light settling (a cave lit only after its chunks load is taken
in when its light comes). And the chunks under the land are loaded whole,
rock and all, a cube around each lit edge.

**What should replace it.** A walk through what's open from the lit
edges (as `culling` does on the client), loading the chunks a cave runs
through however dark, rather than a cube around the light; or drawing
what's not loaded under the land dark rather than as sky.

**When to revisit.** If long straight caves become common, or the extra
chunks cost too much.

### Respawn messages

The server still sends plain text for death and respawn notices, including a
skipped bed or a move to a refuge. Move these together to message keys and
mod-defined strings when chat supports localized notices.

## Keep the full player view loaded in caves (2026-12-30)

This supersedes the underground widening and skylit cave loading decisions
of 2026-12-02. Noclip can take the eyes from sunlight through solid rock
into an opening in a few frames. Neither the sky light at the eyes nor
light spreading from a tunnel mouth predicts which chunks will be seen.

The player cylinder uses the configured render distance at every height.
It keeps its existing four levels above and below the player. The surface
band still follows terrain beyond those levels so mountains and valleys
stay visible. It always includes the previous four levels of cave depth
and a neighbour for meshing. Overlaps count once. These are engine
streaming budgets, shared across planets. Simulation distance stays
separate. The rendered eye determines culling, and fog colour can still
change in the dark without changing the horizon.

The tradeoff is more resident chunks and longer initial loads. At radius
24 the cylinder alone is 16,137 chunks. A vertical step can request a disk
of 1,793 chunks. The outer layer counts toward settling but doesn't pull
in horizontal fog. Very fast movement can still outrun generation. If
that becomes limiting, improve the throughput for uniform chunks and
measure with scenarios/cave-flight.txt before changing coverage.

Only the meshes under the surface use the finite vertical edge and the
full-resolution radius when distant land is enabled. Tile geometry
cannot continue an excavated tunnel. A bit in the mesh tag shares the
existing fade binding so this stays independent of the light at the eye.
See scenarios/cave-edges.txt for a shaft and a long lit tunnel.

## Creative names every variant on its item's page (2026-12-31, 2027-01-01)

Players compare colors and materials by name without hovering over each
icon. That was a palette of a catalog group's own; now it's rows of named
choices on the item's page, one for each property, as crafting has. Back
keeps the search and scroll position. Names and properties come from the
mods. The client supplies its own words, such as “Back” and “Made by”, until
the UI has a shared catalog of translatable strings.

## Portable power readouts

The client formats joules, health, charge and the generic insufficient
power message alongside its existing durability and mining labels. Move
these together to a shared UI translation catalog when one is available.
The mod sets the warning fraction and gives equipment-specific instructions
in the item descriptions.
