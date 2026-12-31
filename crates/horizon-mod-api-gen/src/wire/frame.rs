/// One `dyn` the game lends a call: a pointer, its table, and which trait it is of.
#[derive(Clone, Copy)]
struct Lent {
    kind: u16,
    mutable: bool,
    pointer: [*mut (); 2],
}
/// What the game lends one call. No hook lends more than three, so a frame stays small: it is
/// made for every call.
pub struct Frame {
    /// Written up to `count`.
    first: [std::mem::MaybeUninit<Lent>; 3],
    count: u16,
    more: Vec<Lent>,
    newer_host: Option<(u32, fn(&mut Frame))>,
}
impl Default for Frame {
    #[inline]
    fn default() -> Self {
        Self {
            first: [const { std::mem::MaybeUninit::uninit() }; 3],
            count: 0,
            more: Vec::new(),
            newer_host: None,
        }
    }
}
// SAFETY: pointers are used only by unsafe serve during the synchronous call that lent them.
unsafe impl Send for Frame {}
impl Frame {
    /// Everything lent. A withdrawn one keeps its place, of kind 0.
    #[inline]
    fn all(&mut self) -> impl Iterator<Item = &mut Lent> {
        let count = usize::from(self.count).min(self.first.len());
        // SAFETY: `lend` wrote every one before it counted it.
        let first = self.first[..count]
            .iter_mut()
            .map(|lent| unsafe { lent.assume_init_mut() });
        first.chain(&mut self.more)
    }
    #[inline]
    fn lent(&self, kind: u16) -> Option<Lent> {
        let count = usize::from(self.count).min(self.first.len());
        // SAFETY: as in `all`.
        let first = self.first[..count]
            .iter()
            .map(|lent| unsafe { lent.assume_init_ref() });
        first
            .chain(&self.more)
            .find(|lent| lent.kind == kind)
            .copied()
    }
    /// Lends `pointer` as `kind`, in place of what was lent as that before.
    #[inline]
    fn lend(&mut self, kind: u16, mutable: bool, pointer: [*mut (); 2]) {
        self.withdraw(kind);
        let lent = Lent {
            kind,
            mutable,
            pointer,
        };
        match self.first.get_mut(usize::from(self.count)) {
            Some(slot) => {
                slot.write(lent);
                self.count += 1;
            }
            None => self.more.push(lent),
        }
    }
    #[inline]
    fn withdraw(&mut self, kind: u16) {
        if let Some(old) = self.all().find(|lent| lent.kind == kind) {
            old.kind = 0;
        }
    }
}
