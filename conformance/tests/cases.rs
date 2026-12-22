use std::path::{Path, PathBuf};
use std::process::Command;

use conformance::directive;
use conformance::report::{Class, Report};

/// Cases that show a known difference between wgslift and the reference, or that wgslift
/// cannot translate yet. Remove a line when wgslift gets the fix.
const KNOWN_FAILURES: [(&str, Class); 17] = [
    ("compute/atomic_signed.hlsl", Class::Unsupported),
    ("compute/atomics.hlsl", Class::Unsupported),
    ("compute/byte_address.hlsl", Class::Unsupported),
    ("compute/byte_address_types.hlsl", Class::Unsupported),
    ("compute/control_flow.hlsl", Class::Unsupported),
    ("compute/float_to_int.hlsl", Class::Unsupported),
    ("compute/groupshared_sum.hlsl", Class::Unsupported),
    ("compute/integer_edges.hlsl", Class::Unsupported),
    ("compute/special_floats.hlsl", Class::Unsupported),
    ("compute/struct_functions.hlsl", Class::Unsupported),
    ("compute/structured_float.hlsl", Class::Unsupported),
    ("compute/structured_matrix.hlsl", Class::Unsupported),
    ("compute/structured_struct.hlsl", Class::Unsupported),
    ("compute/texture_reads.hlsl", Class::Unsupported),
    ("compute/thread_ids.hlsl", Class::Unsupported),
    ("compute/typed_buffer.hlsl", Class::Unsupported),
    ("modern/texture_objects.hlsl", Class::Unsupported),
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
    let wrong = |(_, class): &(&str, Class)| *class != Class::Unsupported;
    let code = i32::from(KNOWN_FAILURES.iter().any(wrong));
    assert_eq!(status.code(), Some(code));
    let text = std::fs::read_to_string(json).expect("the reports exist");
    let reports: Vec<Report> = serde_json::from_str(&text).expect("the reports are JSON");
    let mut failures: Vec<(&str, Class)> = reports
        .iter()
        .flat_map(|r| r.pairs.iter().map(|p| (r.name.as_str(), p.class)))
        .filter(|(_, class)| *class != Class::Match)
        .collect();
    failures.sort_by_key(|(name, _)| *name);
    failures.dedup();
    assert_eq!(failures, KNOWN_FAILURES);
}
