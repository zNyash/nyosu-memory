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
    /// The system won't let us read osu!. On Windows that usually means osu! runs as admin and
    /// the app doesn't.
    AccessDenied,
    /// Any other error from the system.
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
            Error::AccessDenied => write!(
                formatter,
                "the system won't let us read osu!, is it running as admin?"
            ),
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
        if error.kind() == io::ErrorKind::PermissionDenied {
            return Error::AccessDenied;
        }
        Error::Io(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_read_is_access_denied() {
        let error = Error::from(io::Error::from(io::ErrorKind::PermissionDenied));
        assert!(matches!(error, Error::AccessDenied));
    }

    #[test]
    fn other_io_errors_stay_io() {
        let error = Error::from(io::Error::from(io::ErrorKind::InvalidInput));
        assert!(matches!(error, Error::Io(_)));
    }
}
