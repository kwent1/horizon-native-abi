//! Handlers only a native module can give the game: called on worldgen or meshing workers, or
//! lent something of the game's that WebAssembly has no form for.
use crate::wire::wire_handlers::arc_handler;
use crate::wire::{Reader, Wire, WireError, Writer};
use crate::world::holder_set_type::ErasedHolderSetKind;
use crate::*;
use std::sync::Arc;

arc_handler!(dyn EntityPart, "EntityPart");
arc_handler!(dyn PresetSpawnCenter, "PresetSpawnCenter");
arc_handler!(dyn BiomeSource, "BiomeSource");
arc_handler!(dyn DensityFunctionType, "DensityFunctionType");
arc_handler!(dyn DensityFunction, "DensityFunction");
arc_handler!(dyn StructureCandidateSelector, "StructureCandidateSelector");
arc_handler!(dyn ChunkGenerator, "ChunkGenerator");
arc_handler!(dyn FeatureType, "FeatureType");
arc_handler!(dyn PlacementModifierType, "PlacementModifierType");
arc_handler!(dyn StructurePlacementType, "StructurePlacementType");
arc_handler!(dyn ErasedHolderSetKind, "ErasedHolderSetKind");
arc_handler!(dyn FaceSpritePicker, "FaceSpritePicker");
arc_handler!(dyn InventorySlot, "InventorySlot");
arc_handler!(dyn BiomeMapperType, "BiomeMapperType");
arc_handler!(dyn BiomeMapper, "BiomeMapper");
