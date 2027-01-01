use super::super::tests::generated;
use super::*;
use defaria_core::content::{Content, MODS_DIR, fixture};

#[test]
fn shelves_break_up_the_climb_without_adding_two_block_steps() {
    for (span, landing, grade, rise) in [
        (80, Galleries::EXIT_LANDING, Galleries::EXIT_GRADE, 48),
        (72, Galleries::EXIT_LANDING, Galleries::EXIT_GRADE, 57),
        (52, Galleries::PATH_LANDING, Galleries::PATH_GRADE, -38),
        (80, Galleries::PATH_LANDING, Galleries::PATH_GRADE, -32),
    ] {
        let mut seed = 0;
        for _ in 0..64 {
            let key = splitmix64(&mut seed);
            let mut previous = 0;
            let mut flat = 0;
            let mut longest = 0;
            for i in 0..=span {
                let t = ((i as f32 / span as f32 - landing) / grade).clamp(0., 1.);
                let y = climb(t, span as f32 * grade, rise, key);
                assert!((0..=1).contains(&((y - previous) * rise.signum())));
                flat = if y == previous && y != 0 && y != rise {
                    flat + 1
                } else {
                    0
                };
                longest = longest.max(flat);
                previous = y;
            }
            assert_eq!(previous, rise);
            if span == 80 {
                assert!(longest >= 2);
            }
        }
    }
}

#[test]
fn mouths_have_broken_banks_and_a_continuous_low_route() {
    let planet = fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:underground")
        .unwrap();
    for seed in [1, 17, 91] {
        let terrain = Terrain::new(seed, planet);
        let net = terrain.galleries.as_ref().unwrap();
        let a = net.junction(IVec3::ZERO);
        let mut b = a;
        b.pos.x += net.def.spacing;
        b.pos.y = net.sea + net.def.exit_height;
        let mut slices = vec![Vec::new(); net.def.spacing as usize + 1];
        net.path(
            a,
            b,
            a.key,
            a.pos.xz() - 48,
            b.pos.xz() + 48,
            &mut |at, cut| {
                assert!(cut.roof - cut.floor >= 3);
                slices[(at.x - a.pos.x) as usize].push((at.y, cut.floor));
            },
        );
        let mut previous = vec![a.pos.z];
        let mut last = a.pos.y;
        let mut banks = 0;
        for slice in slices {
            let y = slice.iter().map(|&(_, y)| y).min().unwrap();
            let low: Vec<_> = slice
                .iter()
                .filter(|&&(_, h)| h == y)
                .map(|&(z, _)| z)
                .collect();
            assert!((0..=1).contains(&(y - last)));
            let reachable: Vec<_> = low
                .chunk_by(|a, b| *b == *a + 1)
                .filter(|run| run.iter().any(|z| previous.contains(z)))
                .flatten()
                .copied()
                .collect();
            assert!(!reachable.is_empty());
            banks += usize::from(slice.iter().any(|&(_, h)| h >= y + 2));
            previous = reachable;
            last = y;
        }
        assert!(previous.contains(&b.pos.z));
        assert_eq!(last, b.pos.y);
        assert!(banks > 10, "flat cross-sections on seed {seed}");
    }
}

#[test]
fn raised_exits_reach_high_plateaus_in_chunks_and_distant_land() {
    let mut planet = fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:underground")
        .unwrap()
        .clone();
    let sea = planet.sea.level;
    let land = planet.shape.land_mut().unwrap();
    land.height = (sea + 60) as f32;
    land.hill_height = 0.;
    for knot in land
        .continental_height
        .iter_mut()
        .chain(&mut land.peak_height)
    {
        knot.y = 0.;
        knot.slope = 0.;
    }
    let def = planet.galleries.as_mut().unwrap();
    def.spacing = 160;
    def.entrances = 1.;
    def.exit_height = 60;
    def.clearing = 0;
    let terrain = Terrain::new(17, &planet);
    let net = terrain.galleries.as_ref().unwrap();
    let start = net.junction(IVec3::ZERO);
    let mut at = generated(&terrain);
    let mut openings = 0;
    let mut tiles = HashMap::new();
    for dir in [IVec2::X, IVec2::Y, IVec2::NEG_X, IVec2::NEG_Y] {
        let end = start.pos.xz() + dir * net.def.spacing;
        for x in end.x - 10..=end.x + 10 {
            for z in end.y - 10..=end.y + 10 {
                let col = terrain.column_at(x, z);
                let p = IVec3::new(x, col.top - 1, z);
                assert!(p.y > sea + 48);
                let (coord, _) = ChunkCoord::split(p);
                let tile = defaria_core::far::Tile::of_chunk(1, coord.0);
                let local = (p - tile.origin()) / tile.cell();
                if tile.origin() + local * tile.cell() + tile.cell() / 2 != p {
                    continue;
                }
                let cells = tiles.entry(tile).or_insert_with(|| terrain.far_tile(tile));
                let open = col.caves.unwrap().open;
                assert_eq!(open, cells.cells.at(local).is_air());
                assert_eq!(open, fixture().state(at(p)).collision.is_empty());
                openings += usize::from(open);
            }
        }
    }
    assert!(openings > 0);
}

#[test]
fn prior_worlds_and_other_planets_keep_their_caves() {
    let base = Content::load(MODS_DIR);
    assert!(base.errors.is_empty(), "{:?}", base.errors);
    for planet in &base.planets {
        let legacy = Terrain::for_generator(17, planet, 8);
        let mut original = planet.clone();
        original.galleries = None;
        original.covers.retain(|c| c.since_generator <= 8);
        let before = Terrain::new(17, &original);
        let now = Terrain::new(17, planet);
        assert_eq!(now.galleries.is_some(), planet.id == "defaria:home");
        for c in [
            IVec3::new(-3, -3, 5),
            IVec3::new(2, 1, 2),
            IVec3::new(6, -9001, 1),
        ] {
            let old = legacy.chunk(ChunkCoord(c));
            assert_eq!(before.chunk(ChunkCoord(c)), old);
            if planet.galleries.is_none() {
                assert_eq!(now.chunk(ChunkCoord(c)), old)
            }
        }
    }
}

#[test]
fn depth_bias_grows_gradually_then_stops() {
    let planet = fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:underground")
        .unwrap();
    let mut def = planet.galleries.clone().unwrap();
    def.habitats.truncate(1);
    def.depth = 100.;
    def.habitats[0].bias = 0.25;
    def.habitats[0].deep = 0.;
    let mut deeper = def.habitats[0].clone();
    deeper.bias = 0.;
    deeper.deep = 0.5;
    def.habitats.push(deeper);
    let mut net = Network::new(1, &def, 0);
    // Equal fields cancel out, leaving only the configured bias.
    for field in &mut net.regions {
        *field = density::Field::new(
            1,
            Noise3 {
                scale: def.scale,
                squash: def.squash,
                octaves: 2,
            },
        );
    }
    for (y, expected) in [(0, 0), (-49, 0), (-51, 1), (-100, 1), (-50_000, 1)] {
        assert_eq!(net.region(IVec3::new(7, y, 4)), expected);
    }
    // Even far beyond the limit the second score cannot exceed 0.5.
    net.def.habitats[0].bias = 0.6;
    assert_eq!(net.region(IVec3::new(7, -50_000, 4)), 0);
}

#[test]
fn caves_keep_varying_and_pools_are_closed_even_on_seams() {
    let base = Content::load(MODS_DIR);
    let habitats = &base.planet().unwrap().galleries.as_ref().unwrap().habitats;
    let mut regions = vec![0; habitats.len()];
    let mut pools = vec![0; habitats.len()];
    let mut yields = vec![0; habitats.len()];
    let mut seams = 0;
    let mut marked = 0;
    let mut lights = [0; 2];
    let mut growth_seams = [0; 2];
    for seed in [TerrainSettings::default().seed, 1, 17] {
        let terrain = Terrain::new(seed, base.planet().unwrap());
        let mut at = generated(&terrain);
        let net = terrain.galleries.as_ref().unwrap();
        for layer in [0, 1, 3, 4, 6, 10, 30, 310, 30_000, 300_000] {
            for x in -1..=1 {
                for z in -1..=1 {
                    let j = net.junction(IVec3::new(x, layer, z));
                    let region = net.room_region(j);
                    if layer > 10 {
                        regions[region] += 1;
                    }
                    let h = &net.def.habitats[region];
                    let p = j.pos;
                    assert!(net.sea - p.y >= h.min_depth as i32);
                    let mut water = 0;
                    let mut moss = 0;
                    let mut ore = 0;
                    let radius = (h.pool_radius.ceil() as i32).max(8);
                    for dx in -radius..=radius {
                        for dz in -radius..=radius {
                            let pos = p + IVec3::new(dx, -1, dz);
                            let block = at(pos);
                            if base.state(block).fluid.is_some() {
                                if Some(block) != h.fluid {
                                    continue;
                                }
                                water += 1;
                                // A sealed one-block plate above a vault
                                // passes the leak check but floats in midair.
                                if layer >= 6 {
                                    for down in 1..=6 {
                                        assert_eq!(
                                            base.state(at(pos - IVec3::Y * down)).fluid_room,
                                            0,
                                            "thin floor under {pos} on seed {seed}"
                                        );
                                    }
                                }
                                seams += usize::from(
                                    pos.x.rem_euclid(SIZE) == 0 || pos.z.rem_euclid(SIZE) == 0,
                                );
                                for side in
                                    [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z, IVec3::NEG_Y]
                                {
                                    let neighbor = at(pos + side);
                                    assert!(
                                        neighbor == block || base.state(neighbor).fluid_room == 0,
                                        "leak on seed {seed} at {pos} toward {side} {:?}",
                                        base.state(neighbor).name
                                    );
                                }
                            }
                            for dy in 1..=22 {
                                let here = pos + IVec3::Y * dy;
                                let growth = at(here);
                                let (kind, side) = if Some(growth) == h.plant {
                                    (0, IVec3::NEG_Y)
                                } else if Some(growth) == h.hanging {
                                    (1, IVec3::Y)
                                } else {
                                    continue;
                                };
                                let support = here + side;
                                assert!(
                                    base.supports(growth, at(support)),
                                    "unsupported on {seed} at {here}"
                                );
                                lights[kind] += 1;
                                growth_seams[kind] += usize::from(
                                    here.y.div_euclid(SIZE) != support.y.div_euclid(SIZE),
                                );
                            }
                            if region == 0 && Some(at(pos + IVec3::Y)) == h.fringe {
                                assert!(base.supports(h.fringe.unwrap(), block));
                                moss += 1;
                            }
                            if base
                                .state(block)
                                .values
                                .iter()
                                .any(|(k, v)| k == "ore" && v != "none")
                            {
                                ore += 1;
                            }
                        }
                    }
                    if water > 0 {
                        pools[region] += 1
                    }
                    if moss > 0 {
                        marked += 1;
                        assert!(water > 0, "false trail on {seed} at {p}")
                    }
                    if layer >= 6 {
                        yields[region] += ore
                    }
                }
            }
        }
    }
    eprintln!("deep habitats {regions:?}, basins {pools:?}, deep ore {yields:?}, seams {seams}");
    eprintln!("lights {lights:?}, vertical seams {growth_seams:?}, marked pools {marked}");
    assert!(growth_seams.into_iter().all(|n| n > 0));
    assert!(marked * 10 >= pools[0] * 9);
    for (i, h) in habitats.iter().enumerate() {
        if h.landmark_chance > 0. {
            continue;
        }
        assert!(regions[i] > 0, "missing habitat {i}");
        if h.fluid.is_some() {
            assert!(pools[i] > 0, "missing pools in {i}");
        }
        if h.deposit.is_some() {
            assert!(yields[i] > 0, "missing ore in {i}");
        }
    }
    assert!(seams > 50 && pools[0] > 10 && pools[2] > 10);
}

#[test]
fn neighboring_chunks_agree_in_both_orders() {
    let planet = fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:underground")
        .unwrap();
    let first = Terrain::new(13, planet);
    let second = Terrain::new(13, planet);
    let net = first.galleries.as_ref().unwrap();
    for layer in [2, 260_000] {
        let p = net.junction(IVec3::new(-1, layer, 0)).pos;
        let center = ChunkCoord::split(p).0.0;
        let mut coords = Vec::new();
        let mut chunks = Vec::new();
        for y in -1..=1 {
            for x in -1..=1 {
                for z in -1..=1 {
                    let coord = ChunkCoord(center + IVec3::new(x, y, z));
                    coords.push(coord);
                    chunks.push(first.chunk(coord));
                }
            }
        }
        for (coord, chunk) in coords.into_iter().zip(chunks).rev() {
            assert_eq!(chunk, second.chunk(coord), "{coord:?}");
        }
        let mut at = generated(&first);
        assert_eq!(at(p - IVec3::Y), planet.sea.fluid);
        assert!(at(p).is_air());
    }
}

/// Find a route using only reversible steps. No relying on a two-block
/// leap, swimming, mining or a one-way drop. Require headroom on both
/// sides of a step. Trace every tenth foothold for replay in a scenario.
#[test]
fn walk_from_daylight_past_the_old_limit_and_back() {
    let content = Content::load(MODS_DIR);
    let terrain = Terrain::new(TerrainSettings::default().seed, content.planet().unwrap());
    let spawn = crate::spawn::Start::on(&terrain)
        .feet
        .floor()
        .as_ivec3()
        .xz();
    let mut at = generated(&terrain);
    let solid = |b| !content.state(b).collision.is_empty();
    let clear = |b| !solid(b) && content.state(b).fluid.is_none();
    let mut mouths = Vec::new();
    for dx in -144..=144 {
        for dz in -144..=144 {
            let p = spawn + IVec2::new(dx, dz);
            let col = terrain.column_at(p.x, p.y);
            if !col.caves.unwrap().open {
                continue;
            }
            assert!((p - spawn).as_vec2().length() >= 28.);
            let feet = IVec3::new(p.x, col.top - 1, p.y);
            if solid(at(feet - IVec3::Y)) && clear(at(feet)) && clear(at(feet + IVec3::Y)) {
                mouths.push(feet);
            }
        }
    }
    assert!(!mouths.is_empty());
    mouths.sort_by_key(|p| (p.xz() - spawn).length_squared());
    eprintln!(
        "{} mouths {:?}",
        mouths.len(),
        mouths.iter().step_by(4).take(15).collect::<Vec<_>>()
    );
    // Start at the nearest opening, not the easiest one in the search area.
    let network = terrain.galleries.as_ref().unwrap();
    for &p in &mouths {
        let column = terrain.column_at(p.x, p.z);
        assert!(network.far_mouth(p, column.band.floor()), "{p}");
        assert!(!terrain.blocks.is_cover(at(p + IVec3::Y)), "{p}");
    }
    mouths.truncate(1);
    let mut previous = HashMap::new();
    let mut queue = VecDeque::new();
    for p in mouths {
        previous.insert(p, p);
        queue.push_back(p);
    }
    let mut deepest = IVec3::Y * 100;
    while let Some(p) = queue.pop_front() {
        if p.y < deepest.y {
            deepest = p;
        }
        if p.y <= -134 || previous.len() > 240_000 {
            break;
        }
        for dir in [IVec3::X, IVec3::Z, IVec3::NEG_X, IVec3::NEG_Z] {
            for dy in [0, 1, -1] {
                let q = p + dir + IVec3::Y * dy;
                if previous.contains_key(&q) || q.y >= terrain.top(q.x, q.z) {
                    continue;
                }
                if solid(at(q - IVec3::Y))
                    && clear(at(q))
                    && clear(at(q + IVec3::Y))
                    && (dy == 0 || clear(at(if dy > 0 { p } else { q } + IVec3::Y * 2)))
                {
                    previous.insert(q, p);
                    queue.push_back(q);
                }
            }
        }
    }
    let mut path = vec![deepest];
    while let Some(&p) = path.last() {
        if previous[&p] == p {
            break;
        }
        path.push(previous[&p]);
    }
    path.reverse();
    eprintln!(
        "{} steps, {} reachable: {:?}",
        path.len(),
        previous.len(),
        path.iter().step_by(10).collect::<Vec<_>>()
    );
    assert!(deepest.y <= -134, "{deepest}");
}

#[test]
fn relocated_spawn_and_shorelines_keep_their_roof() {
    let planet = |id: &str| fixture().planets.iter().find(|p| p.id == id).unwrap();
    let mut coast = planet("fixture:rugged").clone();
    coast.galleries = planet("fixture:underground").galleries.clone();
    let terrain = Terrain::new(TerrainSettings::default().seed, &coast);
    let center = terrain.clearing_center();
    assert_ne!(
        center,
        crate::spawn::Start::default().feet.floor().as_ivec3().xz()
    );
    let network = terrain.galleries.as_ref().unwrap();
    assert_eq!(network.spawn, center);
    let mut at = generated(&terrain);
    let mut wet = 0;
    for x in -32..=32 {
        for z in -32..=32 {
            let p = center + IVec2::new(x, z);
            let column = terrain.column_at(p.x, p.y);
            if (p - center).as_vec2().length() < network.def.clearing as f32 {
                assert!(!column.caves.unwrap().open);
            }
            if column.top < coast.sea.level {
                wet += 1;
                let bed = IVec3::new(p.x, column.top - 1, p.y);
                assert_eq!(fixture().state(at(bed)).fluid_room, 0);
                assert_eq!(at(bed + IVec3::Y), coast.sea.fluid);
            }
        }
    }
    assert!(wet > 0);
}

#[test]
fn deposit_and_basin_begin_at_the_habitats_minimum_depth() {
    let mut planet = fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:underground")
        .unwrap()
        .clone();
    let seed = TerrainSettings::default().seed;
    let terrain = Terrain::new(seed, &planet);
    let center = terrain
        .galleries
        .as_ref()
        .unwrap()
        .junction(IVec3::ZERO)
        .pos;
    let depth = (planet.sea.level - center.y) as u32;
    let mut sample = |below, limit, richness| {
        let galleries = planet.galleries.as_mut().unwrap();
        galleries.depth = limit;
        let habitat = &mut galleries.habitats[0];
        habitat.below = below;
        habitat.richness = richness;
        let ore = habitat.deposit.unwrap();
        let terrain = Terrain::new(seed, &planet);
        let mut at = generated(&terrain);
        let mut deposits = 0;
        for x in -8..=8 {
            for z in -8..=8 {
                deposits += usize::from(at(center + IVec3::new(x, -1, z)) == ore);
            }
        }
        (at(center - IVec3::Y), deposits)
    };
    let (water, deposits) = sample(depth, depth as f32, [1., 1.]);
    let (dry, none) = sample(depth + 1, depth as f32, [1., 1.]);
    // The deep endpoint applies both at the limit and beyond it.
    for limit in [depth as f32, depth as f32 / 2.] {
        assert_eq!(sample(depth, limit, [0., 1.]).1, deposits);
        assert_eq!(sample(depth, limit, [1., 0.]).1, 0);
    }
    assert_eq!(water, planet.sea.fluid);
    assert_ne!(dry, water);
    assert!(deposits > 0);
    assert_eq!(none, 0);
}

#[test]
fn smaller_basins_leave_a_wider_dry_bank() {
    let mut planet = fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:underground")
        .unwrap()
        .clone();
    let mut pool = |radius| {
        planet.galleries.as_mut().unwrap().habitats[0].pool_radius = radius;
        let terrain = Terrain::new(TerrainSettings::default().seed, &planet);
        let center = terrain
            .galleries
            .as_ref()
            .unwrap()
            .junction(IVec3::ZERO)
            .pos;
        let mut at = generated(&terrain);
        let mut count = 0;
        for x in -5..=5 {
            for z in -5..=5 {
                let offset = IVec3::new(x, -1, z);
                if at(center + offset) == planet.sea.fluid {
                    assert!(offset.xz().as_vec2().length() <= radius);
                    count += 1;
                }
            }
        }
        count
    };
    let small = pool(2.);
    assert!(small > 0 && small < pool(4.));
}

#[test]
fn dry_fringe_only_grows_on_the_configured_floor() {
    let mut planet = fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:underground")
        .unwrap()
        .clone();
    let h = &mut planet.galleries.as_mut().unwrap().habitats[0];
    h.fluid = None;
    h.floor = planet.ground.soil;
    let tuft = fixture().default_state("fixture:tuft").unwrap();
    h.fringe = Some(tuft);
    h.fringe_chance = 1.;
    let terrain = Terrain::new(TerrainSettings::default().seed, &planet);
    let center = terrain
        .galleries
        .as_ref()
        .unwrap()
        .junction(IVec3::ZERO)
        .pos;
    let mut at = generated(&terrain);
    let mut fringe = 0;
    for x in -9..=9 {
        for z in -9..=9 {
            for y in 0..=3 {
                let pos = center + IVec3::new(x, y, z);
                if at(pos) == tuft {
                    assert_eq!(at(pos - IVec3::Y), planet.ground.soil, "{pos}");
                    fringe += 1;
                }
            }
        }
    }
    assert!(fringe > 20);
}

#[test]
fn deep_bands_repeat_with_fresh_veins_across_vertical_chunk_faces() {
    let planet = fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:underground")
        .unwrap();
    let mut planet = planet.clone();
    planet.galleries = None;
    let terrain = Terrain::new(42, &planet);
    let min = IVec2::splat(-16);
    let max = IVec2::splat(15);
    let mut at = generated(&terrain);
    let mut previous = Vec::new();
    // The small seam sample can miss veins crossing the upper boundary.
    // Search a wider area at just that height, then generate one such chunk.
    let top = planet.sea.level - 180;
    let span = IVec2::splat(256);
    let tip = terrain
        .veins_between(-span, span, Some((top, top)))
        .into_iter()
        .flat_map(|vein| vein.blocks)
        .find(|pos| pos.y > top)
        .expect("a raw vein should extend above the first band");
    assert_ne!(at(tip), planet.veins[0].vein.block);
    for band in [0, 1, 16000] {
        let high = planet.sea.level - 180 - band * 32;
        let mut starts = Vec::new();
        let mut crosses = false;
        for vein in terrain.veins_between(min, max, Some((high - 31, high))) {
            if !(high - 31..=high).contains(&vein.start.y) {
                continue;
            }
            starts.push(vein.start.xz());
            for pos in vein.blocks {
                if planet.sea.level - pos.y < 180 {
                    assert_ne!(at(pos), planet.veins[0].vein.block);
                    continue;
                }
                crosses |= pos.y.div_euclid(SIZE) != vein.start.y.div_euclid(SIZE);
                assert_eq!(at(pos), planet.veins[0].vein.block);
            }
        }
        assert!(crosses);
        assert_ne!(previous, starts);
        previous = starts;
    }
}

#[test]
fn shallow_vaults_never_cut_above_their_roofs() {
    let planet = fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:underground")
        .unwrap();
    let mut net = Network::new(42, planet.galleries.as_ref().unwrap(), 12);
    net.def.start = 20;
    net.def.relief_depths = Some([0., 1.]);
    net.def.habitats[0].radius = 20.;
    net.def.habitats[0].height = 16.;
    let j = net.junction(IVec3::new(0, 0, 4));
    let mut cuts = 0;
    net.room(j, j.pos.xz() - 72, j.pos.xz() + 72, &mut |_, cut| {
        assert!(cut.floor < cut.roof);
        cuts += 1;
    });
    assert!(cuts > 0);
}

#[test]
fn rifts_break_deep_crossings_and_leave_entrances_intact() {
    let planet = fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:underground")
        .unwrap();
    let mut net = Network::new(1, planet.galleries.as_ref().unwrap(), 0);
    net.def.rift_chance = 1.;
    for (height, end_height, key) in [(-400, -400, 1), (-1200, -1200, 0), (-24, 24, 1)] {
        let a = Junction {
            pos: IVec3::new(0, height, 0),
            key,
        };
        let b = Junction {
            pos: IVec3::new(80, end_height, 0),
            key,
        };
        let mut floors = |depths| {
            net.def.rift_depths = depths;
            let mut cuts = Vec::new();
            net.path(
                a,
                b,
                key,
                IVec2::new(40, -32),
                IVec2::new(40, 32),
                &mut |_, cut| cuts.push(cut.floor),
            );
            assert!(!cuts.is_empty());
            cuts
        };
        let standard = floors([24, 48]);
        let short = floors([6, 12]);
        if end_height > 0 {
            assert_eq!(standard, short);
        } else {
            assert!(standard.iter().min() < short.iter().min());
            assert!(short.iter().all(|y| *y >= height - 12));
        }
    }
}

#[test]
fn exposed_seams_have_rock_borders_even_across_chunk_edges() {
    let planet = fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:underground")
        .unwrap();
    let net = Network::new(42, planet.galleries.as_ref().unwrap(), planet.sea.level);
    let mut edges = 0;
    for i in -4..=4 {
        let j = net.junction(IVec3::new(i, 3, 0));
        for x in -18..=18 {
            for z in -18..=18 {
                let pos = j.pos.xz() + IVec2::new(x, z);
                assert!(net.outcrop(j, pos, 15., 0.).is_none());
                if net.outcrop(j, pos, 15., 1.) != Some(true) {
                    continue;
                }
                for dir in [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y] {
                    let next = pos + dir;
                    assert!(net.outcrop(j, next, 15., 1.).is_some());
                    edges += usize::from(
                        pos.div_euclid(IVec2::splat(SIZE)) != next.div_euclid(IVec2::splat(SIZE)),
                    );
                }
            }
        }
    }
    assert!(edges > 0);
}

#[test]
fn fractured_vaults_grow_beyond_the_shallows_and_keep_level_banks() {
    let planet = fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:underground")
        .unwrap();
    let mut net = Network::new(42, planet.galleries.as_ref().unwrap(), 0);
    net.def.relief_depths = Some([80., 520.]);
    assert_eq!(net.relief(-80), 0.);
    assert_eq!(net.relief(-300), 0.5);
    assert_eq!(net.relief(-1000), 1.);
    let shape = |y| {
        let j = Junction {
            pos: IVec3::Y * y,
            key: u64::MAX,
        };
        let mut area = 0;
        let mut peak = 0;
        let mut cliff = 0;
        net.room(j, IVec2::splat(-80), IVec2::splat(80), &mut |at, c| {
            area += 1;
            peak = peak.max(c.roof - y);
            cliff = cliff.max(c.floor - y);
            if at.length_squared() <= bank_radius(net.def.habitats[c.region].pool_radius).pow(2) {
                assert_eq!(c.floor, y);
            }
        });
        (area, peak, cliff)
    };
    let shallow = shape(-64);
    let deep = shape(-520);
    assert!(deep.0 > shallow.0 * 2);
    assert!(deep.1 > MAX_ROOM_HEIGHT && deep.1 <= VAULT_HEIGHT);
    assert!(deep.2 > shallow.2);
}

#[test]
fn long_rifts_have_no_center_strip_and_arch_over_open_air() {
    let planet = fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:underground")
        .unwrap();
    let mut net = Network::new(1, planet.galleries.as_ref().unwrap(), 0);
    net.def.rift_chance = 1.;
    let a = Junction {
        pos: IVec3::new(0, -1200, 0),
        key: 0,
    };
    let b = Junction {
        pos: IVec3::new(80, -1200, 0),
        key: 0,
    };
    for arch in [false, true] {
        net.def.arch_chance = if arch { 1. } else { 0. };
        let mut slices = vec![Vec::new(); 81];
        net.path(
            a,
            b,
            0,
            IVec2::new(0, -24),
            IVec2::new(80, 24),
            &mut |at, c| {
                if at.x == 40 && at.y == -11 {
                    assert!(c.floor < -1220);
                }
                slices[at.x as usize].push((at.y, c));
            },
        );
        assert!(slices[40].iter().any(|(z, c)| *z == -11 && c.floor < -1220));
        let mut spans = 0;
        for slice in slices {
            for pair in slice.windows(2) {
                if pair[0].0 == pair[1].0 {
                    assert!(pair[0].1.roof + 2 <= pair[1].1.floor);
                    spans += 1;
                }
            }
        }
        assert_eq!(spans > 0, arch);
    }
}

#[test]
fn isolated_rooms_keep_the_approach_and_roots_stay_anchored() {
    let mut planet = fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:underground")
        .unwrap()
        .clone();
    let g = planet.galleries.as_mut().unwrap();
    let h = &mut g.habitats[1];
    g.landmark_spacing = 0;
    h.landmark_chance = 1.;
    let root = h.roots.unwrap();
    let terrain = Terrain::new(17, &planet);
    let net = terrain.galleries.as_ref().unwrap();
    assert_eq!(net.room_region(net.junction(IVec3::ZERO)), 0);
    assert_eq!(net.room_region(net.junction(IVec3::Y * 5)), 0);
    let j = net.junction(IVec3::Y * 2);
    assert_eq!(net.room_region(j), 1);
    assert_eq!(net.region(j.pos), 0);
    let mut at = generated(&terrain);
    let mut strands = 0;
    for x in -12..=12 {
        for z in -12..=12 {
            let p = j.pos + IVec3::new(x, 0, z);
            for y in 0..=MAX_ROOM_HEIGHT {
                let q = p + IVec3::Y * y;
                if at(q) == root {
                    assert!(y >= 4);
                    let above = at(q + IVec3::Y);
                    assert!(
                        !fixture().state(above).collision.is_empty(),
                        "detached at {q}"
                    );
                    strands += usize::from(above != root);
                }
            }
        }
    }
    assert!(strands > 10);
}

#[test]
fn same_landmarks_keep_their_distance_including_stacked_rooms() {
    let planet = fixture()
        .planets
        .iter()
        .find(|p| p.id == "fixture:underground")
        .unwrap();
    let mut def = planet.galleries.clone().unwrap();
    def.habitats[1].landmark_chance = 1.;
    def.habitats[1].min_depth = 0;
    def.habitats[1].max_depth = None;
    let net = Network::new(12, &def, 0);
    let mut selected = Vec::new();
    for x in -5..=5 {
        for z in -5..=5 {
            for y in 0..=10 {
                let j = net.junction(IVec3::new(x, y, z));
                assert_eq!(net.candidate(j), Some(1));
                if net.room_region(j) == 1 {
                    assert!(
                        selected
                            .iter()
                            .all(|&p: &IVec3| (j.pos - p).length_squared() >= 160 * 160)
                    );
                    selected.push(j.pos);
                }
            }
        }
    }
    assert!(selected.len() > 3);
}
