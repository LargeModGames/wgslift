use std::path::{Path, PathBuf};
use std::process::Command;

use conformance::directive;
use conformance::report::{Class, Report};

/// Cases that show a known defect of wgslift or naga. Remove a line when it gets the fix.
const KNOWN_FAILURES: [(&str, Class); 31] = [
    ("compute/float_to_int_out_of_range.hlsl", Class::Mismatch),
    ("d3d9/sincos_matrix.hlsl", Class::Unsupported),
    ("d3d9/sincos_same_place.hlsl", Class::Mismatch),
    ("modern/constant_nested_vector.hlsl", Class::ExecutionError),
    ("modern/division_in_dead_code.hlsl", Class::WgslInvalid),
    ("modern/global_functions.hlsl", Class::WgslInvalid),
    ("modern/global_matrix_select.hlsl", Class::Unsupported),
    ("modern/inout_struct_matrix.hlsl", Class::Mismatch),
    ("modern/logical_functions.hlsl", Class::Unsupported),
    ("modern/matrix_column_swizzle.hlsl", Class::WgslInvalid),
    ("modern/matrix_functions.hlsl", Class::Unsupported),
    ("modern/method_object_reference.hlsl", Class::Mismatch),
    ("modern/overflow_test.hlsl", Class::ExecutionError),
    ("modern/overload_matrix_swizzle.hlsl", Class::Unsupported),
    ("modern/overload_out_parameter.hlsl", Class::Unsupported),
    ("modern/scalar_reflect.hlsl", Class::Unsupported),
    ("modern/single_element_matrix.hlsl", Class::Unsupported),
    ("modern/smoothstep_equal_edges.hlsl", Class::Mismatch),
    ("modern/square_matrix_conversion.hlsl", Class::Unsupported),
    ("modern/struct_matrix_write.hlsl", Class::Mismatch),
    ("modern/swizzle_index_write.hlsl", Class::Unsupported),
    ("modern/uint_shift_vector.hlsl", Class::WgslInvalid),
    ("modern/uniform_bool_matrix.hlsl", Class::WgslInvalid),
    ("modern/uniform_int_matrix.hlsl", Class::WgslInvalid),
    ("modern/uniform_line_matrix.hlsl", Class::WgslInvalid),
    ("modern/uniform_struct_alignment.hlsl", Class::WgslInvalid),
    ("modern/uniform_struct_matrix.hlsl", Class::ExecutionError),
    ("modern/zero_array_argument.hlsl", Class::Unsupported),
    ("modern/zero_struct_member.hlsl", Class::ExecutionError),
    // wgpu has no clip distances on Direct3D 12.
    ("vertex/clip_distance.hlsl", Class::WgslInvalid),
    // wgpu 30 gives `w` and not `1 / w` on Direct3D 12; wgpu 31 is right.
    ("vertex/interpolation.hlsl", Class::Mismatch),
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

#[test]
#[ignore = "needs a GPU, Vulkan and the Windows SDK"]
fn a_short_fuzz_run_finds_nothing_new() {
    for dialect in ["d3d9", "modern"] {
        let status = Command::new(env!("CARGO_BIN_EXE_conformance"))
            .args(["fuzz", "--seed", "2000", "--count", "300"])
            .args(["--dialect", dialect])
            .status()
            .expect("the command starts");
        assert!(status.success(), "{dialect}: {status}");
    }
}
