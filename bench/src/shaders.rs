//! The shaders that `corpus export` wrote, and their language.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::tools::{Family, Project};

/// One shader of the export.
#[derive(Debug, Clone, Deserialize)]
pub struct Shader {
    pub holdout: bool,
    pub id: String,
    pub project: String,
    pub domain: String,
    pub file: String,
    pub entry: String,
    pub stage: String,
    model: String,
    pub defines: Vec<(String, String)>,
    dxc_args: Vec<String>,
    pub expanded_bytes: usize,
    pub path: PathBuf,
    pub include_dirs: Vec<PathBuf>,
    /// The project turns on 16-bit types.
    #[serde(skip)]
    pub half: bool,
    /// `hlsl-2021`, `hlsl-2018`, `sm4-5` or `d3d9`.
    #[serde(skip)]
    pub language: String,
}

/// The longest path that every program can open.
const LONGEST_PATH: usize = 259;

/// What the results keep of a shader, without a path of this computer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Listed {
    pub id: String,
    pub project: String,
    pub domain: String,
    pub file: String,
    pub entry: String,
    pub stage: String,
    pub language: String,
    /// DXC accepts it as HLSL 2018, perhaps also as HLSL 2021.
    pub hlsl_2018: bool,
    pub expanded_bytes: usize,
    /// The project, or the family of `tools.toml` that it belongs to.
    #[serde(skip)]
    pub family: String,
}

impl Shader {
    /// The shader model for DXC and Slang: 6.6, or the newer one of the project.
    pub fn profile(&self) -> &str {
        match self.model.as_str() {
            newer @ ("6_7" | "6_8" | "6_9") => newer,
            _ => "6_6",
        }
    }

    pub fn is_d3d9(&self) -> bool {
        self.model.starts_with(['1', '2', '3'])
    }

    /// The smallest pixel shader, written to `dir`: it shows what a start costs.
    pub fn trivial(dir: &Path) -> Result<Shader, String> {
        let path = dir.join("trivial.hlsl");
        let text = "float4 main() : SV_Target { return float4(1, 0, 0, 1); }\n";
        std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        Ok(Shader::of_file(path, "main", "pixel", "hlsl-2021"))
    }

    /// A shader that is not from the corpus.
    pub fn of_file(path: PathBuf, entry: &str, stage: &str, language: &str) -> Shader {
        Shader {
            holdout: false,
            id: String::new(),
            project: String::new(),
            domain: String::new(),
            file: String::new(),
            entry: entry.into(),
            stage: stage.into(),
            model: "6_0".into(),
            defines: Vec::new(),
            dxc_args: Vec::new(),
            expanded_bytes: 0,
            path,
            include_dirs: Vec::new(),
            half: false,
            language: language.into(),
        }
    }

    pub fn listed(&self) -> Listed {
        Listed {
            id: self.id.clone(),
            project: self.project.clone(),
            domain: self.domain.clone(),
            file: self.file.clone(),
            entry: self.entry.clone(),
            stage: self.stage.clone(),
            language: self.language.clone(),
            hlsl_2018: false,
            expanded_bytes: self.expanded_bytes,
            family: String::new(),
        }
    }
}

/// Reads the export. The set is held out when one of its shaders is.
pub fn read(file: &Path, projects: &[Project]) -> Result<Vec<Shader>, String> {
    let mut shaders: Vec<Shader> = lines(file)?;
    for shader in &mut shaders {
        shader.half = shader.dxc_args.iter().any(|a| a == "-enable-16bit-types");
        if let Some(other) = shader.dxc_args.iter().find(|a| *a != "-enable-16bit-types") {
            return Err(format!("`{other}` has no counterpart in tools.toml"));
        }
        if shader.path.as_os_str().len() > LONGEST_PATH {
            let path = shader.path.display();
            return Err(format!(
                "{path} is too long: export with a shorter WGSLIFT_CORPUS_DIR"
            ));
        }
        for project in projects.iter().filter(|p| p.name == shader.project) {
            shader.defines.extend(project.define.iter().cloned());
        }
    }
    if shaders.is_empty() {
        return Err(format!("{} has no shader", file.display()));
    }
    Ok(shaders)
}

/// The values of a file with one JSON value in each line. A last line that was cut off by
/// a stop is left out.
pub fn lines<T: serde::de::DeserializeOwned>(file: &Path) -> Result<Vec<T>, String> {
    let text = std::fs::read_to_string(file)
        .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let mut out = Vec::new();
    let all: Vec<&str> = text.lines().collect();
    for (i, line) in all.iter().enumerate() {
        match serde_json::from_str(line) {
            Ok(value) => out.push(value),
            Err(_) if i + 1 == all.len() => {}
            Err(e) => return Err(format!("{} line {}: {e}", file.display(), i + 1)),
        }
    }
    Ok(out)
}

/// Reads the shaders of a coverage run.
pub fn listed(file: &Path, families: &[Family]) -> Result<Vec<Listed>, String> {
    let mut all: Vec<Listed> = lines(file)?;
    for shader in &mut all {
        let has = |f: &&Family| {
            let mut members = f.members.iter();
            members.any(|(project, start)| {
                *project == shader.project && shader.file.starts_with(start.as_str())
            })
        };
        let family = families.iter().find(has);
        shader.family = family.map_or(&shader.project, |f| &f.name).clone();
    }
    Ok(all)
}

/// Projects copy files from each other and change them. Two shaders with the same name can be
/// two versions of one.
fn name(shader: &Listed) -> (String, &str, &str) {
    let file = shader.file.rsplit('/').next().unwrap_or_default();
    (file.to_lowercase(), &shader.entry, &shader.stage)
}

/// The shaders whose name is not in `known`, also when the entry point is `main`.
pub fn unshared(shaders: &[Listed], known: &[Listed]) -> Vec<Listed> {
    let known: HashSet<_> = known.iter().map(name).collect();
    let new = shaders.iter().filter(|s| !known.contains(&name(s)));
    new.cloned().collect()
}

/// The shaders without repeats. An entry point of a file counts once, whatever its macros are.
/// Projects copy files from each other and change them, so the same file name, entry point and
/// stage in more than one project count as one shader too. `main` says too little for that.
/// The one with the lowest hash counts, which no result decides.
pub fn distinct<'a>(shaders: impl Iterator<Item = &'a Listed>) -> HashSet<&'a str> {
    let mut variants: BTreeMap<_, &Listed> = BTreeMap::new();
    for shader in shaders {
        let key = (&shader.project, &shader.file, &shader.entry, &shader.stage);
        let lowest = variants.entry(key).or_insert(shader);
        if shader.id < lowest.id {
            *lowest = shader;
        }
    }
    let mut groups: BTreeMap<_, Vec<&Listed>> = BTreeMap::new();
    for shader in variants.into_values() {
        groups.entry(name(shader)).or_default().push(shader);
    }
    let mut out = HashSet::new();
    for ((_, entry, _), shaders) in groups {
        let ids = shaders.iter().map(|s| s.id.as_str());
        let projects: BTreeSet<&str> = shaders.iter().map(|s| s.project.as_str()).collect();
        match projects.len() > 1 && entry != "main" {
            true => out.extend(ids.min()),
            false => out.extend(ids),
        }
    }
    out
}

pub fn by_id(listed: &[Listed]) -> HashMap<&str, &Listed> {
    listed.iter().map(|s| (s.id.as_str(), s)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_shader_counts_once() {
        let shader = |id: &str, project: &str, file: &str, entry: &str| Listed {
            id: id.into(),
            project: project.into(),
            domain: String::new(),
            file: file.into(),
            entry: entry.into(),
            stage: "pixel".into(),
            language: String::new(),
            hlsl_2018: true,
            expanded_bytes: 1,
            family: project.into(),
        };
        let all = [
            shader("3", "one", "a/Sprite.fx", "PS"),
            shader("2", "two", "b/sprite.fx", "PS"),
            // Two builds with other macros, and two files with the same name.
            shader("5", "one", "c.hlsl", "PS"),
            shader("4", "one", "c.hlsl", "PS"),
            shader("b", "one", "other/c.hlsl", "PS"),
            // An entry point that says nothing, twice in one project.
            shader("6", "one", "d.hlsl", "main"),
            shader("7", "two", "d.hlsl", "main"),
            shader("c", "two", "d.hlsl", "main"),
        ];
        let mut ids: Vec<&str> = distinct(all.iter()).into_iter().collect();
        ids.sort();
        assert_eq!(ids, ["2", "4", "6", "7", "b"]);

        let known = [
            shader("8", "three", "x/SPRITE.fx", "PS"),
            shader("9", "three", "d.hlsl", "main"),
            shader("a", "three", "c.hlsl", "VS"),
        ];
        let new = unshared(&all, &known);
        let ids: Vec<&str> = new.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["5", "4", "b"]);
    }
}
