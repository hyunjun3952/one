//! Paths in the project file. One that is valid Unicode is written as text, as it always was. File systems allow
//! others, and one of those must not stop the whole project from saving: it is written as its raw units.
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// The name of the file at `path`, which stays in any folder it is joined to. On Windows the last part of a path can be
/// `C:name`, a place of its own when it stands alone, and in a path that begins with `\\?\` it can hold a `/`.
pub fn plain_name(path: &Path) -> Option<&OsStr> {
    let mut name = path.file_name()?;
    loop {
        let alone = Path::new(name).file_name()?;
        if alone == name {
            return Some(name);
        }
        name = alone;
    }
}

#[derive(Serialize, Deserialize)]
enum Raw {
    Unix(Vec<u8>),
    Windows(Vec<u16>),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Stored {
    Text(PathBuf),
    Raw(Raw),
}

#[cfg(unix)]
fn raw(path: &Path) -> Raw {
    Raw::Unix(std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str()).to_vec())
}

#[cfg(windows)]
fn raw(path: &Path) -> Raw {
    Raw::Windows(std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str()).collect())
}

impl From<Stored> for PathBuf {
    /// The name of another system is only near enough to show: its file is not here and has to be found again.
    fn from(stored: Stored) -> Self {
        let name: OsString = match stored {
            Stored::Text(path) => return path,
            #[cfg(unix)]
            Stored::Raw(Raw::Unix(bytes)) => std::os::unix::ffi::OsStringExt::from_vec(bytes),
            #[cfg(not(unix))]
            Stored::Raw(Raw::Unix(bytes)) => String::from_utf8_lossy(&bytes).into_owned().into(),
            #[cfg(windows)]
            Stored::Raw(Raw::Windows(units)) => std::os::windows::ffi::OsStringExt::from_wide(&units),
            #[cfg(not(windows))]
            Stored::Raw(Raw::Windows(units)) => String::from_utf16_lossy(&units).into(),
        };
        name.into()
    }
}

pub(crate) fn serialize<S: Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
    match path.to_str() {
        Some(text) => serializer.serialize_str(text),
        None => raw(path).serialize(serializer),
    }
}

pub(crate) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PathBuf, D::Error> {
    Stored::deserialize(deserializer).map(Into::into)
}

/// The same for a path that may be missing.
pub(crate) mod option {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(path: &Option<PathBuf>, serializer: S) -> Result<S::Ok, S::Error> {
        match path {
            Some(path) => super::serialize(path, serializer),
            None => serializer.serialize_none(),
        }
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<PathBuf>, D::Error> {
        Ok(Option::<Stored>::deserialize(deserializer)?.map(Into::into))
    }
}
