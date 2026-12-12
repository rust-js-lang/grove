//! Read-only GitHub Actions inventory. Never execute a workflow or resolve an expression.
use crate::source::{Files, git};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeSet, io::Write};

fn read(args: &[&str]) -> Result<String> {
    let mut command = vec!["--no-lazy-fetch", "--no-replace-objects"];
    command.extend_from_slice(args);
    String::from_utf8(git(None, &command, &[])?).context("expected UTF-8 workflow metadata")
}

const WORKFLOWS: &str = ".github/workflows/";
const ACTIONS: &str = ".github/actions/";

fn definitions(head: &str) -> Result<Files> {
    let tree = read(&[
        "ls-tree",
        "--full-tree",
        "-rlz",
        head,
        "--",
        ".github/workflows",
        ".github/actions",
    ])?;
    let mut files = Files::new();
    let mut total = 0_u64;
    for record in tree.split_terminator('\0') {
        let (meta, path) = record.split_once('\t').context("invalid Git tree")?;
        let workflow = path
            .strip_prefix(WORKFLOWS)
            .is_some_and(|p| !p.contains('/') && (p.ends_with(".yml") || p.ends_with(".yaml")));
        let action = path.starts_with(ACTIONS)
            && (path.ends_with("/action.yml") || path.ends_with("/action.yaml"));
        if !workflow && !action {
            continue;
        }
        let parts: Vec<_> = meta.split_whitespace().collect();
        let [mode, "blob", oid, size] = parts.as_slice() else {
            anyhow::bail!("invalid definition {path}")
        };
        ensure!(
            matches!(*mode, "100644" | "100755"),
            "expected regular definition {path}"
        );
        let size: u64 = size.parse()?;
        ensure!(
            size <= 1024 * 1024 && total + size <= 8 * 1024 * 1024 && files.len() < 256,
            "inventory limit exceeded at {path}"
        );
        total += size;
        let body = read(&["cat-file", "blob", oid])?;
        ensure!(body.len() as u64 == size, "invalid size for {path}");
        files.insert(path.to_owned(), body);
    }
    Ok(files)
}

fn keys(value: &Value) -> Vec<&str> {
    value
        .as_object()
        .into_iter()
        .flat_map(|m| m.keys().map(String::as_str))
        .collect()
}

fn steps(value: &Value, refs: &mut BTreeSet<String>, tools: &mut Vec<Value>) -> Result<()> {
    for step in value.as_array().context("expected a steps list")? {
        ensure!(step.is_object(), "invalid step");
        if let Some(group) = step.get("parallel") {
            steps(group, refs, tools)?;
        }
        if let Some(action) = step.get("uses") {
            let name = action.as_str().context("expected string uses")?;
            refs.insert(name.to_owned());
            // Report version selectors only. Never copy arbitrary with values or scripts.
            for input in keys(&step["with"]) {
                if input.ends_with("-version")
                    || input.ends_with("-version-file")
                    || input == "toolchain"
                {
                    tools.push(json!({"action":name,"input":input,"value":step["with"][input]}));
                }
            }
        }
    }
    Ok(())
}

// Return a source line only for a unique plain key in the jobs mapping.
fn line(body: &str, id: &str) -> Option<usize> {
    let mut lines = body
        .lines()
        .enumerate()
        .skip_while(|(_, s)| s.trim_end() != "jobs:")
        .skip(1)
        .filter(|(_, s)| !s.trim().is_empty() && !s.trim_start().starts_with('#'))
        .take_while(|(_, s)| s.starts_with(' '))
        .peekable();
    let first = lines.peek()?.1;
    let prefix = format!("{}{id}:", &first[..first.len() - first.trim_start().len()]);
    let mut hits = lines.filter(|(_, s)| s.starts_with(&prefix));
    let n = hits.next()?.0;
    hits.next().is_none().then_some(n + 1)
}

fn disposition(file: &str, id: &str) -> (&'static str, &'static str) {
    match (file, id) {
        (
            "cache-prune.yml" | "issue-labels.yml" | "publish-npm-crates.yml" | "deploy-guide.yml",
            _,
        ) => ("external", "Keep external side effects outside shadow runs"),
        ("check.yml", "lint") => (
            "needs-mapping",
            "Compare rust-js-check setup and Linux platform with lint",
        ),
        ("check.yml", "test") => (
            "needs-mapping",
            "Compare selected tests, controls, timings and native outcomes with rust-js-cases",
        ),
        ("check.yml", "wasm") => (
            "blocked",
            "Stage the matching Rust frontend and Chromium, then verify browser parity",
        ),
        ("check.yml", "plan") | ("test-map.yml", _) => (
            "blocked",
            "Supply event, base revision and test-map evidence",
        ),
        _ => (
            "needs-mapping",
            "Review the job, its dependencies and target platform before replay",
        ),
    }
}

// Literal references only. Keep the consumer on the job where the reference
// occurs instead of guessing about the value of an expression.
fn output_refs(value: &Value, refs: &mut BTreeSet<String>) {
    match value {
        Value::Array(items) => items.iter().for_each(|v| output_refs(v, refs)),
        Value::Object(map) => map.values().for_each(|v| output_refs(v, refs)),
        Value::String(s) => {
            for token in
                s.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '.'))
            {
                let mut parts = token.trim_end_matches('.').split('.');
                if let (Some("needs"), Some(id), Some("outputs"), Some(output)) =
                    (parts.next(), parts.next(), parts.next(), parts.next())
                    && !id.is_empty()
                    && !output.is_empty()
                {
                    refs.insert(format!("{id}.{output}"));
                }
            }
        }
        _ => {}
    }
}

fn inventory(head: &str, files: &Files) -> Result<Value> {
    let mut jobs = vec![];
    let mut actions = vec![];
    let mut workflows = vec![];
    let mut unresolved = BTreeSet::new();
    for (path, body) in files {
        let yaml: serde_yaml::Value = serde_yaml::from_str(body).with_context(|| path.clone())?;
        let def = serde_json::to_value(yaml)?;
        if path.starts_with(ACTIONS) {
            ensure!(
                def["runs"]["using"].is_string(),
                "missing action runtime in {path}"
            );
            let mut refs = BTreeSet::new();
            let mut tools = vec![];
            if def["runs"]["using"] == "composite" {
                steps(&def["runs"]["steps"], &mut refs, &mut tools)
                    .with_context(|| path.clone())?;
            }
            actions
                .push(json!({"file":path, "using":def["runs"]["using"],"uses":refs,"tools":tools}));
            continue;
        }
        let file = &path[WORKFLOWS.len()..];
        let triggers = &def["on"];
        ensure!(!triggers.is_null(), "missing triggers in {path}");
        let events = if triggers.is_object() {
            json!(keys(triggers))
        } else {
            triggers.clone()
        };
        workflows.push(json!({
            "file":path, "events":events,
            "call_inputs":keys(&triggers["workflow_call"]["inputs"]),
            "dispatch_inputs":keys(&triggers["workflow_dispatch"]["inputs"]),
            "push":triggers["push"], "pull_request":triggers["pull_request"]
        }));
        let mapping = def["jobs"]
            .as_object()
            .with_context(|| format!("missing jobs in {path}"))?;
        ensure!(!mapping.is_empty(), "empty jobs in {path}");
        for (id, job) in mapping {
            let mut refs = BTreeSet::new();
            let mut tools = vec![];
            if let Some(call) = job.get("uses") {
                refs.insert(call.as_str().context("expected workflow name")?.to_owned());
            } else {
                steps(&job["steps"], &mut refs, &mut tools)
                    .with_context(|| format!("{path} {id}"))?;
            }
            let (state, next) = disposition(file, id);
            let mut reads = BTreeSet::new();
            output_refs(job, &mut reads);
            let permissions = job.get("permissions").unwrap_or(&def["permissions"]);
            jobs.push(json!({
                "file":path,"line":line(body,id),"id":id,"events":events,
                "needs":job["needs"], "if":job["if"], "runs_on":job["runs-on"],
                "matrix":job["strategy"]["matrix"], "permissions":permissions,
                "uses":refs,"tools":tools,"outputs":keys(&job["outputs"]), "reads_outputs":reads,
                "disposition":state, "next":next
            }));
        }
    }
    for row in jobs.iter().chain(&actions) {
        for name in row["uses"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
        {
            if let Some(local) = name.strip_prefix("./")
                && !(local.starts_with(WORKFLOWS) && files.contains_key(local))
                && !["action.yml", "action.yaml"]
                    .iter()
                    .any(|f| files.contains_key(&format!("{local}/{f}")))
            {
                unresolved.insert(name);
            }
        }
    }
    Ok(json!({"revision":head, "schema":1,
        "scope":"Committed HEAD only. Uncommitted edits excluded. Matrices unexpanded. No execution or parity verdict.",
        "policy":"Rust.js advisory mapping by filename and job ID",
        "workflows":workflows,"actions":actions,"jobs":jobs,"unresolved_local_uses":unresolved}))
}

pub fn run() -> Result<()> {
    let head = read(&["rev-parse", "--verify", "HEAD^{commit}"])?;
    let head = head.trim();
    let report = inventory(head, &definitions(head)?)?;
    writeln!(
        std::io::stdout().lock(),
        "{}",
        serde_json::to_string_pretty(&report)?
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_and_parallel_tools_remain_data() {
        let files = Files::from([
            (
                ".github/workflows/check.yml".into(),
                r#"on: [push]
permissions: {contents: read}
jobs:
  plan:
    runs-on: ubuntu-latest
    steps:
      - parallel:
        - uses: actions/setup-node@v7
          with: {node-version: '26', token: never-copy}
        - uses: ./.github/actions/nested
  test:
    needs: plan
    if: needs.plan.outputs.selected != 'none'
    uses: ./.github/workflows/missing.yml
"#
                .into(),
            ),
            (
                ".github/actions/nested/action.yaml".into(),
                "runs: {using: composite, steps: [{uses: 'other/action@tag'}]}".into(),
            ),
        ]);
        let report = inventory("abc", &files).unwrap();
        let plan = &report["jobs"][0];
        assert_eq!(plan["line"], 4);
        assert_eq!(plan["tools"][0]["value"], "26");
        assert_eq!(plan["permissions"]["contents"], "read");
        assert_eq!(report["actions"][0]["uses"][0], "other/action@tag");
        assert_eq!(report["jobs"][1]["reads_outputs"], json!(["plan.selected"]));
        assert_eq!(
            report["unresolved_local_uses"],
            json!(["./.github/workflows/missing.yml"])
        );
        assert!(!report.to_string().contains("never-copy"));
    }

    #[test]
    fn malformed_or_duplicate_jobs_cannot_silently_disappear() {
        for body in [
            "on: push",
            "on: push\njobs: {}",
            "on: push\njobs: {a: {steps: []}, a: {steps: []}}",
            "on: push\njobs: {a: {steps: nope}}",
        ] {
            let files = Files::from([(".github/workflows/a.yml".into(), body.into())]);
            assert!(inventory("abc", &files).is_err());
        }
    }
}
