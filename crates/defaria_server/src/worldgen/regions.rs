//! Compare regional maps without loading millions of chunks. The same
//! climate and land inputs drive both the survey and generated columns.
use super::*;

#[derive(Default, Debug)]
struct Survey {
    area: [usize; 3],
    borders: [usize; 3],
    runs: [usize; 3],
}

fn survey(planet: &Planet, generator: u32, seed: u64) -> Survey {
    let climate = Climate::new(seed, planet.biomes_for(generator).unwrap());
    let shape = TerrainShape::new(seed, planet.shape.land().unwrap(), Some(climate));
    let mut stats = Survey::default();
    let mut above = [None; 256];
    for (row, z) in (-2048..2048).step_by(16).enumerate() {
        let mut left = None;
        let mut line = String::new();
        for (col, x) in (-2048..2048).step_by(16).enumerate() {
            let here = shape.blend_at(x, z).biome as usize;
            if row % 8 == 0 && col % 4 == 0 {
                line.push(['F', '.', 'V'][here]);
            }
            stats.area[here] += 1;
            for prior in [left, above[col]] {
                if prior != Some(here) {
                    stats.runs[here] += 1;
                    if let Some(other) = prior {
                        // The pair is indexed by the biome it leaves out.
                        stats.borders[3 - other - here] += 1;
                    }
                }
            }
            left = Some(here);
            above[col] = left;
        }
        if !line.is_empty() {
            println!("{line}");
        }
    }
    println!("{seed} generator {generator}: {stats:?}");
    stats
}

#[test]
fn broader_regions_can_all_meet_without_a_strip_in_between() {
    let content = content::Content::load(content::MODS_DIR);
    let planet = content.planet().unwrap();
    let mut old = Survey::default();
    let mut new = Survey::default();
    for seed in [TerrainSettings::default().seed, 0, 14, 99, 1001] {
        for (version, total) in [(6, &mut old), (GENERATOR, &mut new)] {
            let stats = survey(planet, version, seed);
            if version == GENERATOR {
                assert!(stats.borders.iter().all(|&n| n > 0), "{seed}: {stats:?}");
                assert!(
                    stats.area.iter().all(|&n| n > 65536 / 6),
                    "{seed}: {stats:?}"
                );
            }
            for i in 0..3 {
                total.area[i] += stats.area[i];
                total.runs[i] += stats.runs[i];
            }
        }
    }
    // Mean contiguous run along both axes, counting partial runs at
    // the edges. Even the narrowest region should get much wider.
    let widths = |s: &Survey| -> [usize; 3] { std::array::from_fn(|i| 32 * s.area[i] / s.runs[i]) };
    let (before, after) = (widths(&old), widths(&new));
    println!(
        "mean widths {before:?} -> {after:?}, areas {:?} -> {:?}",
        old.area, new.area
    );
    for i in 0..3 {
        assert!(after[i] * 4 > before[i] * 5, "{before:?} -> {after:?}");
    }
    let spread = |a: [usize; 3]| a.iter().max().unwrap() - a.iter().min().unwrap();
    assert!(spread(new.area) < spread(old.area), "{old:?} -> {new:?}");
}

/// Compare both sides of a saved chunk boundary against the former
/// layout, including the switches for each pre-regional generator.
#[test]
fn earlier_worlds_keep_their_region_lists_and_chunks() {
    let content = content::Content::load(content::MODS_DIR);
    let planet = content.planet().unwrap();
    let mut former = planet.clone();
    let old = former.earlier_regions.remove(0);
    assert_eq!(old.through, 6);
    former.biomes = old.biomes;
    former.trees = old.features.trees;
    former.covers = old.features.covers;
    former.structures = old.features.structures;
    former.pools = old.features.pools;
    former.rocks = old.features.rocks;
    former.veins = old.features.veins;
    let seed = TerrainSettings::default().seed;
    for version in 1..=6 {
        assert_eq!(planet.biomes_for(version).is_some(), version >= 3);
        let expected = Terrain::with_generator(seed, version, &former);
        let actual = Terrain::with_generator(seed, version, planet);
        for x in [3, 4] {
            for y in [-2, 0, 1] {
                let coord = ChunkCoord(IVec3::new(x, y, 1));
                let a = actual.chunk(coord);
                let b = expected.chunk(coord);
                let size = CHUNK_SIZE as i32;
                for i in 0..size.pow(3) {
                    let at = IVec3::new(i % size, i / size % size, i / size / size);
                    assert_eq!(a.at(at), b.at(at), "{version} {coord:?} {at}");
                    assert_eq!(a.fluid_at(at), b.fluid_at(at), "{version} {coord:?} {at}");
                }
            }
        }
    }
}

/// Independent landmarks from the last generator-six build on the
/// original tour seed. Catch accidental edits to the retained lists
/// themselves, including the stump's bulk and the old shared mines.
#[test]
fn the_original_mines_and_fossil_survive_in_generator_six() {
    let base = content::Content::load(content::MODS_DIR);
    let t = Terrain::with_generator(233_808_922, 6, base.planet().unwrap());
    let mut at = super::tests::generated(&t);
    for (x, y, z, id) in [
        (64, 14, 92, "defaria:coal"),
        (79, 14, 98, "defaria:iron"),
        (55, 12, 73, "defaria:copper"),
        (53, -11, 98, "defaria:gold"),
    ] {
        let pos = IVec3::new(x, y, z);
        assert_eq!(
            at(pos),
            base.block_state("defaria:stone", &[("rock", "defaria:stone"), ("ore", id)])
                .unwrap(),
            "{pos}"
        );
    }
    assert_eq!(
        at(IVec3::new(67, 12, 94)),
        base.default_state("defaria:sunstone").unwrap()
    );
    let trunk = IVec3::new(-35, 41, -157);
    let old = t
        .rocks(trunk.xz(), trunk.xz())
        .into_iter()
        .find(|r| r.base == trunk)
        .unwrap();
    assert_eq!(old.blocks.len(), 965);
    let wood = base.default_state("defaria:petrified_wood").unwrap();
    assert_eq!(at(trunk + IVec3::Y * 7), wood);
}

#[test]
fn forest_and_meadow_milkcaps_are_scarcer_than_before() {
    let base = content::Content::load(content::MODS_DIR);
    let planet = base.planet().unwrap();
    let cap = base.default_state("defaria:mushroom").unwrap();
    let rates = |version| {
        let covers = planet
            .earlier_regions_for(version)
            .map_or(&planet.covers, |e| &e.features.covers);
        planet
            .biomes_for(version)
            .unwrap()
            .list
            .iter()
            .map(|region| {
                covers
                    .iter()
                    .chain(&region.features.covers)
                    .filter(|c| c.block == cap)
                    .map(|c| c.per_thousand)
                    .sum::<u64>()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(rates(6), [5, 8, 5]);
    assert_eq!(rates(GENERATOR), [2, 3, 0]);
}

/// Compare the same nine 48-square digs before and after. Count distinct
/// blocks recovered from chunks, so caves and overlapping deposits matter.
/// Assign an ore block to the first matching vein only.
#[test]
fn the_base_game_has_fewer_smaller_regional_deposits() {
    let base = content::Content::load(content::MODS_DIR);
    let planet = base.planet().unwrap();
    let ore = |id| {
        base.block_state("defaria:stone", &[("rock", "defaria:stone"), ("ore", id)])
            .unwrap()
    };
    let ores = [
        ore("defaria:iron"),
        ore("defaria:copper"),
        ore("defaria:gold"),
        ore("defaria:coal"),
        base.default_state("defaria:sunstone").unwrap(),
    ];
    let mut deposits = [[0usize; 5]; 3];
    let mut totals = [(0usize, 0usize); 2];
    for seed in [TerrainSettings::default().seed, 14, 99] {
        let climate = Climate::new(seed, planet.biomes.as_ref().unwrap());
        // Pick one square wholly in each new biome, nearest the origin
        // first, without favouring land over sea or avoiding caves.
        let mut sites = [None; 3];
        let mut candidates = Vec::new();
        for x in -16..16 {
            for z in -16..16 {
                candidates.push(IVec2::new(x, z) * 64);
            }
        }
        candidates.sort_by_key(|p| p.length_squared());
        let biome =
            |p: IVec2| climate.at(p.x as f32 + 0.5, p.y as f32 + 0.5, 0., 0.).biome as usize;
        for min in candidates {
            let i = biome(min);
            if sites[i].is_none()
                && (0..48).all(|z| (0..48).all(|x| biome(min + IVec2::new(x, z)) == i))
            {
                sites[i] = Some(min);
            }
            if sites.iter().all(Option::is_some) {
                break;
            }
        }
        for (index, version) in [6, GENERATOR].into_iter().enumerate() {
            let terrain = Terrain::with_generator(seed, version, planet);
            for (region, site) in sites.iter().enumerate() {
                let min = site.unwrap();
                let max = min + 47;
                let mut seen = std::collections::HashSet::new();
                let mut at = super::tests::generated(&terrain);
                for vein in terrain.veins(min, max) {
                    if vein.start.xz().cmplt(min).any() || vein.start.xz().cmpgt(max).any() {
                        continue;
                    }
                    let block = terrain.lodes.veins()[vein.kind].vein.block;
                    let kind = ores.iter().position(|&b| b == block).unwrap();
                    let before = seen.len();
                    for pos in vein.blocks {
                        if at(pos) != block || !seen.insert(pos) {
                            continue;
                        }
                        if version == GENERATOR {
                            let col = terrain.column_at(pos.x, pos.z);
                            assert_eq!(col.biome as usize, region);
                            if kind == 2 {
                                assert!(col.top - 1 - pos.y >= 54);
                            }
                            deposits[region][kind] += 1;
                        }
                    }
                    if seen.len() > before {
                        totals[index].0 += 1;
                    }
                }
                totals[index].1 += seen.len();
            }
        }
    }
    let [(old, old_blocks), (new, new_blocks)] = totals;
    let count_ratio = new as f32 / old as f32;
    let size_ratio = (new_blocks as f32 / old_blocks as f32) / count_ratio;
    println!(
        "Deposits and blocks {totals:?}, ratios {count_ratio:.3} and {size_ratio:.3}. Regional yields {deposits:?}"
    );
    assert!((0.60..0.70).contains(&count_ratio));
    assert!((0.67..0.83).contains(&size_ratio));
    let [forest, meadow, valleys] = deposits;
    assert!(forest[0] > meadow[0] && forest[0] > valleys[0]);
    assert!(meadow[1] > forest[1] && forest[1] > 0 && valleys[1] == 0);
    assert!(forest[2] == 0 && meadow[2] == 0 && valleys[2] > 0);
    assert!(valleys[3] > forest[3] && forest[3] > meadow[3]);
    assert!(meadow[4] > valleys[4] && valleys[4] > 0 && forest[4] == 0);
    // Two casings (generator and separator), fuel for thirteen ingots
    // and, outside the valleys, the coil and separator's Luma.
    for region in deposits {
        assert!(region[0] >= 10 && region[3] >= 3);
    }
    assert!(forest[1] >= 3 && meadow[1] >= 3);
}

/// Check real, dry gather sites on a short walk and the rock a pick
/// can reach before deep mining. A valley start needs to leave for Luma.
#[test]
fn the_base_game_supports_survival_starts_in_all_three_regions() {
    let base = content::Content::load(content::MODS_DIR);
    let mut starts = [0; 3];
    let ore = |id| {
        base.block_state("defaria:stone", &[("rock", "defaria:stone"), ("ore", id)])
            .unwrap()
    };
    let ores = [
        ore("defaria:iron"),
        ore("defaria:copper"),
        ore("defaria:coal"),
    ];
    let stone = base.default_state("defaria:loose_stone").unwrap();
    let brush = base.default_state("defaria:dead_bush").unwrap();
    let grass = base.default_state("defaria:tuft").unwrap();
    let food = base.default_state("defaria:mushroom").unwrap();
    for seed in [TerrainSettings::default().seed, 0, 14, 99, 1001] {
        let t = Terrain::new(seed, base.planet().unwrap());
        let start = crate::spawn::Start::on(&t).feet.floor().as_ivec3().xz();
        let region = t.column_at(start.x, start.y).biome;
        starts[region as usize] += 1;
        let mut at = super::tests::generated(&t);
        let mut supplies = |mid: IVec2, radius: i32| {
            let (mut stones, mut handles, mut wood, mut caps, mut tufts) = (0, 0, 0, 0, 0);
            let mut minerals = [0; 3];
            for x in mid.x - radius..mid.x + radius {
                for z in mid.y - radius..mid.y + radius {
                    let col = t.column_at(x, z);
                    if col.top < t.blocks.sea.level {
                        continue;
                    }
                    let pos = IVec3::new(x, col.top, z);
                    let block = at(pos);
                    if col.biome == 2 {
                        assert!(block != food && block != grass, "{seed} {pos}");
                    }
                    stones += usize::from(block == stone);
                    handles += usize::from(
                        block == brush
                            || (!block.is_air()
                                && base.block_of(block).id == "defaria:loose_stick"),
                    );
                    wood += usize::from(t.blocks.is_log(block));
                    caps += usize::from(block == food);
                    tufts += usize::from(block == grass);
                    for depth in 1..=30 {
                        let rock = at(pos - IVec3::Y * (1 + depth));
                        if let Some(i) = ores.iter().position(|&ore| ore == rock) {
                            minerals[i] += 1;
                        }
                    }
                }
            }
            (stones, handles, wood, caps, tufts, minerals)
        };
        let (stones, handles, wood, caps, tufts, minerals) = supplies(start, 32);
        println!(
            "Seed {seed} at {start:?} in {region}: {stones} stones, {handles} handles, {wood} logs, {caps} caps, {tufts} tufts, Brindle/Luma/Volcanite {minerals:?}"
        );
        assert!(stones >= 8 && handles >= 2 && wood > 0, "{seed}");
        assert!(minerals[0] >= 10 && minerals[2] >= 3, "{seed}");
        if region == 2 {
            // Search dry patches near the valley for the first food
            // and wire metal. Check actual columns, not biome names.
            let nearby = (1_i32..=4).flat_map(|r| {
                (-r..=r).flat_map(move |x| {
                    (-r..=r).filter_map(move |z| {
                        (x.abs().max(z.abs()) == r).then_some(start + IVec2::new(x, z) * 64)
                    })
                })
            });
            let destination = nearby
                .filter(|mid| {
                    let col = t.column_at(mid.x, mid.y);
                    col.biome != 2 && col.top > t.blocks.sea.level
                })
                .find(|&mid| {
                    let (_, _, _, caps, _, minerals) = supplies(mid, 16);
                    caps > 0 && minerals[1] >= 3
                })
                .expect("food and wire metal near the valley");
            println!("Valley {seed} Milkcap and Luma within 16 of {destination}");
        } else {
            assert!(minerals[1] >= 3 && tufts >= 2 && caps > 0, "{seed}");
        }
    }
    assert!(starts.iter().all(|&n| n > 0), "{starts:?}");
}

/// Fixed harvest and mine stops in the first walk, plus the two
/// transitions that a player following the northward route should see.
#[test]
fn the_base_game_walk_reaches_the_lantern_and_early_machines() {
    let base = content::Content::load(content::MODS_DIR);
    let t = Terrain::new(TerrainSettings::default().seed, base.planet().unwrap());
    let mut at = super::tests::generated(&t);
    for (z, b) in [(92, 0), (77, 0), (76, 1), (-37, 1), (-38, 2), (-51, 2)] {
        assert_eq!(t.column_at(64, z).biome, b, "z={z}");
    }
    for (x, y, z, id) in [
        (69, 18, 94, "loose_stick"),
        (59, 19, 90, "loose_stone"),
        (68, 19, 88, "loose_stone"),
        (62, 19, 86, "loose_stone"),
        (70, 18, 81, "loose_stone"),
        (59, 18, 88, "mushroom"),
        (62, 22, 18, "wick_tip"),
        (65, 21, 19, "tuft"),
        (60, 22, 18, "tuft"),
        (60, 14, 66, "sunstone"),
    ] {
        let pos = IVec3::new(x, y, z);
        assert_eq!(base.block_of(at(pos)).id, format!("defaria:{id}"), "{pos}");
    }
    for (x, y, z, id) in [
        (56, 12, 97, "coal"),
        (50, 8, 88, "iron"),
        (61, 8, 92, "copper"),
        (32, -37, -31, "gold"),
    ] {
        let pos = IVec3::new(x, y, z);
        assert_eq!(
            at(pos),
            base.block_state(
                "defaria:stone",
                &[("rock", "defaria:stone"), ("ore", &format!("defaria:{id}"))]
            )
            .unwrap(),
            "{pos}"
        );
    }
}
