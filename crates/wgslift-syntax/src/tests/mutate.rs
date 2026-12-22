//! Parses many broken variants of a few shaders: no panic, and spans inside the source.

use super::*;

const SEEDS: [&str; 4] = [
    r#"#define ADD(a, b) ((a) + b##1)
#define STR(x) #x
#if defined(ADD) && !(1 + 2 > 3) || __VERSION__
#pragma pack_matrix(row_major)
#elif 0
#endif
cbuffer C : register(b0, space1) { float4x4 m : packoffset(c0.x); row_major float2x2 n; }
Texture2D<unorm float4> t0 : register(t0), t1 : register(t1);
static const struct { float a : 3; } u = { 1 };
float4 main(float2 uv : TEXCOORD0, out float d : SV_Depth) : SV_Target {
    float x = ADD(uv.x, 1), y[2] = { 1, 0x2u };
    [unroll(4)] for (int i = 0; i < 4; ++i) { x += t0.Load<float4>(i).xy[0] * 1.5e-3f; }
    if (x > 1 && uv.y) discard; else if (x) x = x ? 1 : 2, x--; else return (float4)x;
    switch (int(x)) { case 1: case 2: x = -x; break; default: { } }
    do { x *= 2; continue; } while (x < 3);
    return float4(uv, sizeof(float2), ((float[2])y)[1]);
}"#,
    r#"namespace N { template<typename T, uint K = 4> struct S : B<T>, I { T a[K]; T f(T x) { return x; } }; }
interface I { float f(float x); };
class D : N::S<vector<float, 3> >, I { static float g; float operator+(D o) const { return ::x >> 2; } };
template<class T> T pick(T a, T b) { return a < b ? pick<T>(a, b) : N::f<int, 3>(b); }
enum class E : uint { A = 1, B };
typedef struct { E e; } P, Q[2];
using R = float4;
float D::h() { return this.g; }"#,
    r#"texture tex < string name = "a.dds"; int n = 1; >;
sampler s = sampler_state { Texture = <tex>; MinFilter = LINEAR; AddressU = Wrap; };
BlendState b { BlendEnable[0] = TRUE; Color = float4(0, 0, 0, 0); };
pixelshader ps = asm { ps_2_0
    mov oC0, c0 // }
};
technique10 T < bool on = true; > { pass P { SetPixelShader(CompileShader(ps_4_0, main())); } }
technique { pass { VertexShader = compile vs_3_0 f(1); ZEnable = 1 | 2; } }"#,
    "#line 7 \"b.fx\"\n#ifdef X\n/* \u{e9} */ #error x\n#else\nfloat \\\n a = 1..xxxx, b = .5h; // \u{4e2d}\n#endif\n#include \"none.h\"\nstring n = \"a\\\"b\" \"c\";",
];

fn next(state: &mut u64) -> usize {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state >> 8) as usize
}

fn words(text: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let name = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let end = match rest.find(|c| !name(c)) {
            Some(0) => first.len_utf8(),
            Some(n) => n,
            None => rest.len(),
        };
        let (word, tail) = rest.split_at(end);
        words.push(word);
        rest = tail;
    }
    words
}

fn check(text: &str, fxc: bool) {
    let options = Options {
        fxc,
        ..Options::default()
    };
    let parsed = parse("t.hlsl", text, options);
    for d in &parsed.diagnostics {
        assert!(
            text.get(d.span.start as usize..d.span.end as usize)
                .is_some()
        );
        d.render(&parsed.files).to_string();
    }
    let tree = format!("{:?}", parsed.unit);
    for span in tree.split("start: ").skip(1) {
        let (start, rest) = span.split_once(", end: ").expect("a span");
        let end = rest.split(' ').next().expect("the end");
        let range = start.parse::<usize>().unwrap()..end.parse::<usize>().unwrap();
        assert!(text.get(range.clone()).is_some(), "{range:?} in\n{text}");
    }
}

#[test]
fn broken_shaders_do_not_panic() {
    let pool: Vec<&str> = SEEDS.iter().flat_map(|s| words(s)).collect();
    let mut state = 0x9e37_79b9_7f4a_7c15;
    for seed in SEEDS {
        check(seed, false);
        for round in 0..1500 {
            let mut text = words(seed);
            for _ in 0..1 + next(&mut state) % 4 {
                if text.is_empty() {
                    break;
                }
                let at = next(&mut state) % text.len();
                let to = (at + next(&mut state) % 8).min(text.len());
                match next(&mut state) % 4 {
                    0 => drop(text.drain(at..to)),
                    1 => text[at] = pool[next(&mut state) % pool.len()],
                    2 => text.insert(at, pool[next(&mut state) % pool.len()]),
                    _ => text.truncate(at.max(1)),
                }
            }
            check(&text.concat(), round % 2 == 0);
        }
    }
}
