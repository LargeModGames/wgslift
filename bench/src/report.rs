//! Writes the tables and the charts from the JSON lines. No number is typed by hand.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;
use std::path::Path;

use crate::chart::{self, Bar, Curve, Range};
use crate::coverage::Row;
use crate::execute;
use crate::log::Run;
use crate::shaders::{self, Listed, by_id};
use crate::speed::{PAIRS, Sample, Sets, THREADS};
use crate::stats::{interval, median, quantile, sorted};
use crate::tools::Tools;
use crate::totals::{self, CLASSES, GROUPS, Rate, Total, common};

/// Writes the parts of `document` between its markers, and the charts next to the results.
pub fn run(tools: &Tools, results: &Path, document: &Path, charts: &Path) -> Result<(), String> {
    let mut text = std::fs::read_to_string(document)
        .map_err(|e| format!("cannot read {}: {e}", document.display()))?;
    std::fs::create_dir_all(charts).map_err(|e| e.to_string())?;
    let chart = |name: &str, svg: String| {
        let file = charts.join(name);
        std::fs::write(&file, svg).map_err(|e| format!("cannot write {}: {e}", file.display()))
    };
    let run: Run = json(&results.join("run.json"))?;
    fill(&mut text, "run", &setup(tools, &run))?;

    let listed: Vec<Listed> = shaders::lines(&results.join("shaders.jsonl"))?;
    let rows: Vec<Row> = shaders::lines(&results.join("coverage.jsonl"))?;
    let totals = totals::totals(tools, &listed, &rows);
    fill(&mut text, "coverage", &coverage(tools, &totals))?;
    fill(&mut text, "outcomes", &outcomes(tools, &totals))?;
    fill(&mut text, "steps", &steps(tools, &rows, &listed))?;
    fill(&mut text, "projects", &projects(tools, &rows, &listed))?;
    fill(&mut text, "common", &common_sets(tools, &rows))?;
    chart("coverage.svg", chart::ranges(&ranges(tools, &totals)))?;
    chart("outcomes.svg", chart::stacks(&stacks(tools, &totals)))?;

    let holdout = results.join("holdout-totals.json");
    if holdout.is_file() {
        let run: Run = json(&results.join("holdout-run.json"))?;
        let totals: Vec<Total> = json(&holdout)?;
        let head = format!("Commit `{}`, {}.\n\n", run.commit, run.date);
        fill(&mut text, "holdout", &(head + &coverage(tools, &totals)))?;
    }
    let speed = results.join("speed.jsonl");
    if speed.is_file() {
        let samples: Vec<Sample> = shaders::lines(&speed)?;
        let sets: Sets = json(&results.join("speed-sets.json"))?;
        let speed = Speed::new(&samples, &sets, &listed);
        fill(&mut text, "process", &speed.process(tools))?;
        fill(&mut text, "batch", &speed.batch())?;
        fill(&mut text, "start", &speed.start())?;
        fill(&mut text, "pipeline", &speed.pipeline(tools))?;
        chart("process.svg", speed.process_chart())?;
        chart("start.svg", speed.start_chart())?;
        chart("pipeline.svg", speed.pipeline_chart(tools))?;
    }
    let execute = results.join("execute.jsonl");
    if execute.is_file() {
        let rows: Vec<execute::Row> = shaders::lines(&execute)?;
        fill(&mut text, "execute", &execution(tools, &rows))?;
    }
    std::fs::write(document, text).map_err(|e| e.to_string())
}

fn json<T: serde::de::DeserializeOwned>(file: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(file)
        .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))
}

/// Replaces the text between `<!-- bench:name -->` and `<!-- /bench:name -->`.
fn fill(text: &mut String, name: &str, part: &str) -> Result<(), String> {
    let (open, close) = (
        format!("<!-- bench:{name} -->"),
        format!("<!-- /bench:{name} -->"),
    );
    let start = text.find(&open).map(|i| i + open.len());
    let range = start.and_then(|start| Some(start..text.find(&close)?));
    let range = range.ok_or(format!("the document has no part `{name}`"))?;
    text.replace_range(range, &format!("\n{}\n", part.trim_end()));
    Ok(())
}

/// A table whose first column is text and the others are numbers.
struct Table(String);

impl Table {
    fn new(head: &[&str]) -> Table {
        let line = "| --- ".to_string() + &"| ---: ".repeat(head.len() - 1);
        Table(format!("| {} |\n{line}|\n", head.join(" | ")))
    }

    fn row(&mut self, cells: &[String]) {
        let _ = writeln!(self.0, "| {} |", cells.join(" | "));
    }
}

fn title<'a>(tools: &'a Tools, pipeline: &'a str) -> &'a str {
    let mut all = tools.manifest.pipeline.iter();
    all.find(|p| p.name == pipeline)
        .map_or(pipeline, |p| &p.title)
}

fn setup(tools: &Tools, run: &Run) -> String {
    let mut out = format!("Date {}, commit `{}`", run.date, run.commit);
    if run.dirty {
        out += " with changes that are not committed";
    }
    let _ = write!(
        out,
        ". {}, {} threads, {} GiB of memory, {}.",
        run.processor.trim(),
        run.threads,
        run.memory_gib,
        run.system
    );
    if !run.note.is_empty() {
        let _ = write!(out, " {}.", run.note.trim_end_matches('.'));
    }
    out +=
        "\n\n| program | version | licence | SHA-256 of the archive |\n| --- | --- | --- | --- |\n";
    for tool in &tools.manifest.tool {
        let own = run.programs.iter().find(|(name, _)| *name == tool.name);
        let hash = match tool.archive_sha256.is_empty() {
            true => own.map_or("none".to_string(), |(_, hash)| {
                format!("`{hash}` (program, built here)")
            }),
            false => format!("`{}`", tool.archive_sha256),
        };
        let left_out = match run.skipped.iter().any(|(name, _)| *name == tool.name) {
            true => ", not run",
            false => "",
        };
        let (name, url, version) = (&tool.name, &tool.url, &tool.version);
        let _ = writeln!(
            out,
            "| [{name}]({url}) | {version}{left_out} | {} | {hash} |",
            tool.licence
        );
    }
    out
}

fn percent(rate: &Rate) -> String {
    let (low, high) = rate.interval;
    // All projects have the same rate, or there is only one.
    if low == high {
        return format!("{:.1}", rate.percent);
    }
    format!("{:.1} ({low:.0} to {high:.0})", rate.percent)
}

fn coverage(tools: &Tools, totals: &[Total]) -> String {
    let mut out = String::new();
    for group in GROUPS {
        let own: Vec<&Total> = totals.iter().filter(|t| t.group == group.name).collect();
        let Some(first) = own.first() else { continue };
        let _ = write!(
            out,
            "**{}**, {} shaders\n\n",
            group.title, first.rates["strict both"].shaders
        );
        let mut table = Table::new(&[
            "pipeline",
            "strict, %",
            "naga alone",
            "Tint alone",
            "adapted, %",
            "naga alone",
            "Tint alone",
            "adapted and edited",
            "mean of the projects",
            "mean of the entry points",
        ]);
        for total in &own {
            let rate = |name: &str| &total.rates[name];
            let mark = if total.in_scope {
                ""
            } else {
                " (out of its scope)"
            };
            table.row(&[
                format!("{}{mark}", title(tools, &total.tool)),
                percent(rate("strict both")),
                format!("{:.1}", rate("strict naga").percent),
                format!("{:.1}", rate("strict tint").percent),
                percent(rate("adapted both")),
                format!("{:.1}", rate("adapted naga").percent),
                format!("{:.1}", rate("adapted tint").percent),
                format!("{:.1}", rate("edited both").percent),
                format!("{:.1}", rate("adapted both").projects),
                format!("{:.1}", rate("adapted both").entries),
            ]);
        }
        out += &table.0;
        out.push('\n');
    }
    out
}

fn modern(totals: &[Total]) -> impl Iterator<Item = &Total> {
    totals.iter().filter(|t| t.group == GROUPS[0].name)
}

fn outcomes(tools: &Tools, totals: &[Total]) -> String {
    let mut head = vec!["pipeline"];
    head.extend(CLASSES);
    let mut table = Table::new(&head);
    for total in modern(totals) {
        let mut cells = vec![title(tools, &total.tool).to_string()];
        let count = |class: &str| total.classes.get(class).copied().unwrap_or(0);
        cells.extend(CLASSES.iter().map(|c| count(c).to_string()));
        table.row(&cells);
    }
    table.0
}

/// How many shaders each step brings.
fn steps(tools: &Tools, rows: &[Row], listed: &[Listed]) -> String {
    let shaders = by_id(listed);
    let mut table = Table::new(&["pipeline and step", "shaders"]);
    for pipeline in tools.pipelines() {
        for (n, step) in pipeline.step.iter().enumerate() {
            let brings = |row: &&Row| {
                row.tool == pipeline.name
                    && row.steps.len() == n + 1
                    && row.steps[n].raw.is_some_and(|v| v.naga && v.tint)
                    && shaders
                        .get(row.id.as_str())
                        .is_some_and(|s| (GROUPS[0].has)(s))
            };
            let count = rows.iter().filter(brings).count();
            let flags = match step.more.is_empty() {
                true => String::new(),
                false => format!(": `{}`", step.more),
            };
            table.row(&[
                format!("{}, {}{flags}", pipeline.title, step.name),
                count.to_string(),
            ]);
        }
    }
    table.0
}

/// The adapted rate of every project, for the shaders of the first group.
fn projects(tools: &Tools, rows: &[Row], listed: &[Listed]) -> String {
    let shaders = by_id(listed);
    let names: Vec<&str> = tools.pipelines().map(|p| p.name.as_str()).collect();
    let mut counts: BTreeMap<&str, HashMap<&str, (usize, usize)>> = BTreeMap::new();
    for row in rows {
        let Some(shader) = shaders.get(row.id.as_str()) else {
            continue;
        };
        if !(GROUPS[0].has)(shader) {
            continue;
        }
        let project = counts.entry(&shader.project).or_default();
        let count = project.entry(&row.tool).or_default();
        count.0 += usize::from(totals::accepted(row, "adapted", "both"));
        count.1 += 1;
    }
    let mut head = vec!["project", "shaders"];
    head.extend(names.iter().map(|n| title(tools, n)));
    let mut table = Table::new(&head);
    for (project, tools) in counts {
        let count = |name: &str| tools.get(name).copied().unwrap_or_default();
        let shaders = names.iter().map(|n| count(n).1).max().unwrap_or(0);
        let mut cells = vec![project.to_string(), shaders.to_string()];
        cells.extend(names.iter().map(|n| match count(n) {
            (_, 0) => "-".to_string(),
            (good, all) => format!("{:.0}", 100.0 * good as f64 / all as f64),
        }));
        table.row(&cells);
    }
    table.0
}

fn common_sets(tools: &Tools, rows: &[Row]) -> String {
    let names: Vec<&str> = tools.pipelines().map(|p| p.name.as_str()).collect();
    let mut table = Table::new(&["pipelines", "shaders that all of them translate"]);
    table.row(&["all".to_string(), common(rows, &names).len().to_string()]);
    for name in names.iter().filter(|n| **n != "wgslift") {
        let both = common(rows, &["wgslift", name]).len();
        table.row(&[
            format!("wgslift and {}", title(tools, name)),
            both.to_string(),
        ]);
    }
    table.0
}

/// The rows of all backends by the name and the title of the case, then by pipeline.
type Grid<'a> = BTreeMap<(&'a str, &'a str), HashMap<&'a str, Vec<&'a execute::Row>>>;

/// The best result over the backends. The program that runs the WGSL has defects too, and
/// they do not make a wrong shader right. "Differs" needs Direct3D and Vulkan, because the
/// graphics card and WARP get the same translation.
fn verdict(rows: &[&execute::Row]) -> &'static str {
    let apis: BTreeSet<&str> = rows
        .iter()
        .filter_map(|r| r.backend.split(' ').next())
        .collect();
    let order = [
        "match",
        "layout only",
        "differs",
        "out of scope",
        "not run",
        "invalid",
        "no WGSL",
        "crash",
        "timeout",
    ];
    let best = order
        .into_iter()
        .find(|o| rows.iter().any(|r| r.result == *o));
    match best {
        Some("differs") if apis.len() < 2 || rows.iter().any(|r| r.result != "differs") => {
            "inconclusive"
        }
        Some(result) => result,
        None => "inconclusive",
    }
}

/// A grid of cases and pipelines, what differs, and where the backends do not agree.
fn execution(tools: &Tools, rows: &[execute::Row]) -> String {
    let names: Vec<&str> = tools.pipelines().map(|p| p.name.as_str()).collect();
    let mut grid = Grid::new();
    for row in rows {
        let line = grid.entry((&row.case, &row.title)).or_default();
        line.entry(&row.tool).or_default().push(row);
    }
    let backends: BTreeSet<&str> = rows.iter().map(|r| r.backend.as_str()).collect();
    let backends: Vec<&str> = backends.into_iter().collect();
    let mut head = vec!["case"];
    head.extend(names.iter().map(|n| title(tools, n)));
    let mut table = Table::new(&head);
    let (mut differs, mut unsure) = (String::new(), String::new());
    for ((case, about), line) in &grid {
        let mut cells = vec![format!("`{case}`: {about}")];
        for name in &names {
            let Some(rows) = line.get(name) else {
                cells.push("-".to_string());
                continue;
            };
            let (result, first) = (verdict(rows), rows[0]);
            cells.push(result.to_string());
            let (tool, step) = (title(tools, name), &first.step);
            if result == "differs" {
                let _ = writeln!(differs, "- `{case}`, {tool} ({step}): {}", first.detail);
            } else if rows.iter().any(|r| r.result != result) {
                let all = rows
                    .iter()
                    .map(|r| format!("{} on {}", r.result, r.backend));
                let all: Vec<String> = all.collect();
                let _ = writeln!(unsure, "- `{case}`, {tool}: {}", all.join(", "));
            }
        }
        table.row(&cells);
    }
    let mut out = format!("Backends: {}.\n\n{}", backends.join(", "), table.0);
    if !differs.is_empty() {
        let _ = write!(out, "\nThe first value that differs:\n\n{differs}");
    }
    if !unsure.is_empty() {
        let _ = write!(out, "\nNot the same on every backend:\n\n{unsure}");
    }
    out
}

fn ranges(tools: &Tools, totals: &[Total]) -> Vec<Range> {
    let ranges = modern(totals).map(|total| {
        let (strict, adapted) = (&total.rates["strict both"], &total.rates["adapted both"]);
        Range {
            name: title(tools, &total.tool).to_string(),
            strict: strict.percent,
            adapted: adapted.percent,
            interval: adapted.interval,
            own: total.tool == "wgslift",
        }
    });
    ranges.collect()
}

/// The classes in five parts: a chart with seven colors is hard to read.
fn stacks(tools: &Tools, totals: &[Total]) -> Vec<(String, [usize; 5])> {
    let stacks = modern(totals).map(|total| {
        let sum = |classes: &[&str]| -> usize {
            classes.iter().filter_map(|c| total.classes.get(*c)).sum()
        };
        let parts = [
            sum(&["valid"]),
            sum(&["one validator"]),
            sum(&["refused", "refused by the reader"]),
            sum(&["invalid"]),
            sum(&["crash", "timeout"]),
        ];
        (title(tools, &total.tool).to_string(), parts)
    });
    stacks.collect()
}

/// The median time of a tool for each shader, in milliseconds.
type Medians<'a> = HashMap<(&'a str, &'a str), f64>;

struct Speed<'a> {
    samples: &'a [Sample],
    sets: &'a Sets,
    listed: HashMap<&'a str, &'a Listed>,
    process: Medians<'a>,
    pipeline: Medians<'a>,
}

fn milliseconds(sample: &Sample) -> f64 {
    sample.ns as f64 / 1e6
}

/// Three digits that count, at most.
fn short(value: f64) -> String {
    match value {
        v if v >= 100.0 => format!("{v:.0}"),
        v if v >= 10.0 => format!("{v:.1}"),
        v if v >= 1.0 => format!("{v:.2}"),
        v => format!("{v:.3}"),
    }
}

impl<'a> Speed<'a> {
    fn new(samples: &'a [Sample], sets: &'a Sets, listed: &'a [Listed]) -> Speed<'a> {
        let medians = |table: &str| {
            let mut all: HashMap<(&str, &str), Vec<f64>> = HashMap::new();
            for sample in samples.iter().filter(|s| s.table == table) {
                let key = (sample.tool.as_str(), sample.shader.as_str());
                all.entry(key).or_default().push(milliseconds(sample));
            }
            all.into_iter().map(|(k, v)| (k, median(v))).collect()
        };
        Speed {
            samples,
            sets,
            listed: by_id(listed),
            process: medians("process"),
            pipeline: medians("pipeline"),
        }
    }

    fn table(&self, table: &str) -> impl Iterator<Item = &'a Sample> {
        let table = table.to_string();
        self.samples.iter().filter(move |s| s.table == table)
    }

    fn tools(&self, table: &str) -> Vec<&'a str> {
        let mut tools: Vec<&str> = self.table(table).map(|s| s.tool.as_str()).collect();
        tools.sort_by_key(|t| (*t != "wgslift", *t));
        tools.dedup();
        tools
    }

    /// Says so when the machine was busy: such a run is only a trial.
    fn warning(&self, table: &str) -> String {
        let busy = self.table(table).filter(|s| !s.quiet).count();
        match busy {
            0 => String::new(),
            n => {
                format!("**A trial and no measurement: the machine was busy for {n} samples.**\n\n")
            }
        }
    }

    /// The title of a chart, which people can copy without the page.
    fn caption(&self, table: &str, text: &str) -> String {
        match self.warning(table).is_empty() {
            true => text.to_string(),
            false => format!("{text} (a trial on a busy machine)"),
        }
    }

    /// The factor between the times of two tools: its geometric mean over the shaders, with
    /// the 95 % interval over the projects.
    fn factor(&self, medians: &Medians, tool: &str, ids: &[String]) -> Option<(f64, f64, f64)> {
        let mut projects: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
        for id in ids {
            let other = medians.get(&(tool, id.as_str()))?;
            let own = medians.get(&("wgslift", id.as_str()))?;
            let project = self.listed.get(id.as_str())?.project.as_str();
            projects
                .entry(project)
                .or_default()
                .push((other / own).ln());
        }
        let mean = |groups: &[&Vec<f64>]| {
            let n: usize = groups.iter().map(|g| g.len()).sum();
            (groups.iter().flat_map(|g| g.iter()).sum::<f64>() / n as f64).exp()
        };
        let groups: Vec<Vec<f64>> = projects.into_values().collect();
        let (low, high) = interval(&groups, mean);
        (!groups.is_empty()).then(|| (mean(&groups.iter().collect::<Vec<_>>()), low, high))
    }

    fn times(&self, medians: &Medians, tool: &str, ids: &[String]) -> Vec<f64> {
        let times = ids
            .iter()
            .filter_map(|id| medians.get(&(tool, id.as_str())));
        sorted(times.copied().collect())
    }

    fn latency(&self, medians: &Medians, names: &[(&str, &str)], ids: &[String]) -> String {
        let mut table = Table::new(&[
            "compiler",
            "median, ms",
            "p90",
            "p95",
            "p99",
            "all shaders, ms",
            "time compared with wgslift",
        ]);
        for (tool, title) in names {
            let times = self.times(medians, tool, ids);
            if times.is_empty() {
                continue;
            }
            let factor = match self.factor(medians, tool, ids) {
                Some(_) if *tool == "wgslift" => "1".to_string(),
                Some((mean, low, high)) => {
                    format!("{} ({} to {})", short(mean), short(low), short(high))
                }
                None => "-".to_string(),
            };
            table.row(&[
                title.to_string(),
                short(quantile(&times, 0.5)),
                short(quantile(&times, 0.9)),
                short(quantile(&times, 0.95)),
                short(quantile(&times, 0.99)),
                short(times.iter().sum()),
                factor,
            ]);
        }
        table.0
    }

    fn process(&self, tools: &Tools) -> String {
        let mut out = self.warning("process");
        let names: Vec<(&str, &str)> = self.tools("process").iter().map(|t| (*t, *t)).collect();
        let _ = write!(
            out,
            "The {} shaders that every compiler translates:\n\n{}",
            self.sets.all.len(),
            self.latency(&self.process, &names, &self.sets.all)
        );
        for ((pipeline, ids), (_, kinds)) in self.sets.pairs.iter().zip(PAIRS) {
            let names: Vec<(&str, &str)> = kinds.iter().map(|k| (k.name(), k.name())).collect();
            let _ = write!(
                out,
                "\nThe {} shaders that wgslift and {} translate:\n\n{}",
                ids.len(),
                title(tools, pipeline),
                self.latency(&self.process, &names, ids)
            );
        }
        let mut ready = Table::new(&["compiler", "first time, ms", "median of the others, ms"]);
        for tool in self.tools("ready") {
            let own = self.table("ready").filter(|s| s.tool == tool);
            let (first, others): (Vec<_>, Vec<_>) = own.partition(|s| s.round == 0);
            let time = |s: Vec<&Sample>| short(median(s.into_iter().map(milliseconds).collect()));
            ready.row(&[tool.to_string(), time(first), time(others)]);
        }
        let _ = write!(
            out,
            "\nTo load the library and make a compiler, which is not in the times above. wgslift and \
             naga are a part of the program that measures.\n\n{}",
            ready.0
        );
        out + "\nHow steady the samples are:\n\n" + &self.noise("process")
    }

    /// How steady the samples are. Nothing is left out as an outlier.
    fn noise(&self, table: &str) -> String {
        let mut out = Table::new(&[
            "compiler",
            "samples",
            "middle half around the median, %",
            "above 3 times the median",
            "largest factor",
        ]);
        for tool in self.tools(table) {
            let mut shaders: HashMap<&str, Vec<f64>> = HashMap::new();
            for sample in self.table(table).filter(|s| s.tool == tool) {
                shaders
                    .entry(&sample.shader)
                    .or_default()
                    .push(milliseconds(sample));
            }
            let (mut spread, mut count, mut far, mut largest) = (Vec::new(), 0, 0, 0.0_f64);
            for times in shaders.into_values() {
                let times = sorted(times);
                let middle = quantile(&times, 0.5);
                spread.push(100.0 * (quantile(&times, 0.75) - quantile(&times, 0.25)) / middle);
                count += times.len();
                far += times.iter().filter(|t| **t > 3.0 * middle).count();
                largest = largest.max(times[times.len() - 1] / middle);
            }
            out.row(&[
                tool.to_string(),
                count.to_string(),
                format!("{:.1}", median(spread)),
                far.to_string(),
                format!("{largest:.1}"),
            ]);
        }
        out.0
    }

    fn batch(&self) -> String {
        let mut head = vec!["compiler".to_string()];
        head.extend(THREADS.map(|n| match n {
            1 => "shaders per second, 1 thread".to_string(),
            n => format!("{n} threads"),
        }));
        let mut table = Table::new(&head.iter().map(String::as_str).collect::<Vec<_>>());
        for tool in self.tools("batch") {
            let mut cells = vec![tool.to_string()];
            for threads in THREADS {
                let threads = threads.to_string();
                let own = self
                    .table("batch")
                    .filter(|s| s.tool == tool && s.shader == threads);
                let rates: Vec<f64> = own.map(|s| 1e9 * s.count as f64 / s.ns as f64).collect();
                cells.push(format!("{:.0}", median(rates)));
            }
            table.row(&cells);
        }
        self.warning("batch") + &table.0
    }

    /// The times of every start of a program, in milliseconds and in order, and its memory.
    fn starts(&self, tool: &str) -> (Vec<f64>, f64) {
        let own: Vec<&Sample> = self.table("start").filter(|s| s.tool == tool).collect();
        let peak = own.iter().map(|s| s.peak).max().unwrap_or(0);
        let times = sorted(own.iter().map(|s| milliseconds(s)).collect());
        (times, peak as f64 / (1 << 20) as f64)
    }

    fn start(&self) -> String {
        let head = ["program", "median, ms", "p95", "largest working set, MiB"];
        let mut table = Table::new(&head);
        for tool in self.tools("start") {
            let (times, peak) = self.starts(tool);
            table.row(&[
                tool.to_string(),
                short(quantile(&times, 0.5)),
                short(quantile(&times, 0.95)),
                format!("{peak:.0}"),
            ]);
        }
        self.warning("start") + &table.0
    }

    fn pipeline(&self, tools: &Tools) -> String {
        let names: Vec<(&str, &str)> = tools
            .pipelines()
            .map(|p| (p.name.as_str(), p.title.as_str()))
            .collect();
        let ids = &self.sets.pipeline;
        format!(
            "{}The {} shaders are common to every pipeline.\n\n{}",
            self.warning("pipeline"),
            ids.len(),
            self.latency(&self.pipeline, &names, ids)
        )
    }

    fn process_chart(&self) -> String {
        let curves = self.tools("process").into_iter().map(|tool| Curve {
            name: tool.to_string(),
            values: self.times(&self.process, tool, &self.sets.all),
        });
        chart::curves(
            &self.caption(
                "process",
                "Shaders that are done within a time, in a warm process",
            ),
            &curves.collect::<Vec<_>>(),
        )
    }

    fn start_chart(&self) -> String {
        let bars = self.tools("start").into_iter().map(|tool| Bar {
            name: tool.to_string(),
            value: quantile(&self.starts(tool).0, 0.5),
            own: tool == "wgslift",
        });
        chart::bars(
            &self.caption(
                "start",
                "Start of each program with the smallest shader, median",
            ),
            &bars.collect::<Vec<_>>(),
        )
    }

    fn pipeline_chart(&self, tools: &Tools) -> String {
        let bars = tools.pipelines().map(|p| Bar {
            name: p.title.clone(),
            value: quantile(
                &self.times(&self.pipeline, &p.name, &self.sets.pipeline),
                0.5,
            ),
            own: p.name == "wgslift",
        });
        let bars: Vec<Bar> = bars.filter(|b| !b.value.is_nan()).collect();
        chart::bars(
            &self.caption(
                "pipeline",
                "From the HLSL file to the WGSL file with new processes, median",
            ),
            &bars,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_is_replaced_between_its_markers() {
        let mut text = "a\n<!-- bench:x -->\nold\n<!-- /bench:x -->\nb".to_string();
        fill(&mut text, "x", "new\n\n").unwrap();
        assert_eq!(text, "a\n<!-- bench:x -->\nnew\n<!-- /bench:x -->\nb");
        assert!(fill(&mut text, "y", "").is_err());
    }

    #[test]
    fn one_backend_alone_cannot_blame_a_pipeline() {
        let row = |backend: &str, result: &str| execute::Row {
            case: String::new(),
            title: String::new(),
            tool: String::new(),
            backend: backend.to_string(),
            step: String::new(),
            result: result.to_string(),
            detail: String::new(),
        };
        let direct3d = row("dx12", "differs");
        assert_eq!(verdict(&[&direct3d]), "inconclusive");
        let warp = row("dx12 on WARP", "differs");
        assert_eq!(verdict(&[&direct3d, &warp]), "inconclusive");
        assert_eq!(verdict(&[&direct3d, &row("vulkan", "differs")]), "differs");
        assert_eq!(verdict(&[&direct3d, &row("vulkan", "match")]), "match");
    }

    #[test]
    fn numbers_keep_three_digits() {
        assert_eq!(short(0.1234), "0.123");
        assert_eq!(short(12.34), "12.3");
        assert_eq!(short(1234.5), "1234");
    }
}
