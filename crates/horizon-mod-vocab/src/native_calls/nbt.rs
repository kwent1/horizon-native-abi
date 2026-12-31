//! Items and NBT, written as their published codecs write them and read as they read them. The
//! codecs clear room for the deepest tree before each tag and copy an item's components twice.
//! They stay as they are, since published mods are checked against their text, so a native
//! boundary uses these for the values that `nbt` in `horizon-mod-api-gen/src/wire/calls.rs` names.
use crate::wire::{OPTION_NONE, OPTION_SOME, Reader, Wire, WireError, Writer};
use crate::{ItemStack, Tag};
use horizon_core::nbt::{Compound, JavaString, discard_tag};

/// How deep lists and compounds may nest in a tag, as in its codec.
const CONTAINERS: usize = 512;

/// A value that holds NBT.
pub trait PutNbt {
    /// Writes its published bytes, which are the same in every revision.
    fn put_nbt(&self, out: &mut Writer);
    /// Drops it, however deep its tags are.
    fn discard(self)
    where
        Self: Sized,
    {
    }
}
/// A value that holds NBT, and owns it.
pub trait TakeNbt: Wire {
    /// Reads its published bytes.
    fn take_nbt(input: &mut Reader<'_>) -> Result<Self, WireError> {
        input.take()
    }
}

/// `out.put(value)`.
pub fn put_nbt<T: PutNbt + ?Sized>(out: &mut Writer, value: &T) {
    value.put_nbt(out);
}
/// `out.put_owned(value)`.
pub fn put_nbt_owned<T: PutNbt>(out: &mut Writer, value: T) {
    put_nbt(out, &value);
    value.discard();
}
/// `input.take()`.
pub fn take_nbt<T: TakeNbt>(input: &mut Reader<'_>) -> Result<T, WireError> {
    T::take_nbt(input)
}

enum Frame<'a> {
    List(std::slice::Iter<'a, Tag>),
    Map(std::collections::btree_map::Iter<'a, JavaString, Tag>),
}
/// Writes `tag`. `frames`, its open containers, is empty before and after.
fn put_tag<'a>(tag: &'a Tag, frames: &mut Vec<Frame<'a>>, out: &mut Writer) {
    let mut next = Some(tag);
    while let Some(tag) = next {
        match tag {
            Tag::List(_) | Tag::Compound(_) if frames.len() >= CONTAINERS => {
                out.fail(WireError::Depth);
            }
            Tag::List(values) => {
                out.put(&9u32);
                out.put_len(values.len());
                frames.push(Frame::List(values.iter()));
            }
            Tag::Compound(values) => {
                out.put(&10u32);
                out.put_len(values.len());
                frames.push(Frame::Map(values.iter()));
            }
            Tag::String(value) => {
                out.put(&8u32);
                out.put(value);
            }
            Tag::End => out.put(&0u32),
            Tag::Byte(value) => out.put(&(1u32, *value)),
            Tag::Short(value) => out.put(&(2u32, *value)),
            Tag::Int(value) => out.put(&(3u32, *value)),
            Tag::Long(value) => out.put(&(4u32, *value)),
            Tag::Float(value) => out.put(&(5u32, *value)),
            Tag::Double(value) => out.put(&(6u32, *value)),
            Tag::ByteArray(values) => {
                out.put(&7u32);
                out.put(values);
            }
            Tag::IntArray(values) => {
                out.put(&11u32);
                out.put(values);
            }
            Tag::LongArray(values) => {
                out.put(&12u32);
                out.put(values);
            }
        }
        if out.error().is_some() {
            return frames.clear();
        }
        next = loop {
            let value = match frames.last_mut() {
                None => break None,
                Some(Frame::List(values)) => values.next(),
                Some(Frame::Map(values)) => values.next().map(|(key, value)| {
                    out.put(key);
                    value
                }),
            };
            if value.is_some() {
                break value;
            }
            frames.pop();
        };
    }
}

impl PutNbt for Tag {
    fn put_nbt(&self, out: &mut Writer) {
        put_tag(self, &mut Vec::new(), out);
    }
    fn discard(self) {
        discard_tag(self);
    }
}
impl TakeNbt for Tag {}

impl PutNbt for Compound {
    fn put_nbt(&self, out: &mut Writer) {
        out.put_len(self.len());
        let mut frames = Vec::new();
        for (key, value) in self {
            out.put(key);
            put_tag(value, &mut frames, out);
        }
    }
    fn discard(self) {
        self.into_values().for_each(discard_tag);
    }
}
impl TakeNbt for Compound {}

impl PutNbt for ItemStack {
    fn put_nbt(&self, out: &mut Writer) {
        out.put(&self.item());
        out.put(&self.count());
        out.put(&self.damage_component());
        match self.components() {
            Some(components) => {
                out.put(&OPTION_SOME);
                out.nested(|out| components.as_nbt().put_nbt(out));
            }
            None => out.put(&OPTION_NONE),
        }
    }
}
impl TakeNbt for ItemStack {
    fn take_nbt(input: &mut Reader<'_>) -> Result<Self, WireError> {
        let mut stack = Self::new(input.take()?, input.take()?)
            .ok_or(WireError::Invalid("empty item stack"))?;
        if let Some(damage) = input.take::<Option<u32>>()? {
            stack.set_damage(damage);
        }
        if input.take::<Option<()>>()?.is_some() {
            stack
                .set_components(input.nested(|input| input.take::<Compound>())?)
                .map_err(|_| WireError::Invalid("invalid item components"))?;
        }
        Ok(stack)
    }
}

impl<T: PutNbt + ?Sized> PutNbt for &T {
    fn put_nbt(&self, out: &mut Writer) {
        (**self).put_nbt(out);
    }
}
impl<T: PutNbt> PutNbt for Option<T> {
    fn put_nbt(&self, out: &mut Writer) {
        match self {
            Some(value) => {
                out.put(&OPTION_SOME);
                value.put_nbt(out);
            }
            None => out.put(&OPTION_NONE),
        }
    }
    fn discard(self) {
        if let Some(value) = self {
            value.discard();
        }
    }
}
impl<T: TakeNbt> TakeNbt for Option<T> {
    fn take_nbt(input: &mut Reader<'_>) -> Result<Self, WireError> {
        input
            .take::<Option<()>>()?
            .map(|()| T::take_nbt(input))
            .transpose()
    }
}
impl<T: PutNbt> PutNbt for [T] {
    fn put_nbt(&self, out: &mut Writer) {
        out.put_len(self.len());
        self.iter().for_each(|value| value.put_nbt(out));
    }
}
impl<T: PutNbt> PutNbt for Vec<T> {
    fn put_nbt(&self, out: &mut Writer) {
        self.as_slice().put_nbt(out);
    }
    fn discard(self) {
        self.into_iter().for_each(PutNbt::discard);
    }
}
impl<T: TakeNbt> TakeNbt for Vec<T> {
    fn take_nbt(input: &mut Reader<'_>) -> Result<Self, WireError> {
        input.list_with(usize::MAX, T::take_nbt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ItemKey, wire::REVISION};

    fn text(text: &str) -> JavaString {
        JavaString::from(text)
    }
    /// One tag of each kind, with full and empty containers beside each other.
    fn every_tag() -> Compound {
        let numbers = [
            Tag::End,
            Tag::Byte(-1),
            Tag::Short(2),
            Tag::Int(-3),
            Tag::Long(4),
            Tag::Float((-0.0f32).to_bits()),
            Tag::Double(6.5f64.to_bits()),
        ];
        let inner = Compound::from([
            (text("empty"), Tag::Compound(Compound::new())),
            (text("after"), Tag::String(JavaString(vec![0xD800, 7]))),
        ]);
        let mut tags = Compound::from([
            (text("bytes"), Tag::ByteArray(vec![1, 2, 255])),
            (text("ints"), Tag::IntArray(vec![i32::MIN, 5])),
            (text("longs"), Tag::LongArray(vec![i64::MIN, 6])),
            (
                text("list"),
                Tag::List(vec![
                    Tag::List(Vec::new()),
                    Tag::Compound(inner),
                    Tag::Byte(9),
                ]),
            ),
        ]);
        tags.extend((numbers.into_iter().enumerate()).map(|(i, tag)| (text(&i.to_string()), tag)));
        tags
    }
    /// `depth` lists or compounds, one inside the other.
    fn nested(depth: usize, compound: bool) -> Tag {
        (0..depth).fold(Tag::Int(1), |inner, _| match compound {
            true => Tag::Compound(Compound::from([(text("in"), inner)])),
            false => Tag::List(vec![inner]),
        })
    }
    fn stacks() -> [ItemStack; 3] {
        let plain = ItemStack::new(ItemKey(7), 64).unwrap();
        let mut worn = ItemStack::of(ItemKey(8));
        worn.set_damage(12);
        let mut named = worn.clone();
        named.set_components(every_tag()).unwrap();
        [plain, worn, named]
    }
    /// Compares the bytes, or the refusal, for a reader of `revision` with the codec's.
    fn same_bytes<T: PutNbt + Wire>(value: T, revision: u32) {
        let [mut codec, mut lent, mut owned] = [(); 3].map(|()| Writer::for_revision(revision));
        codec.put(&value);
        put_nbt(&mut lent, &value);
        put_nbt_owned(&mut owned, value);
        for ours in [lent, owned] {
            assert_eq!(ours.error(), codec.error());
            if codec.error().is_none() {
                assert_eq!(ours.bytes(), codec.bytes());
            }
        }
    }

    #[test]
    fn nbt_is_written_and_refused_as_its_codecs_do() {
        for revision in [0, REVISION - 1, REVISION] {
            same_bytes(every_tag(), revision);
            same_bytes(Some(Tag::Compound(every_tag())), revision);
            same_bytes(None::<Compound>, revision);
            same_bytes(vec![every_tag(), Compound::new(), every_tag()], revision);
            for stack in stacks() {
                same_bytes(stack, revision);
            }
            same_bytes(stacks().map(Some).to_vec(), revision);
            same_bytes(vec![None::<ItemStack>], revision);
            for compound in [false, true] {
                for depth in [CONTAINERS, CONTAINERS + 1] {
                    same_bytes(nested(depth, compound), revision);
                    let around = Compound::from([(text("in"), nested(depth, compound))]);
                    same_bytes(around, revision);
                }
            }
        }
    }

    #[test]
    fn items_are_read_as_their_codec_reads_them() {
        let mut keys = horizon_mod_runtime::registry_keys::Requests::default();
        for slot in 0..9 {
            keys.items
                .request("example", &format!("example:{slot}"))
                .unwrap();
        }
        let keys = std::rc::Rc::new(std::cell::RefCell::new(keys));
        crate::parts::REGISTERING_KEYS.set(Some(keys));
        let sent = stacks().map(Some).to_vec();
        let mut out = Writer::new();
        out.put(&sent);
        let mut input = Reader::new(out.bytes());
        assert_eq!(
            take_nbt::<Vec<Option<ItemStack>>>(&mut input).unwrap(),
            sent
        );
        assert!(input.rest().is_empty());

        // An empty stack, two damages that differ, and a text cut short.
        let two = Compound::from([(text("minecraft:damage"), Tag::Int(3))]);
        let mut empty = Writer::new();
        empty.put(&(ItemKey(1), 0u32, None::<u32>, None::<Compound>));
        let mut conflict = Writer::new();
        conflict.put(&(ItemKey(1), 1u32, Some(2u32), Some(two)));
        let mut whole = Writer::new();
        whole.put(&stacks()[2]);
        let cut = &whole.bytes()[..whole.bytes().len() - 1];
        for bytes in [empty.bytes(), conflict.bytes(), cut] {
            let refusal = Reader::new(bytes).take::<ItemStack>().unwrap_err();
            let ours = take_nbt::<ItemStack>(&mut Reader::new(bytes)).unwrap_err();
            assert_eq!(ours, refusal);
        }
    }
}
