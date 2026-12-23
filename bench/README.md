# wgslift-bench

Compares wgslift with other ways to turn HLSL into WGSL. The results and the method are in
[`docs/benchmarks.md`](../docs/benchmarks.md).

The crate is not part of the main workspace and is not published. It needs Windows, because DXC,
FXC and the times of processes are used there. It downloads nothing: you get the other programs
yourself, and it runs a program only when its hash is the one in `tools.toml`.

## Programs

`tools.toml` has the link, the version, the licence and the SHA-256 of each archive. Unpack them
into one folder, so that each `program` path exists, and set `WGSLIFT_BENCH_TOOLS` to that folder
(the default is `bench/tools`). A program that is missing is left out, and the report says so. naga
and Tint are required, because they check every result.

```
cargo run --release -- check
```

CrossTL and OneShader have commands in `tools.toml`, which are from their documentation and not
tested. Their hashes are missing: add them to `files` after you installed the programs.

## Coverage

```
cd corpus
cargo run --release -- fetch
cargo run --release -- export --out ../bench/work/dev --reference
cd ..
cargo build --release -p wgslift-cli
cd bench
cargo run --release -- coverage --shaders work/dev/shaders.jsonl --results results/dev
```

A run that stopped goes on when you start it again. It refuses to go on with another commit,
another program or other flags. The paths of the shaders must be short: when `coverage` says that
one is too long, set `WGSLIFT_CORPUS_DIR` to a short folder and export again.

### The held-out part

Run it once, after the flags in `tools.toml` are final. It prints totals only, it deletes the rows
of the single shaders, and it refuses to run a second time into the same results.

```
cargo run --release -- export --holdout --out ../bench/work/holdout-set --reference   (in corpus)
cargo run --release -- coverage --shaders work/holdout-set/shaders.jsonl --results results/dev
```

## Speed

The computer must be quiet: close other programs. The run waits until others use less than 5 % of
the processors, and stops after 10 minutes of waiting. It uses the shaders that the coverage run in
the same results folder found.

```
cargo run --release -- speed --shaders work/dev/shaders.jsonl --results results/dev --note "power plan, graphics card"
```

Run it on two days, and use the numbers only when the medians agree within 5 %. `--table` runs one
of the four measurements. `--busy --rounds 2 --limit 10` is a trial: the report marks it.

## Report

```
cargo run --release -- report --results results/dev
```

This writes the tables into `docs/benchmarks.md` between its markers, and the charts into
`charts/`.
