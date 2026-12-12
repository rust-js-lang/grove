//! Read-only GitHub Actions inventory. Never execute a workflow or resolve an expression.
use crate::source::{Files, git};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
    sync::atomic::Ordering,
};

fn active() -> Result<()> {
    ensure!(
        !crate::runner::STOP.load(Ordering::Relaxed),
        "inspection interrupted"
    );
    Ok(())
}

const OUTPUT_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Default)]
struct Output(Vec<u8>);
impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > OUTPUT_LIMIT - self.0.len() {
            return Err(io::Error::other("inspection output exceeds 4 MiB"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// libyaml anchor/alias names use ASCII letters, digits, '-' and '_'.
// Fail closed even when a matching pair appears in quoted text or comments.
fn reject_aliases(body: &str) -> Result<()> {
    let mut anchors = BTreeSet::new();
    let mut aliases = BTreeSet::new();
    for (i, ch) in body.match_indices(['&', '*']) {
        let name = body[i + 1..]
            .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_')))
            .next()
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        if ch == "&" {
            anchors.insert(name);
        } else {
            aliases.insert(name);
        }
    }
    ensure!(
        anchors.is_disjoint(&aliases),
        "possible YAML aliases are unsupported"
    );
    Ok(())
}

fn count_nodes(value: &serde_yaml::Value, left: &mut usize) -> Result<()> {
    use serde_yaml::Value as Y;
    *left = left
        .checked_sub(1)
        .context("inventory node limit exceeded")?;
    match value {
        Y::Sequence(items) => {
            for item in items {
                count_nodes(item, left)?;
            }
        }
        Y::Mapping(map) => {
            for (key, item) in map {
                ensure!(
                    key.is_string() && key.as_str() != Some("<<"),
                    "expected plain string keys without merges"
                );
                count_nodes(key, left)?;
                count_nodes(item, left)?;
            }
        }
        Y::Tagged(_) => anyhow::bail!("YAML tags unsupported"),
        _ => {}
    }
    Ok(())
}

// Charge strings and container entries before duplicating workflow metadata.
fn weight(v: &Value) -> usize {
    64 + match v {
        Value::String(s) => s.len(),
        Value::Array(a) => a.iter().map(weight).sum(),
        Value::Object(o) => o.iter().map(|(k, v)| k.len() + 64 + weight(v)).sum(),
        _ => 0,
    }
}

fn raw(args: &[&str]) -> Result<Vec<u8>> {
    let mut command = vec!["--no-lazy-fetch", "--no-replace-objects"];
    command.extend_from_slice(args);
    git(None, &command, &[])
}

fn read(args: &[&str]) -> Result<String> {
    String::from_utf8(raw(args)?).context("expected UTF-8 workflow metadata")
}

const WORKFLOWS: &str = ".github/workflows/";
const ACTIONS: &str = ".github/actions/";

fn definitions(head: &str) -> Result<Files> {
    let tree = raw(&[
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
    for record in tree.split(|&c| c == 0).filter(|r| !r.is_empty()) {
        active()?;
        let tab = record
            .iter()
            .position(|&c| c == b'\t')
            .context("invalid Git tree")?;
        let path = &record[tab + 1..];
        let workflow = path
            .strip_prefix(WORKFLOWS.as_bytes())
            .is_some_and(|p| !p.contains(&b'/') && (p.ends_with(b".yml") || p.ends_with(b".yaml")));
        let action = path.starts_with(ACTIONS.as_bytes())
            && (path.ends_with(b"/action.yml") || path.ends_with(b"/action.yaml"));
        if !workflow && !action {
            continue;
        }
        let meta = std::str::from_utf8(&record[..tab])?;
        let path = std::str::from_utf8(path)?;
        ensure!(path.len() <= 1024, "definition path too long");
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
            size <= 256 * 1024 && total + size <= 2 * 1024 * 1024 && files.len() < 256,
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

fn steps(
    value: &Value,
    refs: &mut BTreeSet<String>,
    tools: &mut Vec<Value>,
    remaining: &mut usize,
) -> Result<()> {
    for step in value.as_array().context("expected a steps list")? {
        *remaining = remaining
            .checked_sub(1)
            .context("inventory step limit exceeded")?;
        ensure!(step.is_object(), "invalid step");
        if let Some(group) = step.get("parallel") {
            steps(group, refs, tools, remaining)?;
        }
        if let Some(action) = step.get("uses") {
            let name = action.as_str().context("expected string uses")?;
            ensure!(name.len() <= 512, "action reference too long");
            refs.insert(name.to_owned());
            // Report version selectors only. Never copy arbitrary with values or scripts.
            let mut selectors = 0;
            for input in keys(&step["with"]) {
                if input.ends_with("-version")
                    || input.ends_with("-version-file")
                    || input == "toolchain"
                {
                    selectors += 1;
                    ensure!(selectors <= 16, "too many version selectors");
                    tools.push(json!({"action":name,"input":input,"value":step["with"][input]}));
                }
            }
        }
    }
    Ok(())
}

// Return a source line only for a unique plain key in the jobs mapping.
fn lines(body: &str) -> BTreeMap<&str, Option<usize>> {
    let mut index = BTreeMap::new();
    let mut indent = None;
    for (i, line) in body
        .lines()
        .enumerate()
        .skip_while(|(_, s)| s.trim_end() != "jobs:")
        .skip(1)
    {
        let key = line.trim_start();
        if key.is_empty() || key.starts_with('#') {
            continue;
        }
        let depth = line.len() - key.len();
        if depth == 0 {
            break;
        }
        if depth == *indent.get_or_insert(depth)
            && let Some((id, _)) = key.split_once(':')
        {
            index
                .entry(id)
                .and_modify(|n| *n = None)
                .or_insert(Some(i + 1));
        }
    }
    index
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
    let mut nodes_left = 50000;
    let mut steps_left = 4096;
    let mut metadata_left = OUTPUT_LIMIT;
    for (path, body) in files {
        active()?;
        reject_aliases(body).with_context(|| path.clone())?;
        let yaml: serde_yaml::Value = serde_yaml::from_str(body).with_context(|| path.clone())?;
        count_nodes(&yaml, &mut nodes_left)?;
        let def = serde_json::to_value(yaml)?;
        if path.starts_with(ACTIONS) {
            ensure!(
                def["runs"]["using"].is_string(),
                "missing action runtime in {path}"
            );
            let mut refs = BTreeSet::new();
            let mut tools = vec![];
            if def["runs"]["using"] == "composite" {
                steps(
                    &def["runs"]["steps"],
                    &mut refs,
                    &mut tools,
                    &mut steps_left,
                )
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
        ensure!(
            jobs.len() + mapping.len() <= 1024,
            "inventory job limit exceeded"
        );
        let inherited = weight(&events) + weight(&def["permissions"]) + path.len();
        metadata_left = metadata_left
            .checked_sub(inherited * mapping.len())
            .context("inherited metadata limit exceeded")?;
        let index = lines(body);
        for (id, job) in mapping {
            active()?;
            let mut refs = BTreeSet::new();
            let mut tools = vec![];
            if let Some(call) = job.get("uses") {
                refs.insert(call.as_str().context("expected workflow name")?.to_owned());
            } else {
                steps(&job["steps"], &mut refs, &mut tools, &mut steps_left)
                    .with_context(|| format!("{path} {id}"))?;
            }
            let (state, next) = disposition(file, id);
            let mut reads = BTreeSet::new();
            output_refs(job, &mut reads);
            let permissions = job.get("permissions").unwrap_or(&def["permissions"]);
            jobs.push(json!({
                "file":path,"line":index.get(id.as_str()),"id":id,"events":events,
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
            if let Some(local) = name.strip_prefix("./").map(|s| s.trim_end_matches('/'))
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
    let files = definitions(head)?;
    // All child processes have been reaped. Ordinary signal termination
    // now also interrupts parsing or a blocked stdout write.
    for sig in [libc::SIGINT, libc::SIGTERM] {
        unsafe {
            libc::signal(sig, libc::SIG_DFL);
        }
    }
    active()?;
    let report = inventory(head, &files)?;
    let mut output = Output::default();
    serde_json::to_writer_pretty(&mut output, &report)?;
    output.write_all(b"\n")?;
    active()?;
    std::io::stdout().lock().write_all(&output.0)?;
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
        - uses: ./.github/actions/nested/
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
    fn aliases_and_expansion_are_bounded() {
        for value in [
            "[&a data,*a]",
            "x: &_a-2 something\ny: *_a-2",
            "[&1 [x], *1]",
        ] {
            assert!(reject_aliases(value).is_err());
        }
        reject_aliases("paths: ['**/*.rs', 'test/*']\n# &mut I\nrun: echo ok && true").unwrap();
        let mut output = Output::default();
        assert!(serde_json::to_writer_pretty(&mut output, &"\n".repeat(OUTPUT_LIMIT / 2)).is_err());
        assert!(output.0.len() <= OUTPUT_LIMIT);
    }

    #[test]
    fn reject_excess_work_before_report_generation() {
        let check = |body: String, error: &str| {
            let files = Files::from([(".github/workflows/a.yml".into(), body)]);
            let err = inventory("abc", &files).unwrap_err();
            assert!(format!("{err:#}").contains(error), "{err:#}");
        };
        let jobs = |n| {
            (0..n)
                .map(|i| format!("  j{i}: {{uses: some/workflow}}\n"))
                .collect::<String>()
        };
        check(format!("on: push\njobs:\n{}", jobs(1025)), "job limit");
        check(
            format!(
                "on: push\npermissions: {{contents: {}}}\njobs:\n{}",
                "a".repeat(8192),
                jobs(512)
            ),
            "metadata limit",
        );
        check(
            format!(
                "on: push\njobs:\n  j:\n    steps:\n{}",
                "      - run: x\n".repeat(4097)
            ),
            "step limit",
        );
        check(
            format!(
                "on: push\njobs: {{a: {{steps: []}}}}\nenv: [{}]",
                "x,".repeat(50000)
            ),
            "node limit",
        );
        let inputs = (0..17)
            .map(|i| format!("          tool{i}-version: v1\n"))
            .collect::<String>();
        check(
            format!(
                "on: push\njobs:\n  j:\n    steps:\n      - uses: action\n        with:\n{inputs}"
            ),
            "selectors",
        );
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
