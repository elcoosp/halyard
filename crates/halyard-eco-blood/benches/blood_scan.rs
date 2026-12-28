//! Bench: Blood manifest scan (M8, ADR-0064) — the hand-rolled
//! block-literal parser plus row assembly over a representative
//! workspace (`workspace.blood` + member `package.blood` files with
//! `deps`, `test_deps` and skipped fields).

use criterion::Criterion;
use halyard_core::EcosystemAdapter;
use halyard_core::discover::DiscoverCtx;
use halyard_eco_blood::BloodAdapter;

const WORKSPACE: &str = r#"Workspace {
    members: ["pkg/*", "app"]
    toolchain: "0.0.25"
    grants: [
        Grant { via: ["sql.sqlite", "bsqlite"], caps: [.Clock, .Fs, .Process, .Stdio, .Tty] }
    ]
}
"#;

const APP: &str = r#"Package {
    name: "app"
    version: "0.1.0"
    caps: [.Env, .Fs]
    test_caps: [.Clock, .Env, .Fs, .Net, .Process, .Random, .Scheduler, .Stdio, .Tty]
    deps: [
        Dep { name: "lib.a", source: .Path { path: "pkg/a" }, caps: [.Fs] }
        Dep { name: "decimal", source: .Blood, caps: [] }
    ]
    batches: [
        Batch { name: "app", include: ["*.blood"], exclude: ["*_tests.blood"] }
    ]
}
"#;

const MEMBER: &str = r#"Package {
    name: "lib.a"
    version: "0.1.0"
    caps: [.Fs]
    deps: [
        Dep { name: "coag.campaign", source: .Git { url: "https://github.com/elcoosp/coag", rev: "v0.1.0", path: "campaign" }, caps: [.Clock] }
    ]
    test_deps: [
        Dep { name: "verify", source: .Blood }
    ]
}
"#;

fn ctx() -> DiscoverCtx {
    let mut ctx = DiscoverCtx::new();
    ctx.insert_file("workspace.blood", WORKSPACE.as_bytes().to_vec());
    ctx.insert_file("app/package.blood", APP.as_bytes().to_vec());
    for name in ["a", "b", "c", "d", "e"] {
        ctx.insert_file(
            &format!("pkg/{name}/package.blood"),
            MEMBER.as_bytes().to_vec(),
        );
    }
    ctx
}

fn scan() {
    let ctx = ctx();
    // The fixture is a constant that must discover; a failure exits
    // loudly (bench fns are not `#[test]`, so the test-lint allowance
    // does not reach them — the gomod bench posture).
    let rows = match BloodAdapter::new().discover(&ctx) {
        Ok(rows) => rows,
        Err(error) => {
            eprintln!("the bench fixture must discover: {error}");
            std::process::exit(101);
        }
    };
    assert_eq!(rows.len(), 6);
}

fn bench(c: &mut Criterion) {
    c.bench_function("blood_scan_6_packages", |b| b.iter(scan));
}

/// The bench entry point (the criterion macros generate undocumented
/// items — the workspace's missing-docs gate forbids them; the sibling
/// benches call the group directly).
fn main() {
    bench(&mut Criterion::default().configure_from_args());
}
