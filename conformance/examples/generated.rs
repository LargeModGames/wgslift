//! Runs generated cases, as a fuzzer does: `cargo run --example generated -- 1000`.

use std::time::{Duration, Instant};

use conformance::case::{Case, Dialect, Tolerance};
use conformance::data::Rng;
use conformance::engine::Options;
use conformance::pool::{Pool, run_worker};
use conformance::report::Class;

fn expression(rng: &mut Rng, depth: u32) -> String {
    let pick = rng.word() as usize;
    if depth == 0 {
        return ["p.x", "p.y", "k.z", "k.w", "0.5", "-2.0"][pick % 6].to_string();
    }
    let a = expression(rng, depth - 1);
    let b = expression(rng, depth - 1);
    match pick % 8 {
        0 => format!("({a} + {b})"),
        1 => format!("({a} - {b})"),
        2 => format!("({a} * {b})"),
        3 => format!("max({a}, {b})"),
        4 => format!("min({a}, {b})"),
        5 => format!("({a} < {b} ? {a} : {b})"),
        6 => format!("floor({a} + {b})"),
        _ => format!("saturate({a} * {b})"),
    }
}

fn main() {
    run_worker();
    let count = std::env::args().nth(1).map_or(1000, |n| {
        n.parse().expect("the argument is a number of cases")
    });
    let cases = (0..count).map(|seed| {
        let mut rng = Rng::new(seed);
        let hlsl = format!(
            "cbuffer Settings {{ float4 k; }};
float4 main(float4 pos : SV_Position, float2 p : TEXCOORD0) : SV_Target {{
    return float4({}, {}, {}, 1);
}}",
            expression(&mut rng, 3),
            expression(&mut rng, 3),
            expression(&mut rng, 3),
        );
        Case::pixel(&format!("seed {seed}"), &hlsl, Dialect::Modern, 16, 16)
            .uniform("k", &[1.0, 2.0, 3.0, -0.75])
            .tolerance(Tolerance::ulp(4))
    });
    let pool = Pool {
        jobs: 4,
        timeout: Duration::from_secs(30),
        options: Options::default(),
    };
    let start = Instant::now();
    let mut failures = 0;
    pool.run(cases, |report| {
        for pair in report.pairs.iter().filter(|p| p.class != Class::Match) {
            failures += 1;
            println!(
                "{} {}: {} - {}",
                pair.class, report.name, pair.left, pair.right
            );
        }
    });
    let time = start.elapsed().as_secs_f64();
    println!(
        "{count} cases, {failures} pairs without a match, {:.0} cases/s",
        count as f64 / time
    );
}
