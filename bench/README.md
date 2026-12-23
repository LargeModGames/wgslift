# wgslift-bench

Compares wgslift with other ways to turn HLSL into WGSL. The results and the method are in
[`docs/benchmarks.md`](../docs/benchmarks.md).

The crate is not part of the main workspace and is not published. It needs Windows, because DXC,
FXC and the times of processes are used there. It downloads nothing: you get the other programs
yourself, and it runs a program only when its hash is the one in `tools.toml`. naga has no download:
build it with `cargo install naga-cli --version 31.0.1 --locked --root <folder>`. Your build has
another hash and is accepted by its version.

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

A run that stopped goes on when you start it again. It refuses to go on after a change of the
compiler, of this program, of another tool or of the flags. `run.json` has the hash of each program,
and the folder `programs` in the results keeps `bench.exe` and `wgslift.exe`. Go on with these two
after you changed the sources. The paths of the shaders must be short:
when `coverage` says that one is too long, set `WGSLIFT_CORPUS_DIR` to a short folder and export
again.

### The held-out part

Run it once, after the flags in `tools.toml` are final, and into the results of the development
part, because one of its two results leaves out the names of that part. It prints totals only, it
deletes the rows of the single shaders, and it refuses to run a pipeline a second time into the same
results. A pipeline that comes later runs once with `--only`, and its totals go to files of their
own.

```
cargo run --release -- export --holdout --out ../bench/work/holdout-set --reference   (in corpus)
cargo run --release -- coverage --shaders work/holdout-set/shaders.jsonl --results results/dev
```

## Speed

The computer must be quiet: close other programs, and start the run at normal priority. The run
waits until others use less than 5 % of the processors, and measures a round again when they use
more than 10 % during it: the work of Windows for the files and processes of the run counts as
theirs. It gives up after 10 minutes. It uses the shaders that the coverage run in the same
results folder found.

```
$speed = "speed", "--shaders", "work/dev/shaders.jsonl", "--results", "results/dev",
    "--wgslift", "results/dev/programs/wgslift.exe", "--note", "power plan, graphics card"
results/dev/programs/bench.exe @speed --seed 1
results/dev/programs/bench.exe @speed --seed 2
```

These are two windows with another random order, about 12 minutes each. Leave at least an hour between
them. The report compares them: use the numbers only when they agree within 5 %. `--table` runs one
of the four measurements. `--busy --rounds 2 --limit 10` is a trial: the report marks it.

## Execution

```
cargo run --release -- execute --results results/dev --warp
cargo run --release -- execute --results results/dev --backend dx12
cargo run --release -- execute --results results/dev --backend vulkan
```

Each file in `cases/` is a small shader for one documented rule of HLSL, in the format of
[`conformance/`](../conformance/README.md). The rules come from the documentation and not from the
tests of wgslift. Every resource needs a `register`, because the program finds a binding by its
number. Inputs of a pixel shader are `TEXCOORD0`, `TEXCOORD1` and so on, in this order. Give each
loop a bound: a loop that does not end makes Windows reset the graphics card.

FXC and DXC have to agree on the values, or the case is inconclusive. `execute` needs the folder of
the pinned `dxcompiler.dll` in `WGSLIFT_DXC_DIR`.

Run Vulkan and one of the two others. The report says "differs" only when both APIs give a wrong
value, because wgpu translates the WGSL again and has defects of its own.

A result "differs" is first of all a suspicion against this program. Check it a second way before
you tell anybody: read the WGSL, try another WebGPU, and try the newest release of the tool.

## Graphics card

```
cargo run --release -- gpu --results results/dev --table create --shaders work/dev/shaders.jsonl --backend dx12-dxc
cargo run --release -- gpu --results results/dev --table run --backend dx12-dxc
```

`create` makes pipeline objects from the WGSL of each pipeline and does not run them. `run` has
three shaders of ours, for a few milliseconds each, and checks their result first. Do the same with
`--backend dx12-fxc` and `--backend vulkan`: wgpu gives its HLSL to DXC or FXC, and the times
depend on that. `dx12-dxc` uses the pinned DXC. Each command stops after 4.5 minutes of work, and at
once when the device is lost. Nothing else may use the card. `--warp` is a trial without it.

The time and the graphics memory for each back end. The memory is estimated from the sizes of the
buffers and textures:

- `create`: 1 to 2 minutes, below 300 MB. The computer must be quiet, as for the speed: each round
  waits for that, and is made again when others used more than 10 % of the processors. `--busy` is a
  trial without the check, and the report marks it.
- `run`: below 2 minutes, below 500 MB. The processor need not be quiet, because the times come from
  the clock of the card.
- `execute` (above): about 5 minutes for all cases, below 300 MB.

## Report

```
cargo run --release -- report --results results/dev
```

This writes the tables into `docs/benchmarks.md` between its markers, and the charts into
`charts/`. It also writes `coverage.csv` and `speed.csv` next to the results. The page says how each
table is made.
