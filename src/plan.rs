//! Lower local definitions into a flat ordered graph. Call barriers carry
//! values only. Concrete jobs always get their own lease and guest.
use crate::{inputs, source::Files};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap as Map;

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Definition {
    version: u32,
    #[serde(rename = "name")]
    _name: String,
    #[serde(rename = "on")]
    _events: Option<serde_yaml::Value>,
    call: Option<Interface>,
    jobs: Map<String, Job>,
    steps: Vec<Step>,
    #[serde(flatten)]
    interface: Interface,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Interface {
    inputs: Map<String, Input>,
    outputs: Map<String, Output>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    r#type: String,
    required: Option<bool>,
    default: Option<Value>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Output {
    r#type: String,
    value: String,
}
#[derive(Deserialize, Clone, Debug)]
#[serde(untagged)]
enum Value {
    Bool(bool),
    Int(i64),
    Text(String),
}
type Values = Map<String, Value>;
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
struct Job {
    needs: Vec<String>,
    runs_on: Vec<String>,
    steps: Vec<Step>,
    uses: Option<String>,
    with: Values,
    outputs: Map<String, String>,
    timeout_seconds: Option<u64>,
}
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Step {
    id: Option<String>,
    tools: Option<Map<String, Recipe>>,
    run: Option<String>,
    uses: Option<String>,
    with: Values,
    env: Values,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipe {
    from: String,
}

#[derive(Serialize, Debug, Clone)]
pub struct Ref {
    pub owner: String,
    pub key: String,
}
#[derive(Serialize, Debug, Clone)]
pub enum Arg {
    Literal(String),
    Step(Ref),
    Dependency(Ref),
}
#[derive(Serialize, Debug)]
pub struct Command {
    pub location: String,
    pub run: String,
    pub env: Map<String, Arg>,
    pub required: Vec<Ref>,
}
#[derive(Serialize, Debug, Default)]
pub struct Node {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cases: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub controls: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub test_files: Vec<String>,
    pub id: String,
    pub needs: Vec<String>,
    pub commands: Vec<Command>,
    pub bun: bool,
    pub rust: bool,
    pub javascript: bool,
    pub outputs: Map<String, Ref>,
    pub timeout: u64,
}
impl Node {
    pub fn barrier(&self) -> bool {
        self.commands.is_empty()
    }
}

fn valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
fn expression(s: &str) -> Result<Option<&str>> {
    if !s.contains("${{") {
        return Ok(None);
    }
    Ok(Some(
        s.strip_prefix("${{")
            .and_then(|s| s.strip_suffix("}}"))
            .context("expressions must fill a field")?
            .trim(),
    ))
}
fn reference(s: &str) -> Result<(&str, &str, &str)> {
    let v = expression(s)?
        .context("expected output expression")?
        .split('.')
        .collect::<Vec<_>>();
    ensure!(
        v.len() == 4 && v[2] == "outputs" && valid(v[1]) && valid(v[3]),
        "bad output {s}"
    );
    Ok((v[0], v[1], v[3]))
}
fn resolve(v: &Value, params: &Values) -> Result<Value> {
    if let Value::Text(s) = v
        && let Some(e) = expression(s)?
    {
        return params
            .get(e.strip_prefix("inputs.").context("expected inputs.name")?)
            .cloned()
            .with_context(|| format!("unknown {e}"));
    }
    Ok(v.clone())
}
fn bind(i: &Interface, with: &Values, parent: &Values) -> Result<Values> {
    ensure!(
        with.keys().all(|k| i.inputs.contains_key(k)),
        "unknown parameter"
    );
    i.inputs
        .iter()
        .map(|(k, d)| {
            ensure!(
                valid(k) && (d.required == Some(true)) != d.default.is_some(),
                "declare required or default for {k}"
            );
            let check = |v: &Value| {
                matches!(
                    (v, d.r#type.as_str()),
                    (Value::Text(_), "string")
                        | (Value::Bool(_), "boolean")
                        | (Value::Int(_), "integer")
                )
            };
            ensure!(d.default.as_ref().is_none_or(check), "bad default for {k}");
            let v = match with.get(k) {
                Some(v) => resolve(v, parent)?,
                None => d.default.clone().with_context(|| format!("missing {k}"))?,
            };
            ensure!(check(&v), "wrong type for {k}");
            Ok((k.clone(), v))
        })
        .collect()
}

struct Planner<'a> {
    files: &'a Files,
    nodes: Vec<Node>,
    stack: Vec<String>,
    budget: usize,
}
type Exports = Map<String, Ref>;
type Steps = Map<String, Slot>;
enum Slot {
    Direct(usize),
    Action(Exports),
}
fn step_ref(s: &str, steps: &Steps) -> Result<Ref> {
    let (scope, id, key) = reference(s)?;
    ensure!(scope == "steps", "expected step output");
    match steps.get(id).context("unknown or forward step")? {
        Slot::Direct(n) => Ok(Ref {
            owner: n.to_string(),
            key: key.into(),
        }),
        Slot::Action(exports) => exports.get(key).cloned().context("unknown action export"),
    }
}
fn outputs(i: &Interface, lookup: impl Fn(&str) -> Result<Ref>) -> Result<Exports> {
    i.outputs
        .iter()
        .map(|(name, out)| {
            ensure!(
                valid(name) && out.r#type == "string",
                "invalid export {name}"
            );
            Ok((name.clone(), lookup(&out.value)?))
        })
        .collect()
}
fn order(jobs: &Map<String, Job>) -> Result<Vec<String>> {
    let mut done = Vec::new();
    while done.len() < jobs.len() {
        let id = jobs
            .iter()
            .find(|(k, v)| !done.contains(k) && v.needs.iter().all(|n| done.contains(&n)))
            .map(|(k, _)| k)
            .context("cyclic or unknown needs")?;
        ensure!(valid(id), "invalid job id");
        done.push(id);
    }
    Ok(done.into_iter().cloned().collect())
}
impl Planner<'_> {
    fn debit(&mut self) -> Result<()> {
        self.budget = self.budget.checked_sub(1).context("expansion limit")?;
        Ok(())
    }
    fn read(&mut self, path: &str) -> Result<Definition> {
        self.debit()?;
        ensure!(
            self.stack.len() < 16 && !self.stack.iter().any(|x| x == path),
            "recursive call or depth limit: {path}"
        );
        ensure!(
            path.split('/').all(|c| !matches!(c, "" | "." | "..")),
            "invalid definition path"
        );
        let raw = self
            .files
            .get(path)
            .with_context(|| format!("missing {path}"))?;
        let value: serde_yaml::Value =
            serde_yaml::from_str(raw).with_context(|| path.to_owned())?;
        let def: Definition = serde_yaml::from_value(value).with_context(|| path.to_owned())?;
        ensure!(def.version == 1, "expected version 1 in {path}");
        self.stack.push(path.to_owned());
        Ok(def)
    }
    fn link(&self, owner: String, key: &str) -> Result<Ref> {
        ensure!(
            self.nodes
                .iter()
                .any(|n| n.id == owner && n.outputs.contains_key(key)),
            "unknown export {owner}.{key}"
        );
        Ok(Ref {
            owner,
            key: key.into(),
        })
    }
    fn workflow(&mut self, path: &str, node: Node, with: &Values, parent: &Values) -> Result<()> {
        let d = self.read(path)?;
        ensure!(
            d.steps.is_empty()
                && !d.jobs.is_empty()
                && d.interface.inputs.is_empty()
                && d.interface.outputs.is_empty(),
            "expected workflow: {path}"
        );
        let root = node.id.is_empty();
        ensure!(
            root || d.call.is_some(),
            "workflow does not declare call: {path}"
        );
        let interface = d.call.unwrap_or_default();
        let params = bind(&interface, with, parent)?;
        let prefix = if root {
            String::new()
        } else {
            format!("{}/", node.id)
        };
        let mut children = vec![];
        for id in order(&d.jobs)? {
            self.debit()?;
            let job = &d.jobs[&id];
            let mut child = Node {
                id: format!("{prefix}{id}"),
                needs: node.needs.clone(),
                ..Node::default()
            };
            children.push(child.id.clone());
            child
                .needs
                .extend(job.needs.iter().map(|x| format!("{prefix}{x}")));
            if let Some(target) = &job.uses {
                ensure!(
                    job.steps.is_empty()
                        && job.runs_on.is_empty()
                        && job.outputs.is_empty()
                        && job.timeout_seconds.is_none(),
                    "mixed workflow call"
                );
                ensure!(
                    target.starts_with("./.grove/workflows/"),
                    "expected local workflow"
                );
                self.workflow(&target[2..], child, &job.with, &params)
                    .with_context(|| target.clone())?;
            } else {
                ensure!(
                    job.with.is_empty() && job.runs_on == ["linux", "arm64"],
                    "requires runs-on: [linux, arm64] for {id}"
                );
                child.timeout = job.timeout_seconds.unwrap_or(120);
                ensure!(
                    (1..=3600).contains(&child.timeout),
                    "timeout outside 1..3600"
                );
                let steps = self.expand(&job.steps, &params, &mut child, &prefix)?;
                ensure!(!child.commands.is_empty(), "empty job {id}");
                for (k, v) in &job.outputs {
                    ensure!(valid(k), "invalid output name");
                    child.outputs.insert(k.clone(), step_ref(v, &steps)?);
                }
                self.nodes.push(child);
            }
        }
        let exports = outputs(&interface, |s| {
            let (scope, k, key) = reference(s)?;
            ensure!(scope == "jobs", "expected job output");
            self.link(format!("{prefix}{k}"), key)
        })?;
        if !root {
            self.nodes.push(Node {
                id: node.id,
                needs: children,
                outputs: exports,
                ..Node::default()
            })
        }
        self.stack.pop();
        Ok(())
    }
    fn expand(
        &mut self,
        list: &[Step],
        params: &Values,
        node: &mut Node,
        prefix: &str,
    ) -> Result<Steps> {
        let mut steps = Steps::new();
        for (i, step) in list.iter().enumerate() {
            self.debit()?;
            let loc = format!("{}:step {}", self.stack.last().unwrap(), i + 1);
            let slot = match (&step.uses, &step.tools, &step.run) {
                (Some(path), None, None) if step.env.is_empty() => {
                    ensure!(
                        path.starts_with("./.grove/actions/"),
                        "expected local action"
                    );
                    let action = self.read(&format!("{}/action.yml", &path[2..]))?;
                    ensure!(
                        action.call.is_none() && action.jobs.is_empty() && !action.steps.is_empty(),
                        "expected action"
                    );
                    let inner = bind(&action.interface, &step.with, params)?;
                    let members = self
                        .expand(&action.steps, &inner, node, prefix)
                        .with_context(|| loc.clone())?;
                    self.stack.pop();
                    let exports = outputs(&action.interface, |s| step_ref(s, &members))?;
                    node.commands
                        .last_mut()
                        .context("empty action")?
                        .required
                        .extend(exports.values().cloned());
                    Slot::Action(exports)
                }
                (None, Some(t), None)
                    if step.env.is_empty()
                        && step.with.is_empty()
                        && t.len() == 1
                        && t.get("javascript").is_some_and(|r| r.from == "bun.lock") =>
                {
                    ensure!(
                        node.bun && !node.javascript,
                        "JavaScript dependencies require earlier Bun setup"
                    );
                    node.javascript = true;
                    node.commands.push(Command {
                        location: loc,
                        run: include_str!("js-setup.sh").into(),
                        required: vec![],
                        env: Map::new(),
                    });
                    Slot::Direct(node.commands.len() - 1)
                }
                (None, Some(t), None)
                    if step.env.is_empty()
                        && step.with.is_empty()
                        && t.len() == 1
                        && t.get("rust")
                            .is_some_and(|r| r.from == "rust-toolchain.toml") =>
                {
                    let manifest = self
                        .files
                        .get("rust-toolchain.toml")
                        .context("missing rust-toolchain.toml")?;
                    ensure!(
                        inputs::digest(manifest.as_bytes())
                            == "a95a587e60575fd75570f3481b08b6cf34a9aede26b7bd2e80885b7a17768a89",
                        "unsupported Rust toolchain manifest"
                    );
                    ensure!(
                        !node.rust && self.files.contains_key("Cargo.lock"),
                        "Rust setup requires Cargo.lock and one tools step"
                    );
                    node.rust = true;
                    node.commands.push(Command {
                        location: loc,
                        run: include_str!("rust-setup.sh").into(),
                        required: vec![],
                        env: Map::new(),
                    });
                    Slot::Direct(node.commands.len() - 1)
                }
                (None, Some(t), None) if step.env.is_empty() && step.with.is_empty() => {
                    ensure!(
                        t.len() == 1
                            && t.get("bun")
                                .is_some_and(|r| r.from == "package.json#packageManager"),
                        "unsupported tools in {loc}"
                    );
                    let pkg: serde_json::Value = serde_json::from_str(
                        self.files
                            .get("package.json")
                            .context("missing package.json")?,
                    )?;
                    ensure!(
                        pkg["packageManager"] == format!("bun@{}", inputs::BUN),
                        "unavailable Bun version"
                    );
                    node.bun = true;
                    node.commands.push(Command {
                        location: loc,
                        required: vec![],
                        run: format!("if test -f /grove-bun; then mv /grove-bun /bin/bun; fi\ntest \"$(bun --version)\" = '{}'", inputs::BUN),
                        env: Map::new(),
                    });
                    Slot::Direct(node.commands.len() - 1)
                }
                (None, None, Some(run)) if step.with.is_empty() => {
                    ensure!(
                        !run.contains("${{") && !run.contains('\0') && !run.trim().is_empty(),
                        "invalid run, use env for expressions"
                    );
                    let mut env = Map::new();
                    for (name, v) in &step.env {
                        ensure!(
                            valid(name)
                                && !name.contains('-')
                                && !name.as_bytes()[0].is_ascii_digit()
                                && !name.starts_with("GROVE_"),
                            "invalid env name"
                        );
                        let arg = match v {
                            Value::Text(s)
                                if expression(s)?.is_some_and(|e| e.starts_with("steps.")) =>
                            {
                                Arg::Step(step_ref(s, &steps)?)
                            }
                            Value::Text(s)
                                if expression(s)?.is_some_and(|e| e.starts_with("needs.")) =>
                            {
                                let (_, id, k) = reference(s)?;
                                let owner = format!("{prefix}{id}");
                                ensure!(node.needs.contains(&owner), "undeclared dependency");
                                Arg::Dependency(self.link(owner, k)?)
                            }
                            _ => Arg::Literal(match resolve(v, params)? {
                                Value::Bool(b) => b.to_string(),
                                Value::Int(n) => n.to_string(),
                                Value::Text(s) => s,
                            }),
                        };
                        env.insert(name.clone(), arg);
                    }
                    node.commands.push(Command {
                        location: loc,
                        run: run.clone(),
                        required: vec![],
                        env,
                    });
                    Slot::Direct(node.commands.len() - 1)
                }
                _ => bail!("expected exactly one step type in {loc}"),
            };
            if let Some(name) = &step.id {
                ensure!(
                    valid(name) && steps.insert(name.clone(), slot).is_none(),
                    "invalid or duplicate step id"
                );
            }
        }
        Ok(steps)
    }
}
pub fn compile(files: &Files, name: &str) -> Result<Vec<Node>> {
    ensure!(valid(name), "expected a workflow name");
    let mut planner = Planner {
        files,
        nodes: vec![],
        stack: vec![],
        budget: 1024,
    };
    planner.workflow(
        &format!(".grove/workflows/{name}.yml"),
        Node::default(),
        &Map::new(),
        &Map::new(),
    )?;
    Ok(planner.nodes)
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
