//! A chunk's biome cells, resolved in the module before they cross.
use crate::{ChunkBiomes, ChunkPos};
use std::borrow::Cow;
use std::collections::HashMap;

/// Where quart cell `at` of chunk `pos` lies in the list: vanilla's order, sections bottom to
/// top and x, then y, then z within each. `min` is the lowest quart the chunk stores.
pub(crate) fn biome_cell(pos: ChunkPos, min: i32, [x, y, z]: [i32; 3]) -> Option<usize> {
    let [x, y, z] = [
        x.checked_sub(pos.x.checked_mul(4)?)?,
        y.checked_sub(min)?,
        z.checked_sub(pos.z.checked_mul(4)?)?,
    ];
    if !(0..4).contains(&x) || !(0..4).contains(&z) || y < 0 {
        return None;
    }
    Some(((y >> 2) * 64 + x * 16 + (y & 3) * 4 + z) as usize)
}

// hidden: native transport of `ChunkBiomes::fill_biomes_from_noise`.
/// Asks `resolver` for every cell of `chunk` in vanilla's order: the names, and each cell's.
#[doc(hidden)]
pub fn resolve_biomes(
    chunk: &dyn ChunkBiomes,
    resolver: &mut dyn FnMut([i32; 3]) -> Cow<'static, str>,
) -> (Vec<String>, Vec<u16>) {
    let (pos, min) = (chunk.pos(), chunk.min_y() >> 2);
    let count = chunk.height().max(0) as usize / 4 * 16;
    let mut palette = Vec::new();
    let mut known: HashMap<Cow<'static, str>, u16> = HashMap::new();
    let cells = (0..count as i32)
        .map(|at| {
            let name = resolver([
                pos.x * 4 + (at >> 4 & 3),
                min + (at >> 6) * 4 + (at >> 2 & 3),
                pos.z * 4 + (at & 3),
            ]);
            *known.entry(name).or_insert_with_key(|name| {
                palette.push(name.to_string());
                (palette.len() - 1) as u16
            })
        })
        .collect();
    (palette, cells)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Chunk(Vec<([i32; 3], String)>);
    impl ChunkBiomes for Chunk {
        fn pos(&self) -> ChunkPos {
            ChunkPos::new(-2, 3)
        }
        fn level(&self) -> &str {
            "a:b"
        }
        fn seed(&self) -> i64 {
            0
        }
        fn min_y(&self) -> i32 {
            -64
        }
        fn height(&self) -> i32 {
            32
        }
        fn fill_biomes_from_noise(
            &mut self,
            resolver: &mut dyn FnMut([i32; 3]) -> Cow<'static, str>,
        ) {
            for section in 0..2 {
                for (x, y, z) in
                    (0..64).map(|i| (i >> 4 & 3, i >> 2 & 3, i & 3))
                {
                    let quart = [-8 + x, -16 + section * 4 + y, 12 + z];
                    self.0.push((quart, resolver(quart).into_owned()));
                }
            }
        }
    }

    #[test]
    fn resolved_cells_reach_the_positions_they_were_asked_for() {
        fn name([x, y, z]: [i32; 3]) -> Cow<'static, str> {
            format!("a:{}", (x * 7 + y * 3 + z).rem_euclid(5)).into()
        }
        let mut direct = Chunk(Vec::new());
        let mut order = Vec::new();
        direct.fill_biomes_from_noise(&mut |quart| {
            order.push(quart);
            name(quart)
        });
        let mut crossed = Chunk(Vec::new());
        let mut asked = Vec::new();
        let (palette, cells) = resolve_biomes(&crossed, &mut |quart| {
            asked.push(quart);
            name(quart)
        });
        assert_eq!(asked, order);
        assert_eq!(palette.len(), 5);
        crossed.__native_fill(palette, cells);
        assert_eq!(crossed.0, direct.0);
    }
}
