//! Workspace automation for HALYARD (`xtask`, §7.1).
//!
//! Subcommands (run via `cargo run -p xtask -- <subcommand>`; the full
//! argv reference is `cargo run -p xtask` with no arguments):
//!
//! | Subcommand | Purpose |
//! |---|---|
//! | `check-layers` | Enforce the §7.2 crate dependency rules |
//! | `schema-check` | Regenerate/verify the frozen config JSON schema (M0.7) |
//! | `schema-check-plan` | Regenerate/verify the frozen plan schema (M0.7) |
//! | `perf-gate` | Compare measured budgets against §14.1 limits (M2.6+) |
//! | `size-gate` | Check the release binary size budget (§14.1) |
//! | `corpus` | List/fetch the pinned corpus repositories (M0.2) |
//! | `gen-repo` | Deterministic synthetic repo generator (M0.4) |
//! | `bench-competitors` | Competitor benchmark harness (M0.3) |
//! | `discover-diff` | Discovery differential vs `cargo metadata`/`pnpm m ls` (M1.5/M1.6) |
//! | `git-diff` | Walk/tree-diff differential vs `git` plumbing (M2.2/M2.3) |
//! | `replay` | History-replay ("time machine") over the corpus (M2.7) |
//! | `bench-public` | Reproducible public benchmark runner (§14, M6.5) |
//! | `pgo` | PGO prototype steps for the release pipeline (§14.2) |
//! | `check-docs-site` | Docs-site structure + link gate (M4.8, ADR-0048) |
//! | `check-release` | The §12 composite distribution drift gate (M5.4, ADR-0052) |
//! | `check-readme` | The documentation drift gate (README/doc quoted facts vs the tree) |

mod bench;
mod competitors;
mod corpus;
mod discover_diff;
mod docs_site;
mod genrepo;
mod gitdiff;
mod layers;
mod perf;
mod readme;
mod release;
mod replay;
mod schema;
mod size;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("xtask: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let (sub, rest) = match args.split_first() {
        Some((s, r)) => (s.as_str(), r),
        None => usage_exit(),
    };
    match sub {
        "check-layers" => layers::check_layers(),
        "schema-check" => schema::schema_check(flag(rest, "--write")),
        "schema-check-plan" => schema::schema_check_plan(flag(rest, "--write")),
        "perf-gate" => perf::perf_gate(),
        "size-gate" => size::size_gate(value_after(rest, "--binary")?),
        "corpus" => corpus::corpus(rest),
        "discover-diff" => discover_diff::discover_diff(rest),
        "gen-repo" => genrepo::gen_repo(rest),
        "bench-competitors" => competitors::bench_competitors(rest),
        "git-diff" => gitdiff::git_diff(),
        "replay" => replay::replay(rest),
        "bench-public" => bench::bench_public(rest),
        "pgo" => bench::pgo(rest),
        "check-docs-site" => docs_site::check_docs_site(),
        "check-release" => release::check_release(),
        "check-readme" => readme::check_readme(),
        "help" | "--help" | "-h" => {
            print_help();
            Ok(())
        }
        other => {
            print_help();
            Err(format!("unknown subcommand {other:?}"))
        }
    }
}

fn usage_exit() -> ! {
    eprintln!("xtask: expected a subcommand (see `cargo run -p xtask -- help`)");
    std::process::exit(2);
}

fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn value_after(args: &[String], name: &str) -> Result<Option<String>, String> {
    let mut iter = args.iter();
    while let Some(a) = iter.next() {
        if a == name {
            return iter
                .next()
                .cloned()
                .map(Some)
                .ok_or_else(|| format!("{name} needs a value"));
        }
    }
    Ok(None)
}

fn print_help() {
    println!(
        "xtask — HALYARD workspace automation

USAGE:
    cargo run -p xtask -- <SUBCOMMAND> [FLAGS]

SUBCOMMANDS:
    check-layers                      enforce crate dependency layers (§7.2)
    schema-check [--write]            verify/regenerate frozen JSON schemas (M0.7)
    perf-gate                         check measured budgets vs §14.1 (M2.6+)
    size-gate [--binary PATH]         check release binary size budget (§14.1)
    corpus <list|fetch> [--shallow|--full] [--only NAME]
                                      pinned corpus repos (M0.2)
    discover-diff --corpus cargo|npm [--repo NAME]
                                      differential discovery vs cargo metadata
                                      / pnpm m ls on fetched corpus (M1.5/M1.6)
    gen-repo --packages N --commits K --shape SHAPE --seed S --out DIR
                                      deterministic synthetic repo (M0.4)
    bench-competitors [--tool T] [--fixture DIR] [--report]
                                      competitor harness (M0.3)
    schema-check-plan [--write]       verify/regenerate the plan schema (D0)
    git-diff                          tree-diff attribution vs git diff-tree (Slice C)
    replay [--corpus DIR] [--format json]
                                      time-machine replay harness (M2.7)
    bench-public [--dry]              measure the §14.1 scenario budgets (M2.6)
    pgo                               PGO generate/use prototype (M2.6b)
    check-docs-site                   docs-site structure + link gate (M4.8)
    check-release                     the §12 distribution drift gate (M5.4, ADR-0052)
    check-readme                      the documentation drift gate (quoted facts vs the tree)"
    );
}
