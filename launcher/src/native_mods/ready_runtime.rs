//! Validate the actual runtime images used by a ready-only installation.
//!
//! The signed SDK cache's stamp is a list of lengths, not per-file SHA-256.
//! The ready-made build pins the SDK record; here verify that the executable
//! and every SDK library to be copied still match that record.
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Component, Path};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Error {
    Record(String),
    ChangedRecord,
    UnsafePath(String),
    Unlisted(String),
    Read { file: String, why: String },
    Altered(String),
}

/// `identity_digest` is the digest used when selecting exact ready-made images.
/// Hash the same record and the exact runtime input paths, rather than trusting
/// an unpack stamp or a version folder. The caller supplies the streaming hash.
pub(super) fn verify<'a>(
    runtime: &Path,
    identity: &Path,
    identity_digest: &str,
    images: impl IntoIterator<Item = &'a Path>,
    linked: impl Fn(&fs::Metadata) -> bool,
    file_digest: impl Fn(&Path) -> Result<String, String>,
) -> Result<(), Error> {
    // `symlink_metadata` on a child cannot detect a linked runtime directory.
    // The launcher also checks the ancestry of this managed cache directory.
    if !fs::symlink_metadata(runtime).is_ok_and(|metadata| metadata.is_dir() && !linked(&metadata))
    {
        return Err(Error::UnsafePath("runtime".into()));
    }
    if identity.parent() != Some(runtime)
        || !fs::symlink_metadata(identity)
            .is_ok_and(|metadata| metadata.is_file() && !linked(&metadata))
    {
        return Err(Error::Record(
            "not a regular file in the runtime directory".into(),
        ));
    }
    let body = fs::read(identity).map_err(|e| Error::Record(e.to_string()))?;
    if format!("{:x}", Sha256::digest(&body)) != identity_digest {
        return Err(Error::ChangedRecord);
    }
    let record: serde_json::Value =
        serde_json::from_slice(&body).map_err(|e| Error::Record(e.to_string()))?;
    let files = record
        .get("files")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| Error::Record("missing SDK file digest map".into()))?;
    for image in images {
        let unsafe_path = || {
            Error::UnsafePath(
                image
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
                    .to_owned(),
            )
        };
        let relative = image.strip_prefix(runtime).map_err(|_| unsafe_path())?;
        // Match the forward-slash paths in the SDK record on both Unix and Windows.
        // Do not hash a file through an unexpected parent or symlink.
        let mut pieces = Vec::new();
        let mut checked = runtime.to_owned();
        let mut components = relative.components().peekable();
        while let Some(component) = components.next() {
            let Component::Normal(name) = component else {
                return Err(unsafe_path());
            };
            pieces.push(name.to_str().ok_or_else(unsafe_path)?);
            checked.push(name);
            let meta = fs::symlink_metadata(&checked).map_err(|e| Error::Read {
                file: pieces.join("/"),
                why: e.to_string(),
            })?;
            let expected_kind = if components.peek().is_some() {
                meta.is_dir()
            } else {
                meta.is_file()
            };
            if linked(&meta) || !expected_kind {
                return Err(unsafe_path());
            }
        }
        let name = pieces.join("/");
        if name.is_empty() {
            return Err(unsafe_path());
        }
        let expected = files
            .get(&name)
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| Error::Unlisted(name.clone()))?;
        let actual = file_digest(image).map_err(|why| Error::Read {
            file: name.clone(),
            why,
        })?;
        if actual != expected {
            return Err(Error::Altered(name));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    // Match native_cache::linked in the isolated verifier tests. Production supplies
    // that shared predicate, which rejects Windows junctions and other reparse points.
    fn linked(metadata: &fs::Metadata) -> bool {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            metadata.file_attributes() & 0x400 != 0
        }
        #[cfg(not(windows))]
        {
            metadata.file_type().is_symlink()
        }
    }

    fn sha256(path: &Path) -> Result<String, String> {
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    /// Real file bytes and SHA-256, not a mock of the size stamp. No sources or
    /// real game data needed; these images are never loaded or executed.
    struct Fixture {
        _home: tempfile::TempDir,
        runtime: PathBuf,
        identity: PathBuf,
        executable: PathBuf,
        library: PathBuf,
        digest: String,
    }

    impl Fixture {
        fn new() -> Self {
            let home = tempfile::tempdir().unwrap();
            let runtime = home.path().to_owned();
            fs::create_dir(runtime.join("bin")).unwrap();
            fs::create_dir(runtime.join("deps")).unwrap();
            let identity = runtime.join("horizon-prebuilt.json");
            let executable = runtime.join("bin/horizon-client");
            let library = runtime.join("deps/libgame.so");
            fs::write(&executable, b"good executable").unwrap();
            fs::write(&library, b"good library").unwrap();
            fs::write(
                &identity,
                serde_json::json!({"files":{
                    "bin/horizon-client":sha256(&executable).unwrap(),
                    "deps/libgame.so":sha256(&library).unwrap(),
                }})
                .to_string(),
            )
            .unwrap();
            let digest = sha256(&identity).unwrap();
            Self {
                _home: home,
                runtime,
                identity,
                executable,
                library,
                digest,
            }
        }

        fn verify(&self) -> Result<(), Error> {
            verify(
                &self.runtime,
                &self.identity,
                &self.digest,
                [&*self.executable, &*self.library],
                linked,
                sha256,
            )
        }
    }

    #[test]
    fn same_length_runtime_library_and_executable_mutations_are_refused() {
        let f = Fixture::new();
        assert_eq!(f.verify(), Ok(()));
        fs::write(&f.library, b"evil library").unwrap();
        assert_eq!(f.verify(), Err(Error::Altered("deps/libgame.so".into())));
        fs::write(&f.library, b"good library").unwrap();
        fs::write(&f.executable, b"evil executable").unwrap();
        assert_eq!(f.verify(), Err(Error::Altered("bin/horizon-client".into())));
    }

    #[test]
    fn a_record_changed_after_ready_selection_or_missing_a_file_is_refused() {
        let mut f = Fixture::new();
        let value = serde_json::json!({"files":{
            "bin/horizon-client":sha256(&f.executable).unwrap(),
        }});
        fs::write(&f.identity, value.to_string()).unwrap();
        assert_eq!(f.verify(), Err(Error::ChangedRecord));
        // Even if a replacement record is selected, it must name every image.
        f.digest = sha256(&f.identity).unwrap();
        assert_eq!(f.verify(), Err(Error::Unlisted("deps/libgame.so".into())));
    }

    #[test]
    fn a_runtime_image_path_outside_the_selected_tree_is_never_hashed() {
        let f = Fixture::new();
        let image = f.runtime.join("../outside");
        assert!(matches!(
            verify(
                &f.runtime,
                &f.identity,
                &f.digest,
                [&*image],
                linked,
                |_| { panic!("an escaping path must not be hashed") }
            ),
            Err(Error::UnsafePath(_))
        ));
    }

    #[test]
    fn a_record_outside_the_runtime_directory_cannot_be_used() {
        let f = Fixture::new();
        let other = tempfile::tempdir().unwrap();
        let identity = other.path().join("horizon-prebuilt.json");
        fs::copy(&f.identity, &identity).unwrap();
        assert!(matches!(
            verify(
                &f.runtime,
                &identity,
                &f.digest,
                [&*f.executable],
                linked,
                |_| { panic!("an external record must not be accepted") }
            ),
            Err(Error::Record(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_runtime_root_is_refused_even_with_matching_bytes() {
        let f = Fixture::new();
        let other = tempfile::tempdir().unwrap();
        let runtime = other.path().join("runtime");
        std::os::unix::fs::symlink(&f.runtime, &runtime).unwrap();
        let identity = runtime.join("horizon-prebuilt.json");
        let executable = runtime.join("bin/horizon-client");
        assert_eq!(
            verify(
                &runtime,
                &identity,
                &f.digest,
                [&*executable],
                linked,
                |_| { panic!("a linked runtime root must not be hashed") }
            ),
            Err(Error::UnsafePath("runtime".into()))
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_intermediate_directory_is_refused_even_with_matching_bytes() {
        let f = Fixture::new();
        let other = f.runtime.join("other");
        fs::rename(f.runtime.join("deps"), &other).unwrap();
        std::os::unix::fs::symlink(other, f.runtime.join("deps")).unwrap();
        assert!(matches!(f.verify(), Err(Error::UnsafePath(_))));
    }

    #[cfg(unix)]
    #[test]
    fn a_same_bytes_symlink_cannot_substitute_for_a_runtime_image() {
        let f = Fixture::new();
        let other = f.runtime.join("other");
        fs::rename(&f.library, &other).unwrap();
        std::os::unix::fs::symlink(other, &f.library).unwrap();
        assert!(matches!(f.verify(), Err(Error::UnsafePath(_))));
    }
}
