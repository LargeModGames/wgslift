//! The examples of the page: their JSON has only known keys, the names in it are names of
//! the shaders, and every pass gives WGSL that naga accepts, for WebGPU and for naga.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::read_to_string;
use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};

const FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/web/examples");

#[derive(Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
struct Listed {
    id: String,
    title: String,
    group: String,
    summary: String,
    shows: Vec<String>,
    poster: String,
    cost: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Example {
    version: u32,
    id: String,
    title: String,
    group: String,
    summary: String,
    about: Vec<String>,
    shows: Vec<String>,
    dialect: String,
    cost: String,
    poster: String,
    still: f64,
    loop_limit: Option<u32>,
    files: Vec<String>,
    size: Size,
    #[serde(default)]
    resources: BTreeMap<String, Resource>,
    #[serde(default)]
    samplers: BTreeMap<String, Sampler>,
    passes: Vec<Pass>,
    #[serde(default)]
    parameters: BTreeMap<String, Parameter>,
    #[allow(dead_code)]
    camera: Option<Camera>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Size {
    aspect: [u32; 2],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Resource {
    texture: Option<String>,
    size: Option<Value>,
    #[serde(default = "one")]
    mips: u32,
    dimension: Option<String>,
    buffer: Option<u32>,
    #[serde(default)]
    previous: bool,
}

fn one() -> u32 {
    1
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sampler {
    filter: Option<String>,
    address: Option<Value>,
    anisotropy: Option<u32>,
}

/// A pass, or a list of `passes` with how often they run.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pass {
    file: Option<String>,
    vertex: Option<String>,
    pixel: Option<String>,
    compute: Option<String>,
    #[serde(default)]
    defines: BTreeMap<String, Value>,
    #[serde(default)]
    bind: BTreeMap<String, String>,
    threads: Option<Value>,
    mips: Option<String>,
    to: Option<Value>,
    depth: Option<String>,
    blend: Option<String>,
    #[allow(dead_code)]
    clear: Option<[f32; 4]>,
    draw: Option<Draw>,
    #[serde(default)]
    passes: Vec<Pass>,
    #[allow(dead_code)]
    once: Option<bool>,
    #[allow(dead_code)]
    simulate: Option<bool>,
    #[allow(dead_code)]
    repeat: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Draw {
    #[allow(dead_code)]
    vertices: Option<u32>,
    instances: Option<Value>,
    #[allow(dead_code)]
    topology: Option<String>,
}

#[allow(dead_code)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameter {
    label: Option<String>,
    value: Option<Value>,
    min: Option<f64>,
    max: Option<f64>,
    step: Option<f64>,
    unit: Option<String>,
    curve: Option<String>,
    color: Option<bool>,
}

#[allow(dead_code)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Camera {
    start: [f64; 3],
    pitch: Option<[f64; 2]>,
    yaw: Option<[f64; 2]>,
    distance: Option<[f64; 2]>,
    target: Option<[f64; 3]>,
    eye: Option<[f64; 3]>,
    roll: Option<f64>,
    fov: Option<f64>,
    drift: Option<Drift>,
}

#[allow(dead_code)]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Drift {
    pitch: f64,
    yaw: f64,
    seconds: f64,
}

fn list() -> Vec<(Listed, Example)> {
    let index = read_to_string(format!("{FOLDER}/index.json")).unwrap();
    let index: Vec<Listed> = serde_json::from_str(&index).unwrap();
    let read = |listed: Listed| {
        let path = format!("{FOLDER}/{}/example.json", listed.id);
        let text = read_to_string(&path).unwrap();
        let example = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"));
        (listed, example)
    };
    index.into_iter().map(read).collect()
}

impl Example {
    fn text(&self) -> BTreeMap<&String, String> {
        let read = |name| {
            let path = format!("{FOLDER}/{}/{name}", self.id);
            let text = read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
            (name, text.replace("\r\n", "\n"))
        };
        self.files.iter().map(read).collect()
    }

    fn passes(&self) -> impl Iterator<Item = &Pass> {
        self.passes.iter().flat_map(|p| match p.passes.is_empty() {
            true => std::slice::from_ref(p),
            false => &p.passes,
        })
    }

    /// The resource that a text such as `bloom.above` names.
    fn resource(&self, text: &str) -> &Resource {
        let name = text.split('.').next().unwrap();
        let found = self.resources.get(name);
        found.unwrap_or_else(|| panic!("{}: no resource `{name}`", self.id))
    }
}

impl Pass {
    fn stages(&self) -> impl Iterator<Item = (&str, &String)> {
        let all = [
            ("vertex", &self.vertex),
            ("pixel", &self.pixel),
            ("compute", &self.compute),
        ];
        all.into_iter()
            .filter_map(|(stage, entry)| Some((stage, entry.as_ref()?)))
    }
}

/// Translates the stages of a pass as `js/gpu/graph.js` does, and gives the reflections.
fn translate(example: &Example, pass: &Pass, target: &str) -> Vec<Value> {
    let text = example.text();
    let file = pass.file.as_ref().unwrap();
    let mut formats: BTreeMap<&String, &String> = BTreeMap::new();
    for (name, resource) in &example.resources {
        formats.extend(resource.texture.iter().map(|format| (name, format)));
    }
    for (name, bound) in &pass.bind {
        formats.extend(example.resource(bound).texture.iter().map(|f| (name, f)));
    }
    formats.retain(|_, format| !format.starts_with("depth"));
    // For WebGPU, check the text that the page runs.
    let loop_limit = (target == "webgpu").then(|| example.loop_limit.unwrap_or(10_000));
    let define = |(name, value): (&String, &Value)| json!([name, value.to_string()]);
    let defines: Vec<Value> = pass.defines.iter().map(define).collect();

    let mut locations = json!([]);
    let mut reflections = Vec::new();
    for (group, (stage, entry)) in pass.stages().enumerate() {
        let settings = json!({
            "file": file, "files": text, "defines": defines, "group": group,
            "locations": locations, "stage": stage, "dialect": example.dialect, "entry": entry,
            "target": target, "bounds_checks": true, "loop_limit": loop_limit,
            "texture_formats": formats,
        });
        let result = wgslift_playground::translate(&settings.to_string(), &text[file]).unwrap();
        let mut result: Value = serde_json::from_str(&result).unwrap();
        let place = format!("{} {file} {entry} for {target}", example.id);
        assert!(
            !result["wgsl"].is_null(),
            "{place}: {}",
            result["diagnostics"]
        );
        assert!(result["naga"].is_null(), "{place}: {}", result["naga"]);
        let outputs = result["reflection"]["outputs"].as_array().unwrap();
        locations = outputs
            .iter()
            .filter(|o| !o["location"].is_null())
            .map(|o| json!([o["semantic"], o["location"]]))
            .collect();
        reflections.push(result["reflection"].take());
    }
    reflections
}

#[test]
fn the_index_has_what_the_examples_say() {
    for (listed, e) in list() {
        assert_eq!(e.version, 1, "{}", e.id);
        assert!(e.still >= 0.0 && e.size.aspect[1] > 0, "{}", e.id);
        assert!(!e.about.is_empty(), "{}", e.id);
        assert!(
            ["low", "medium", "high"].contains(&e.cost.as_str()),
            "{}",
            e.id
        );
        let poster = Path::new(FOLDER).join(&e.id).join(&e.poster);
        assert!(poster.exists(), "{}", poster.display());
        let own = Listed {
            id: e.id,
            title: e.title,
            group: e.group,
            summary: e.summary,
            shows: e.shows,
            poster: e.poster,
            cost: e.cost,
        };
        assert_eq!(listed, own);
    }
}

#[test]
fn every_file_of_an_example_is_in_its_list() {
    for (_, example) in list() {
        let folder = std::fs::read_dir(format!("{FOLDER}/{}", example.id)).unwrap();
        let shaders = folder
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .filter(|name| !name.ends_with(".json") && !name.ends_with(".webp"));
        let named = example.files.iter().cloned().collect::<BTreeSet<_>>();
        assert_eq!(shaders.collect::<BTreeSet<_>>(), named, "{}", example.id);
    }
}

#[test]
fn a_resource_is_a_texture_or_a_buffer() {
    for (_, example) in list() {
        for (name, r) in &example.resources {
            let place = format!("{}: {name}", example.id);
            assert!(r.texture.is_some() != r.buffer.is_some(), "{place}");
            assert_eq!(r.texture.is_some(), r.size.is_some(), "{place}");
            assert!(r.mips >= 1 && !(r.mips > 1 && r.previous), "{place}");
            let known = ["2d", "2d-array", "3d"];
            assert!(
                r.dimension.as_deref().is_none_or(|d| known.contains(&d)),
                "{place}"
            );
        }
        for (name, s) in &example.samplers {
            let filters = ["linear", "nearest"];
            assert!(
                s.filter.as_deref().is_none_or(|f| filters.contains(&f)),
                "{name}"
            );
            let known = ["repeat", "clamp-to-edge", "mirror-repeat"].map(Value::from);
            let given = s.address.iter().flat_map(|a| match a {
                Value::Array(axes) => axes.clone(),
                one => vec![one.clone()],
            });
            assert!(given.into_iter().all(|a| known.contains(&a)), "{name}");
            assert!(s.anisotropy.is_none_or(|n| (1..=16).contains(&n)), "{name}");
        }
    }
}

#[test]
fn every_pass_gives_valid_wgsl_with_the_names_of_the_json() {
    for (_, example) in list() {
        if example.id == "errors" {
            continue;
        }
        let mut paths = BTreeSet::new();
        for pass in example.passes() {
            let place = format!("{} {:?}", example.id, pass.file);
            for text in [&pass.threads, &pass.to]
                .into_iter()
                .flatten()
                .chain(pass.draw.iter().filter_map(|d| d.instances.as_ref()))
                .flat_map(|v| v.as_array().cloned().unwrap_or(vec![v.clone()]))
                .filter_map(|v| v.as_str().map(str::to_string))
                .chain(pass.mips.clone())
                .chain(pass.depth.clone())
                .filter(|name| name != "screen")
            {
                example.resource(&text);
            }
            let known = ["add", "alpha"];
            assert!(
                pass.blend.as_deref().is_none_or(|b| known.contains(&b)),
                "{place}"
            );

            translate(&example, pass, "naga");
            let mut bindings = BTreeSet::new();
            for reflection in translate(&example, pass, "webgpu") {
                for binding in reflection["bindings"].as_array().unwrap() {
                    let name = binding["name"].as_str().unwrap();
                    bindings.insert(name.to_string());
                    for member in binding["kind"]["members"].as_array().into_iter().flatten() {
                        let member = member["name"].as_str().unwrap();
                        paths.insert(match name {
                            "$Globals" => member.to_string(),
                            _ => format!("{name}.{member}"),
                        });
                    }
                }
            }
            for name in pass.bind.keys() {
                assert!(bindings.contains(name), "{place} does not use `{name}`");
            }
        }
        for path in example.parameters.keys() {
            assert!(paths.contains(path), "{}: no value `{path}`", example.id);
        }
    }
}

#[test]
fn the_example_with_mistakes_has_messages() {
    let (_, example) = list().into_iter().find(|(l, _)| l.id == "errors").unwrap();
    let text = example.text();
    let settings = json!({
        "stage": "pixel", "dialect": example.dialect, "entry": "main", "target": "webgpu",
        "bounds_checks": true, "loop_limit": null,
    });
    let source = &text[&example.files[0]];
    let result = wgslift_playground::translate(&settings.to_string(), source).unwrap();
    let result: Value = serde_json::from_str(&result).unwrap();
    assert!(
        result["wgsl"].is_null() && result["errors"].as_u64() >= Some(3),
        "{result}"
    );
}
