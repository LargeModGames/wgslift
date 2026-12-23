//! Checks the guides: every code block in `docs/` and the README files is run, or compared
//! with a file that CI builds. A comment before the block says what it is:
//!
//! - `<!-- file: blur.hlsl -->`: a file, which the test writes into the folder of the page.
//! - `<!-- from: examples/cpp/main.cpp -->`: a part of this file of the repository.
//! - `<!-- output -->`: what the commands before it print.
//! - `<!-- output: blur.wgsl -->`: a file that a command wrote.
//! - `<!-- unchecked: the reason -->`: nothing checks it.
//!
//! In a block with the language `sh`, the lines that start with `wgslift` run, and end with
//! the code 0 or the one of `<!-- exit: 1 -->`. `<!-- run: wgslift a.hlsl -->` runs a
//! command that the reader does not see. A line `...` stands for any number of lines.
//!
//! After a change of the compiler, this writes the outputs that have no `...`:
//!
//! ```sh
//! WGSLIFT_WRITE_DOCS=1 cargo test -p wgslift-cli --test docs
//! ```

use std::path::{Path, PathBuf};
use std::process::Command;

const REPOSITORY: &str = "https://github.com/LargeModGames/wgslift/blob/main/";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &Path) -> String {
    let text = std::fs::read_to_string(path);
    let text = text.unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.replace("\r\n", "\n")
}

/// The pages, or nothing in a published crate, which does not have them.
fn pages() -> Vec<PathBuf> {
    let Ok(folder) = std::fs::read_dir(root().join("docs")) else {
        return Vec::new();
    };
    let files = folder.map(|entry| entry.unwrap().path());
    let mut pages: Vec<_> = files
        .filter(|p| p.extension() == Some("md".as_ref()))
        .collect();
    let others = [
        "README.md",
        "CONTRIBUTING.md",
        "ROADMAP.md",
        "crates/wgslift-cli/README.md",
        "crates/wgslift-syntax/README.md",
        "examples/README.md",
    ];
    pages.extend(others.map(|p| root().join(p)));
    pages.sort();
    pages
}

/// Whether `text` has the parts of `pattern` between the lines `...`, in their order.
/// Without such a line, and when `whole` is set, the two are equal.
fn matches(pattern: &str, text: &str, whole: bool) -> bool {
    let lines = |text: &str| -> Vec<String> {
        text.trim_end()
            .lines()
            .map(|l| l.trim().to_string())
            .collect()
    };
    let (pattern, text) = (lines(pattern), lines(text));
    let gap = |line: &String| line == "...";
    if whole && !pattern.iter().any(gap) {
        return pattern == text;
    }
    let mut rest = &text[..];
    pattern
        .split(gap)
        .filter(|part| !part.is_empty())
        .all(|part| {
            let found = rest.windows(part.len()).position(|w| w == part);
            rest = found.map_or(&[], |at| &rest[at + part.len()..]);
            found.is_some()
        })
}

struct Page {
    name: String,
    /// The folder where the commands run.
    folder: PathBuf,
    /// What the last commands printed.
    printed: String,
    problems: Vec<String>,
}

impl Page {
    fn run(&mut self, line: usize, commands: &str, exit: i32) {
        self.printed.clear();
        let commands = commands.replace("\\\n", " ");
        for command in commands.lines().filter(|c| c.starts_with("wgslift ")) {
            let mut run = Command::new(env!("CARGO_BIN_EXE_wgslift"));
            run.current_dir(&self.folder)
                .args(command.split_whitespace().skip(1));
            let output = run.output().expect("wgslift starts");
            let text = [output.stdout, output.stderr].concat();
            self.printed += &String::from_utf8_lossy(&text).replace("\r\n", "\n");
            if output.status.code() != Some(exit) {
                let (status, printed) = (output.status, &self.printed);
                let problem = format!("{}:{line}: `{command}`: {status}\n{printed}", self.name);
                self.problems.push(problem);
            }
        }
    }

    /// Checks one block and returns the text that belongs there.
    fn check(&mut self, line: usize, language: &str, comment: &str, block: &str) -> Option<String> {
        let (kind, argument) = comment.split_once(": ").unwrap_or((comment, ""));
        let fine = match (kind, language) {
            ("file", _) => {
                std::fs::write(self.folder.join(argument), block).unwrap();
                true
            }
            ("from", _) => matches(block, &read(&root().join(argument)), false),
            ("output", _) => {
                let text = match argument {
                    "" => self.printed.clone(),
                    file => read(&self.folder.join(file)),
                };
                if !matches(block, &text, true) {
                    let at = format!("{}:{line}", self.name);
                    self.problems
                        .push(format!("{at}: the output is now\n{text}"));
                    let whole = !block.lines().any(|l| l.trim() == "...");
                    return whole.then_some(text);
                }
                true
            }
            ("unchecked", _) => !argument.is_empty(),
            ("exit" | "", "sh") => {
                self.run(line, block, argument.parse().unwrap_or(0));
                true
            }
            _ => false,
        };
        if !fine {
            let problem = format!("{}:{line}: `{comment}` does not hold", self.name);
            self.problems.push(problem);
        }
        None
    }
}

#[test]
fn every_code_block_is_true() {
    let write = std::env::var_os("WGSLIFT_WRITE_DOCS").is_some();
    let mut problems = Vec::new();
    for path in pages() {
        let name = path
            .strip_prefix(root())
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let folder = format!("wgslift-{}-{}", std::process::id(), name.replace('/', "-"));
        let folder = std::env::temp_dir().join(folder);
        std::fs::create_dir_all(&folder).unwrap();
        let mut page = Page {
            name,
            folder,
            printed: String::new(),
            problems: Vec::new(),
        };
        let text = read(&path);
        let mut new = String::new();
        let mut comment = "";
        let mut lines = text.lines().enumerate();
        while let Some((i, line)) = lines.next() {
            new += &format!("{line}\n");
            if let Some(found) = line
                .strip_prefix("<!-- ")
                .and_then(|l| l.strip_suffix(" -->"))
                .filter(|l| !l.starts_with("number: "))
            {
                match found.strip_prefix("run: ") {
                    Some(command) => page.run(i + 1, command, 0),
                    None => comment = found,
                }
            } else if let Some(language) = line.strip_prefix("```") {
                let block: Vec<&str> = lines
                    .by_ref()
                    .map(|(_, l)| l)
                    .take_while(|l| *l != "```")
                    .collect();
                let block = block.join("\n") + "\n";
                let changed = page.check(i + 1, language, comment, &block);
                new += changed.as_deref().unwrap_or(&block);
                new += "```\n";
                comment = "";
            }
        }
        if write && new != text {
            std::fs::write(&path, new).unwrap();
        }
        std::fs::remove_dir_all(&page.folder).unwrap();
        problems.extend(page.problems);
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The names that GitHub gives the headings of a page in links.
fn anchors(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in text.lines().filter(|l| l.starts_with('#')) {
        let heading = line.trim_start_matches('#').trim().to_lowercase();
        let kept = heading
            .chars()
            .filter(|c| c.is_alphanumeric() || " -_".contains(*c));
        let name: String = kept.map(|c| if c == ' ' { '-' } else { c }).collect();
        let same = names.iter().filter(|n| **n == name).count();
        names.push(name.clone());
        if same > 0 {
            names.push(format!("{name}-{same}"));
        }
    }
    names
}

#[test]
fn every_link_has_a_target() {
    let mut broken = Vec::new();
    for page in pages() {
        let text = read(&page);
        for target in text
            .split("](")
            .skip(1)
            .filter_map(|rest| rest.split(')').next())
        {
            let (path, heading) = target.split_once('#').unwrap_or((target, ""));
            let file = match path.strip_prefix(REPOSITORY) {
                Some(path) => root().join(path),
                None if path.contains("://") => continue,
                None if path.is_empty() => page.clone(),
                None => page.with_file_name(path),
            };
            let has = |text: String| anchors(&text).iter().any(|a| a == heading);
            if !file.exists() || (!heading.is_empty() && !has(read(&file))) {
                broken.push(format!("{}: {target}", page.display()));
            }
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}
