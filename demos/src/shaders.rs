//! Translates the HLSL files at run time.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use wgslift::syntax::IncludeResolver;
use wgslift::{Options, Output, Target, translate};

/// The folder with the shaders of the demos.
pub const FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/shaders");

/// Reads shader files below `root` and notes which ones.
pub struct Sources {
    pub root: PathBuf,
    files: Vec<(PathBuf, Option<SystemTime>)>,
}

impl Sources {
    pub fn new(root: &Path) -> Sources {
        Sources {
            root: root.to_path_buf(),
            files: Vec::new(),
        }
    }

    /// One of the files that were read is not the same any more.
    pub fn changed(&self) -> bool {
        let mut files = self.files.iter();
        files.any(|(path, time)| modified(path) != *time)
    }

    fn read(&mut self, name: &str) -> Result<String, String> {
        let path = self.root.join(name);
        self.files.push((path.clone(), modified(&path)));
        fs::read_to_string(path).map_err(|e| format!("cannot read `{name}`: {e}"))
    }

    /// Translates `file` for naga with the options that `set` changes. Its includes are
    /// relative to the file that names them.
    pub fn translate(
        &mut self,
        file: &str,
        set: impl FnOnce(&mut Options<'_>),
    ) -> Result<Output, String> {
        let text = self.read(file)?;
        let mut options = Options {
            includes: Some(self),
            target: Target::Naga,
            ..Options::default()
        };
        set(&mut options);
        translate(file, &text, options).map_err(|failed| failed.to_string())
    }
}

impl IncludeResolver for Sources {
    fn resolve(&mut self, path: &str, _: bool, includer: &str) -> Result<(String, String), String> {
        let folder = Path::new(includer).parent().unwrap_or(Path::new(""));
        let name = folder.join(path).to_string_lossy().replace('\\', "/");
        let text = self.read(&name)?;
        Ok((name, text))
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}
