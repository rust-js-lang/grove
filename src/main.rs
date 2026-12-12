mod boot;
mod inputs;
mod runner;
use anyhow::{Result, ensure};
use std::{fs, path::PathBuf, time::Duration};
fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    if command == "__vm" {
        return runner::helper(args.next().unwrap_or_default().parse()?);
    }
    ensure!(command == "dev", "usage: grove dev");
    let home = std::env::var_os("GROVE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap()).join(".grove-local"));
    fs::create_dir_all(&home)?;
    let home = home.canonicalize()?;
    let _slot = runner::lock(&home.join("slot.lock"))?;
    runner::recover(&home)?;
    inputs::install(&home.join("inputs"))?;
    runner::signals();
    let proof = runner::execute(
        &home,
        runner::Attempt {
            id: "qualification",
            source: &[0; 1024],
            script: "bun --version",
            bun: true,
            timeout: Duration::from_secs(30),
        },
        || false,
    );
    runner::recover(&home)?;
    let out = proof?;
    println!(
        "{}{} prepare={}ms execute={}ms cleanup=verified",
        out.log, out.status, out.prepare_ms, out.execute_ms
    );
    ensure!(
        out.status == "passed" && out.log.lines().any(|l| l == inputs::BUN),
        "qualification failed"
    );
    Ok(())
}
