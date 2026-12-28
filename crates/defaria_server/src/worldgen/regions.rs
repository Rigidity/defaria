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
                assert!(stats.area.iter().all(|&n| n > 65536 / 6), "{seed}: {stats:?}");
            }
            for i in 0..3 {
                total.area[i] += stats.area[i];
                total.runs[i] += stats.runs[i];
            }
        }
    }
    // Mean contiguous run along both axes, counting partial runs at
    // the edges. Even the narrowest region should get much wider.
    let widths = |s: &Survey| -> [usize; 3] {
        std::array::from_fn(|i| 32 * s.area[i] / s.runs[i])
    };
    let (before, after) = (widths(&old), widths(&new));
    println!("mean widths {before:?} -> {after:?}, areas {:?} -> {:?}",old.area,new.area);
    for i in 0..3 {
        assert!(after[i] * 4 > before[i] * 5, "{before:?} -> {after:?}");
    }
    let spread = |a: [usize;3]| a.iter().max().unwrap()-a.iter().min().unwrap();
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
        let expected = Terrain::with_generator(seed,version,&former);
        let actual = Terrain::with_generator(seed,version,planet);
        for x in [3,4] {
            for y in [-2,0,1] {
                let coord = ChunkCoord(IVec3::new(x,y,1));
                let a = actual.chunk(coord);
                let b = expected.chunk(coord);
                let size = CHUNK_SIZE as i32;
                for i in 0..size.pow(3) {
                    let at = IVec3::new(i%size, i/size%size, i/size/size);
                    assert_eq!(a.at(at),b.at(at),"{version} {coord:?} {at}");
                    assert_eq!(a.fluid_at(at),b.fluid_at(at),"{version} {coord:?} {at}");
                }
            }
        }
    }
}
