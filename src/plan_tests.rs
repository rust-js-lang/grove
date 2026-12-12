use super::*;
fn files() -> Files {
    [
        (
            ".grove/workflows/check.yml",
            include_str!("../profiles/rust-js/.grove/workflows/check.yml"),
        ),
        (
            ".grove/workflows/verify.yml",
            include_str!("../profiles/rust-js/.grove/workflows/verify.yml"),
        ),
        (
            ".grove/actions/verify-node/action.yml",
            include_str!("../profiles/rust-js/.grove/actions/verify-node/action.yml"),
        ),
        (
            ".grove/actions/prepare/action.yml",
            include_str!("../profiles/rust-js/.grove/actions/prepare/action.yml"),
        ),
        ("package.json", r#"{"packageManager":"bun@1.4.5"}"#),
    ]
    .into_iter()
    .map(|(k, v)| (k.into(), v.into()))
    .collect()
}
const CHECK: &str = ".grove/workflows/check.yml";
const VERIFY: &str = ".grove/workflows/verify.yml";
const ACTION: &str = ".grove/actions/prepare/action.yml";
fn reject(path: &str, old: &str, new: &str) {
    let mut files = files();
    assert!(files[path].contains(old));
    files.insert(path.into(), files[path].replace(old, new));
    assert!(compile(&files, "check").is_err(), "accepted {new}");
}
#[test]
fn action_runs_in_caller_and_call_is_a_barrier() {
    let plan = compile(&files(), "check").unwrap();
    assert_eq!(plan.len(), 2);
    assert!(plan[0].bun);
    assert_eq!(plan[0].id, "checks/runtime");
    assert_eq!(plan[0].commands.len(), 3);
    assert!(plan[1].barrier());
    assert_eq!(plan[1].needs, ["checks/runtime"]);
}
#[test]
fn reject_ambiguous_or_invalid_input() {
    reject(CHECK, "suite: focused", "suite: true");
    reject(CHECK, "suite: focused", "suite: focused\n      extra: 4");
    reject(
        CHECK,
        "suite: focused",
        "suite: focused\n      suite: duplicate",
    );
    reject(CHECK, "suite: focused", "other: true");
    reject(CHECK, "version: 1", "version: 1\nunknown: true");
    reject(VERIFY, "[linux, arm64]", "[macos, arm64]");
    reject("package.json", "1.4.5", "1.4.6");
    reject(VERIFY, "inputs.suite", "steps.later.outputs.x");
}
#[test]
fn reject_recursion_and_path_escapes() {
    reject(
        ACTION,
        "steps:",
        "steps:\n  - uses: ./.grove/actions/prepare",
    );
    reject(CHECK, "verify.yml", "check.yml");
    reject(VERIFY, "runtime:", "runtime:\n    needs: [runtime]");
    reject(CHECK, "verify.yml", "../workflows/verify.yml");
}
#[test]
fn literal_is_shell_data() {
    let mut f = files();
    f.insert(
        CHECK.into(),
        f[CHECK].replace("focused", r#""I'm $(false)""#),
    );
    let plan = compile(&f, "check").unwrap();
    let script = crate::script::render(&plan[0], &Map::new()).unwrap();
    assert!(script.contains(r#"SUITE='I'\''m $(false)'"#));
}
#[test]
fn cleanup_quarantines_unknown_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    std::fs::write(root.join("lease"), "1").unwrap();
    let attempt = root.join("attempt");
    std::fs::create_dir(&attempt).unwrap();
    std::fs::write(attempt.join("foreign"), "preserve").unwrap();
    assert!(crate::runner::recover(root, Some("1")).is_err());
    assert!(attempt.join("foreign").exists());
}
#[test]
fn outputs_require_exact_membership() {
    let mut node = Node::default();
    node.outputs.insert(
        "x".into(),
        Ref {
            owner: "0".into(),
            key: "x".into(),
        },
    );
    assert!(crate::script::extract(&node, "").is_err());
    assert!(crate::script::extract(&node, "GROVE_FIELD x=one\nGROVE_FIELD x=two").is_err());
    assert_eq!(
        crate::script::extract(&node, "GROVE_FIELD x=a=b").unwrap()["x"],
        "a=b"
    );
}

#[test]
fn compiler_step_rejects_stale_output_when_compiler_writes_nothing() {
    let workflow = include_str!("../profiles/rust-js/.grove/workflows/compiler.yml");
    let def: Definition = serde_yaml::from_str(workflow).unwrap();
    let step = def.jobs["compiler"]
        .steps
        .last()
        .unwrap()
        .run
        .as_ref()
        .unwrap();
    let (_, body) = step.split_once("rm -f actual.js").unwrap();
    let (body, _) = body.split_once("/tmp/native >").unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("actual.js");
    std::fs::write(&file, "stale").unwrap();
    let script = format!(
        "file=fixture\nrm -f actual.js{}",
        body.replace("target/debug/rust-js ", "true ")
    );
    assert!(
        !std::process::Command::new("/bin/sh")
            .args(["-eu", "-c", &script])
            .current_dir(tmp.path())
            .status()
            .unwrap()
            .success()
    );
    assert!(!file.exists());
}

#[test]
fn workspace_requires_pinned_bun_before_a_single_install() {
    let mut files = files();
    let workflow = include_str!("../profiles/rust-js/.grove/workflows/types.yml");
    files.insert(CHECK.into(), workflow.into());
    let plan = compile(&files, "check").unwrap();
    assert!(plan[0].javascript && plan[0].bun && !plan[0].rust);
    let step = "      - tools:\n          javascript: {from: bun.lock}";
    for invalid in [
        workflow.replace("      - uses: ./.grove/actions/prepare", ""),
        workflow.replace(step, &format!("{step}\n{step}")),
        workflow.replace("bun.lock", "other.lock"),
    ] {
        files.insert(CHECK.into(), invalid);
        assert!(compile(&files, "check").is_err());
    }
}

#[test]
fn standalone_shards_cover_the_focused_suite_once() {
    let mut files = files();
    files.insert(
        ".grove/workflows/shards.yml".into(),
        include_str!("../profiles/rust-js/.grove/workflows/shards.yml").into(),
    );
    files.insert(
        ".grove/actions/standalone/action.yml".into(),
        include_str!("../profiles/rust-js/.grove/actions/standalone/action.yml").into(),
    );
    let baseline = compile(&files, "check").unwrap();
    let script = crate::script::render(&baseline[0], &Default::default()).unwrap();
    let shards = compile(&files, "shards").unwrap();
    assert_eq!(shards.len(), 4);
    assert_eq!(script.matches(".test.ts").count(), shards.len());
    for node in &shards {
        assert!(node.bun && !node.rust && !node.javascript);
        assert!(!node.barrier() && node.needs.is_empty() && node.outputs.is_empty());
        let file = format!("test/{}.test.ts", node.id);
        assert!(script.contains(&file));
        assert!(
            crate::script::render(node, &Default::default())
                .unwrap()
                .contains(&file)
        );
    }
}
