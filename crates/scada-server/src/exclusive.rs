//! Per-profile exclusion (design §3-11): one core per profile directory.
//!
//! Windows uses a named mutex whose name is derived from the canonical
//! profile path; other platforms hold an exclusive lock on a file in the
//! profile directory.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{ErrorCode, ServerError};

/// Held for the core's lifetime; dropping it releases the profile.
#[derive(Debug)]
pub(crate) struct ProfileLock {
    _inner: imp::Lock,
}

impl ProfileLock {
    pub(crate) fn acquire(dir: &Path) -> Result<Self, ServerError> {
        fs::create_dir_all(dir)
            .map_err(|e| ServerError::storage("cannot create the profile directory", e))?;
        let canonical = canonical_dir(dir)?;
        imp::Lock::acquire(&canonical).map(|inner| Self { _inner: inner })
    }
}

fn canonical_dir(dir: &Path) -> Result<PathBuf, ServerError> {
    fs::canonicalize(dir)
        .map_err(|e| ServerError::storage("cannot resolve the profile directory", e))
}

fn already_running(dir: &Path) -> ServerError {
    ServerError::new(
        ErrorCode::AlreadyRunning,
        format!(
            "another scada-server core is already using {}",
            dir.display()
        ),
    )
}

/// FNV-1a (64 bit): stable across Rust releases, unlike `DefaultHasher`.
#[cfg_attr(not(windows), allow(dead_code))]
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// The mutex name for a canonical profile path. Paths are compared
/// case-insensitively, as Windows file systems do. The name lives in the
/// `Global\` namespace so that the exclusion holds across Windows sessions
/// (a `Local\` name would let a second session open the same profile).
#[cfg_attr(not(windows), allow(dead_code))]
fn mutex_name(canonical: &Path) -> String {
    let key = canonical.to_string_lossy().to_lowercase();
    format!("Global\\temp-scada-server-{:016x}", fnv1a64(key.as_bytes()))
}

#[cfg(windows)]
mod imp {
    use std::path::Path;

    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, HANDLE,
    };
    use windows_sys::Win32::System::Threading::CreateMutexW;

    use super::{already_running, mutex_name};
    use crate::error::ServerError;

    #[derive(Debug)]
    pub(super) struct Lock {
        handle: HANDLE,
    }

    // SAFETY: the handle is only closed once, in `Drop`; a kernel handle may
    // be used from any thread.
    unsafe impl Send for Lock {}
    unsafe impl Sync for Lock {}

    impl Lock {
        pub(super) fn acquire(canonical: &Path) -> Result<Self, ServerError> {
            let name: Vec<u16> = mutex_name(canonical)
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: `name` is NUL-terminated and outlives the call; null
            // security attributes mean the default descriptor.
            let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
            // Read the last error before any other call can overwrite it.
            let last_error = unsafe { GetLastError() };
            if handle.is_null() {
                // Another session's core (another user) holds the mutex
                // under a descriptor that does not let us open it: the
                // profile is in use all the same.
                if last_error == ERROR_ACCESS_DENIED {
                    return Err(already_running(canonical));
                }
                return Err(ServerError::storage(
                    "cannot create the profile mutex",
                    std::io::Error::from_raw_os_error(last_error as i32),
                ));
            }
            if last_error == ERROR_ALREADY_EXISTS {
                // SAFETY: `handle` is a valid handle returned above.
                unsafe { CloseHandle(handle) };
                return Err(already_running(canonical));
            }
            Ok(Self { handle })
        }
    }

    impl Drop for Lock {
        fn drop(&mut self) {
            // SAFETY: the handle was opened in `acquire` and is closed once.
            unsafe { CloseHandle(self.handle) };
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::fs::{File, OpenOptions, TryLockError};
    use std::path::Path;

    use super::already_running;
    use crate::error::ServerError;

    const LOCK_FILE: &str = "server.lock";

    #[derive(Debug)]
    pub(super) struct Lock {
        _file: File,
    }

    impl Lock {
        pub(super) fn acquire(canonical: &Path) -> Result<Self, ServerError> {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(canonical.join(LOCK_FILE))
                .map_err(|e| ServerError::storage("cannot open the profile lock file", e))?;
            match file.try_lock() {
                Ok(()) => Ok(Self { _file: file }),
                Err(TryLockError::WouldBlock) => Err(already_running(canonical)),
                Err(TryLockError::Error(e)) => {
                    Err(ServerError::storage("cannot lock the profile lock file", e))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutex_names_ignore_case_and_have_no_path_separators() {
        let a = mutex_name(Path::new(r"C:\Users\Op\AppData\Local\temp-scada\server"));
        let b = mutex_name(Path::new(r"c:\users\op\appdata\local\TEMP-SCADA\server"));
        assert_eq!(a, b);
        assert!(a.starts_with("Global\\temp-scada-server-"));
        assert!(!a["Global\\".len()..].contains('\\'));
        assert_ne!(a, mutex_name(Path::new(r"C:\other")));
    }
}
