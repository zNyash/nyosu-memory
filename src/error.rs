//! What can go wrong while reading osu!.

use std::fmt;
use std::io;

/// Everything that can go wrong, as a list apps can `match` on.
#[derive(Debug)]
#[non_exhaustive] // a new kind of error later won't break apps
pub enum Error {
    /// osu! isn't open (or just closed).
    NotRunning,
    /// A signature wasn't found, usually because osu! updated. Holds its name, like "beatmap".
    SignatureNotFound(&'static str),
    /// We read something that makes no sense, like a null pointer or a string a million letters
    /// long. Usually osu! is still loading, or we followed the wrong path.
    BadRead(&'static str),
    /// The OS refused the read.
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotRunning => write!(formatter, "osu! isn't running"),
            Error::SignatureNotFound(name) => {
                write!(
                    formatter,
                    "couldn't find the {name} signature, did osu! update?"
                )
            }
            Error::BadRead(what) => write!(formatter, "read something that makes no sense: {what}"),
            Error::Io(error) => write!(formatter, "couldn't read osu!'s memory: {error}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(error) => Some(error),
            _ => None,
        }
    }
}

/// Lets `?` turn an `io::Error` into our `Error` by itself.
impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error::Io(error)
    }
}
