use anyhow::{bail, Result};
use std::path::{Path, PathBuf};

pub struct Repository {
    pub path: PathBuf,
}

impl Repository {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let repo = gix::discover(&path)?;
        let work_dir = match repo.workdir() {
            Some(d) => d.to_path_buf(),
            None => bail!("bare repositories are not supported"),
        };
        Ok(Self { path: work_dir })
    }
}
