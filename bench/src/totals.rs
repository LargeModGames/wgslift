//! Counts and rates of a coverage run.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::coverage::{Row, Verdict};
use crate::shaders::{Listed, by_id, distinct};
use crate::stats::interval;
use crate::tools::{End, Pipeline, Tools};

/// The parts of the corpus that are never added up into one number.
pub const GROUPS: [Group; 4] = [
    Group {
        name: "modern",
        title: "HLSL that DXC accepts",
        languages: &["hlsl-2021", "hlsl-2018"],
        has: |s| s.language == "hlsl-2021" || s.language == "hlsl-2018",
    },
    Group {
        name: "hlsl-2018",
        title: "The part of it that is also valid as HLSL 2018",
        languages: &["hlsl-2018"],
        has: |s| s.hlsl_2018,
    },
    Group {
        name: "sm4-5",
        title: "Shader models 4 and 5 that only FXC accepts",
        languages: &["sm4-5"],
        has: |s| s.language == "sm4-5",
    },
    Group {
        name: "d3d9",
        title: "Direct3D 9",
        languages: &["d3d9"],
        has: |s| s.language == "d3d9",
    },
];

pub struct Group {
    pub name: &'static str,
    pub title: &'static str,
    /// A pipeline is in scope when it documents one of these.
    pub languages: &'static [&'static str],
    pub has: fn(&Listed) -> bool,
}

/// How well a pipeline does on a set of shaders.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Rate {
    pub shaders: usize,
    pub accepted: usize,
    /// In percent, with the 95 % interval over the families of projects.
    pub percent: f64,
    /// Not there for fewer than `FAMILIES`.
    pub interval: Option<(f64, f64)>,
    /// The mean of the rates of the families.
    pub projects: f64,
    /// The mean of the rates of the entry points: permutations count once together.
    pub entries: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Total {
    pub tool: String,
    pub group: String,
    pub in_scope: bool,
    /// By name: `strict`, `adapted` or `edited`, then `naga`, `tint` or `both`.
    pub rates: BTreeMap<String, Rate>,
    /// The same with every shader, also the ones that projects have from each other.
    pub with_repeats: BTreeMap<String, Rate>,
    /// How many shaders ended in each class, with the best step of each.
    pub classes: BTreeMap<String, usize>,
}

/// The two results of the held-out part.
#[derive(Debug, Serialize, Deserialize)]
pub struct Holdout {
    pub all: Vec<Total>,
    /// Without the shaders that share their name with one of the development part.
    pub unshared: Vec<Total>,
}

/// Drawing fewer families again says nothing about the next one.
const FAMILIES: usize = 5;

pub const CONFIGS: [&str; 3] = ["strict", "adapted", "edited"];
pub const VALIDATORS: [&str; 3] = ["naga", "tint", "both"];
pub const CLASSES: [&str; 7] = [
    "valid",
    "one validator",
    "invalid",
    "refused",
    "refused by the reader",
    "crash",
    "timeout",
];

fn passes(verdict: Verdict, validator: &str) -> bool {
    match validator {
        "naga" => verdict.naga,
        "tint" => verdict.tint,
        _ => verdict.naga && verdict.tint,
    }
}

/// The WGSL of the row counts in this configuration for this validator.
pub fn accepted(row: &Row, config: &str, validator: &str) -> bool {
    let steps = match config {
        "strict" => &row.steps[..row.steps.len().min(1)],
        _ => &row.steps[..],
    };
    steps.iter().any(|s| {
        let edited = s.edited.filter(|_| config == "edited");
        [s.raw, edited]
            .into_iter()
            .flatten()
            .any(|v| passes(v, validator))
    })
}

/// The class of the best step.
pub fn class(row: &Row, pipeline: &Pipeline) -> &'static str {
    let of = |step: &crate::coverage::Attempt| match (step.raw, step.end) {
        (Some(v), _) if v.naga && v.tint => 0,
        (Some(v), _) if v.naga || v.tint => 1,
        (Some(_), _) => 2,
        (None, End::Crashed(_)) => 5,
        (None, End::Timeout) => 6,
        (None, _) if pipeline.command.first().is_some_and(|c| c.tool != step.at) => 4,
        (None, _) => 3,
    };
    CLASSES[row.steps.iter().map(of).min().unwrap_or(3)]
}

pub fn rate(rows: &[(&Row, &Listed)], ok: impl Fn(&Row) -> bool) -> Rate {
    // Of each family, and of each entry point: the accepted shaders and all of them.
    let mut projects: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut entries: BTreeMap<_, (usize, usize)> = BTreeMap::new();
    for (row, shader) in rows {
        let add = usize::from(ok(row));
        let key = (&shader.project, &shader.file, &shader.entry, &shader.stage);
        for count in [
            projects.entry(shader.family.as_str()).or_default(),
            entries.entry(key).or_default(),
        ] {
            count.0 += add;
            count.1 += 1;
        }
    }
    let mean = |counts: &mut dyn Iterator<Item = (usize, usize)>| {
        let (sum, n) = counts.fold((0.0, 0), |(sum, n), c| {
            (sum + c.0 as f64 / c.1 as f64, n + 1)
        });
        if n == 0 { 0.0 } else { 100.0 * sum / n as f64 }
    };
    let pooled = |counts: &[&(usize, usize)]| {
        let (a, n) = counts.iter().fold((0, 0), |(a, n), c| (a + c.0, n + c.1));
        if n == 0 {
            0.0
        } else {
            100.0 * a as f64 / n as f64
        }
    };
    let groups: Vec<(usize, usize)> = projects.values().copied().collect();
    let all: Vec<&(usize, usize)> = groups.iter().collect();
    Rate {
        shaders: rows.len(),
        accepted: groups.iter().map(|c| c.0).sum(),
        percent: pooled(&all),
        interval: (groups.len() >= FAMILIES).then(|| interval(&groups, pooled)),
        projects: mean(&mut groups.iter().copied()),
        entries: mean(&mut entries.values().copied()),
    }
}

/// The rates of every pipeline for every part of the corpus.
pub fn totals(tools: &Tools, listed: &[Listed], rows: &[Row]) -> Vec<Total> {
    let shaders = by_id(listed);
    let mut out = Vec::new();
    for group in GROUPS {
        let counted = distinct(listed.iter().filter(|s| (group.has)(s)));
        for pipeline in tools.pipelines() {
            let every: Vec<(&Row, &Listed)> = rows
                .iter()
                .filter(|r| r.tool == pipeline.name)
                .filter_map(|r| Some((r, *shaders.get(r.id.as_str())?)))
                .filter(|(_, s)| (group.has)(s))
                .collect();
            if every.is_empty() {
                continue;
            }
            let own = every.iter().copied();
            let own: Vec<(&Row, &Listed)> = own
                .filter(|(_, s)| counted.contains(s.id.as_str()))
                .collect();
            let rates = |rows: &[(&Row, &Listed)]| -> BTreeMap<String, Rate> {
                let names = CONFIGS.iter().flat_map(|c| VALIDATORS.map(|v| (*c, v)));
                let rate = |(c, v)| (format!("{c} {v}"), rate(rows, |row| accepted(row, c, v)));
                names.map(rate).collect()
            };
            let mut classes: BTreeMap<String, usize> = BTreeMap::new();
            for (row, _) in &own {
                *classes.entry(class(row, pipeline).to_string()).or_default() += 1;
            }
            out.push(Total {
                tool: pipeline.name.clone(),
                group: group.name.to_string(),
                in_scope: group
                    .languages
                    .iter()
                    .any(|l| pipeline.scope.iter().any(|s| s == l)),
                rates: rates(&own),
                with_repeats: rates(&every),
                classes,
            });
        }
    }
    out
}

/// The rows of the first group without repeats: what the tables after the first one, and the
/// sets of the timed shaders, are made of.
pub fn modern<'a>(rows: &'a [Row], listed: &[Listed]) -> Vec<&'a Row> {
    let counted = distinct(listed.iter().filter(|s| (GROUPS[0].has)(s)));
    let rows = rows.iter().filter(|r| counted.contains(r.id.as_str()));
    rows.collect()
}

/// The shaders whose strict result both validators accept, for every pipeline in `tools`.
pub fn common(rows: &[&Row], tools: &[&str]) -> Vec<String> {
    let mut count: HashMap<&str, usize> = HashMap::new();
    for row in rows {
        if tools.contains(&row.tool.as_str()) && accepted(row, "strict", "both") {
            *count.entry(&row.id).or_default() += 1;
        }
    }
    let mut ids: Vec<String> = count
        .into_iter()
        .filter(|(_, n)| *n == tools.len())
        .map(|(id, _)| id.to_string())
        .collect();
    ids.sort();
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coverage::Attempt;

    fn step(raw: Option<(bool, bool)>, edited: Option<(bool, bool)>) -> Attempt {
        let verdict = |v: (bool, bool)| Verdict {
            naga: v.0,
            tint: v.1,
        };
        Attempt {
            end: if raw.is_some() {
                End::Success
            } else {
                End::Failed(1)
            },
            at: String::new(),
            raw: raw.map(verdict),
            edited: edited.map(verdict),
            checked: None,
            wgsl_bytes: 0,
            message: String::new(),
        }
    }

    fn row(steps: Vec<Attempt>) -> Row {
        Row {
            id: "a".into(),
            tool: "t".into(),
            steps,
        }
    }

    #[test]
    fn the_best_step_counts_only_in_the_adapted_configuration() {
        let row = row(vec![
            step(None, None),
            step(Some((true, false)), Some((true, true))),
        ]);
        assert!(!accepted(&row, "strict", "naga"));
        assert!(accepted(&row, "adapted", "naga"));
        assert!(!accepted(&row, "adapted", "both"));
        assert!(accepted(&row, "edited", "both"));
    }

    #[test]
    fn a_big_project_does_not_dominate_the_mean_of_the_projects() {
        let shader = |project: &str, entry: &str| Listed {
            id: String::new(),
            project: project.into(),
            domain: String::new(),
            file: "f".into(),
            entry: entry.into(),
            stage: "pixel".into(),
            language: "hlsl-2021".into(),
            hlsl_2018: true,
            expanded_bytes: 1,
            family: project.into(),
        };
        let good = row(vec![step(Some((true, true)), None)]);
        let bad = row(vec![step(None, None)]);
        // Three permutations of one entry point in `big`, one shader in `small`.
        let shaders = [
            shader("big", "a"),
            shader("big", "a"),
            shader("big", "a"),
            shader("small", "b"),
        ];
        let rows: Vec<(&Row, &Listed)> = [&good, &good, &good, &bad]
            .into_iter()
            .zip(&shaders)
            .collect();
        let rate = rate(&rows, |r| accepted(r, "strict", "both"));
        assert_eq!((rate.accepted, rate.percent), (3, 75.0));
        assert_eq!((rate.projects, rate.entries), (50.0, 50.0));
    }
}
