//! Offsets of texture functions, which must be constants in WGSL.

use naga::valid::{Capabilities, ValidationFlags, Validator};
use wgslift::{Dialect, Options, translate};

const TEXTURE: &str = "Texture2D t; SamplerState s;\n";

/// Translates a pixel shader with this `main` body after `globals`.
fn shader(globals: &str, body: &str) -> Result<String, String> {
    let source = format!(
        "{TEXTURE}{globals}
        float4 main(float2 uv : TEXCOORD) : SV_Target {{ float4 o = 0; {body} return o; }}"
    );
    let options = Options {
        dialect: Dialect::modern(),
        ..Options::default()
    };
    let output = translate("test.hlsl", &source, options).map_err(|e| e.to_string())?;
    let module = naga::front::wgsl::parse_str(&output.wgsl).expect("valid WGSL");
    Validator::new(ValidationFlags::all(), Capabilities::default())
        .validate(&module)
        .expect("a valid module");
    Ok(output.wgsl)
}

/// The offsets of the samples in `wgsl`, in order.
fn offsets(wgsl: &str) -> Vec<&str> {
    let calls = wgsl.split("textureSample(t, s, uv, vec2<i32>(").skip(1);
    calls.map(|c| c.split(')').next().unwrap()).collect()
}

#[test]
fn loops_are_unrolled_for_an_offset() {
    for (globals, body, expected) in [
        (
            "",
            "for (int i = -1; i <= 1; i++) o += t.Sample(s, uv, int2(i, 2));",
            &["-1i, 2i", "0i, 2i", "1i, 2i"][..],
        ),
        (
            "",
            "int i = 0; do { o += t.Sample(s, uv, int2(i, 1)); i += 2; } while (i < 3);",
            &["0i, 1i", "2i, 1i"],
        ),
        (
            "",
            "for (int i = 0; i < 9; i++) {
                if (i == 1) continue;
                if (i == 3) break;
                o += t.Sample(s, uv, int2(i, 1));
            }",
            &["0i, 1i", "2i, 1i"],
        ),
        (
            "static int2 k[2] = { int2(1, 2), int2(3, 4) };",
            "for (uint i = 0; i < 2; i++) o += t.Sample(s, uv, k[i]);",
            &["1i, 2i", "3i, 4i"],
        ),
        (
            "",
            "int2 k = int2(5, 6); k.y = 7; o = t.Sample(s, uv, k);",
            &["5i, 7i"],
        ),
        (
            "",
            "for (int i = 0; i < 2; i++) for (int j = 0; j < 2; j++) o += t.Sample(s, uv, int2(i, j));",
            &["0i", "0i, 1i", "1i, 0i", "1i"],
        ),
        (
            "int2 off(int i) { return int2(i, -i); }",
            "o = t.Sample(s, uv, off(1));",
            &["1i, -1i"],
        ),
        (
            "struct K { int2 o; };",
            "K q; q.o = int2(1, 2); o = t.Sample(s, uv, q.o);",
            &["1i, 2i"],
        ),
        (
            "",
            "int2 k = 0; k[1] = 3; o = t.Sample(s, uv, k);",
            &["0i, 3i"],
        ),
        (
            "",
            "for (int i = 0; i < 2; i++) {
                int2 k;
                switch (i) { case 0: k = int2(1, 0); break; default: k = int2(0, 1); break; }
                o += t.Sample(s, uv, k);
            }",
            &["1i, 0i", "0i, 1i"],
        ),
    ] {
        let wgsl = shader(globals, body).unwrap();
        assert_eq!(offsets(&wgsl), expected, "{wgsl}");
        assert!(!wgsl.contains("loop"), "{wgsl}");
    }
}

#[test]
fn functions_are_copied_for_an_offset() {
    let wgsl = shader(
        "float4 at(float2 uv, float w, int2 k) { return t.Sample(s, uv, k) * w; }
        float4 row(float2 uv, int y) { return at(uv, 1, int2(0, y)) + at(uv, uv.x, int2(0, y)); }",
        "o = row(uv, 1) + row(uv, 2) + row(uv, 1);",
    )
    .unwrap();
    assert_eq!(offsets(&wgsl).len(), 2, "{wgsl}");
    assert_eq!(wgsl.matches("\nfn row").count(), 2, "{wgsl}");
}

#[test]
fn a_loop_is_unrolled_for_an_offset_in_a_function() {
    let globals = "float4 at(float2 uv, float w, int2 k) {
            for (int i = 0; i < 2; i++) { if (w < i) break; w += t.Sample(s, uv, k).x; }
            return w;
        }
        float4 row(float2 uv, int y) {
            float4 o = 0;
            for (int x = -1; x < 2; x += 2) o += at(uv, x * uv.x, int2(x, y));
            return o;
        }";
    for (body, expected) in [
        (
            "for (int i = 0; i < 2; i++) o += at(uv, i, int2(i, 3));",
            &["0i, 3i", "1i, 3i"][..],
        ),
        (
            "for (int y = 1; y < 3; y++) o += row(uv, y);",
            &["-1i, 1i", "-1i, 2i", "1i", "1i, 2i"],
        ),
        (
            "for (int i = 0; i < n; i++) o += at(uv, uv.y * i, 2);",
            &["2i"],
        ),
    ] {
        let wgsl = shader(&format!("int n; {globals}"), body).unwrap();
        let mut found = offsets(&wgsl);
        found.sort_unstable();
        assert_eq!(found, expected, "{wgsl}");
    }
}

#[test]
fn a_break_that_is_not_constant_leaves_the_passes() {
    let body = "for (int i = 0; i < 3; i++) {
        o += t.Sample(s, uv, int2(i, 0) + 1);
        if (o.x > 1) break;
    }";
    let wgsl = shader("", body).unwrap();
    assert_eq!(offsets(&wgsl), ["1i", "2i, 1i", "3i, 1i"], "{wgsl}");
    assert_eq!(wgsl.matches("break;").count(), 4, "{wgsl}");
}

#[test]
fn a_continue_that_is_not_constant_skips_the_rest_of_a_pass() {
    let body =
        "for (int i = 0; i < 3; i++) { if (uv.x > i) continue; o += t.Sample(s, uv, int2(i, 0)); }";
    let wgsl = shader("", body).unwrap();
    assert_eq!(offsets(&wgsl), ["0i", "1i, 0i", "2i, 0i"], "{wgsl}");
    assert!(!wgsl.contains("continue"), "{wgsl}");
}

#[test]
fn an_offset_that_is_not_constant_is_an_error() {
    let at = "float4 at(float2 uv, int2 k) { return t.Sample(s, uv, k); }";
    for (globals, body) in [
        ("", "o = t.Sample(s, uv, int2(uv));"),
        ("", "o = t.Sample(s, uv, 8);"),
        (
            "int n;",
            "for (int i = 0; i < n; i++) o += t.Sample(s, uv, i);",
        ),
        (
            "",
            "for (int i = 0; i < 3; i += 0) o += t.Sample(s, uv, i);",
        ),
        (
            "",
            "for (int i = 0; i < 9999999; i++) o += t.Sample(s, uv, i & 1);",
        ),
        (
            "",
            "int k = 1; if (uv.x > 0) k = 2; o = t.Sample(s, uv, k);",
        ),
        (at, "o = at(uv, 1) + at(uv, int2(uv));"),
        (at, "for (int i = 0; i < 2000; i++) o += at(uv, i);"),
        (
            at,
            "for (int i = 0; i < 2; i++) o += at(uv, int2(i, uv.x));",
        ),
    ] {
        let error = shader(globals, body).unwrap_err();
        assert!(error.contains("an offset must be a constant"), "{error}");
    }
    assert!(shader(at, "").is_ok(), "nothing calls the function");
}
