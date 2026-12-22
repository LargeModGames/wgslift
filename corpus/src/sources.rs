//! The source manifest, `sources.toml`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    source: Vec<Source>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    #[default]
    Git,
    /// A local folder of MilkDrop presets, named by `path_env`.
    Milkdrop,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub name: String,
    #[serde(default)]
    pub kind: SourceKind,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub commit: String,
    #[serde(default)]
    pub licence: String,
    /// The file of the repository that states the licence.
    #[serde(default)]
    pub licence_file: String,
    pub domain: String,
    /// Not to be looked at during development.
    #[serde(default)]
    pub holdout: bool,
    #[serde(default)]
    pub path_env: String,
    /// The folders to check out, `.` for all. Only shader and header files are fetched.
    #[serde(default)]
    pub folders: Vec<String>,
    /// Globs of the files that can hold entry points.
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    #[serde(flatten)]
    pub build: Build,
    #[serde(default)]
    pub rule: Vec<Rule>,
}

/// How the project compiles a shader. A rule adds to the build of its source.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Build {
    #[serde(default)]
    pub include_dirs: Vec<String>,
    /// `NAME` or `NAME=value`.
    #[serde(default)]
    pub defines: Vec<String>,
    /// The shader model, for example `3_0`.
    pub model: Option<String>,
    /// More arguments for the DXC reference compile.
    #[serde(default)]
    pub dxc_args: Vec<String>,
}

/// One way to compile the files that match. A file that matches several rules is
/// compiled once for each; a file that matches none uses the build of the source.
#[derive(Debug, Clone, Deserialize)]
pub struct Rule {
    pub files: Vec<String>,
    /// The entry points. Without them, detection finds them.
    #[serde(default)]
    pub entries: Vec<String>,
    /// The stage of `entries`, or the stage that detection keeps.
    pub stage: Option<Stage>,
    /// The start of a function that the project removes before it compiles the file.
    pub remove: Option<String>,
    #[serde(flatten)]
    pub build: Build,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Vertex,
    Pixel,
    Compute,
    Geometry,
    Hull,
    Domain,
    Mesh,
    Amplification,
    Raytracing,
    Node,
}

impl Stage {
    pub const ALL: [Stage; 10] = [
        Stage::Vertex,
        Stage::Pixel,
        Stage::Compute,
        Stage::Geometry,
        Stage::Hull,
        Stage::Domain,
        Stage::Mesh,
        Stage::Amplification,
        Stage::Raytracing,
        Stage::Node,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Stage::Vertex => "vertex",
            Stage::Pixel => "pixel",
            Stage::Compute => "compute",
            Stage::Geometry => "geometry",
            Stage::Hull => "hull",
            Stage::Domain => "domain",
            Stage::Mesh => "mesh",
            Stage::Amplification => "amplification",
            Stage::Raytracing => "raytracing",
            Stage::Node => "node",
        }
    }

    /// The prefix of a compiler profile such as `ps_5_0`.
    pub fn from_profile(prefix: &str) -> Option<Stage> {
        Some(match prefix {
            "vs" => Stage::Vertex,
            "ps" => Stage::Pixel,
            "cs" => Stage::Compute,
            "gs" => Stage::Geometry,
            "hs" => Stage::Hull,
            "ds" => Stage::Domain,
            "ms" => Stage::Mesh,
            "as" => Stage::Amplification,
            "lib" => Stage::Raytracing,
            _ => return None,
        })
    }

    /// WebGPU has this stage.
    pub fn in_webgpu(self) -> bool {
        matches!(self, Stage::Vertex | Stage::Pixel | Stage::Compute)
    }
}

impl Source {
    /// Where the files are, when they are on this computer.
    pub fn root(&self, cache: &Path) -> Option<PathBuf> {
        match self.kind {
            SourceKind::Git => Some(self.checkout_dir(cache)).filter(|dir| dir.is_dir()),
            SourceKind::Milkdrop => std::env::var_os(&self.path_env).map(PathBuf::from),
        }
    }

    pub fn checkout_dir(&self, cache: &Path) -> PathBuf {
        let short = self.commit.get(..12).unwrap_or(&self.commit);
        cache.join("src").join(format!("{}-{short}", self.name))
    }

    /// The builds of `file`, each with its explicit entries and stage.
    pub fn builds(&self, file: &str) -> Vec<Rule> {
        let rules: Vec<Rule> = self
            .rule
            .iter()
            .filter(|rule| any_glob(&rule.files, file))
            .map(|rule| Rule {
                build: self.build.with(&rule.build),
                ..rule.clone()
            })
            .collect();
        if !rules.is_empty() {
            return rules;
        }
        vec![Rule {
            files: Vec::new(),
            entries: Vec::new(),
            stage: None,
            remove: None,
            build: self.build.clone(),
        }]
    }

    /// The files that can hold entry points, relative to `root` with `/`, sorted.
    pub fn shader_files(&self, root: &Path) -> Vec<String> {
        let mut out = Vec::new();
        walk(root, root, &mut out);
        out.retain(|f| any_glob(&self.files, f) && !any_glob(&self.exclude, f));
        out.sort();
        out
    }
}

impl Build {
    fn with(&self, more: &Build) -> Build {
        let join = |a: &[String], b: &[String]| [a, b].concat();
        Build {
            include_dirs: join(&self.include_dirs, &more.include_dirs),
            defines: join(&self.defines, &more.defines),
            model: more.model.clone().or_else(|| self.model.clone()),
            dxc_args: join(&self.dxc_args, &more.dxc_args),
        }
    }

    pub fn define_pairs(&self) -> Vec<(String, String)> {
        self.defines
            .iter()
            .map(|d| {
                let (name, value) = d.split_once('=').unwrap_or((d, "1"));
                (name.to_string(), value.to_string())
            })
            .collect()
    }
}

/// Reads the manifest and keeps the sources in `only` (all when it is empty).
pub fn load(file: &Path, only: &[String]) -> Result<Vec<Source>, String> {
    let text = std::fs::read_to_string(file)
        .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let all = toml::from_str::<Manifest>(&text)
        .map_err(|e| format!("{}: {e}", file.display()))?
        .source;
    if let Some(unknown) = only.iter().find(|o| all.iter().all(|s| s.name != **o)) {
        return Err(format!("no source is named `{unknown}`"));
    }
    Ok(all
        .into_iter()
        .filter(|s| only.is_empty() || only.contains(&s.name))
        .collect())
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_name() == ".git" {
            continue;
        }
        if path.is_dir() {
            walk(root, &path, out);
        } else if let Ok(relative) = path.strip_prefix(root) {
            out.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
}

pub fn any_glob(globs: &[String], path: &str) -> bool {
    globs.iter().any(|g| glob(g.as_bytes(), path.as_bytes()))
}

/// Matches `*` (not over `/`), `**` and `?`, without regard to case.
fn glob(pattern: &[u8], path: &[u8]) -> bool {
    match pattern {
        [] => path.is_empty(),
        [b'*', b'*', b'/', rest @ ..] => {
            glob(rest, path)
                || (0..path.len()).any(|i| path[i] == b'/' && glob(rest, &path[i + 1..]))
        }
        [b'*', b'*', rest @ ..] => (0..=path.len()).any(|i| glob(rest, &path[i..])),
        [b'*', rest @ ..] => {
            let end = path.iter().position(|b| *b == b'/').unwrap_or(path.len());
            (0..=end).any(|i| glob(rest, &path[i..]))
        }
        [p, rest @ ..] => path.split_first().is_some_and(|(c, tail)| {
            (p.eq_ignore_ascii_case(c) || (*p == b'?' && *c != b'/')) && glob(rest, tail)
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(pattern: &str, path: &str) -> bool {
        glob(pattern.as_bytes(), path.as_bytes())
    }

    #[test]
    fn globs() {
        assert!(matches("**/*.hlsl", "a.hlsl"));
        assert!(matches("**/*.hlsl", "x/y/a.HLSL"));
        assert!(matches("x/**", "x/y/a.hlsl"));
        assert!(matches("x/*_vs.hlsl", "x/a_VS.hlsl"));
        assert!(!matches("x/*.hlsl", "x/y/a.hlsl"));
        assert!(!matches("*.hlsl", "x/a.hlsl"));
        assert!(!matches("**/*.hlsl", "a.hlsli"));
    }

    #[test]
    fn the_manifest_is_complete() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("sources.toml");
        let sources = load(&file, &[]).unwrap();
        for s in sources.iter().filter(|s| s.kind == SourceKind::Git) {
            assert_eq!(s.commit.len(), 40, "{}: the commit is not pinned", s.name);
            assert!(
                !s.licence.is_empty() && !s.licence_file.is_empty(),
                "{}",
                s.name
            );
            assert!(!s.folders.is_empty() && !s.files.is_empty(), "{}", s.name);
        }
    }

    #[test]
    fn a_rule_adds_to_the_build_of_its_source() {
        let source: Source = toml::from_str(
            "name = 'a'\ndomain = 'd'\nmodel = '5_0'\ndefines = ['A=2']\n\
             [[rule]]\nfiles = ['*.fx']\nmodel = '3_0'\ndefines = ['B']",
        )
        .unwrap();
        let builds = source.builds("x.fx");
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].build.model.as_deref(), Some("3_0"));
        assert_eq!(
            builds[0].build.define_pairs(),
            [("A".into(), "2".into()), ("B".into(), "1".into())]
        );
        assert_eq!(
            source.builds("x.hlsl")[0].build.model.as_deref(),
            Some("5_0")
        );
    }
}
