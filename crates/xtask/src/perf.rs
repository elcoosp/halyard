//! `perf-gate`: compare measured scenario timings (§14.1) against the
//! registered budgets.
//!
//! Inputs (both deterministic TOML, checked in):
//!
//! * `bench/budgets.toml` — `[[budget]]` entries with `scenario`, `p50_ms`,
//!   `p99_ms`. Budgets are registered as the corresponding milestones land
//!   (first at M2.6); an empty registry passes vacuously.
//! * `bench/measurements.toml` — `[[measurement]]` entries produced by the
//!   benchmark harness (`xtask bench-public`, M6.5) for the fixed corpus.
//!
//! Gate rule (§14.1/§15.6): a scenario fails when its measured p50 exceeds
//! the budget by more than 5 %; p99 overruns are reported as warnings.

use std::path::PathBuf;

use serde::Deserialize;

/// One registered budget from `bench/budgets.toml`.
#[derive(Debug, Deserialize)]
struct Budget {
    /// Scenario identifier matching the harness (`no-op-warm`, …).
    scenario: String,
    /// p50 budget in milliseconds.
    p50_ms: f64,
    /// p99 budget in milliseconds.
    p99_ms: f64,
}

/// One measured scenario from `bench/measurements.toml`.
#[derive(Debug, Deserialize)]
struct Measurement {
    /// Scenario identifier matching a budget.
    scenario: String,
    /// Measured p50 in milliseconds.
    p50_ms: f64,
    /// Measured p99 in milliseconds.
    p99_ms: f64,
}

#[derive(Debug, Deserialize)]
struct Budgets {
    /// Registered budgets.
    #[serde(default)]
    budget: Vec<Budget>,
}

#[derive(Debug, Deserialize)]
struct Measurements {
    /// Measured scenarios.
    #[serde(default)]
    measurement: Vec<Measurement>,
}

/// Host load1 above which the gate refuses to judge wall-clock numbers:
/// a busy shared host makes every measurement meaningless (the crew rule
/// is never to publish a loaded timing as a claim).
const LOAD_THRESHOLD: f64 = 8.0;

/// The 1-minute load average when the platform exposes it: Linux
/// `/proc/loadavg`, macOS/BSD `sysctl -n vm.loadavg`. `None` when
/// unreadable — the gate then runs rather than skipping on a guess.
fn load_average_1() -> Option<f64> {
    if let Ok(text) = std::fs::read_to_string("/proc/loadavg")
        && let Some(load) = parse_loadavg(&text)
    {
        return Some(load);
    }
    let out = std::process::Command::new("sysctl")
        .args(["-n", "vm.loadavg"])
        .output()
        .ok()?;
    parse_loadavg(&String::from_utf8_lossy(&out.stdout))
}

/// The first number in a load-average line (`0.52 0.61 0.68` on Linux,
/// `{ 1.23 1.45 1.67 }` on macOS).
fn parse_loadavg(text: &str) -> Option<f64> {
    text.split(|c: char| c == '{' || c == '}' || c.is_whitespace())
        .find(|token| !token.is_empty())
        .and_then(|token| token.replace(',', ".").parse::<f64>().ok())
}

/// The skip message when the host is too loaded to judge a timing.
fn load_skip(load: f64) -> Option<String> {
    if load >= LOAD_THRESHOLD {
        Some(format!(
            "perf-gate: skipped — host load1 {load:.2} >= {LOAD_THRESHOLD}: wall-clock timings \
             are not comparable on a busy host; rerun when load1 < {LOAD_THRESHOLD}"
        ))
    } else {
        None
    }
}

/// Run the perf gate.
pub fn perf_gate() -> Result<(), String> {
    if let Some(load) = load_average_1()
        && let Some(message) = load_skip(load)
    {
        println!("{message}");
        return Ok(());
    }
    let root = crate::schema::workspace_root()?;
    let budgets: Budgets = parse_toml(&root.join("bench/budgets.toml"))?;
    if budgets.budget.is_empty() {
        println!(
            "perf-gate: no budgets registered yet (first budgets land with M2.6); \
             bench/budgets.toml is intentionally empty"
        );
        return Ok(());
    }
    let measurements: Measurements = parse_toml(&root.join("bench/measurements.toml"))?;
    let by_scenario: std::collections::BTreeMap<&str, &Measurement> = measurements
        .measurement
        .iter()
        .map(|m| (m.scenario.as_str(), m))
        .collect();
    let mut failures = Vec::new();
    let mut warnings = Vec::new();
    for b in &budgets.budget {
        match by_scenario.get(b.scenario.as_str()) {
            None => failures.push(format!(
                "{}: no measurement found; run the bench harness first",
                b.scenario
            )),
            Some(m) => {
                if m.p50_ms > b.p50_ms * 1.05 {
                    failures.push(format!(
                        "{}: p50 {:.2} ms exceeds budget {:.2} ms by more than 5 %",
                        b.scenario, m.p50_ms, b.p50_ms
                    ));
                }
                if m.p99_ms > b.p99_ms {
                    warnings.push(format!(
                        "{}: p99 {:.2} ms over budget {:.2} ms (reported, not gating)",
                        b.scenario, m.p99_ms, b.p99_ms
                    ));
                }
            }
        }
    }
    for w in &warnings {
        println!("warn  {w}");
    }
    if failures.is_empty() {
        println!("perf-gate: all {} budgets met", budgets.budget.len());
        Ok(())
    } else {
        Err(format!("perf gate failed:\n  {}", failures.join("\n  ")))
    }
}

fn parse_toml<T: for<'de> Deserialize<'de>>(path: &PathBuf) -> Result<T, String> {
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    toml::from_str(&text).map_err(|e| format!("parse {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_budget_registry_parses() {
        let b: Budgets = toml::from_str("# empty\n").expect("empty budgets");
        assert!(b.budget.is_empty());
    }

    #[test]
    fn load_average_lines_parse_both_formats() {
        assert_eq!(parse_loadavg("0.52 0.61 0.68 1/512 12345"), Some(0.52));
        assert_eq!(parse_loadavg("{ 9.75 8.10 6.40 }\n"), Some(9.75));
        assert_eq!(
            parse_loadavg("{ 9,75 8,10 6,40 }\n"),
            Some(9.75),
            "a comma decimal locale still parses"
        );
        assert_eq!(parse_loadavg(""), None);
        assert_eq!(parse_loadavg("not a load"), None);
    }

    #[test]
    fn a_loaded_host_skips_loudly_and_a_quiet_one_does_not() {
        assert!(load_skip(8.0).is_some_and(|m| m.contains("skipped")));
        assert!(load_skip(32.4).is_some(), "32.4 is over the threshold");
        assert_eq!(load_skip(7.99), None);
        assert_eq!(load_skip(0.0), None);
    }

    #[test]
    fn budget_row_parses() {
        let b: Budgets =
            toml::from_str("[[budget]]\nscenario = \"no-op-warm\"\np50_ms = 8\np99_ms = 20\n")
                .expect("budget row");
        assert_eq!(b.budget.len(), 1);
        assert_eq!(b.budget.first().expect("row").scenario, "no-op-warm");
    }
}
