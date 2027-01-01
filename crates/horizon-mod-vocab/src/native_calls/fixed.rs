//! Values whose published bytes always have one length: numbers, arrays of them, and the handles
//! made of them. A native module writes these on its stack.
use crate::*;

/// Such a value.
pub trait Fixed: Copy {
    /// The length of its published bytes.
    const SIZE: usize;
    /// Writes them at the start of `out`, and returns what is left.
    fn write(self, out: &mut [u8]) -> &mut [u8];
    /// A value whose every number differs, by the numbers after `last`.
    #[cfg(test)]
    fn sample(last: &mut u8) -> Self;
}

macro_rules! numbers {
    ($($ty:ty),*) => {$(
        impl Fixed for $ty {
            const SIZE: usize = size_of::<Self>();
            #[inline(always)]
            fn write(self, out: &mut [u8]) -> &mut [u8] {
                let (head, rest) = out.split_first_chunk_mut().expect("sized by `SIZE`");
                *head = self.to_le_bytes();
                rest
            }
            #[cfg(test)]
            fn sample(last: &mut u8) -> Self {
                Self::from_le_bytes(std::array::from_fn(|_| {
                    *last += 1;
                    *last
                }))
            }
        }
    )*};
}
numbers!(u8, i8, u16, i16, u32, i32, u64, i64, u128, i128, f32, f64);

impl Fixed for bool {
    const SIZE: usize = 1;
    #[inline(always)]
    fn write(self, out: &mut [u8]) -> &mut [u8] {
        u8::from(self).write(out)
    }
    #[cfg(test)]
    fn sample(_: &mut u8) -> Self {
        true
    }
}

impl Fixed for usize {
    const SIZE: usize = 8;
    #[inline(always)]
    fn write(self, out: &mut [u8]) -> &mut [u8] {
        (self as u64).write(out)
    }
    #[cfg(test)]
    fn sample(last: &mut u8) -> Self {
        u64::sample(last) as usize
    }
}

impl<T: Fixed, const N: usize> Fixed for [T; N] {
    const SIZE: usize = T::SIZE * N;
    #[inline(always)]
    fn write(self, mut out: &mut [u8]) -> &mut [u8] {
        for item in self {
            out = item.write(out);
        }
        out
    }
    #[cfg(test)]
    fn sample(last: &mut u8) -> Self {
        std::array::from_fn(|_| T::sample(last))
    }
}

/// An argument of `host_text!`: a fixed value, or a lent text.
pub trait Short {
    /// The length of its published bytes.
    fn size(&self) -> usize;
    /// Writes them at the start of `out`, and returns what is left.
    fn write_short(self, out: &mut [u8]) -> &mut [u8];
}
impl<T: Fixed> Short for T {
    #[inline(always)]
    fn size(&self) -> usize {
        T::SIZE
    }
    #[inline(always)]
    fn write_short(self, out: &mut [u8]) -> &mut [u8] {
        Fixed::write(self, out)
    }
}
impl Short for &str {
    #[inline(always)]
    fn size(&self) -> usize {
        self.len().saturating_add(4)
    }
    #[inline(always)]
    fn write_short(self, out: &mut [u8]) -> &mut [u8] {
        // A text that reaches here was found to fit the stack.
        let out = Fixed::write(self.len() as u32, out);
        let (text, rest) = out.split_at_mut(self.len());
        text.copy_from_slice(self.as_bytes());
        rest
    }
}

/// Each handle with its fields in order. The generator writes the arguments of a call this way
/// when `FIXED_HANDLES` in `horizon-mod-api-gen/src/wire/calls.rs` names their types.
macro_rules! handles {
    ($($name:ident { $($field:tt: $ty:ty),+ })*) => {
        $(impl Fixed for $name {
            const SIZE: usize = 0 $(+ <$ty>::SIZE)+;
            #[inline(always)]
            fn write(self, out: &mut [u8]) -> &mut [u8] {
                $(let out = self.$field.write(out);)+
                out
            }
            #[cfg(test)]
            fn sample(last: &mut u8) -> Self {
                Self { $($field: Fixed::sample(last)),+ }
            }
        })*

        #[test]
        fn every_handle_is_written_as_its_codec_writes_it() {
            $({
                let handle = $name::sample(&mut 0);
                let mut published = wire::Writer::new();
                published.put(&handle);
                let mut fixed = [0xAA; $name::SIZE];
                assert!(handle.write(&mut fixed).is_empty());
                assert_eq!(fixed, published.bytes(), stringify!($name));
            })*
        }
    };
}
handles! {
    WorldEpoch { 0: u64 }
    BlockKey { 0: u32 }
    DimensionKey { 0: u32 }
    EffectKey { 0: u32 }
    FluidKey { 0: u32 }
    ItemKey { 0: u32 }
    TagKey { 0: u32 }
    LevelRef { epoch: WorldEpoch, dimension: DimensionKey, generation: u32 }
    ChunkRef { level: LevelRef, pos: [i32; 2] }
    RaidRef { level: LevelRef, id: i32 }
    BlockEntityRef { level: LevelRef, position: [i32; 3], generation: u64 }
    EntityRef { epoch: WorldEpoch, id: u32 }
    PlayerRef { entity: EntityRef, uuid: u128 }
    MenuRef { player: PlayerRef, window: i32, generation: u64 }
    LivingRef { 0: EntityRef }
    MobRef { 0: EntityRef }
    DisplayRef { 0: EntityRef }
    MinecartRef { 0: EntityRef }
    MerchantRef { 0: EntityRef }
    ItemEntityRef { 0: EntityRef }
    ProjectileRef { 0: EntityRef }
    DragonRef { 0: EntityRef }
    FishingHookRef { 0: EntityRef }
    UnspawnedMobRef { epoch: WorldEpoch, lend: u64 }
    ObjectiveRef { epoch: WorldEpoch, instance: u64 }
    BossBarRef { epoch: WorldEpoch, uuid: u128 }
}

#[test]
fn numbers_and_arrays_are_written_as_their_codecs_write_them() {
    fn check<T: Fixed + wire::Wire>(value: T) {
        let mut published = wire::Writer::new();
        published.put(&value);
        let mut fixed = vec![0xAA; T::SIZE];
        assert!(value.write(&mut fixed).is_empty());
        assert_eq!(fixed, published.bytes());
    }
    check(true);
    check(false);
    check(i8::MIN);
    check(200u8);
    check(i16::MIN);
    check(u16::MAX - 1);
    check(-7i32);
    check(0x0102_0304u32);
    check(-0.0f32);
    check(i64::MIN + 5);
    check(0x0102_0304_0506_0708u64);
    check(f64::NAN);
    check(usize::MAX - 9);
    check(u128::MAX - 3);
    check(i128::MIN + 3);
    check([1.5f64, -2.0, f64::INFINITY]);
    check([[1.0f32, 2.0], [3.0, 4.0], [5.0, 6.0], [7.0, 8.0]]);
}
