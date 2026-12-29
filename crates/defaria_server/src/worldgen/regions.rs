//! Compare regional maps without loading millions of chunks. The same
//! climate and land inputs drive both the survey and generated columns.
use super::*;

#[derive(Default, Debug)]
struct Survey {
    area: [usize; 3],
    borders: [usize; 3],
    runs: [usize; 3],
}

fn survey(planet: &Planet, seed: u64) -> Survey {
    let climate = Climate::new(seed, planet.biomes.as_ref().unwrap());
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
    println!("{seed}: {stats:?}");
    stats
}

#[test]
fn broad_regions_can_all_meet_without_a_strip_in_between() {
    let content = content::Content::load(content::MODS_DIR);
    let planet = content.planet().unwrap();
    for seed in [TerrainSettings::default().seed, 0, 14, 99, 1001] {
        let stats = survey(planet, seed);
        assert!(stats.borders.iter().all(|&n| n > 0), "{seed}: {stats:?}");
        assert!(
            stats.area.iter().all(|&n| n > 65536 / 6),
            "{seed}: {stats:?}"
        );
        // Mean contiguous run along both axes, in blocks, counting partial
        // runs at the edges.
        let widths: [usize; 3] = std::array::from_fn(|i| 32 * stats.area[i] / stats.runs[i]);
        println!("{seed} mean widths {widths:?}");
    }
}

#[test]
fn milkcaps_are_scarce_and_none_grow_in_the_valleys() {
    let base = content::Content::load(content::MODS_DIR);
    let planet = base.planet().unwrap();
    let cap = base.default_state("defaria:milkcap").unwrap();
    let regions = &planet.biomes.as_ref().unwrap().list;
    let rates: Vec<u64> = (regions.iter())
        .map(|region| {
            (planet.covers.iter())
                .chain(&region.features.covers)
                .filter(|c| c.blocks.contains(&cap))
                .map(|c| c.per_thousand)
                .sum()
        })
        .collect();
    assert_eq!(rates, [2, 3, 0]);
}

/// What nine 48-square digs yield, three in each biome. Count distinct
/// blocks recovered from chunks, so caves and overlapping deposits matter.
/// Assign an ore block to the first matching vein only.
#[test]
fn the_base_game_has_regional_deposits() {
    let base = content::Content::load(content::MODS_DIR);
    let planet = base.planet().unwrap();
    let ore = |id| {
        base.block_state("defaria:stone", &[("rock", "defaria:stone"), ("ore", id)])
            .unwrap()
    };
    let ores = [
        ore("defaria:brindle"),
        ore("defaria:luma"),
        ore("defaria:veyrite"),
        ore("defaria:volcanite"),
        base.default_state("defaria:sunstone").unwrap(),
    ];
    let mut deposits = [[0usize; 5]; 3];
    for seed in [TerrainSettings::default().seed, 14, 99] {
        let climate = Climate::new(seed, planet.biomes.as_ref().unwrap());
        // Pick one square wholly in each biome, nearest the origin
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
        let terrain = Terrain::new(seed, planet);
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
                for pos in vein.blocks {
                    if at(pos) != block || !seen.insert(pos) {
                        continue;
                    }
                    let col = terrain.column_at(pos.x, pos.z);
                    assert_eq!(col.biome as usize, region);
                    if kind == 2 {
                        assert!(col.top - 1 - pos.y >= 54);
                    }
                    deposits[region][kind] += 1;
                }
            }
        }
    }
    println!("Regional yields {deposits:?}");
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
        ore("defaria:brindle"),
        ore("defaria:luma"),
        ore("defaria:volcanite"),
    ];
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
                    let is = |id| !block.is_air() && base.block_of(block).id == id;
                    if col.biome == 2 {
                        assert!(
                            !is("defaria:milkcap") && !is("defaria:ribbon_grass"),
                            "{seed} {pos}"
                        );
                    }
                    stones += usize::from(is("defaria:loose_stone"));
                    handles += usize::from(is("defaria:rattlebrush") || is("defaria:loose_stick"));
                    wood += usize::from(t.blocks.is_log(block));
                    caps += usize::from(is("defaria:milkcap"));
                    tufts += usize::from(is("defaria:ribbon_grass"));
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
        (59, 18, 88, "milkcap"),
        (62, 22, 18, "wick_tip"),
        (65, 21, 19, "ribbon_grass"),
        (60, 22, 18, "ribbon_grass"),
        (60, 14, 66, "sunstone"),
    ] {
        let pos = IVec3::new(x, y, z);
        assert_eq!(base.block_of(at(pos)).id, format!("defaria:{id}"), "{pos}");
    }
    for (x, y, z, id) in [
        (56, 12, 97, "volcanite"),
        (50, 8, 88, "brindle"),
        (61, 8, 92, "luma"),
        (32, -37, -31, "veyrite"),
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

/// The Lush Forest's loose sticks are of the woods that grow around them:
/// of each wood's, most have more of its trees near than of the others',
/// the rest being where two stands meet or by a stray.
#[test]
fn the_base_games_loose_sticks_lie_among_their_trees() {
    let base = content::Content::load(content::MODS_DIR);
    let t = Terrain::new(TerrainSettings::default().seed, base.planet().unwrap());
    let mut at = super::tests::generated(&t);
    let wood = |state| {
        let values = &base.state(state).values;
        let (_, wood) = values.iter().find(|(name, _)| name == "wood").unwrap();
        wood.clone()
    };
    let (min, max) = (IVec2::splat(-256), IVec2::splat(256));
    let trees: Vec<(IVec2, String)> = (t.trees(min, max).iter())
        .map(|tree| {
            let log = t.blocks.tree_part(tree.kind, Part::Log);
            (tree.root.xz(), wood(log))
        })
        .collect();
    let mut seen = std::collections::BTreeMap::<String, [usize; 2]>::new();
    for (x, z) in (min.x..max.x).flat_map(|x| (min.y..max.y).map(move |z| (x, z))) {
        let column = t.column_at(x, z);
        let block = at(IVec3::new(x, column.top, z));
        if column.biome != 0 || base.block_of(block).id != "defaria:loose_stick" {
            continue;
        }
        let near: Vec<&String> = (trees.iter())
            .filter(|(root, _)| root.distance_squared(IVec2::new(x, z)) <= 12 * 12)
            .map(|(_, wood)| wood)
            .collect();
        if near.is_empty() {
            continue;
        }
        let stick = wood(block);
        let own = near.iter().filter(|&&wood| *wood == stick).count();
        seen.entry(stick).or_default()[usize::from(own * 2 > near.len())] += 1;
    }
    println!("sticks by wood, [among others, among their own]: {seen:?}");
    assert_eq!(seen.len(), 2, "{seen:?}");
    for (wood, [others, own]) in seen {
        assert!(own >= 20 && own > others * 2, "{wood}: {own} to {others}");
    }
}
