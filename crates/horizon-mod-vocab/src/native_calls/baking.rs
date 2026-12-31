//! The resource bake's model catalog, lent for `modify_baking_result`. A module reads one model
//! at a time and sends back one list of quad edits, so no geometry it doesn't ask for crosses.
use crate::client::baked_models::built::{BakedModelFaces, BakedModelsAccess, baked_model_quad};
use crate::{
    BakedModelEditError, BakedModelKey, BakedModelQuad, BakedModelView, BakedModels,
    BakedQuadChange, Direction,
};
use std::cell::{Cell, OnceCell};

// hidden: native transport of a borrowed key.
/// [`BakedModelKey`], owned.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq, horizon_mod_api_macros::Wire)]
// exhaustive: the native transport builds and matches it
pub enum OwnedBakedModelKey {
    Variant {
        model: String,
        rotations: [u8; 3],
        uv_lock: bool,
    },
    Standalone(String),
}
impl From<BakedModelKey<'_>> for OwnedBakedModelKey {
    fn from(key: BakedModelKey<'_>) -> Self {
        match key {
            BakedModelKey::Variant {
                model,
                rotations,
                uv_lock,
            } => Self::Variant {
                model: model.to_owned(),
                rotations,
                uv_lock,
            },
            BakedModelKey::Standalone(id) => Self::Standalone(id.to_owned()),
        }
    }
}
impl OwnedBakedModelKey {
    fn key(&self) -> BakedModelKey<'_> {
        match self {
            Self::Variant {
                model,
                rotations,
                uv_lock,
            } => BakedModelKey::Variant {
                model,
                rotations: *rotations,
                uv_lock: *uv_lock,
            },
            Self::Standalone(id) => BakedModelKey::Standalone(id),
        }
    }
}

#[derive(Clone, Debug, PartialEq, horizon_mod_api_macros::Wire)]
struct OwnedQuad {
    positions: [[f32; 3]; 4],
    uvs: [[f32; 2]; 4],
    /// The index of its name in the model's `sprites`.
    sprite: u32,
    facing: Direction,
    cull_face: Option<Direction>,
    tint_index: Option<i32>,
    shade: bool,
    shade_direction_override: Option<Direction>,
    ambient_occlusion: Option<bool>,
    color: Option<i32>,
    light: [u8; 2],
}

// hidden: native transport of a borrowed model.
/// A copy of one model's geometry.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, horizon_mod_api_macros::Wire)]
// exhaustive: its fields are private
pub struct OwnedBakedModel {
    ambient_occlusion: bool,
    sprites: Vec<String>,
    quads: Vec<OwnedQuad>,
}
impl OwnedBakedModel {
    fn copy(model: BakedModelView<'_>) -> Self {
        let mut sprites: Vec<String> = Vec::new();
        let quads = model
            .quads()
            .map(|quad| {
                let sprite = sprites
                    .iter()
                    .position(|name| name == quad.sprite)
                    .unwrap_or_else(|| {
                        sprites.push(quad.sprite.to_owned());
                        sprites.len() - 1
                    });
                OwnedQuad {
                    positions: *quad.positions,
                    uvs: *quad.uvs,
                    sprite: sprite as u32,
                    facing: quad.facing,
                    cull_face: quad.cull_face,
                    tint_index: quad.tint_index,
                    shade: quad.shade,
                    shade_direction_override: quad.shade_direction_override,
                    ambient_occlusion: quad.ambient_occlusion,
                    color: quad.color,
                    light: quad.light,
                }
            })
            .collect();
        Self {
            ambient_occlusion: model.ambient_occlusion(),
            sprites,
            quads,
        }
    }
}
impl BakedModelFaces for OwnedBakedModel {
    fn ambient_occlusion(&self) -> bool {
        self.ambient_occlusion
    }
    fn quad_count(&self) -> usize {
        self.quads.len()
    }
    fn quad(&self, index: usize) -> BakedModelQuad<'_> {
        let quad = &self.quads[index];
        baked_model_quad(
            &quad.positions,
            &quad.uvs,
            &self.sprites[quad.sprite as usize],
            quad.facing,
            quad.cull_face,
            quad.tint_index,
            quad.shade,
            quad.shade_direction_override,
            quad.ambient_occlusion,
            quad.color,
            quad.light,
        )
    }
}

// hidden: the catalog's calls as a module makes them.
#[doc(hidden)]
pub trait BakedModelCalls {
    fn copy_model(&self, key: OwnedBakedModelKey) -> Option<OwnedBakedModel>;
    /// Every variant of a block state in order; none when the state has no model binding.
    fn block_state_models(
        &self,
        block: &str,
        properties: &[(&str, &str)],
    ) -> Option<Vec<(OwnedBakedModelKey, OwnedBakedModel)>>;
    /// One change for each quad of the model, in order.
    fn change_quads(
        &mut self,
        key: OwnedBakedModelKey,
        changes: Vec<BakedQuadChange>,
    ) -> Result<(), BakedModelEditError>;
}
impl BakedModelCalls for BakedModels<'_> {
    fn copy_model(&self, key: OwnedBakedModelKey) -> Option<OwnedBakedModel> {
        self.model(key.key()).map(OwnedBakedModel::copy)
    }
    fn block_state_models(
        &self,
        block: &str,
        properties: &[(&str, &str)],
    ) -> Option<Vec<(OwnedBakedModelKey, OwnedBakedModel)>> {
        let mut models = Vec::new();
        self.visit_block_state(block, properties, |key, model| {
            models.push((key.into(), OwnedBakedModel::copy(model)));
        })
        .then_some(models)
    }
    fn change_quads(
        &mut self,
        key: OwnedBakedModelKey,
        changes: Vec<BakedQuadChange>,
    ) -> Result<(), BakedModelEditError> {
        let mut changes = changes.into_iter();
        self.edit_quads(key.key(), |_| {
            changes.next().unwrap_or(BakedQuadChange::Keep)
        })
    }
}

/// Values that live as long as the arena, added through a shared borrow: views of the models a
/// module read stay valid until the hook returns.
struct Arena<T> {
    /// Bucket `i` holds `2^i` values, so none ever moves.
    buckets: [OnceCell<Vec<OnceCell<T>>>; 32],
    len: Cell<usize>,
}
impl<T> Arena<T> {
    fn new() -> Self {
        Self {
            buckets: std::array::from_fn(|_| OnceCell::new()),
            len: Cell::new(0),
        }
    }
    fn hold(&self, value: T) -> &T {
        let at = self.len.replace(self.len.get() + 1) + 1;
        let bucket = at.ilog2() as usize;
        let slots = self.buckets[bucket]
            .get_or_init(|| (0..1usize << bucket).map(|_| OnceCell::new()).collect());
        slots[at - (1 << bucket)].get_or_init(|| value)
    }
}

// hidden: a module's side of the catalog.
// no wire: borrows the call's own proxies.
// exhaustive: its fields are private, so mods cannot build or destructure it
#[doc(hidden)]
pub struct RemoteBakedModels<'a> {
    calls: &'a mut dyn BakedModelCalls,
    models: Arena<(OwnedBakedModelKey, OwnedBakedModel)>,
}
impl BakedModelsAccess for RemoteBakedModels<'_> {
    fn model(&self, key: BakedModelKey<'_>) -> Option<BakedModelView<'_>> {
        let key = OwnedBakedModelKey::from(key);
        let model = self.calls.copy_model(key.clone())?;
        Some(BakedModelView::new(&self.models.hold((key, model)).1))
    }
    fn visit_block_state<'a>(
        &'a self,
        block: &str,
        properties: &[(&str, &str)],
        visit: &mut dyn FnMut(BakedModelKey<'a>, BakedModelView<'a>),
    ) -> bool {
        let Some(models) = self.calls.block_state_models(block, properties) else {
            return false;
        };
        for model in models {
            let (key, model) = self.models.hold(model);
            visit(key.key(), BakedModelView::new(model));
        }
        true
    }
    fn edit_quads(
        &mut self,
        key: BakedModelKey<'_>,
        edit: &mut dyn FnMut(BakedModelQuad<'_>) -> BakedQuadChange,
    ) -> Result<(), BakedModelEditError> {
        let key = OwnedBakedModelKey::from(key);
        let Some(model) = self.calls.copy_model(key.clone()) else {
            return Err(BakedModelEditError::UnknownModel);
        };
        let changes: Vec<_> = BakedModelView::new(&model).quads().map(edit).collect();
        if changes
            .iter()
            .all(|change| matches!(change, BakedQuadChange::Keep))
        {
            return Ok(());
        }
        self.calls.change_quads(key, changes)
    }
}
impl<'a> BakedModels<'a> {
    // hidden: native transport of the borrowed catalog.
    #[doc(hidden)]
    pub fn __native_frame(&mut self) -> &mut dyn BakedModelCalls {
        self
    }
    // hidden: native transport of the borrowed catalog.
    #[doc(hidden)]
    pub fn __native_remote(calls: &'a mut dyn BakedModelCalls) -> RemoteBakedModels<'a> {
        RemoteBakedModels {
            calls,
            models: Arena::new(),
        }
    }
    // hidden: native transport of the borrowed catalog.
    #[doc(hidden)]
    pub fn __native_from(remote: &'a mut RemoteBakedModels<'_>) -> Self {
        Self::new(remote)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_arena_keeps_every_value_where_it_was() {
        let arena = Arena::new();
        let held: Vec<&String> = (0..100).map(|i| arena.hold(i.to_string())).collect();
        for (i, value) in held.iter().enumerate() {
            assert_eq!(**value, i.to_string());
        }
    }

    /// A catalog of one model with two quads.
    struct One(Vec<BakedQuadChange>);
    const POSITIONS: [[f32; 3]; 4] = [[0.0; 3]; 4];
    const UVS: [[f32; 2]; 4] = [[0.5; 2]; 4];
    impl BakedModelFaces for One {
        fn ambient_occlusion(&self) -> bool {
            true
        }
        fn quad_count(&self) -> usize {
            2
        }
        fn quad(&self, index: usize) -> BakedModelQuad<'_> {
            baked_model_quad(
                &POSITIONS,
                &UVS,
                ["a:top", "a:side"][index],
                Direction::Up,
                None,
                Some(index as i32),
                true,
                None,
                None,
                None,
                [0, 15],
            )
        }
    }
    const STONE: BakedModelKey<'static> = BakedModelKey::Variant {
        model: "a:stone",
        rotations: [0, 1, 0],
        uv_lock: true,
    };
    impl BakedModelsAccess for One {
        fn model(&self, key: BakedModelKey<'_>) -> Option<BakedModelView<'_>> {
            (key == STONE).then(|| BakedModelView::new(self))
        }
        fn visit_block_state<'a>(
            &'a self,
            block: &str,
            properties: &[(&str, &str)],
            visit: &mut dyn FnMut(BakedModelKey<'a>, BakedModelView<'a>),
        ) -> bool {
            if (block, properties) != ("a:stone", &[("lit", "true")]) {
                return false;
            }
            visit(STONE, BakedModelView::new(self));
            true
        }
        fn edit_quads(
            &mut self,
            _: BakedModelKey<'_>,
            edit: &mut dyn FnMut(BakedModelQuad<'_>) -> BakedQuadChange,
        ) -> Result<(), BakedModelEditError> {
            self.0 = [0, 1].map(|at| edit(self.quad(at))).into();
            Ok(())
        }
    }

    #[test]
    fn a_module_reads_and_edits_the_catalog_it_is_lent() {
        let mut one = One(Vec::new());
        let mut game = BakedModels::new(&mut one);
        let mut remote = BakedModels::__native_remote(game.__native_frame());
        let mut models = BakedModels::__native_from(&mut remote);
        let first = models.model(STONE).unwrap();
        assert!(models.model(BakedModelKey::Standalone("a:none")).is_none());
        // The first view is still good after another read.
        let sprites: Vec<_> = first.quads().map(|quad| quad.sprite).collect();
        assert_eq!(sprites, ["a:top", "a:side"]);
        let mut seen = 0;
        assert!(
            models.visit_block_state("a:stone", &[("lit", "true")], |key, model| {
                assert_eq!((key, model.quads().len()), (STONE, 2));
                seen += 1;
            })
        );
        assert_eq!(seen, 1);
        assert!(!models.visit_block_state("a:dirt", &[], |_, _| unreachable!()));
        assert_eq!(
            models.edit_quads(BakedModelKey::Standalone("a:none"), |_| unreachable!()),
            Err(BakedModelEditError::UnknownModel)
        );
        models
            .edit_quads(STONE, |quad| match quad.tint_index {
                Some(0) => BakedQuadChange::Keep,
                _ => BakedQuadChange::Remove,
            })
            .unwrap();
        assert!(matches!(
            one.0[..],
            [BakedQuadChange::Keep, BakedQuadChange::Remove]
        ));
    }
}
