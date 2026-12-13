//! Integration-only bridge from GitHub artifacts to the production parser.
use crate::{cases, plan::Node, script, source::Source};
use anyhow::{Context, Result, ensure};
use std::{env, fs, path::PathBuf};

fn check(node: &Node, binding: &str, transcript: &str) -> Result<()> {
    let (header, log) = transcript.split_once('\n').context("missing hosted log")?;
    ensure!(header == binding, "wrong hosted receipt identity");
    ensure!(log.len() <= 2 * 1024 * 1024, "oversized hosted log");
    script::extract(node, log)?;
    Ok(())
}

#[test]
fn reject_wrong_binding_missing_duplicate_and_swapped_results() {
    let node = Node {
        cases: vec!["a.rs".into()],
        ..Default::default()
    };
    let valid = "job1\n(pass) a.rs\n 0 fail\nVerified 1 corpus cases\n";
    check(&node, "job1", valid).unwrap();
    for invalid in [
        valid.replace("job1", "job2"),
        valid.replace("(pass) a.rs", ""),
        valid.replace("a.rs", "a.rs\n(pass) a.rs"),
        valid.replace("a.rs", "b.rs"),
        valid.replace("0 fail", "1 fail"),
    ] {
        assert!(check(&node, "job1", &invalid).is_err());
    }
}

#[test]
#[ignore = "requires five hosted artifacts and the pinned fixture, run alone"]
fn corpus_receipts() -> Result<()> {
    let root = PathBuf::from(env::var("GITHUB_WORKSPACE")?).canonicalize()?;
    let grove = env::var("GITHUB_SHA")?;
    let fixture = env::var("FIXTURE")?;
    let receipts = root.join("receipts");
    ensure!(
        fs::read_dir(&receipts)?.count() == 5,
        "expected five artifacts"
    );
    // Run this ignored test alone. Source resolves Git relative to cwd.
    env::set_current_dir(root.join("fixture"))?;
    let source = Source::capture(true, None, Some(&fixture))?;
    let mut selection = cases::Selection::default();
    selection.shard("1/1")?;
    let nodes = selection.plan(&source, true, true, 4)?;
    ensure!(nodes.len() == 4, "incomplete plan");
    let mut files = crate::test_files::Selection::default();
    for name in [
        "compiler",
        "diagnostics",
        "emission",
        "link",
        "semantics",
        "traits",
    ] {
        files.add(&format!("{name}.test.ts"))?;
    }
    let expected = files.resolve(&source.tar)?;
    let suite = Node {
        test_files: expected,
        ..Default::default()
    };
    let load = |id: &str| -> Result<String> {
        let path = receipts.join(format!("receipt-{id}/receipt.txt"));
        let meta = path.symlink_metadata()?;
        ensure!(
            meta.is_file() && meta.len() < 2 * 1024 * 1024 + 256,
            "invalid artifact"
        );
        Ok(fs::read_to_string(path)?)
    };
    let text = load("files")?;
    check(&suite, &format!("{grove} {fixture} files"), &text)?;
    ensure!(
        crate::test_files::verify(&suite.test_files, &text)?.len() == 592,
        "wrong compiler test count"
    );
    println!("Verified 592 tests in six files");
    let mut total = 0;
    for (i, node) in nodes.iter().enumerate() {
        let part = i + 1;
        let text = load(&part.to_string())?;
        check(node, &format!("{grove} {fixture} {part}/4"), &text)?;
        let n = node.controls.len() + node.cases.len();
        println!("{} verified {n} titles", node.id);
        total += n;
    }
    ensure!(total == 3242, "unexpected fixture total");
    println!("Hosted corpus verified for {fixture} with {total} titles");
    Ok(())
}
