//! Generate the guest-side step driver. Script bodies and data are quoted
//! separately. Output references always point at an earlier step.
use crate::plan::{Arg, Node, Ref};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap as Map, fmt::Write};

pub type Outputs = Map<String, Map<String, String>>;
fn literal(s: &str) -> Result<String> {
    ensure!(!s.contains('\0'), "NUL in argument");
    Ok(format!("'{}'", s.replace('\'', "'\\''")))
}
pub fn lookup<'a>(outputs: &'a Outputs, r: &Ref) -> Result<&'a str> {
    outputs
        .get(&r.owner)
        .and_then(|m| m.get(&r.key))
        .map(String::as_str)
        .context("missing dependency output")
}
pub fn render(node: &Node, outputs: &Outputs) -> Result<String> {
    let mut script = String::from(
        r#"read_output() {
    awk -v k="$2" 'index($0,k "=")==1 { print substr($0,length(k)+2); ok=1 } END {if (!ok) exit 1}' "/grove/$1"
}
validate() {
    test "$(wc -c < "$1")" -le 65536
    awk '!/^[A-Za-z0-9_-]+=/ {exit 1} {k=substr($0,1,index($0,"=")-1); if (seen[k]++) exit 1}' "$1"
}
"#,
    );
    if !node.cases.is_empty() {
        writeln!(
            script,
            "printf '%s\\n' {} > /grove/cases",
            literal(&node.cases.join("\n"))?
        )?;
    }
    if !node.test_files.is_empty() {
        writeln!(
            script,
            "printf '%s\\n' {} > /grove/test-files",
            literal(&node.test_files.join("\n"))?
        )?;
    }
    for (i, cmd) in node.commands.iter().enumerate() {
        writeln!(
            script,
            "echo {} \n(\nexport GROVE_OUTPUT=/grove/{i}\n: > \"$GROVE_OUTPUT\"",
            literal(&cmd.location)?
        )?;
        if node.rust {
            writeln!(
                script,
                "if test -f /grove/rust-env; then . /grove/rust-env; fi"
            )?;
        }
        for (k, v) in &cmd.env {
            let arg = match v {
                Arg::Literal(s) => literal(s)?,
                Arg::Dependency(r) => literal(lookup(outputs, r)?)?,
                Arg::Step(r) => format!("$(read_output {} {})", r.owner, r.key),
            };
            writeln!(script, "{k}={arg}\nexport {k}")?;
        }
        writeln!(
            script,
            "/bin/sh -eu -c {}\n)\nvalidate /grove/{i}",
            literal(&cmd.run)?
        )?;
        for r in &cmd.required {
            writeln!(script, "read_output {} {} >/dev/null", r.owner, r.key)?;
        }
    }
    for (key, r) in &node.outputs {
        writeln!(
            script,
            "v=$(read_output {} {})\nprintf '\\nGROVE_FIELD {key}=%s\\n' \"$v\"",
            r.owner, r.key
        )?;
    }
    ensure!(script.len() < 1024 * 1024, "expanded job too large");
    Ok(script)
}
pub fn extract(node: &Node, log: &str) -> Result<Map<String, String>> {
    if !node.controls.is_empty() {
        let passed = crate::test_files::verify(&node.test_files, log)?;
        crate::cases::verify_titles(&node.cases, &node.controls, &passed)?;
    } else if !node.cases.is_empty() {
        crate::cases::verify(&node.cases, log)?;
    } else if !node.test_files.is_empty() {
        crate::test_files::verify(&node.test_files, log)?;
    }
    let mut out = Map::new();
    for line in log.lines().filter_map(|l| l.strip_prefix("GROVE_FIELD ")) {
        let (name, value) = line.split_once('=').context("bad field")?;
        ensure!(
            node.outputs.contains_key(name)
                && out.insert(name.to_owned(), value.to_owned()).is_none(),
            "unexpected output"
        );
    }
    ensure!(out.len() == node.outputs.len(), "missing output");
    Ok(out)
}
