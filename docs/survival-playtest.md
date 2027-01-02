# From loose stones to a return ticket

Playtest proposal for [#819](https://github.com/Rigidity/defaria/issues/819).
Start a **fresh survival world on Alderra** with `cargo play`. The base game
includes the ship parts and a short flight to Eshara. Bring everything
you need for the trip back. The air on Eshara is thin, and its surface
has no wood or food. Ships in older trial saves use different block and fuel IDs.

With the default controls, **J** opens the tasks. Pick any one and choose
**Track**. **E** opens inventory and hand crafting. **R** shows the recipes
you've discovered by carrying materials. Use an ingot, a pressed component
or charcoal in hand away from machines, then open **L** for your notes.
Gathering, First Tools and Timber all track from the start. Gathering
counts your largest stack of matching loose stones. Crafting the tools
and mining the blocks count as they happen. The remaining tasks cover
Volcanite, torches, a bedroll, running a furnace and smelting your first
Brindle ingot.
No task unlocks a recipe.

## Start with empty hands

1. Hold Mine on loose sticks and stones. Four matching stones and one stick
   make a pickaxe. Ask for the whole tool and the queue will make its head.
   Mine a plain rock block and split it into four matching loose stones.
   Add a second stick to make an axe. Chop low, walk around the stump and
   pick up the fallen logs. Save leaves for torches.
2. Save six plain rock and one log for a furnace. You can [automate it](#two-jobs-one-fire)
   before looking for metal. Look under Lush Forest
   for Brindle, under Glowing Meadow for Luma, and under
   Ancient Valleys for Volcanite. Return with a few of each instead of
   carrying all the rock. An ore block cracks by hand into a chunk and
   plain rock. Crack Volcanite ore the same way for fuel.
3. Smelt chunks using Volcanite or charcoal. Two logs cooked over wood
   give three charcoal. Each ingot needs 12 seconds of heat. A Volcanite
   burns for 60 seconds, a charcoal for five. For glass, smelt bare sand.
4. A metal pick head takes three ingots. Brindle lasts longer, while
   Luma breaks common rock in fewer hits. Either can mine Veyrite, which
   makes faster, longer-lasting tools. For mixed rock and soil try a
   drill with a three-ingot bit and a five-ingot body. Wear a charged
   Battery Pack to run it. Stop briefly when
   it runs hot. Later, press one motor and one Brindle ingot for the body.

## Two jobs, one fire

Open **J** and pick **Furnace Fittings**. After the furnace, one log
and two more blocks of plain rock make a short feed line. Any local
wood works. Save fuel for three seconds of firing.

1. Search **Cobbled** in **E** and turn one rock into cobbles.
   Load them into the furnace input with wood in Fuel. Take the smooth
   stone. Saw the log into three planks. Make one tube with a plank
   and the smooth stone, then one Batch Bin with the other two planks
   and the plain rock.
2. Sneak to put the tube on the furnace. Stand on a step to put the bin
   on the tube. Put two logs in Fuel and two matching cobbles in the bin.
   Watch the cobbles travel down and the furnace light up.
3. To leave it running through a change of product, add a second tube
   and bin below the furnace. If building from scratch, start with the
   lower bin, then stack tube, furnace, tube and bin. Use a ledge to
   reach the top. Put two matching cobbles and two matching logs
   in the top bin.
   With two logs for fuel, the lower bin should collect two smooth stone
   and three charcoal. Keep pairs of logs together. An odd log left in
   the furnace input blocks the next job.

Each bin has two slots holding up to 12 weight or 12 items apiece.
Wooden tubes move two items a second. A Brindle tube moves four and
a crate holds 900 weight. Use an ingot in hand to find the next workshop
note. Run `cargo headless scenarios/first-batches.txt --radius 4` to see
the two jobs finish.

## Leave something running

**With crates** try this vertical stack. Build from the floor up.
Sneak to place against a machine. Face the furnace toward you. Three
Brindle ingots, two sets of five matching planks and one glass cover
two crates and three tubes. Add a third crate for automatic fuel. For the cheapest
test, use just a feed crate and one tube, then collect directly from the furnace.

```text
                  chunk crate
                      tube       fuel crate
                     furnace  —  tube behind it
                      tube
                   ingot crate
```

**With power** put a wire on solid ground between a combustion generator
and a press. These two machines together cost ten Brindle ingots, three
Luma ingots and a furnace. Allow another ingot for the wire. Burn logs
in the generator or use solar panels under open sky, with batteries for
the night. Add water by bucket or face a pump into a pond and pipe its
back to the side of the press. Use one job at a time per press.

| Stock through top | Feed through back | Water | Result |
| --- | --- | --- | --- |
| 2 Brindle ingots | 1 Volcanite | ¼ | 2 alloy plates |
| 2 Brindle dust | 1 Veyrite dust | ¼ | 4 plates |
| 1 Luma ingot | — | ¼ | 8 wires, up from 6 by hand |
| 3 Luma wires | 1 plate | — | 1 motor |
| 3 Luma wires | 1 glass or 1 Glow Paste | ¼ | 1 circuit with glass, 2 with paste |
| 1 Veyrite ingot | 1 glass | ¼ | 4 circuits |
| 1 Silven Plate | 1 Amber Binder | — | 4 Light Hull panels |

To automate motors, make plates in one press and place a second below it. Route the
**first press's bottom to the second's back**. Run a crate of Luma wire
to the second's top and another crate underneath to catch motors. A
1 kW generator can run both 500 W presses. Check the receiving crate to confirm delivery.

For more yield, a separator frees the chunk and returns the rock. Tube the
chunk from its bottom and the rock from its left or right. It stops when
either has nowhere to go. A crusher turns four chunks into five dust. Veyrite
lies deep in Ancient Valleys. Try a horizontal dig there before siting
a quarry.

**Quarry.** With a press, budget nine Brindle ingots, one Luma ingot
drawn into six wires, two Volcanite, one glass and ¾ water. Make four
plates, one motor, one circuit and one casing by hand from five Brindle.
One plate remains. Clear plants first. Mount wire against the side of the
quarry and tube from its top to a crate lid outside the pit. Stand clear.
A full 3×3 shaft takes 216 seconds and 108 kJ. It also removes placed
rock. It skips obstructed columns, including water, Esharan ores and
blocks supporting a wire, and waits on full output. Move it after 24 layers.

## A factory that runs itself

One log and an ingot of any metal make four **Power Poles** by hand. Put one
beside a generator and another beside a machine up to 24 blocks away: a cable
strings itself between them. Stack poles into a mast to clear what's in the
way: click the top of the last one, and climb on something past the second. With a wrench, click one pole and then another to add or take down a
cable. Each wire or pole only holds back what goes through it, so a thin wire
to one lamp leaves the rest of the line alone.

A **Fabricator** takes a casing, a motor and two circuits, by hand. Wire it on
any side and right-click it to choose what it makes, from what you know how to
make by hand. Tube parts into its top and take what it makes from below. It
makes that one thing, so give each step its own.

On a crate's screen, switch on **Only these kinds** to keep it to what's in
it, and set **Up to** how many of each. Tubes fill machines first, then crates
told to keep something, then any other.

Hold a wrench, wire, pipe or tube and look at a line to see which way
things go, and a red box on what's full or stuck.

## A first harvest

Gather a Honeybell, two loose stones, four sticks and one Ribbon Grass.
Craft a Stone Hoe and a Watering Can by hand. Use the hoe on clear dirt
under the sun. Hold Sneak and use the Honeybell on the tilled loam. Use
the can on pond water, then on the sprout. One full can waters six dry
plots. Aim at the sprout to see progress, moisture and what would help.
Use an empty hand on a ripe flower to pick two blooms or four from a thriving crop. The
roots regrow. Break it instead to take the planting stock too. Roast two
matching blooms for 18 hunger or eat a Honeybell as it is.

With a planetary calendar, each crop gets a boost in its favorite
season. Without one, the base temperature stays at 16°C before local
sunlight, lamps, soil and rain change it.

| Soil | What to try |
| --- | --- |
| Tilled Loam | Fertile, good for a quick Honeybell in spring or Ribbon Grass in summer. |
| Tilled Sand | Drains fast. Give Duskbells some shade in autumn, then make Glow Paste or purple dye. |
| Tilled Rust Sand | Warmer. Grow Cinderblooms dry and sunny in summer for dye in the parent color. |
| Mulched Bed | Mix Dirt and Thatch. Holds water for Silverreed and keeps Stillbloom moist through winter. |

Four Ribbon Grass or Silverreed make Thatch. Existing beds are Mulched
Beds. Move a nearby wild plant onto one to start it. Change species
after a harvest for stronger growth. Stress slows or pauses a crop.
A lamp can warm and light a cold, dark plot. A glass roof keeps out rain.

A water channel level with a plot feeds both banks as long as water
remains. For automatic watering, set a Sprinkler level with eight plots
around it. Run pipe underneath to the bottom of a Tank. Connect another
pipe from its top to a Rain Catcher in open sky. Sneak and use a full can
on the tank to prime it. Rain alone also wets exposed soil.

## Run on Oil (optional)

Look for dark pools in Ancient Valleys or pockets underground on Alderra.
Press **R** and search for Oil Coke. A bucket works for a first batch.
For a continuous line, craft a Seep Refinery from a casing, three pipes
and one glass. The same machine processes Amber Seep on Eshara.

1. Place a Pump from the pool facing the bank so its intake faces you.
   Pipe its back to the top of a Tank. Pipe the bottom to either side of
   the refinery. Keep the line to one fluid at a time.
2. Tube the refinery's bottom to the top of a Combustion Generator.
   Wire the two together. With no other loads, a stick starts the first
   batch. Leave room in the fuel slot for the coke.
3. Every five seconds, 500 L and 2 kJ make one Oil Coke. A full bucket
   nets 76 kJ. At 1 kW a piece lasts 40 seconds, between a log (15)
   and Volcanite (60), or eight charcoal (5 each). It also smelts metal.
   The pump and transport need no power. When the pool runs dry, top up
   any partial batch or drain the intake by bucket before changing fluids.

Only Amber Seep yields Amber Binder. Keep charcoal or binder for the Fuel Mixer.

## Build for two launches

For the capsule below, including **two pads and controllers**, start
with a powered workshop. This is one shopping list using hand-drawn
wire, hand-built casings and the glass circuit route. It excludes tools,
meals, factory equipment, furnace fuel and generator fuel.

| Materials | Uses |
| --- | --- |
| 45 Brindle ingots, 14 Volcanite | 28 plates, two casings, three pipes, two controllers and a crate |
| 7 Luma ingots | 42 wires for motors, circuits and thrusters |
| 12 glass, 4 Ribbon Grass | Five circuits, two moss for life support, tank and windows |
| 62 planks, 8 smooth stone | Shell, seat, crate and both pads |
| 4¾ water, 16 charcoal | Wet pressing and one full tank |

1. Press five motors and five circuits. For **each controller** press two
   Brindle ingots with two circuits. For **each thruster** press six Luma
   wires with two motors. Alternatively press four Brindle dust and one
   motor. Hand craft the seat, life support, tank, crate, mixer, pipes
   and eight batches of pads. One plate remains. Pressing and mixing
   take 114 kJ on the first route.
2. Put a pipe between the powered mixer's bottom and the tank lid.
   Sixteen charcoal take 64 seconds. Pick up the full tank with a pick.
   Keep it separate from empty tanks.
3. Lay a flat 4×4 pad. Set a controller beside it. Build these layers
   directly on the pad, from left to right in the diagram. Each square
   shows the same footprint from above. Dots are empty. The lower cabin
   has one clear corner with room above for the pilot.

```text
engines     floor       cabin       windows     roof
....        ####        ####        ####        ####
TK.T        ####        #SL#        #..#        ####
....        ####        #C.#        #..#        ####
....        ####        ####        #GG#        ####
```

   T is a thruster, K the full tank, S the seat, L life support, C the
   crate, G glass and # a plank. Leave the air above the seat clear.
4. **Pack 16 more pad blocks and the other controller.** Take an axe,
   Veyrite pickaxe or drill bit, shovel, food and a light. Craft four Air Canisters from glass and
   Brindle. Pack some spare roof blocks. Seal the cabin, disconnect external
   pipes and use the controls. Inspect gaps, total weight and return
   fuel with your pack on. Two thrusters lift 300 at Alderra. At weight
   200, Eshara takes 6 fuel and the return at the same weight takes
   4.4. Added cargo changes that.
5. Check the destination says **Eshara**, leave the landing point
   blank and **Launch**. Break through the
   planks to get out. Dig out one layer under the engine row and its
   footprint, fit the second pad there and put the controller beside it.
   Clear touching terrain from the ship, close the cabin and check Alderra
   before loading more cargo.

## The landing wash

Walk north under the red bank to x 64, z 69.
Stand in Bellows to refill oxygen. Use a canister if the way back is long.
Cover slows the drain, especially at midday. Look above pools for Glass
Threads to upgrade a canister.

1. Mine the silver-blue Silven ore by the hollow with a Veyrite or better
   pickaxe or drill bit. Quarries leave it in place. Crack it by hand or
   use a Separator. Smelt the chunk with charcoal or Volcanite, then
   shape the ingot by hand into one Silven Plate.
2. Bring a bucket of Amber Seep to a powered Seep Refinery or face a Pump
   into the pool and pipe it to either side. Look for more pools underground,
   especially in the Black Basins. One Solar Panel in full sun can run the
   refinery. A full block of seep makes four binders.
3. Feed the refinery's output from below to a Fuel Mixer for one block of
   rocket fuel per binder, or send it to the back of a powered Press.
   Feed a Silven Plate through the top for four Light Hull panels.
4. Compare the same ship at the controller with three different roofs.
   Replacing a 4×4 Sailwood roof frees 8 weight with Silven Plates and
   14 with Light Hull panels. Unload the old roof before comparing.

Dig through Salt Dust in the White Flats, Rust Sand in the Fins, or
Volcanic Grit in the Black Basins. Follow the exposed rock across the
biome edges. Bring circuits and spare parts from Alderra. Brindle and
Luma do not occur in Eshara’s rock.
Try four matching loose stones for a tool head. Saltstone is light and
brittle, Finstone cuts hard, and Basin Rock lasts longest. Hollow out
a plain Finstone block by hand to make a pipe that carries lava.

## Esharan equipment

Bring a Veyrite pickaxe or a drill with a Veyrite bit for all four ores.
The three local metals make tier 4 tools. Silven swings fastest, Aurex
carries 6000 W per wire, and Cindral takes the most wear and carries lava.

| Deposit | Where to dig | Depth in blocks |
| --- | --- | --- |
| Silven | All regions, extra shallow veins in the Fins | 3–38, 2–12 in the extra veins |
| Prism Salt | White Flats | 3–18 |
| Aurex | White Flats | 16–56 |
| Cindral | Black Basins | 20–78 |

Split Prism Salt by hand for one crystal or separate it for two. Mix a
crystal with two Amber Binders by hand. One concentrate gives four blocks
of rocket fuel in the mixer. In a dry Press put Glass Threads in the top
and binder in the back for three polymers. Each makes two seals by hand.
Press an Aurex ingot with a circuit for two control chips.

Select gear in the inventory and choose **Wear**. The Prism Respirator
quarters oxygen loss. The Cindral Heat Suit cuts lava damage by 90%.
Wear either a Battery Pack or a Silven Jetpack in the backpack slot.
Insert the pack or a loose cell into a powered Battery to recharge.
Standard cells hold 100 kJ. Aurex, Prism Salt and polymer unlock 500 kJ
High-Density cells. Check the tooltip for current charge and health.
Take the pack off and click it to swap its cell. Repair a worn loose
cell with Luma or Aurex to recover capacity.

Both packs run drills and chainsaws. Only hits draw power. With the
jetpack, hold Jump to thrust upward and release to fall under gravity.
Brake before landing. If power runs out after thrust, the pack slows
your descent until touchdown. Keep it on until you land.

Upgrade a tank or crate to halve its empty weight. A High-Lift Thruster
lifts 240 on Alderra and uses 25% less fuel per unit of weight than a
standard thruster. Check the controller again after loading cargo.

## Jump to a milestone

These headless demonstrations use stocked test scenes. Run
`cargo headless scenarios/first-line.txt --radius 4` and substitute a
name below. Screenshots go under `target/scenarios/`.

| Scenario | Look for |
| --- | --- |
| `first-line.txt` | Two ingots arrive below the furnace |
| `industry.txt` | Two presses turn one batch into four motors |
| `first-harvest.txt` | Hoe, plant, refill, water and harvest in Survival |
| `growing-beds.txt` | Crop stages, furrows, sprinkler, rain storage, food and circuits |
| `automation.txt` | Oil and ore become casings and wire, over poles and through two Fabricators |
| `quarry.txt` | Two layers disappear and the crate gets the rock and ore |
| `field-notes.txt` | Open tasks, an analysed ingot and a running line |
| `expedition.txt` | Both thruster routes, fuel transfer, launch and arrival |
| `eshara.txt` | The landing wash, its pool and the exposed rock in all three biomes |
| `eshara-materials.txt` | Three soils over their rocks, ores and bricks, with a Finstone pipe |
| `eshara-walk.txt` | Walk in, refill oxygen, walk back to the landing |
| `eshara-shade.txt` | Night, a solar roof and two portable air supplies |
| `eshara-gear.txt` | Two control chips, three polymers and four blocks of fuel |
| `oil-coke.txt` | A stick starts a generator fed by its own refinery |
| `seep-refinery.txt` | Solar refining, Silven separation and smelting, fuel and hull panels |

To skip manufacturing and inspect example hulls, run
`cargo play -- --mods trial-mods` in a separate fresh world. Use
`/planet ship:yard` and the westernmost sample. Choose **Next planet**
until the controls show Eshara.

## Feedback

Where did you first need the guide? Did automation save a trip, or did
you still babysit a slot? Did you go looking for a particular biome?
Before leaving, could you tell what would stay behind? Record time to
first ingot, unattended batch and launch. The machine times above exclude
travel, search and building. The wheel, research shortcuts, additional
extraction patterns, animal interactions and longer stays on another
planet are follow-ups.
