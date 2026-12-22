//! Translates every shader and reports how far each one came.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::adapter::{self, Error};
use crate::demand::is_language_word;
use crate::pool::{self, Outcome};
use crate::reference::{self, Reference, Verdict};
use crate::report::{Table, percent};
use crate::shaders::{Shader, discover};
use crate::sources::{Source, SourceKind, Stage};

/// The time that one translation and its validation may take.
const LIMIT: Duration = Duration::from_secs(20);
/// The rows of a diagnostic table.
const TOP: usize = 40;

pub struct Options {
    pub holdout: bool,
    pub json: Option<PathBuf>,
    pub jobs: usize,
    pub reference: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum State {
    /// WebGPU has no such stage.
    NoStage,
    Unsupported,
    /// naga rejects the WGSL.
    NagaInvalid,
    NagaValid,
    Panic,
    Timeout,
}

#[derive(Debug, Serialize)]
struct Row {
    source: String,
    domain: String,
    file: String,
    entry: String,
    stage: Stage,
    model: String,
    defines: Vec<String>,
    parsed: bool,
    checked: bool,
    translated: bool,
    state: State,
    /// The errors of wgslift, the first line of naga or the panic message.
    errors: Vec<Error>,
    reference: Option<Reference>,
    #[serde(skip)]
    milkdrop: bool,
    #[serde(skip)]
    model_group: &'static str,
}

impl Row {
    fn new(shader: &Shader, reference: Option<Reference>) -> Row {
        Row {
            source: shader.source.name.clone(),
            domain: shader.source.domain.clone(),
            file: shader.file.clone(),
            entry: shader.input.entry.clone(),
            stage: shader.stage(),
            model: shader.model.clone(),
            defines: shader
                .input
                .defines
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect(),
            parsed: false,
            checked: false,
            translated: false,
            state: State::NoStage,
            errors: Vec::new(),
            reference,
            milkdrop: shader.source.kind == SourceKind::Milkdrop,
            model_group: shader.model_group(),
        }
    }

    fn invalid(&self) -> bool {
        self.verdict() == Some(Verdict::Invalid)
    }

    fn verdict(&self) -> Option<Verdict> {
        self.reference.as_ref().map(|r| r.verdict)
    }
}

/// The counts of one group of shaders.
#[derive(Debug, Default, Clone, Serialize)]
struct Totals {
    shaders: usize,
    no_stage: usize,
    /// The compilers of Microsoft reject the source. The other counts leave it out.
    invalid_source: usize,
    parsed: usize,
    checked: usize,
    translated: usize,
    naga_valid: usize,
    naga_invalid: usize,
    unsupported: usize,
    panic: usize,
    timeout: usize,
}

impl Totals {
    const HEAD: [&'static str; 13] = [
        "shaders",
        "no WebGPU stage",
        "invalid source",
        "eligible",
        "parsed",
        "checked",
        "translated",
        "naga-valid",
        "% valid",
        "naga-invalid",
        "unsupported",
        "panic",
        "timeout",
    ];

    fn of<'a>(rows: impl IntoIterator<Item = &'a Row>) -> Totals {
        let mut t = Totals::default();
        for row in rows {
            t.shaders += 1;
            if row.state == State::NoStage {
                t.no_stage += 1;
                continue;
            }
            if row.invalid() {
                t.invalid_source += 1;
                continue;
            }
            t.parsed += usize::from(row.parsed);
            t.checked += usize::from(row.checked);
            t.translated += usize::from(row.translated);
            *match row.state {
                State::NagaValid => &mut t.naga_valid,
                State::NagaInvalid => &mut t.naga_invalid,
                State::Panic => &mut t.panic,
                State::Timeout => &mut t.timeout,
                State::Unsupported | State::NoStage => &mut t.unsupported,
            } += 1;
        }
        t
    }

    /// The shaders that a WebGPU translator should accept.
    fn eligible(&self) -> usize {
        self.shaders - self.no_stage - self.invalid_source
    }

    fn cells(&self) -> Vec<String> {
        let mut cells: Vec<String> = [
            self.shaders,
            self.no_stage,
            self.invalid_source,
            self.eligible(),
            self.parsed,
            self.checked,
            self.translated,
            self.naga_valid,
        ]
        .map(|n| n.to_string())
        .to_vec();
        cells.push(percent(self.naga_valid, self.eligible()));
        cells.extend(
            [
                self.naga_invalid,
                self.unsupported,
                self.panic,
                self.timeout,
            ]
            .map(|n| n.to_string()),
        );
        cells
    }
}

pub fn run(mut sources: Vec<Source>, cache: &Path, options: &Options) -> Result<(), String> {
    // Discovery sees all sources, so a held-out copy of a development shader is dropped.
    let started = Instant::now();
    if !options.holdout {
        sources.retain(|s| !s.holdout);
    }
    let mut found = discover(&sources, cache, options.jobs);
    found
        .shaders
        .retain(|s| s.source.holdout == options.holdout);
    for name in &found.missing {
        eprintln!("{name}: not on this computer, run `corpus fetch` or set its path variable");
    }
    let shaders = found.shaders;
    let known = reference::check(&shaders, cache, false, options.jobs)?;
    let mut rows: Vec<Row> = shaders
        .iter()
        .zip(known)
        .map(|(s, r)| Row::new(s, r))
        .collect();

    let (indices, inputs): (Vec<usize>, Vec<_>) = shaders
        .iter()
        .enumerate()
        .filter(|(_, s)| s.stage().in_webgpu())
        .map(|(i, s)| (i, s.input.clone()))
        .unzip();
    let translate_started = Instant::now();
    let results = pool::map(inputs, options.jobs, LIMIT, |input| {
        let attempt = adapter::translate(input);
        let naga = attempt.output.as_ref().map(adapter::validate);
        (attempt, naga)
    });
    let translate_time = translate_started.elapsed();
    for (index, result) in indices.into_iter().zip(results) {
        let row = &mut rows[index];
        match result {
            Outcome::Done((attempt, naga)) => {
                row.parsed = attempt.parsed;
                row.checked = attempt.checked;
                row.translated = attempt.output.is_some();
                (row.state, row.errors) = match naga {
                    None => (State::Unsupported, attempt.errors),
                    Some(Ok(())) => (State::NagaValid, Vec::new()),
                    Some(Err(report)) => (State::NagaInvalid, vec![Error::new(report)]),
                };
            }
            Outcome::Panic(message) => {
                row.state = State::Panic;
                row.errors = vec![Error::new(message)];
            }
            Outcome::Timeout => row.state = State::Timeout,
        }
    }
    if options.reference {
        // Of the presets only the failures: they are the ones that can be invalid.
        let wanted: Vec<usize> = (0..rows.len())
            .filter(|&i| {
                let row = &rows[i];
                row.stage.in_webgpu() && !(row.milkdrop && row.state == State::NagaValid)
            })
            .collect();
        let selected: Vec<Shader> = wanted.iter().map(|&i| shaders[i].clone()).collect();
        let verdicts = reference::check(&selected, cache, true, options.jobs)?;
        for (i, verdict) in wanted.into_iter().zip(verdicts) {
            rows[i].reference = verdict;
        }
    }

    println!(
        "{} shaders in {} files, {} duplicates left out, {} files without an entry point, \
         {} files not scanned; {} jobs, translation {:.1?}, total {:.1?}\n",
        rows.len(),
        found.files,
        found.duplicates,
        found.without_entry.len(),
        found.failed.len(),
        options.jobs,
        translate_time,
        started.elapsed()
    );
    let (presets, code): (Vec<&Row>, Vec<&Row>) = rows.iter().partition(|r| r.milkdrop);
    if options.holdout {
        // Only totals: a diagnostic would tell a developer about the held-out set.
        let mut table = Table::new(&[&["held-out set"], &Totals::HEAD[..]].concat());
        table.row(
            [
                vec!["all".to_string()],
                Totals::of(code.iter().copied()).cells(),
            ]
            .concat(),
        );
        table.print();
        return match &options.json {
            Some(file) => write_json(file, &Totals::of(code)),
            None => Ok(()),
        };
    }
    for (rows, title) in [(&code, "sources"), (&presets, "MilkDrop presets")] {
        if rows.is_empty() {
            continue;
        }
        println!("## {title}\n");
        group_table("source", rows, |r| r.source.clone());
        if title == "sources" {
            group_table("domain", rows, |r| r.domain.clone());
            group_table("stage", rows, |r| r.stage.name().to_string());
            group_table("shader model", rows, |r| r.model_group.to_string());
        }
        reference_summary(rows);
        diagnostics("blocking diagnostics", rows, State::Unsupported);
        diagnostics("naga errors", rows, State::NagaInvalid);
        diagnostics("panics", rows, State::Panic);
        diagnostics("timeouts", rows, State::Timeout);
    }
    match &options.json {
        Some(file) => write_json(file, &rows),
        None => Ok(()),
    }
}

fn write_json<T: Serialize>(file: &Path, value: &T) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    std::fs::write(file, text).map_err(|e| format!("cannot write {}: {e}", file.display()))
}

fn group_table(title: &str, rows: &[&Row], key: impl Fn(&Row) -> String) {
    let mut groups: BTreeMap<String, Vec<&Row>> = BTreeMap::new();
    for row in rows {
        groups.entry(key(row)).or_default().push(row);
    }
    let mut table = Table::new(&[&[title], &Totals::HEAD[..]].concat());
    for (name, rows) in groups {
        table.row([vec![name], Totals::of(rows).cells()].concat());
    }
    table.row(
        [
            vec!["**all**".to_string()],
            Totals::of(rows.iter().copied()).cells(),
        ]
        .concat(),
    );
    table.print();
}

fn reference_summary(rows: &[&Row]) {
    let count = |verdict: Option<Verdict>, state: Option<State>| {
        rows.iter()
            .filter(|r| r.stage.in_webgpu() && r.verdict() == verdict)
            .filter(|r| state.is_none_or(|s| r.state == s))
            .count()
    };
    println!(
        "Reference compile: {} valid, {} invalid, {} unknown, {} not run. wgslift translates {} \
         invalid shaders.\n",
        count(Some(Verdict::Valid), None),
        count(Some(Verdict::Invalid), None),
        count(Some(Verdict::Unknown), None),
        count(None, None),
        count(Some(Verdict::Invalid), Some(State::NagaValid)),
    );
}

#[derive(Default)]
struct Blocker {
    /// Shaders where it is the first error.
    first: usize,
    /// Shaders where it is one of the errors.
    any: usize,
    /// Shaders where every error is in this group.
    only: usize,
    sources: BTreeSet<String>,
    example: String,
}

fn diagnostics(title: &str, rows: &[&Row], state: State) {
    let mut groups: BTreeMap<String, Blocker> = BTreeMap::new();
    let rows = rows.iter().filter(|r| r.state == state && !r.invalid());
    let mut count = 0;
    for row in rows {
        count += 1;
        let errors: Vec<String> = match row.errors.is_empty() {
            true => vec![format!("{} {}", row.source, row.file)],
            false => row.errors.iter().map(|e| group(&e.message)).collect(),
        };
        let distinct: BTreeSet<&String> = errors.iter().collect();
        for message in &distinct {
            let at = errors.iter().position(|e| e == *message);
            let at = at.and_then(|i| row.errors.get(i)).map_or("", |e| &e.at);
            let blocker = groups.entry((*message).clone()).or_default();
            blocker.any += 1;
            blocker.first += usize::from(errors[0] == **message);
            blocker.only += usize::from(distinct.len() == 1);
            blocker.sources.insert(row.source.clone());
            if blocker.example.is_empty() {
                blocker.example = format!("{}: {} ({}) {at}", row.source, row.file, row.entry);
            }
        }
    }
    if count == 0 {
        return;
    }
    let mut ranked: Vec<(String, Blocker)> = groups.into_iter().collect();
    ranked.sort_by_key(|(_, b)| std::cmp::Reverse((b.first, b.any)));
    println!("### {title}: {count} shaders, {} groups\n", ranked.len());
    let mut table = Table::new(&["first", "only", "any", "sources", "message", "example"]);
    for (message, b) in ranked.into_iter().take(TOP) {
        table.row([
            b.first.to_string(),
            b.only.to_string(),
            b.any.to_string(),
            b.sources.len().to_string(),
            message,
            b.example,
        ]);
    }
    table.print();
}

/// The message with the names of the shader left out, so that similar errors are one
/// group. Words of the language stay.
fn group(message: &str) -> String {
    let mut out = String::new();
    for (i, part) in message.split('`').enumerate() {
        if i % 2 == 0 {
            out.push_str(part);
            continue;
        }
        // `0b01` and other numbers that differ only in their digits.
        if part.starts_with("0b") {
            out.push_str("`0b...`");
            continue;
        }
        let is_name = part.chars().any(|c| c.is_alphanumeric()) && !is_language_word(part);
        out.push('`');
        out.push_str(if is_name { "_" } else { part });
        out.push('`');
    }
    // A long list of alternatives or a path would make a group for each shader.
    match out.char_indices().nth(160) {
        Some((end, _)) => format!("{}...", &out[..end]),
        None => out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_group_without_the_names_of_the_shader() {
        assert_eq!(group("unknown name `foo`"), "unknown name `_`");
        assert_eq!(
            group("unknown type `Texture2D`"),
            "unknown type `Texture2D`"
        );
        assert_eq!(group("expected `;`, found `x1`"), "expected `;`, found `_`");
        assert_eq!(group("`0b01u` is bad"), "`0b...` is bad");
        assert_eq!(group("no quotes"), "no quotes");
    }
}
