//! Compare regional maps without loading millions of chunks. The same
//! climate and land inputs drive both the survey and generated columns.
use super::*;

#[derive(Default, Debug)]
struct Survey {
    area: [usize; 4],
    borders: [[usize; 4]; 4],
    mixed: usize,
}

fn survey(planet: &Planet, seed: u64) -> Survey {
    let climate = Climate::new(seed, planet.biomes.as_ref().unwrap());
    let shape = TerrainShape::new(seed, planet.shape.land().unwrap(), Some(climate));
    let mut stats = Survey::default();
    let mut above = [None::<usize>; 256];
    for (row, z) in (-2048..2048).step_by(16).enumerate() {
        let mut left = None;
        let mut line = String::new();
        for (col, x) in (-2048..2048).step_by(16).enumerate() {
            let blend = shape.blend_at(x, z);
            let here = blend.biome as usize;
            stats.mixed += usize::from(blend.surface != blend.biome);
            if row % 8 == 0 && col % 4 == 0 {
                line.push(['F', '.', 'V', 'M'][here]);
            }
            stats.area[here] += 1;
            for prior in [left, above[col]] {
                if let Some(other) = prior.filter(|&other| other != here) {
                    stats.borders[other][here] += 1;
                    stats.borders[here][other] += 1;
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
fn regional_biomes_follow_the_terrain_without_reshaping_it() {
    let content = content::Content::load(content::MODS_DIR);
    let planet = content.planet().unwrap();
    let seed = TerrainSettings::default().seed;
    let land = planet.shape.land().unwrap();
    let plain = TerrainShape::new(seed, land, None);
    let mut biomes = planet.biomes.clone().unwrap();
    for biome in &mut biomes.list {
        biome.land.height = 100.0;
        biome.land.rugged = 0.0;
    }
    let regional = TerrainShape::new(seed, land, Some(Climate::new(seed, &biomes)));
    let mut meadow = 0;
    for x in (-1024..1024).step_by(16) {
        for z in (-1024..1024).step_by(16) {
            let a = plain.sample(x, z);
            let b = regional.sample(x, z);
            assert_eq!((a.surface, a.rugged), (b.surface, b.rugged));
            if b.biome == 1 {
                meadow += 1;
                assert!(b.surface < 50.0, "high meadow at {x}, {z}");
            }
        }
    }
    assert!(meadow > 0);
}

#[test]
fn broad_regions_can_all_meet_without_a_strip_in_between() {
    let content = content::Content::load(content::MODS_DIR);
    let planet = content.planet().unwrap();
    for seed in [TerrainSettings::default().seed, 0, 14, 99, 1001] {
        let stats = survey(planet, seed);
        for (i, row) in stats.borders.iter().enumerate() {
            assert!(
                row.iter().enumerate().all(|(j, &n)| i == j || n > 0),
                "{seed}: {stats:?}"
            );
        }
        // Lowland biomes have less land to choose from. All four have room, and
        // the patchwork of neighboring turf stays near the boundaries.
        assert!(
            stats.area.iter().all(|&n| n > 65536 / 12),
            "{seed}: {stats:?}"
        );
        assert!((1..65536 / 8).contains(&stats.mixed), "{seed}: {stats:?}");
        let crossings: usize = stats.borders.iter().flatten().sum::<usize>() / 2;
        assert!(crossings < 2 * 256 * 255 / 16, "{seed}: {stats:?}");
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
    assert_eq!(rates, [2, 2, 0, 0]);
}

/// What twelve 48-square digs yield, three in each biome. Count distinct
/// blocks recovered from chunks, so caves and overlapping deposits matter.
/// Assign an ore block to the first matching vein only.
#[test]
fn the_base_game_has_regional_deposits() {
    let base = content::Content::load(content::MODS_DIR);
    let planet = base.planet().unwrap();
    let ore = |id| {
        base.block_state(
            "defaria:stone",
            &[("rock", "defaria:greystone"), ("ore", id)],
        )
        .unwrap()
    };
    let ores = [
        ore("defaria:brindle"),
        ore("defaria:luma"),
        ore("defaria:veyrite"),
        ore("defaria:volcanite"),
    ];
    let mut deposits = [[0usize; 4]; 4];
    for seed in [TerrainSettings::default().seed, 14, 99] {
        let climate = Climate::new(seed, planet.biomes.as_ref().unwrap());
        let shape = TerrainShape::new(seed, planet.shape.land().unwrap(), Some(climate));
        // Pick one square wholly in each biome, nearest the origin
        // first, without favouring land over sea or avoiding caves.
        let mut sites = [None; 4];
        let mut candidates = Vec::new();
        for x in -16..16 {
            for z in -16..16 {
                candidates.push(IVec2::new(x, z) * 64);
            }
        }
        candidates.sort_by_key(|p| p.length_squared());
        let biome = |p: IVec2| shape.blend_at(p.x, p.y).biome as usize;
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
                let placement = &terrain.lodes.veins()[vein.kind];
                // Compare regional veins separately from the shared deep seams.
                if placement.biome.is_none() {
                    continue;
                }
                let block = placement.vein.block;
                let kind = ores.iter().position(|&b| b == block).unwrap();
                for pos in vein.blocks {
                    if at(pos) != terrain.section(pos).at(block, pos) || !seen.insert(pos) {
                        continue;
                    }
                    let col = terrain.column_at(pos.x, pos.z);
                    assert_eq!(col.biome as usize, region);
                    if kind == 2 {
                        assert!(terrain.blocks.sea.level - pos.y >= 112);
                    }
                    deposits[region][kind] += 1;
                }
            }
        }
    }
    println!("Regional yields {deposits:?}");
    let [forest, meadow, valleys, marsh] = deposits;
    assert!(marsh[1] >= 3 && marsh[2] == 0);
    assert!(forest[0] > meadow[0] && forest[0] > valleys[0]);
    assert!(meadow[1] > forest[1] && forest[1] > 0 && valleys[1] == 0);
    assert!(forest[2] == 0 && meadow[2] == 0 && valleys[2] > 0);
    assert!(valleys[3] > forest[3] && forest[3] > meadow[3]);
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
fn the_base_game_supports_survival_starts_in_all_four_regions() {
    let base = content::Content::load(content::MODS_DIR);
    let mut starts = [0; 4];
    let ore = |id| {
        base.block_state(
            "defaria:stone",
            &[("rock", "defaria:greystone"), ("ore", id)],
        )
        .unwrap()
    };
    let ores = [
        ore("defaria:brindle"),
        ore("defaria:luma"),
        ore("defaria:volcanite"),
    ];
    for seed in [TerrainSettings::default().seed, 0, 14, 99, 1001, 2, 3, 10] {
        let t = Terrain::new(seed, base.planet().unwrap());
        let start = crate::spawn::Start::on(&t).feet.floor().as_ivec3().xz();
        let region = t.column_at(start.x, start.y).biome;
        starts[region as usize] += 1;
        let mut at = super::tests::generated(&t);
        let mut supplies = |mid: IVec2, radius: i32| {
            let (mut handles, mut wood, mut caps, mut tufts) = (0, 0, 0, 0);
            let mut matching = std::collections::HashMap::new();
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
                    if col.surface_biome == 2 {
                        assert!(
                            !is("defaria:milkcap") && !is("defaria:ribbon_grass"),
                            "{seed} {pos}"
                        );
                    }
                    if is("defaria:loose_stone") {
                        let values = &base.state(block).values;
                        let (_, rock) = values.iter().find(|(key, _)| key == "rock").unwrap();
                        *matching.entry(rock).or_insert(0usize) += 1;
                    }
                    handles += usize::from(is("defaria:rattlebrush") || is("defaria:loose_stick"));
                    wood += usize::from(t.blocks.is_log(block));
                    caps += usize::from(is("defaria:milkcap") || is("defaria:marshcap"));
                    tufts += usize::from(is("defaria:ribbon_grass") || is("defaria:silverreed"));
                    for depth in 1..=30 {
                        let rock = at(pos - IVec3::Y * (1 + depth));
                        if let Some(i) = ores.iter().position(|&ore| {
                            base.block_of(rock).id == "defaria:stone"
                                && base.state(rock).values.iter().find(|(k, _)| k == "ore")
                                    == base.state(ore).values.iter().find(|(k, _)| k == "ore")
                        }) {
                            minerals[i] += 1;
                        }
                    }
                }
            }
            let stones = matching.into_values().max().unwrap_or_default();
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
            let nearby = (1_i32..=12).flat_map(|r| {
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
            println!("Valley {seed} food and Luma within 16 of {destination}");
        } else {
            assert!(minerals[1] >= 3 && tufts >= 2 && caps > 0, "{seed}");
        }
    }
    assert!(starts.iter().all(|&n| n > 0), "{starts:?}");
}

/// Check the supplies at each stop on a walk from the forest northeast to
/// meadow, then west to the valleys. Look in the actual generated chunks.
#[test]
fn the_base_game_walk_reaches_the_lantern_and_early_machines() {
    let base = content::Content::load(content::MODS_DIR);
    let t = Terrain::new(TerrainSettings::default().seed, base.planet().unwrap());
    let mut at = super::tests::generated(&t);
    for (x, z, region, harvest, ores) in [
        (
            0,
            140,
            0,
            &[("loose_stick", 1), ("loose_stone", 4), ("milkcap", 1)][..],
            &["volcanite", "brindle", "luma"][..],
        ),
        (
            64,
            88,
            1,
            &[("wick_tip", 1), ("ribbon_grass", 2)][..],
            &["luma"][..],
        ),
        (-192, 48, 2, &[][..], &["veyrite"][..]),
    ] {
        assert_eq!(t.region(IVec2::new(x, z)), region);
        let min = IVec2::new(x, z) - 32;
        let mut counts = std::collections::HashMap::new();
        for dx in 0..64 {
            for dz in 0..64 {
                let p = min + IVec2::new(dx, dz);
                let state = at(IVec3::new(p.x, t.top(p.x, p.y), p.y));
                *counts.entry(base.block_of(state).id.as_str()).or_insert(0) += 1;
            }
        }
        for &(id, n) in harvest {
            assert!(
                counts
                    .get(format!("defaria:{id}").as_str())
                    .copied()
                    .unwrap_or(0)
                    >= n,
                "{counts:?}"
            );
        }
        let veins = t.veins(min, min + 63);
        for &id in ores {
            let want = base
                .block_state(
                    "defaria:stone",
                    &[
                        ("rock", "defaria:greystone"),
                        ("ore", &format!("defaria:{id}")),
                    ],
                )
                .unwrap();
            assert!(
                veins
                    .iter()
                    .any(|v| t.lodes.veins()[v.kind].vein.block == want
                        && v.blocks.iter().any(|&p| at(p) == t.section(p).at(want, p))),
                "missing {id} near {x}, {z}"
            );
        }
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
        if column.surface_biome != 0 || base.block_of(block).id != "defaria:loose_stick" {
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

#[test]
fn deposits_span_heights_and_match_on_both_sides_of_chunk_faces() {
    let planet = content::fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:regions")
        .unwrap();
    let terrain = Terrain::new(42, planet);
    let ground = planet.ground.rock;
    let strata = planet.strata.as_ref().unwrap();
    let size = CHUNK_SIZE as i32;
    for y in [-96, 16, 112] {
        let mut seen = std::collections::HashSet::new();
        for x in (-512..512).step_by(64) {
            for z in (-512..512).step_by(64) {
                let p = IVec3::new(x, y, z);
                let here = terrain.section(p);
                seen.insert(here.at(ground, p));
                for axis in [IVec3::X, IVec3::Y, IVec3::Z] {
                    let next = p + axis * size;
                    assert_eq!(
                        here.at(ground, next),
                        terrain.section(next).at(ground, next)
                    );
                }
            }
        }
        assert_eq!(seen.len(), strata.materials.len(), "Y {y}");
    }
}

#[test]
fn deep_weight_keeps_surface_and_changes_local_rock_below() {
    let mut planet = content::fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:regions")
        .unwrap()
        .clone();
    let weighted = Terrain::new(42, &planet);
    let strata = planet.strata.as_mut().unwrap();
    strata.deep_deposit_weight = strata.deposit_weight;
    let uniform = Terrain::new(42, &planet);
    let mut changed = 0;
    for x in (-512..512).step_by(32) {
        for z in (-512..512).step_by(32) {
            let differs = |y| {
                let p = IVec3::new(x, y, z);
                let rock = planet.ground.rock;
                weighted.section(p).at(rock, p) != uniform.section(p).at(rock, p)
            };
            assert!(!differs(32));
            changed += usize::from(differs(-256));
        }
    }
    assert!(changed > 0);
}

#[test]
fn submerged_patches_follow_strata_and_leave_banks_exposed() {
    let mut planet = content::fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:regions")
        .unwrap()
        .clone();
    planet.sea.level = 76;
    let terrain = Terrain::new(42, &planet);
    let mut variants = std::collections::HashSet::new();
    let mut sand = 0;
    let mut banks = 0;
    let mut wetlands = 0;
    for x in (-160..160).step_by(8) {
        for z in (-160..160).step_by(8) {
            let column = terrain.column_at(x, z);
            let ground = terrain.blocks.ground_of(column.surface_biome);
            if column.top > planet.sea.level || column.bare(column.top, terrain.rock_line) {
                continue;
            }
            let p = IVec3::new(x, column.top - 1, z);
            let expected = if column.top == planet.sea.level {
                banks += 1;
                ground.shore
            } else if let Some(s) = terrain.bed_patch(p.xz()) {
                let sediment = terrain.section(p).at(s, p);
                variants.insert(sediment);
                sediment
            } else {
                sand += 1;
                if column.surface_biome == 1 {
                    wetlands += 1;
                    assert_ne!(ground.bed, ground.shore);
                }
                ground.bed
            };
            assert_eq!(terrain.ground_voxel(p), expected, "{p}");
        }
    }
    assert!(
        variants.len() >= 2 && sand > 0 && banks > 0 && wetlands > 0,
        "{variants:?} {sand} {banks}"
    );
}
