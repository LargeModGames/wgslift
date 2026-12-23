//! Writes the tables and the charts from the JSON lines. No number is typed by hand.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;
use std::path::Path;

use crate::chart::{self, Bar, Curve, Range};
use crate::coverage::{Row, Storage, held_out};
use crate::execute;
use crate::gpu::{BACKENDS, Card, SLOW, UNCHECKED};
use crate::inproc::Kind;
use crate::log::{Run, read as json};
use crate::shaders::{self, Listed, by_id};
use crate::speed::{PAIRS, Sample, THREADS, TIMED, Window};
use crate::stats::{median, quantile, sorted};
use crate::tools::Tools;
use crate::totals::{self, CLASSES, CONFIGS, GROUPS, Holdout, Rate, Total, VALIDATORS, common};

/// Writes the parts of `document` between its markers, and the charts next to the results.
pub fn run(
    tools: &Tools,
    results: &Path,
    document: &Path,
    charts: &Path,
    readme: Option<&Path>,
) -> Result<(), String> {
    let read = |file: &Path| {
        std::fs::read_to_string(file).map_err(|e| format!("cannot read {}: {e}", file.display()))
    };
    let mut text = read(document)?;
    std::fs::create_dir_all(charts).map_err(|e| e.to_string())?;
    // The document links to a chart only when there is one.
    let chart = |name: &str, about: &str, svg: String| {
        write(&charts.join(name), &svg)?;
        Ok::<_, String>(format!("![{about}](../bench/charts/{name})\n\n"))
    };
    let run: Run = json(&results.join("run.json"))?;
    fill(&mut text, "run", &setup(tools, &run))?;

    let families = &tools.manifest.family;
    let listed: Vec<Listed> = shaders::listed(&results.join("shaders.jsonl"), families)?;
    let rows: Vec<Row> = shaders::lines(&results.join("coverage.jsonl"))?;
    let totals = totals::totals(tools, &listed, &rows);
    write(
        &results.join("coverage.csv"),
        &table_of_shaders(tools, &rows, &listed),
    )?;
    let rows = totals::modern(&rows, &listed);
    let picture = chart(
        "coverage.svg",
        "Share of the shaders that naga and Tint accept, for each pipeline",
        chart::ranges("Development part", &ranges(tools, &totals)),
    )?;
    fill(
        &mut text,
        "coverage",
        &(picture + &coverage(tools, &totals)),
    )?;
    let picture = chart(
        "outcomes.svg",
        "Outcomes for each pipeline",
        chart::stacks(&stacks(tools, &totals)),
    )?;
    fill(
        &mut text,
        "outcomes",
        &(picture + &outcomes(tools, &totals)),
    )?;
    fill(&mut text, "steps", &steps(tools, &rows))?;
    fill(&mut text, "projects", &projects(tools, &rows, &listed))?;
    fill(&mut text, "without", &without(tools, &rows, &listed))?;
    fill(&mut text, "checks", &checks(tools, &rows))?;
    fill(&mut text, "storage", &storage(tools, &rows))?;
    fill(&mut text, "common", &common_sets(tools, &rows, &listed))?;
    fill(&mut text, "sizes", &sizes(tools, &rows))?;

    let mut runs = String::new();
    let mut holdout = Holdout {
        all: Vec::new(),
        unshared: Vec::new(),
    };
    for (run, part) in held_out(results)? {
        let names = modern(&part.all).map(|t| title(tools, &t.tool));
        let names = names.collect::<Vec<_>>().join(", ");
        let _ = writeln!(runs, "- {names}: commit `{}`, {}.", run.commit, run.date);
        holdout.all.extend(part.all);
        holdout.unshared.extend(part.unshared);
    }
    if !holdout.all.is_empty() {
        let picture = chart(
            "held-out.svg",
            "Share of the held-out shaders that naga and Tint accept, for each pipeline",
            chart::ranges("Held-out part", &ranges(tools, &holdout.unshared)),
        )?;
        let part = format!(
            "{runs}\n#### Every held-out shader\n\n{}#### Without names of the \
             development part\n\n{picture}{}",
            coverage(tools, &holdout.all),
            coverage(tools, &holdout.unshared)
        );
        fill(&mut text, "holdout", &part)?;
        if let Some(readme) = readme {
            let mut text = read(readme)?;
            fill(&mut text, "summary", &summary(tools, &holdout, &totals))?;
            write(readme, &text)?;
        }
    }
    let mut windows: Vec<(Window, Vec<Sample>)> = Vec::new();
    for entry in std::fs::read_dir(results).map_err(|e| e.to_string())? {
        let file = entry.map_err(|e| e.to_string())?.path();
        let samples = file.with_extension("jsonl");
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with("speed-") && name.ends_with(".json") && samples.is_file() {
            windows.push((json(&file)?, shaders::lines(&samples)?));
        }
    }
    windows.sort_by_key(|w| w.0.seed);
    let windows: Vec<Speed> = windows
        .iter()
        .map(|(window, samples)| Speed::new(samples, window, &listed))
        .collect();
    let mut cards: Vec<Card> = Vec::new();
    for table in ["create", "run"] {
        for backend in BACKENDS {
            let file = results.join(format!("gpu-{table}-{backend}.json"));
            if file.is_file() {
                cards.push(json(&file)?);
            }
        }
    }
    let part = |table: &str, write: fn(&Tools, &Card) -> String| {
        let own = cards.iter().filter(|c| c.table == table);
        let parts: Vec<String> = own.map(|c| write(tools, c)).collect();
        match parts.is_empty() {
            true => "Not run yet.\n".to_string(),
            false => parts.join("\n"),
        }
    };
    fill(&mut text, "gpu-create", &part("create", creation))?;
    fill(&mut text, "gpu-run", &part("run", card_time))?;
    fill(&mut text, "footprint", &footprint(tools, windows.first()))?;
    if let Some(speed) = windows.first() {
        write(&results.join("speed.csv"), &table_of_times(&windows))?;
        fill(&mut text, "times", &speed.method())?;
        fill(&mut text, "windows", &agreement(tools, &windows))?;
        fill(&mut text, "sizes-of-shaders", &speed.by_size())?;
        fill(&mut text, "batch", &speed.batch())?;
        let picture = chart(
            "process.svg",
            "Shaders done within a time",
            speed.process_chart(),
        )?;
        fill(&mut text, "process", &(picture + &speed.process(tools)))?;
        let picture = chart("start.svg", "Start of each program", speed.start_chart())?;
        fill(&mut text, "start", &(picture + &speed.start()))?;
        let picture = chart(
            "pipeline.svg",
            "Time from file to file",
            speed.pipeline_chart(tools),
        )?;
        fill(&mut text, "pipeline", &(picture + &speed.pipeline(tools)))?;
    }
    let execute = results.join("execute.jsonl");
    if execute.is_file() {
        let rows: Vec<execute::Row> = shaders::lines(&execute)?;
        fill(&mut text, "execute", &execution(tools, &rows))?;
    }
    std::fs::write(document, text).map_err(|e| e.to_string())
}

fn write(file: &Path, text: &str) -> Result<(), String> {
    std::fs::write(file, text).map_err(|e| format!("cannot write {}: {e}", file.display()))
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
        let cells: Vec<String> = cells.iter().map(|c| c.replace('|', "\\|")).collect();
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
    match rate.interval {
        Some((low, high)) if low < high => {
            let digits = usize::from(low.round() == high.round());
            format!("{:.1} ({low:.digits$} to {high:.digits$})", rate.percent)
        }
        _ => format!("{:.1}", rate.percent),
    }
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
                match rate("adapted both") {
                    few if few.interval.is_none() => String::new(),
                    rate => format!("{:.1}", rate.projects),
                },
            ]);
        }
        out += &table.0;
        out.push('\n');
    }
    out
}

/// The table of the README, with the smaller one of the two held-out parts.
fn summary(tools: &Tools, holdout: &Holdout, development: &[Total]) -> String {
    let rates = |totals| modern(totals).map(|t| (t.tool.as_str(), &t.rates["adapted both"]));
    let mut held_out: Vec<(&str, &Rate)> = rates(&holdout.unshared).collect();
    held_out.sort_by(|a, b| b.1.percent.total_cmp(&a.1.percent));
    let development: HashMap<&str, &Rate> = rates(development).collect();
    let Some((first, rate)) = held_out.first() else {
        return String::new();
    };
    let mut table = Table::new(&[
        "from HLSL to WGSL with",
        &format!("held-out projects, {} shaders", rate.shaders),
        &format!(
            "development projects, {} shaders",
            development[first].shaders
        ),
    ]);
    for (tool, rate) in &held_out {
        table.row(&[
            title(tools, tool).to_string(),
            format!("{:.0} %", rate.percent),
            format!("{:.0} %", development[tool].percent),
        ]);
    }
    let naga: HashMap<&str, &Rate> = modern(&holdout.unshared)
        .map(|t| (t.tool.as_str(), &t.rates["adapted naga"]))
        .collect();
    let (mut alone, mut intervals) = (Vec::new(), Vec::new());
    for (tool, rate) in held_out.iter().take(2) {
        let title = title(tools, tool);
        alone.push(format!("{:.0} % for {title}", naga[tool].percent));
        if let Some((low, high)) = rate.interval {
            intervals.push(format!("{low:.0} to {high:.0} % for {title}"));
        }
    }
    let (alone, intervals) = (alone.join(" and "), intervals.join(" and "));
    table.0
        + &format!(
            "\nAn application with wgpu needs only naga. Then the held-out rates are {alone}. The \
             projects\ndiffer a lot: the 95 % intervals of the held-out column are {intervals}.\n"
        )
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
fn steps(tools: &Tools, rows: &[&Row]) -> String {
    let mut table = Table::new(&["pipeline and step", "shaders"]);
    for pipeline in tools.pipelines() {
        for (n, step) in pipeline.step.iter().enumerate() {
            let brings = |row: &&&Row| {
                row.tool == pipeline.name
                    && row.steps.len() == n + 1
                    && row.steps[n].raw.is_some_and(|v| v.naga && v.tint)
            };
            let count = rows.iter().filter(brings).count();
            let name = format!("{}, {}", pipeline.title, step.name);
            table.row(&[name, count.to_string()]);
        }
    }
    table.0
}

/// The adapted rate of every family of projects.
fn projects(tools: &Tools, rows: &[&Row], listed: &[Listed]) -> String {
    let shaders = by_id(listed);
    let names: Vec<&str> = tools.pipelines().map(|p| p.name.as_str()).collect();
    let mut counts: BTreeMap<&str, HashMap<&str, (usize, usize)>> = BTreeMap::new();
    for row in rows {
        let Some(shader) = shaders.get(row.id.as_str()) else {
            continue;
        };
        let project = counts.entry(&shader.family).or_default();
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

/// The adapted rates without the project and without the kind of files that decide the most.
fn without(tools: &Tools, rows: &[&Row], listed: &[Listed]) -> String {
    let shaders = by_id(listed);
    let engine = |s: &Listed| s.project == "wicked-engine";
    let effect = |s: &Listed| s.file.ends_with(".fx") || s.file.ends_with(".fxh");
    let parts: [&dyn Fn(&Listed) -> bool; 4] =
        [&|_| true, &|s| !engine(s), &|s| !effect(s), &|s| {
            !engine(s) && !effect(s)
        }];
    let mut table = Table::new(&[
        "pipeline",
        "all",
        "without `wicked-engine`",
        "without `.fx` and `.fxh` files",
        "without both",
    ]);
    let own = |pipeline: &str, part: &dyn Fn(&Listed) -> bool| {
        let rows = rows.iter().filter(|r| r.tool == pipeline);
        let rows = rows.filter_map(|r| Some((*r, *shaders.get(r.id.as_str())?)));
        let rows: Vec<(&Row, &Listed)> = rows.filter(|(_, s)| part(s)).collect();
        totals::rate(&rows, |row| totals::accepted(row, "adapted", "both"))
    };
    for (n, pipeline) in tools.pipelines().enumerate() {
        let rates = parts.map(|part| own(&pipeline.name, part));
        if n == 0 {
            let mut cells = vec!["shaders".to_string()];
            cells.extend(rates.iter().map(|r| r.shaders.to_string()));
            table.row(&cells);
        }
        let mut cells = vec![pipeline.title.clone()];
        cells.extend(rates.iter().map(|r| format!("{:.1}", r.percent)));
        table.row(&cells);
    }
    table.0
}

/// Who turns off checks in the WGSL, and how many shaders need it.
fn checks(tools: &Tools, rows: &[&Row]) -> String {
    let mut table = Table::new(&[
        "pipeline",
        "strict, Tint accepts it",
        "of these, a directive turns off a check",
        "of these, Tint rejects it without the directive",
    ]);
    for pipeline in tools.pipelines() {
        let own = rows.iter().filter(|r| r.tool == pipeline.name);
        let first = own.filter_map(|r| r.steps.first());
        let good: Vec<_> = first.filter(|s| s.raw.is_some_and(|v| v.tint)).collect();
        let off: Vec<bool> = good.iter().filter_map(|s| s.checked).collect();
        table.row(&[
            pipeline.title.clone(),
            good.len().to_string(),
            off.len().to_string(),
            off.iter().filter(|good| !**good).count().to_string(),
        ]);
    }
    table.0
}

fn storage(tools: &Tools, rows: &[&Row]) -> String {
    let mut table = Table::new(&[
        "pipeline",
        "valid, uses a storage texture",
        "formats of core WebGPU",
        "formats of an optional feature",
        "not possible in WebGPU",
    ]);
    for pipeline in tools.pipelines() {
        let own = rows.iter().filter(|r| r.tool == pipeline.name);
        let own: Vec<Storage> = own.filter_map(|r| r.steps.last()?.storage).collect();
        let count = |s: Storage| own.iter().filter(|x| **x == s).count().to_string();
        table.row(&[
            pipeline.title.clone(),
            own.len().to_string(),
            count(Storage::Core),
            count(Storage::Feature),
            count(Storage::Never),
        ]);
    }
    table.0
}

/// The size of the strict output for the shaders that every pipeline translates.
fn sizes(tools: &Tools, rows: &[&Row]) -> String {
    let names: Vec<&str> = tools.pipelines().map(|p| p.name.as_str()).collect();
    let ids: BTreeSet<String> = common(rows, &names).into_iter().collect();
    let sizes = |name: &str| -> BTreeMap<&str, f64> {
        let own = rows
            .iter()
            .filter(|r| r.tool == name && ids.contains(&r.id));
        own.map(|r| (r.id.as_str(), r.steps[0].wgsl_bytes as f64))
            .collect()
    };
    let base = sizes("wgslift");
    let mut table = Table::new(&[
        "pipeline",
        "median, bytes",
        "sum, KiB",
        "size compared with wgslift",
    ]);
    for name in &names {
        let own = sizes(name);
        let ratios = own.iter().map(|(id, size)| size / base[id]);
        table.row(&[
            title(tools, name).to_string(),
            format!("{:.0}", median(own.values().copied().collect())),
            format!("{:.0}", own.values().sum::<f64>() / 1024.0),
            format!("{:.2}", geometric_mean(ratios)),
        ]);
    }
    let mut out = format!("{} shaders.\n\n{}", ids.len(), table.0);
    for name in &names {
        let own = rows.iter().filter(|r| r.tool == *name);
        let own = own.filter(|r| ids.contains(&r.id));
        let more = own.filter(|r| r.steps[0].entries > Some(1)).count();
        if more > 0 {
            let title = title(tools, name);
            let _ = writeln!(
                out,
                "\n{more} of the {} files of {title} have more entry points than the asked one.",
                ids.len()
            );
        }
    }
    out
}

fn geometric_mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = values.fold((0.0, 0), |(sum, n), v| (sum + v.ln(), n + 1));
    (sum / f64::from(n)).exp()
}

/// The median time of each pipeline and shader on the card, from one of the two times.
fn medians(card: &Card, time: impl Fn(&crate::gpu::Sample) -> u64) -> HashMap<(&str, &str), f64> {
    let mut all: HashMap<(&str, &str), Vec<f64>> = HashMap::new();
    for sample in &card.samples {
        let times = all.entry((&sample.tool, &sample.shader)).or_default();
        times.push(time(sample) as f64 / 1e6);
    }
    all.into_iter()
        .map(|(k, times)| (k, median(times)))
        .collect()
}

fn about(tools: &Tools, card: &Card) -> String {
    let dxc = tools.manifest.tool.iter().find(|t| t.name == "dxc");
    let dxc = dxc.map_or("", |t| &t.version);
    let backend = match card.backend.as_str() {
        "dx12-dxc" => format!("wgpu with Direct3D 12 and DXC {dxc}"),
        "dx12-fxc" => "wgpu with Direct3D 12 and FXC".to_string(),
        _ => "wgpu with Vulkan".to_string(),
    };
    format!(
        "**{backend}**, on {}, driver {}, {}.",
        card.adapter,
        card.driver.trim_end(),
        card.date
    )
}

fn card_title<'a>(tools: &'a Tools, name: &'a str) -> &'a str {
    match name {
        UNCHECKED => "wgslift with `--no-bounds-checks`",
        _ => title(tools, name),
    }
}

/// The time to make a pipeline object from the WGSL.
fn creation(tools: &Tools, card: &Card) -> String {
    let [modules, pipelines] = [medians(card, |s| s.module_ns), medians(card, |s| s.ns)];
    let all: BTreeSet<&str> = pipelines.keys().map(|(_, shader)| *shader).collect();
    let good = |id: &&&str| card.failed.iter().all(|(_, shader, _)| shader != *id);
    let ids: Vec<&str> = all.iter().filter(good).copied().collect();
    let mut table = Table::new(&[
        "WGSL of",
        "rejected",
        "module, ms, median",
        "pipeline, ms, median",
        "both compared with wgslift",
    ]);
    let both = |tool, id| modules[&(tool, id)] + pipelines[&(tool, id)];
    let names = tools.pipelines().map(|p| p.name.as_str());
    for name in names.chain([UNCHECKED]) {
        let own = |times: &HashMap<(&str, &str), f64>| {
            short(median(ids.iter().map(|id| times[&(name, *id)]).collect()))
        };
        let failed = card.failed.iter().filter(|(tool, ..)| tool == name);
        let ratios = ids.iter().map(|id| both(name, *id) / both("wgslift", *id));
        table.row(&[
            card_title(tools, name).to_string(),
            failed.count().to_string(),
            own(&modules),
            own(&pipelines),
            format!("{:.2}", geometric_mean(ratios)),
        ]);
    }
    let rounds = card.samples.iter().map(|s| s.round + 1).max().unwrap_or(0);
    let mut count = format!("{} shaders", ids.len());
    if !card.slow.is_empty() {
        let (slow, limit) = (card.slow.len(), SLOW.as_secs_f64());
        let _ = write!(
            count,
            " without {slow} that needed more than {limit} s for an object"
        );
    }
    let load = match card.load {
        Some((others, true)) => format!(
            "Other programs used at most {:.1} % of the processors in a round.",
            100.0 * others
        ),
        _ => "**A trial and no measurement: the machine was busy.**".to_string(),
    };
    format!(
        "{} {count}, {rounds} rounds. {load}\n\n{}",
        about(tools, card),
        table.0
    )
}

/// The time of three shaders on the graphics card.
fn card_time(tools: &Tools, card: &Card) -> String {
    let mut table = Table::new(&[
        "shader",
        "WGSL of",
        "median, ms",
        "middle half",
        "compared with wgslift, %",
    ]);
    let medians = medians(card, |s| s.ns);
    let mut shaders: Vec<&str> = medians.keys().map(|(_, shader)| *shader).collect();
    shaders.sort();
    shaders.dedup();
    let names: Vec<&str> = tools.pipelines().map(|p| p.name.as_str()).collect();
    for shader in shaders {
        for name in names.iter().copied().chain([UNCHECKED]) {
            let title = card_title(tools, name);
            let own = card.samples.iter();
            let own = own.filter(|s| s.tool == name && s.shader == shader);
            let times = sorted(own.map(|s| s.ns as f64 / 1e6).collect());
            if times.is_empty() {
                let mut cells = vec![shader.to_string(), title.to_string()];
                cells.extend(["no result", "", ""].map(str::to_string));
                table.row(&cells);
                continue;
            }
            let [low, middle, high] = [0.25, 0.5, 0.75].map(|q| quantile(&times, q));
            let change = 100.0 * (middle / medians[&("wgslift", shader)] - 1.0);
            table.row(&[
                shader.to_string(),
                title.to_string(),
                short(middle),
                format!("{} to {}", short(low), short(high)),
                format!("{change:+.1}"),
            ]);
        }
    }
    let rounds = card.samples.iter().map(|s| s.round + 1).max().unwrap_or(0);
    format!(
        "{} {rounds} passes each.\n\n{}",
        about(tools, card),
        table.0
    )
}

/// The files that a pipeline needs, and the memory of its processes.
fn footprint(tools: &Tools, speed: Option<&Speed>) -> String {
    let mib = |bytes: f64| format!("{:.1}", bytes / f64::from(1 << 20));
    let mut table = Table::new(&[
        "pipeline",
        "programs",
        "files",
        "size of the files, MiB",
        "largest working set, MiB, median over the shaders",
        "maximum",
    ]);
    for pipeline in tools.pipelines() {
        let names: BTreeSet<&str> = pipeline.command.iter().map(|c| c.tool.as_str()).collect();
        let files: Vec<u64> = names
            .iter()
            .flat_map(|n| tools.files(n, &pipeline.name))
            .collect();
        let samples = speed.into_iter().flat_map(|s| s.table("pipeline"));
        let mut peaks: BTreeMap<&str, f64> = BTreeMap::new();
        for sample in samples.filter(|s| s.tool == pipeline.name) {
            let peak = peaks.entry(&sample.shader).or_default();
            *peak = peak.max(sample.peak as f64);
        }
        let peaks = sorted(peaks.into_values().collect());
        let memory = |q: f64| match peaks.is_empty() {
            true => "-".to_string(),
            false => mib(quantile(&peaks, q)),
        };
        table.row(&[
            pipeline.title.clone(),
            names.len().to_string(),
            files.len().to_string(),
            mib(files.iter().sum::<u64>() as f64),
            memory(0.5),
            memory(1.0),
        ]);
    }
    table.0
}

/// One line for each shader of the run, also the repeated ones. A cell has the strict, the
/// adapted and the edited result: `n` for naga, `t` for Tint, `b` when both accept one output.
fn table_of_shaders(tools: &Tools, rows: &[Row], listed: &[Listed]) -> String {
    let names: Vec<&str> = tools.pipelines().map(|p| p.name.as_str()).collect();
    let mut cells: HashMap<(&str, &str), String> = HashMap::new();
    for row in rows {
        let cell = CONFIGS.map(|config| {
            let marks = VALIDATORS
                .iter()
                .filter(|v| totals::accepted(row, config, v));
            marks.map(|v| &v[..1]).collect::<String>()
        });
        cells.insert((&row.id, &row.tool), cell.join("/"));
    }
    let counted: Vec<_> = GROUPS
        .iter()
        .map(|g| shaders::distinct(listed.iter().filter(|s| (g.has)(s))))
        .collect();
    let mut out = format!(
        "id,project,family,file,entry,stage,language,hlsl_2018,counted_in,{}\n",
        names.join(",")
    );
    let mut sorted: Vec<&Listed> = listed.iter().collect();
    sorted.sort_by_key(|s| &s.id);
    for shader in sorted {
        let groups = GROUPS.iter().zip(&counted);
        let groups = groups.filter(|(_, ids)| ids.contains(shader.id.as_str()));
        let groups: Vec<&str> = groups.map(|(g, _)| g.name).collect();
        let own = names.iter().map(|name| cells.get(&(&shader.id, name)));
        let own: Vec<&str> = own.map(|c| c.map_or("", String::as_str)).collect();
        let (id, project, family) = (&shader.id, &shader.project, &shader.family);
        let (file, entry) = (&shader.file, &shader.entry);
        let (stage, language, old) = (&shader.stage, &shader.language, shader.hlsl_2018);
        let _ = writeln!(
            out,
            "{id},{project},{family},{file},{entry},{stage},{language},{old},{},{}",
            groups.join(" "),
            own.join(",")
        );
    }
    out
}

/// One line for each program and shader, with the median of each window in nanoseconds.
fn table_of_times(windows: &[Speed]) -> String {
    let mut all: BTreeMap<_, Vec<Vec<f64>>> = BTreeMap::new();
    for (i, window) in windows.iter().enumerate() {
        for sample in window.samples {
            let key = (&sample.table, &sample.tool, &sample.shader);
            let times = all.entry(key).or_insert(vec![Vec::new(); windows.len()]);
            times[i].push(sample.ns as f64 / sample.count.max(1) as f64);
        }
    }
    let mut out = "table,compiler,shader".to_string();
    for window in windows {
        let _ = write!(out, ",median_ns_seed_{}", window.window.seed);
    }
    out.push('\n');
    for ((table, tool, shader), windows) in all {
        let _ = write!(out, "{table},{tool},{shader}");
        for times in windows {
            let time = (!times.is_empty()).then(|| format!("{:.0}", median(times)));
            let _ = write!(out, ",{}", time.unwrap_or_default());
        }
        out.push('\n');
    }
    out
}

/// The pipelines that came last. The page compares the common sets with and without them.
const LAST: [&str; 2] = ["crosstl", "oneshader"];

fn common_sets(tools: &Tools, rows: &[&Row], listed: &[Listed]) -> String {
    let names: Vec<&str> = tools.pipelines().map(|p| p.name.as_str()).collect();
    let shaders = by_id(listed);
    let mut table = Table::new(&[
        "pipelines",
        "shaders that all of them translate",
        "vertex",
        "pixel",
        "compute",
    ]);
    let mut row = |title: String, names: &[&str]| {
        let ids = common(rows, names);
        let of = |stage: &str| {
            let own = ids.iter().filter(|id| shaders[id.as_str()].stage == stage);
            own.count().to_string()
        };
        let all = ids.len().to_string();
        table.row(&[title, all, of("vertex"), of("pixel"), of("compute")]);
    };
    row("all".to_string(), &names);
    let mut before = names.clone();
    before.retain(|n| !LAST.contains(n));
    let last = LAST.map(|n| title(tools, n)).join(" and ");
    row(format!("all without {last}"), &before);
    let timed: Vec<&str> = TIMED.iter().map(|n| title(tools, n)).collect();
    row(timed.join(", "), &TIMED);
    for name in names.iter().filter(|n| **n != "wgslift") {
        let both = format!("wgslift and {}", title(tools, name));
        row(both, &["wgslift", name]);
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
            interval: adapted
                .interval
                .unwrap_or((adapted.percent, adapted.percent)),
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
    window: &'a Window,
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
    fn new(samples: &'a [Sample], window: &'a Window, listed: &'a [Listed]) -> Speed<'a> {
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
            window,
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

    /// The geometric mean of the time compared with wgslift.
    fn factor(&self, medians: &Medians, tool: &str, ids: &[&str]) -> f64 {
        let time = |tool, id| medians.get(&(tool, id)).copied().unwrap_or(f64::NAN);
        geometric_mean(ids.iter().map(|id| time(tool, id) / time("wgslift", id)))
    }

    fn times(&self, medians: &Medians, tool: &str, ids: &[String]) -> Vec<f64> {
        let times = ids
            .iter()
            .filter_map(|id| medians.get(&(tool, id.as_str())));
        sorted(times.copied().collect())
    }

    /// Every shader counts once, with its median time. Only a table with `most` has the
    /// largest time: a few shaders say little about the end of the range.
    fn latency(
        &self,
        medians: &Medians,
        names: &[(&str, &str)],
        ids: &[String],
        most: bool,
    ) -> String {
        let mut head = vec!["over the shaders", "median, ms", "p90"];
        if most {
            head.extend(["maximum", "sum"]);
        }
        let mut table = Table::new(&head);
        for (tool, title) in names {
            let times = self.times(medians, tool, ids);
            if times.is_empty() {
                continue;
            }
            let mut cells = vec![title.to_string()];
            cells.extend([0.5, 0.9].map(|q| short(quantile(&times, q))));
            if most {
                cells.extend([quantile(&times, 1.0), times.iter().sum()].map(short));
            }
            table.row(&cells);
        }
        table.0
    }

    /// The common set in quarters by the size of the shader, because the time compared with
    /// wgslift changes with it.
    fn by_size(&self) -> String {
        let size = |id: &str| self.listed.get(id).map_or(0, |s| s.expanded_bytes);
        let mut ids: Vec<&str> = self.window.all.ids.iter().map(String::as_str).collect();
        ids.sort_by_key(|id| (size(id), *id));
        let parts: Vec<&[&str]> = ids.chunks(ids.len().div_ceil(4).max(1)).collect();
        let kb = |bytes: usize| short(bytes as f64 / 1000.0);
        let mut head = vec!["time compared with wgslift".to_string()];
        head.extend(parts.iter().map(|part| {
            let (first, last) = (part[0], part[part.len() - 1]);
            format!("{} to {} kB", kb(size(first)), kb(size(last)))
        }));
        let mut table = Table::new(&head.iter().map(String::as_str).collect::<Vec<_>>());
        for tool in self.tools("process") {
            let mut cells = vec![tool.to_string()];
            let factors = parts
                .iter()
                .map(|part| self.factor(&self.process, tool, part));
            cells.extend(factors.map(|f| format!("{f:.1}")));
            table.row(&cells);
        }
        let shaders: Vec<&Listed> = self.listed.values().copied().collect();
        let counted = shaders::distinct(shaders.into_iter().filter(|s| (GROUPS[0].has)(s)));
        let all: Vec<usize> = counted.iter().map(|id| size(id)).collect();
        let largest = ids.last().map_or(0, |id| size(id));
        let larger = all.iter().filter(|s| **s > largest).count();
        let middle = |sizes: Vec<usize>| median(sizes.into_iter().map(|s| s as f64).collect());
        format!(
            "{}Half of the timed shaders have less than {} kB after the preprocessor. In the corpus \
             half have less than {} kB, and {:.0} % are larger than the largest timed one.\n\n{}",
            self.warning("process"),
            kb(middle(ids.iter().map(|id| size(id)).collect()) as usize),
            kb(middle(all.clone()) as usize),
            100.0 * larger as f64 / all.len().max(1) as f64,
            table.0
        )
    }

    /// The number of rounds, starts and shaders of the window, for the text.
    fn method(&self) -> String {
        let rounds = |table: &str| self.table(table).map(|s| s.round + 1).max().unwrap_or(0);
        let window = self.window;
        let others = |table: &str| {
            let own = self.table(table).map(|s| s.others);
            100.0 * own.fold(0.0, f64::max)
        };
        format!(
            "- Date {}, seed {}. {}.\n- In a warm process: {} rounds that do not count, then {}. Many \
             threads: {} rounds. Programs: {} starts. File to file: {} rounds.\n- The largest part of \
             the processor time that other programs used during a round: warm process {:.1} %, many \
             threads {:.1} %, start {:.1} %, file to file {:.1} %.",
            window.date,
            window.seed,
            window.note.trim_end_matches('.'),
            window.warm_up,
            rounds("process"),
            rounds("batch"),
            rounds("start"),
            rounds("pipeline"),
            others("process"),
            others("batch"),
            others("start"),
            others("pipeline")
        )
    }

    /// The numbers of a window that a second one has to repeat, by table and program.
    fn numbers(&self) -> BTreeMap<(&'static str, String), f64> {
        let mut out = BTreeMap::new();
        for tool in self.tools("process") {
            let times = self.times(&self.process, tool, &self.window.all.ids);
            out.insert(
                ("warm process, ms", tool.to_string()),
                quantile(&times, 0.5),
            );
        }
        for tool in self.tools("batch") {
            for threads in THREADS {
                let s = if threads == 1 { "" } else { "s" };
                let name = format!("{tool}, {threads} thread{s}");
                out.insert(("shaders per second", name), self.rate(tool, threads));
            }
        }
        for tool in self.tools("start") {
            out.insert(
                ("start, ms", tool.to_string()),
                quantile(&self.starts(tool).0, 0.5),
            );
        }
        for tool in self.tools("pipeline") {
            let times = self.times(&self.pipeline, tool, &self.window.pipeline.ids);
            out.insert(
                ("file to file, ms", tool.to_string()),
                quantile(&times, 0.5),
            );
        }
        out
    }

    fn process(&self, tools: &Tools) -> String {
        let mut out = self.warning("process");
        let names: Vec<(&str, &str)> = self.tools("process").iter().map(|t| (*t, *t)).collect();
        let chosen = |set: &crate::speed::Set| {
            let titles: Vec<&str> = set.pipelines.iter().map(|p| title(tools, p)).collect();
            let (count, all) = (set.ids.len(), set.of);
            format!(
                "{count} shaders, chosen by their hash from the {all} that {} translate",
                titles.join(", ")
            )
        };
        let _ = write!(
            out,
            "{}:\n\n{}",
            chosen(&self.window.all),
            self.latency(&self.process, &names, &self.window.all.ids, true)
        );
        for (set, (_, kinds)) in self.window.pairs.iter().zip(PAIRS) {
            let names: Vec<(&str, &str)> = kinds.iter().map(|k| (k.name(), k.name())).collect();
            let table = self.latency(&self.process, &names, &set.ids, true);
            let _ = write!(out, "\n{}:\n\n{table}", chosen(set));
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
        out + "\nHow steady the samples are:\n\n" + &self.noise(tools, "process")
    }

    /// How steady the samples are. Nothing is left out as an outlier.
    fn noise(&self, tools: &Tools, table: &str) -> String {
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
                title(tools, tool).to_string(),
                count.to_string(),
                format!("{:.1}", median(spread)),
                far.to_string(),
                format!("{largest:.1}"),
            ]);
        }
        out.0
    }

    /// Shaders per second on some threads, the median of the rounds.
    fn rate(&self, tool: &str, threads: usize) -> f64 {
        let threads = threads.to_string();
        let own = self.table("batch");
        let own = own.filter(|s| s.tool == tool && s.shader == threads);
        median(own.map(|s| 1e9 * s.count as f64 / s.ns as f64).collect())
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
                cells.push(format!("{:.0}", self.rate(tool, threads)));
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
        let mut table = Table::new(&[
            "program",
            "median, ms",
            "middle half",
            "largest working set, MiB",
        ]);
        for tool in self.tools("start") {
            let (times, peak) = self.starts(tool);
            let [low, middle, high] = [0.25, 0.5, 0.75].map(|q| short(quantile(&times, q)));
            table.row(&[
                tool.to_string(),
                middle,
                format!("{low} to {high}"),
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
        let set = &self.window.pipeline;
        format!(
            "{}{} shaders, chosen by stage and size from the {} that every pipeline translates.\n\n{}\n\
             How steady the samples are:\n\n{}",
            self.warning("pipeline"),
            set.ids.len(),
            set.of,
            self.latency(&self.pipeline, &names, &set.ids, false),
            self.noise(tools, "pipeline")
        )
    }

    fn process_chart(&self) -> String {
        let mut tools = self.tools("process");
        tools.retain(|tool| ![Kind::DxcOd.name(), Kind::DxcOdVd.name()].contains(tool));
        let curves = tools.into_iter().map(|tool| Curve {
            name: tool.to_string(),
            values: self.times(&self.process, tool, &self.window.all.ids),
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
                &self.times(&self.pipeline, &p.name, &self.window.pipeline.ids),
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

/// The numbers of the first window next to the ones of the others.
fn agreement(tools: &Tools, windows: &[Speed]) -> String {
    let [first, others @ ..] = windows else {
        return String::new();
    };
    if others.is_empty() {
        return "There is only one window. Nothing shows that another one gives the same numbers."
            .to_string();
    }
    let mut head = vec!["number".to_string(), format!("seed {}", first.window.seed)];
    for other in others {
        head.push(format!("seed {}", other.window.seed));
        head.push("difference, %".to_string());
    }
    let mut table = Table::new(&head.iter().map(String::as_str).collect::<Vec<_>>());
    let others: Vec<_> = others.iter().map(Speed::numbers).collect();
    let mut largest = 0.0_f64;
    for ((part, tool), number) in first.numbers() {
        let mut cells = vec![format!("{part}: {}", title(tools, &tool)), short(number)];
        for other in &others {
            let second = other
                .get(&(part, tool.clone()))
                .copied()
                .unwrap_or(f64::NAN);
            let change = 100.0 * (second / number - 1.0);
            largest = largest.max(change.abs());
            cells.extend([short(second), format!("{change:+.1}")]);
        }
        table.row(&cells);
    }
    format!("The largest difference is {largest:.1} %.\n\n{}", table.0)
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
    fn a_pipeline_is_named_once_for_all_groups() {
        let totals = GROUPS.map(|group| Total {
            tool: "wgslift".to_string(),
            group: group.name.to_string(),
            ..Default::default()
        });
        assert_eq!(modern(&totals).count(), 1);
    }

    #[test]
    fn the_table_of_times_has_one_median_for_each_window() {
        let window = |seed: u64| Window {
            seed,
            ..serde_json::from_str(
                r#"{"seed":0,"date":"","note":"","warm_up":0,"pairs":[],
                    "all":{"pipelines":[],"ids":[],"of":0},
                    "pipeline":{"pipelines":[],"ids":[],"of":0}}"#,
            )
            .unwrap()
        };
        let sample = |shader: &str, ns: u64, count: usize| Sample {
            table: "process".into(),
            tool: "a".into(),
            shader: shader.into(),
            round: 0,
            ns,
            peak: 0,
            count,
            others: 0.0,
            quiet: true,
        };
        let first = [sample("x", 10, 1), sample("x", 60, 2), sample("x", 90, 1)];
        let second = [sample("x", 40, 1), sample("y", 7, 1)];
        let (one, two) = (window(1), window(2));
        let speeds = [
            Speed::new(&first, &one, &[]),
            Speed::new(&second, &two, &[]),
        ];
        assert_eq!(
            table_of_times(&speeds),
            "table,compiler,shader,median_ns_seed_1,median_ns_seed_2\n\
             process,a,x,30,40\nprocess,a,y,,7\n"
        );
    }

    #[test]
    fn numbers_keep_three_digits() {
        assert_eq!(short(0.1234), "0.123");
        assert_eq!(short(12.34), "12.3");
        assert_eq!(short(1234.5), "1234");
    }
}
