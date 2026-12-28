//! Explicit, read-only project directory capabilities for the native session manager.
//! Nothing inside a project is read or modified by this module.
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}

#[derive(Clone)]
struct Project {
    path: PathBuf,
    binding: String,
}

fn binding(path: &Path) -> io::Result<String> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.file_type().is_symlink() || path.canonicalize()? != path {
        return Err(invalid("Project directory was replaced or redirected"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let path = path
            .to_str()
            .ok_or_else(|| invalid("Project path must be UTF-8"))?;
        let mut h = Sha256::new();
        h.update(path.as_bytes());
        h.update([0]);
        h.update(m.dev().to_le_bytes());
        h.update(m.ino().to_le_bytes());
        Ok(format!("{:x}", h.finalize()))
    }
    #[cfg(not(unix))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Native project identities currently require Unix",
        ))
    }
}

pub struct ApprovedProjects {
    // Maps only operator-approved canonical paths; HTTP inputs never resolve arbitrary paths.
    roots: BTreeMap<String, Project>,
}

impl ApprovedProjects {
    pub fn open(paths: &[PathBuf], lab: &Path) -> io::Result<Self> {
        if paths.is_empty() || paths.len() > 64 {
            return Err(invalid(
                "Explicitly approve between 1 and 64 project directories",
            ));
        }
        let mut roots = BTreeMap::new();
        for raw in paths {
            let path = raw.canonicalize()?;
            if path.starts_with(lab) || lab.starts_with(&path) {
                return Err(invalid("Project and writable session lab must not overlap"));
            }
            let name = path
                .to_str()
                .ok_or_else(|| invalid("Project path must be UTF-8"))?
                .to_owned();
            if name.len() > 4096 || name.contains(['\n', '\r']) {
                return Err(invalid(
                    "Project path is too long or contains line separators",
                ));
            }
            let binding = binding(&path)?;
            roots.insert(name, Project { path, binding });
        }
        Ok(Self { roots })
    }
    pub fn list(&self) -> Vec<(String, bool)> {
        self.roots
            .iter()
            .map(|(name, p)| (name.clone(), binding(&p.path).is_ok_and(|v| v == p.binding)))
            .collect()
    }
    pub fn resolve(&self, raw: &str) -> io::Result<(String, String)> {
        let p = self.roots.get(raw).ok_or_else(|| {
            io::Error::new(io::ErrorKind::PermissionDenied, "Project is not approved")
        })?;
        if binding(&p.path).ok().as_deref() != Some(p.binding.as_str()) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Project identity changed",
            ));
        }
        Ok((raw.to_owned(), p.binding.clone()))
    }
}
