//! Paths, errors and small borrowed editors.
use crate::wire::{Put, Reader, Wire, WireError, Writer, layout_name};
use crate::{DebugRendererControl, FeatureError, StarMeshEdit};
use horizon_core::random::InvalidBound;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Paths keep the platform's own encoding, so a name that is not Unicode survives. Both sides
/// of a native module are one target.
impl Put for Path {
    fn put_to(&self, out: &mut Writer) {
        #[cfg(unix)]
        out.put(std::os::unix::ffi::OsStrExt::as_bytes(self.as_os_str()));
        #[cfg(windows)]
        out.put(
            &std::os::windows::ffi::OsStrExt::encode_wide(self.as_os_str()).collect::<Vec<u16>>(),
        );
        #[cfg(not(any(unix, windows)))]
        match self.to_str() {
            Some(text) => out.put(text),
            None => out.fail(WireError::Utf8),
        }
    }
}

impl Wire for PathBuf {
    const LAYOUT_SEED: u64 = layout_name("PathBuf");
    const MIN: usize = 4;
    fn put(&self, out: &mut Writer) {
        self.as_path().put_to(out);
    }
    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        #[cfg(unix)]
        let path =
            <OsString as std::os::unix::ffi::OsStringExt>::from_vec(input.take::<Vec<u8>>()?);
        #[cfg(windows)]
        let path =
            <OsString as std::os::windows::ffi::OsStringExt>::from_wide(&input.take::<Vec<u16>>()?);
        #[cfg(not(any(unix, windows)))]
        let path: OsString = input.take::<String>()?.into();
        Ok(Self::from(path))
    }
}

/// It says all it has to by being there.
impl Wire for InvalidBound {
    const LAYOUT_SEED: u64 = layout_name("InvalidBound");
    const MIN: usize = 0;
    fn put(&self, _: &mut Writer) {}
    fn take(_: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(Self)
    }
}

/// The cause a feature error had in the module, as the text it displays.
#[derive(Debug)]
struct Cause(String);
impl std::fmt::Display for Cause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Cause {}

/// What a feature answers for a module that stopped.
impl From<(crate::Identifier, String)> for FeatureError {
    fn from((id, message): (crate::Identifier, String)) -> Self {
        Self::new(Cause(format!("{id}: {message}")))
    }
}
/// What a holder set answers for a module that stopped.
impl From<(crate::Identifier, String)> for crate::HolderSetError {
    fn from((id, message): (crate::Identifier, String)) -> Self {
        Self(format!("{id}: {message}"))
    }
}

/// An error object can't leave its image: its whole chain crosses as text.
impl Wire for FeatureError {
    const LAYOUT_SEED: u64 = layout_name("FeatureError");
    const MIN: usize = 4;
    fn put(&self, out: &mut Writer) {
        let mut text = self.to_string();
        // The first source is the wrapped cause, whose text the error already shows.
        let mut source = std::error::Error::source(self).and_then(std::error::Error::source);
        while let Some(cause) = source {
            text.push_str(": ");
            text.push_str(&cause.to_string());
            source = cause.source();
        }
        out.put_str(&text);
    }
    fn take(input: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(Self::new(Cause(input.take()?)))
    }
}

impl<'a> StarMeshEdit<'a> {
    // hidden: native transport of the borrowed mesh.
    #[doc(hidden)]
    pub fn __native_owned(&self) -> Vec<[f32; 3]> {
        self.vertices().to_vec()
    }
    // hidden: native transport of the borrowed mesh.
    #[doc(hidden)]
    pub fn __native_lend(vertices: &'a mut Vec<[f32; 3]>) -> Self {
        Self::new(vertices)
    }
    // hidden: native transport of the borrowed mesh; the editor's own limits apply again.
    #[doc(hidden)]
    pub fn __native_apply(&mut self, vertices: Vec<[f32; 3]>) {
        if vertices != self.vertices()
            && let Err(reason) = self.replace(vertices)
        {
            log::error!("a native module's star mesh was refused: {reason:?}");
        }
    }
}

impl DebugRendererControl {
    // hidden: native transport of the draw decision, (built in, cancelled).
    #[doc(hidden)]
    pub fn __native_owned(&self) -> (bool, bool) {
        (self.built_in(), self.builtin_cancelled())
    }
    // hidden: native transport of the draw decision.
    #[doc(hidden)]
    pub fn __native_lend(owned: &mut (bool, bool)) -> Self {
        let control = Self::new(owned.0);
        if owned.1 {
            control.cancel_builtin();
        }
        control
    }
    // hidden: native transport of the draw decision; a listener only ever cancels.
    #[doc(hidden)]
    pub fn __native_apply(&self, owned: (bool, bool)) {
        if owned.1 {
            self.cancel_builtin();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_paths_keep_names_that_are_not_unicode() {
        #[cfg(unix)]
        let path = PathBuf::from(<OsString as std::os::unix::ffi::OsStringExt>::from_vec(
            vec![b'/', 0xff, b'a'],
        ));
        #[cfg(windows)]
        let path = PathBuf::from(<OsString as std::os::windows::ffi::OsStringExt>::from_wide(
            &[67, 58, 92, 0xd800],
        ));
        #[cfg(not(any(unix, windows)))]
        let path = PathBuf::from("/a");
        let mut out = Writer::new();
        out.put(path.as_path());
        out.put(&path);
        let mut input = Reader::new(out.bytes());
        assert_eq!(input.take::<PathBuf>(), Ok(path.clone()));
        assert_eq!(input.take::<PathBuf>(), Ok(path));
        assert!(input.rest().is_empty());

        // A path cut short is refused, whatever of it arrived.
        for end in 0..out.bytes().len() / 2 {
            let mut input = Reader::new(&out.bytes()[..end]);
            assert!(input.take::<PathBuf>().is_err(), "{end}");
        }
    }

    #[test]
    fn a_feature_error_crosses_with_its_causes() {
        #[derive(Debug)]
        struct Outer(Cause);
        impl std::fmt::Display for Outer {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("no tree")
            }
        }
        impl std::error::Error for Outer {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                Some(&self.0)
            }
        }
        let mut out = Writer::new();
        out.put(&FeatureError::new(Outer(Cause("no ground".into()))));
        let back: FeatureError = Reader::decode(out.bytes()).unwrap();
        assert_eq!(back.to_string(), "no tree: no ground");
    }

    #[test]
    fn a_star_mesh_comes_back_through_the_editors_limits() {
        let mut stars = vec![[1.0; 3]; 3];
        let mut mesh = StarMeshEdit::new(&mut stars);
        mesh.__native_apply(vec![[2.0; 3]; 2]);
        assert_eq!(mesh.vertices(), [[1.0; 3]; 3]);
        mesh.__native_apply(vec![[2.0; 3]; 6]);
        assert_eq!(mesh.vertices(), [[2.0; 3]; 6]);
    }

    #[test]
    fn only_a_built_in_renderer_is_cancelled_from_a_module() {
        for (built_in, cancelled) in [(true, true), (false, false)] {
            let control = DebugRendererControl::new(built_in);
            let mut owned = control.__native_owned();
            let lent = DebugRendererControl::__native_lend(&mut owned);
            lent.cancel_builtin();
            control.__native_apply(lent.__native_owned());
            assert_eq!(control.builtin_cancelled(), cancelled);
        }
    }
}
