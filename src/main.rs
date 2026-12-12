mod boot;
mod coordinator;
mod inputs;
mod plan;
mod runner;
mod script;
mod source;
use anyhow::{Context, Result, ensure};
use runner::Runner;
use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf, time::Duration};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    if command == "__vm" {
        return runner::helper(args.next().context("missing parent")?.parse()?);
    }
    if matches!(command.as_str(), "" | "--help" | "-h") {
        println!(
            "grove dev | plan NAME | run NAME | status [ID] | cancel ID | recover\nUse rust-js for the built-in standalone Rust.js profile. Run from a trusted Git repository."
        );
        return Ok(());
    }
    let arg = args.next();
    ensure!(args.next().is_none(), "unexpected argument");
    let mut planned = None;
    if matches!(command.as_str(), "plan" | "run") {
        let name = arg.as_deref().unwrap_or("check");
        let profile = name == "rust-js";
        let src = source::Source::capture(profile)?;
        let graph = plan::compile(&src.files, if profile { "check" } else { name })?;
        if command == "plan" {
            println!("{}", serde_json::to_string_pretty(&graph)?);
            return Ok(());
        }
        planned = Some((src, graph));
    }
    let root = match std::env::var_os("GROVE_HOME") {
        Some(p) => PathBuf::from(p),
        None => {
            PathBuf::from(std::env::var_os("HOME").context("missing HOME")?).join(".grove-local")
        }
    };
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&root)?;
    let root = root.canonicalize()?;
    let db = coordinator::open(&root)?;
    match command.as_str() {
        "status" => return coordinator::status(&db, arg.map(|n| n.parse()).transpose()?),
        "cancel" => return coordinator::cancel(&db, arg.context("specify run ID")?.parse()?),
        "dev" | "recover" if arg.is_none() => {}
        "run" => {}
        _ => anyhow::bail!("invalid invocation, see grove --help"),
    }
    let _slot = runner::lock(&root.join("slot.lock"))?;
    runner::signals();
    let local = runner::Local {
        root: &root,
        id: coordinator::identity(&db)?,
    };
    coordinator::reconcile(&local, &db)?;
    if let Some((src, graph)) = planned {
        return coordinator::run(&[&local], &db, &src, &graph);
    }
    if command == "recover" {
        println!("cleanup=verified");
        return Ok(());
    }
    inputs::install(&root.join("inputs"))?;
    let proof = local.dispatch(
        runner::Attempt {
            id: "qualification",
            source: &[0; 1024],
            script: "/grove-bun --version",
            bun: true,
            timeout: Duration::from_secs(30),
        },
        &|| false,
    );
    proof.cleanup?;
    let out = proof.result?;
    println!(
        "{}{} prepare={}ms execute={}ms cleanup=verified",
        out.log, out.status, out.prepare_ms, out.execute_ms
    );
    ensure!(
        out.status == "passed" && out.log.lines().any(|l| l == inputs::BUN),
        "qualification failed"
    );
    println!(
        "ready runner={} state={}",
        coordinator::identity(&db)?,
        root.display()
    );
    Ok(())
}
