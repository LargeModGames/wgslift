use std::path::{Path, PathBuf};
use std::process::Command;

use conformance::directive;
use conformance::report::{Class, Report};

/// Cases that show a known difference between wgslift and the reference. Remove a
/// line when wgslift gets the fix.
const KNOWN_FAILURES: [(&str, Class); 6] = [
    ("d3d9/derivative_quad.hlsl", Class::Mismatch),
    ("d3d9/round_half.hlsl", Class::Mismatch),
    ("d3d9/written_global.hlsl", Class::Mismatch),
    ("modern/derivative_quad.hlsl", Class::Mismatch),
    ("modern/short_circuit.hlsl", Class::Mismatch),
    ("modern/signed_mask_as_uint.hlsl", Class::WgslInvalid),
];

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("cases")
}

#[test]
fn every_case_file_parses() {
    let mut count = 0;
    for group in std::fs::read_dir(folder()).expect("the folder exists") {
        for file in std::fs::read_dir(group.expect("an entry").path()).expect("a folder") {
            let path = file.expect("an entry").path();
            if path.extension().is_some_and(|e| e == "hlsl") {
                if let Err(message) = directive::load(&path, "case") {
                    panic!("{}: {message}", path.display());
                }
                count += 1;
            }
        }
    }
    assert!(count >= 40, "only {count} cases");
}

#[test]
#[ignore = "needs a GPU, Vulkan and the Windows SDK"]
fn only_the_known_cases_fail() {
    let json = Path::new(env!("CARGO_TARGET_TMPDIR")).join("reports.json");
    let status = Command::new(env!("CARGO_BIN_EXE_conformance"))
        .arg("run")
        .arg(folder())
        .arg("--json")
        .arg(&json)
        .status()
        .expect("the command starts");
    assert_eq!(status.code(), Some(1));
    let text = std::fs::read_to_string(json).expect("the reports exist");
    let reports: Vec<Report> = serde_json::from_str(&text).expect("the reports are JSON");
    let mut failures: Vec<(&str, Class)> = reports
        .iter()
        .flat_map(|r| r.pairs.iter().map(|p| (r.name.as_str(), p.class)))
        .filter(|(_, class)| !matches!(class, Class::Match | Class::Unsupported))
        .collect();
    failures.sort_by_key(|(name, _)| *name);
    failures.dedup();
    assert_eq!(failures, KNOWN_FAILURES);
}
