//! Atomic persistence of already-serialized session/settings bytes.
//! No credentials are opened by this module. The caller holds its settings lock.
#![forbid(unsafe_code)]
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

/// Place an exclusively-created temporary file in the destination directory, then
/// replace the target atomically. On Unix the temporary file is private (0600).
/// Retry Windows sharing violations as the previous osutil.replace implementation does.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::Builder::new()
        .prefix(".freehand-")
        .suffix(".tmp")
        .tempfile_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    let attempts = if cfg!(windows) { 40 } else { 1 };
    for attempt in 0..attempts {
        match temp.persist(path) {
            Ok(_) => return Ok(()),
            Err(e) => {
                if e.error.kind() != io::ErrorKind::PermissionDenied || attempt + 1 == attempts {
                    return Err(e.error);
                }
                temp = e.file;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }
    }
    Err(io::Error::other("atomic replace exhausted"))
}

#[cfg(all(unix, feature = "python"))]
fn decode_path(bytes: Vec<u8>) -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt;
    std::ffi::OsString::from_vec(bytes)
}
#[cfg(all(not(unix), feature = "python"))]
fn decode_path(bytes: Vec<u8>) -> std::ffi::OsString {
    std::ffi::OsString::from(String::from_utf8_lossy(&bytes).into_owned())
}
#[cfg(feature = "python")]
mod python {
    use super::*;
    use pyo3::prelude::*;
    #[pyfunction]
    fn write_native(py: Python<'_>, path: Vec<u8>, data: Vec<u8>) -> PyResult<()> {
        let path = decode_path(path);
        py.detach(move || atomic_write(Path::new(&path), &data))
            .map_err(PyErr::from)
    }
    #[pymodule]
    fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
        m.add_function(wrap_pyfunction!(write_native, m)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{Arc, Barrier},
        thread,
    };
    #[test]
    fn bytes_replace_and_private_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("nested/config.json");
        atomic_write(&dest, b"{\"x\":1}\n").unwrap();
        atomic_write(&dest, "{\"x\":\"文😀\"}\n".as_bytes()).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), "{\"x\":\"文😀\"}\n".as_bytes());
        assert_eq!(fs::read_dir(dest.parent().unwrap()).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(dest).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
    #[test]
    fn overwrite_failure_preserves_destination() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("directory");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("marker"), b"old").unwrap();
        assert!(atomic_write(&dest, b"new").is_err());
        assert_eq!(fs::read(dest.join("marker")).unwrap(), b"old");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
    #[test]
    fn concurrent_readers_never_observe_partial_write() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("settings.json");
        let a = vec![b'a'; 65536];
        let b = vec![b'b'; 65536];
        atomic_write(&dest, &a).unwrap();
        let barrier = Arc::new(Barrier::new(2));
        let child = thread::spawn({
            let dest = dest.clone();
            let a = a.clone();
            let b = b.clone();
            let barrier = barrier.clone();
            move || {
                barrier.wait();
                for i in 0..30 {
                    atomic_write(&dest, if i % 2 == 0 { &b } else { &a }).unwrap();
                }
            }
        });
        barrier.wait();
        for _ in 0..100 {
            let data = fs::read(&dest).unwrap();
            assert!(data == a || data == b);
        }
        child.join().unwrap();
    }
}
