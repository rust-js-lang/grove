//! Resolve Rust.js corpus selections against the exact archive sent to the guest.
use anyhow::{Context, Result, ensure};
use std::collections::BTreeSet;

#[derive(Default)]
pub struct Selection {
    names: BTreeSet<String>,
    shard: Option<(usize, usize)>,
}

impl Selection {
    pub fn case(&mut self, path: &str) -> Result<()> {
        let name = path.strip_prefix("test/corpus/").unwrap_or(path);
        ensure!(self.shard.is_none(), "choose either --case or --shard");
        validate(name)?;
        ensure!(self.names.insert(name.to_owned()), "duplicate case {name}");
        Ok(())
    }

    pub fn shard(&mut self, arg: &str) -> Result<()> {
        ensure!(
            self.names.is_empty() && self.shard.is_none(),
            "choose one --shard or individual cases"
        );
        let (index, count) = arg
            .split_once('/')
            .context("expected --shard INDEX/COUNT")?;
        let (index, count) = (index.parse()?, count.parse()?);
        ensure!(index > 0 && index <= count, "expected 1 <= index <= count");
        self.shard = Some((index, count));
        Ok(())
    }

    pub fn resolve(&self, tar: &[u8]) -> Result<Vec<String>> {
        ensure!(
            self.shard.is_some() || !self.names.is_empty(),
            "choose --case NAME.rs or --shard INDEX/COUNT"
        );
        let mut all = BTreeSet::new();
        for entry in tar::Archive::new(tar).entries()? {
            let entry = entry?;
            let path = entry.path()?;
            if path.parent() != Some(std::path::Path::new("test/corpus"))
                // Rust.js uses endsWith(".rs"), including the invalid dotfile ".rs".
                || path.file_name().is_none_or(|s| !s.as_encoded_bytes().ends_with(b".rs"))
            {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .context("invalid corpus name")?;
            validate(name)?;
            ensure!(
                entry.header().entry_type().is_file() && all.insert(name.to_owned()),
                "ambiguous corpus entry {name}"
            );
        }
        self.select(all)
    }

    pub fn plan(
        &self,
        src: &crate::source::Source,
        controls: bool,
        all: bool,
        parts: usize,
    ) -> Result<Vec<crate::plan::Node>> {
        use crate::plan::{self, Arg};
        let names = self.resolve(&src.tar)?;
        ensure!(
            (1..=4).contains(&parts) && parts <= names.len(),
            "more parts than selected cases"
        );
        let mut groups = vec![Vec::new(); parts];
        for (i, name) in names.into_iter().enumerate() {
            groups[i % parts].push(name);
        }
        let mut nodes = Vec::new();
        for (i, cases) in groups.into_iter().enumerate() {
            // Rust.js firstPart owns all controls. Later parts check only
            // assigned basenames, so the union contains each title once.
            let first = controls && i == 0;
            let mut graph = plan::compile(&src.files, if first { "corpus" } else { "cases" })?;
            ensure!(
                graph.len() == 1 && graph[0].rust && graph[0].javascript,
                "invalid corpus plan"
            );
            let mut node = graph.remove(0);
            node.cases = cases;
            let env = &mut node
                .commands
                .last_mut()
                .context("missing corpus command")?
                .env;
            if parts > 1 {
                let ordinal = i + 1;
                node.id = format!("corpus-{ordinal}-of-{parts}");
                if all {
                    // The harness discovers its own full set independently.
                    env.insert(
                        "GROVE_CORPUS_SHARD".into(),
                        Arg::Literal(format!("{ordinal}/{parts}")),
                    );
                }
            }
            if first {
                node.controls = crate::cases::controls();
                let mode = if all { "all" } else { "assigned" };
                env.insert("GROVE_CORPUS_MODE".into(), Arg::Literal(mode.into()));
                let mut suite = crate::test_files::Selection::default();
                suite.add("corpus.test.ts")?;
                node.test_files = suite.resolve(&src.tar)?;
            }
            nodes.push(node);
        }
        Ok(nodes)
    }

    // Same sorted, one-based round robin as Rust.js scripts/shard.ts.
    fn select(&self, all: BTreeSet<String>) -> Result<Vec<String>> {
        if let Some((index, count)) = self.shard {
            ensure!(
                count <= all.len(),
                "too many shards for {} cases",
                all.len()
            );
            Ok(all.into_iter().skip(index - 1).step_by(count).collect())
        } else {
            if let Some(missing) = self.names.difference(&all).next() {
                anyhow::bail!("unknown corpus case {missing} at selected revision");
            }
            Ok(self.names.iter().cloned().collect())
        }
    }
}

fn validate(name: &str) -> Result<()> {
    ensure!(
        name.ends_with(".rs")
            && name.len() > 3
            && (name.as_bytes()[0].is_ascii_alphanumeric() || name.starts_with('_'))
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)),
        "invalid Rust.js case {name:?}"
    );
    Ok(())
}

// Independent of repository code. Changes to the harness require review.
pub fn controls() -> Vec<String> {
    include_str!("../profiles/rust-js/corpus-controls.txt")
        .lines()
        .map(String::from)
        .collect()
}

pub fn verify_titles(cases: &[String], controls: &[String], passed: &[&str]) -> Result<()> {
    let mut missing = cases
        .iter()
        .chain(controls)
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    ensure!(
        !cases.is_empty() && !controls.is_empty() && missing.len() == cases.len() + controls.len(),
        "invalid corpus manifest"
    );
    for name in passed {
        ensure!(
            missing.remove(name),
            "unexpected or repeated corpus result {name:?}"
        );
    }
    if let Some(name) = missing.first() {
        anyhow::bail!(
            "missing {} corpus results including {name:?}",
            missing.len()
        );
    }
    Ok(())
}

// Bun may append one duration. Everything else belongs to the title.
pub(crate) fn title(line: &str) -> &str {
    if let Some((name, time)) = line.rsplit_once(" [")
        && let Some(value) = time.strip_suffix("ms]").or_else(|| time.strip_suffix("s]"))
        && value.matches('.').count() <= 1
        && value
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        return name;
    }
    line
}

// Verify the transcript again at the coordinator so a success status
// cannot replace case membership evidence, including on a named worker.
pub fn verify(expected: &[String], log: &str) -> Result<()> {
    let mut names = Vec::new();
    let summary = format!("Verified {} corpus cases", expected.len());
    let mut verified = false;
    let mut zero_fail = false;
    for line in log.lines().map(str::trim_start) {
        if let Some(pass) = line.strip_prefix("(pass) ") {
            let name = title(pass);
            validate(name)?;
            names.push(name);
        } else if let Some(skip) = line
            .strip_prefix("(skip) ")
            .or_else(|| line.strip_prefix("(todo) "))
        {
            ensure!(
                expected
                    .binary_search_by(|n| n.as_str().cmp(title(skip)))
                    .is_err(),
                "skipped planned case {skip}"
            );
        } else if line.starts_with("(fail)") || line.starts_with("(error)") {
            anyhow::bail!("failure in corpus receipt");
        } else if line.starts_with("Verified ") && line.contains("corpus cases") {
            ensure!(!verified && line == summary, "conflicting corpus summary");
            verified = true;
        } else if let Some(count) = line.strip_suffix(" fail")
            && count.bytes().all(|b| b.is_ascii_digit())
        {
            ensure!(!zero_fail && count == "0", "conflicting failure count");
            zero_fail = true;
        }
    }
    ensure!(verified && zero_fail, "missing corpus summary");
    names.sort_unstable();
    ensure!(
        names == expected,
        "corpus receipt differs from planned cases"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_suffix_matches_cannot_disappear_from_a_mixed_archive() -> Result<()> {
        let mut selection = Selection::default();
        selection.shard("1/1")?;
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt, path::Path};
        for (name, kind) in [
            (b"invalid-\xff.rs".as_slice(), tar::EntryType::Regular),
            (b".rs", tar::EntryType::Regular),
            (b".hidden.rs", tar::EntryType::Regular),
            (b"other.rs", tar::EntryType::Symlink),
            (b"nested.rs/", tar::EntryType::Directory),
        ] {
            let mut tar = tar::Builder::new(Vec::new());
            for (file, ty) in [(b"a.rs".as_slice(), tar::EntryType::Regular), (name, kind)] {
                let mut header = tar::Header::new_gnu();
                header.set_size(0);
                header.set_entry_type(ty);
                tar.append_data(
                    &mut header,
                    Path::new("test/corpus").join(OsStr::from_bytes(file)),
                    std::io::empty(),
                )?;
            }
            assert!(selection.resolve(&tar.into_inner()?).is_err(), "{name:?}");
        }
        Ok(())
    }

    #[test]
    fn controls_require_the_exact_unfiltered_file_receipt() -> Result<()> {
        use crate::{plan::Node, script};
        let file = "test/corpus.test.ts";
        let mut node = Node {
            cases: vec!["a.rs".into(), "b.rs".into()],
            controls: controls(),
            test_files: vec![file.into()],
            ..Default::default()
        };
        assert_eq!(node.controls.len(), 14);
        let mut log = format!("GROVE_TEST_BEGIN {file}\n{file}:\n");
        for name in node.cases.iter().chain(node.controls.iter()).rev() {
            log.push_str(&format!("(pass) {name} [1.20ms]\n"));
        }
        log.push_str(&format!(
            " 16 pass\n 0 fail\nRan 16 tests across 1 file. [201.20s]\nGROVE_TEST_END {file}\n"
        ));
        script::extract(&node, &log)?;
        for bad in [
            log.replace("a.rs", "b.rs"),
            log.replace("a.rs", "other.rs"),
            log.replace("a.rs", "a.rs unrelated.rs"),
            log.replace("a.rs ", "a.rs  "),
            log.replace("a.rs [1.20ms]", "a.rs [abc]"),
            log.replace(&node.controls[0], &node.controls[1]),
            log.replace(&node.controls[1], "new control"),
            log.replace(" 16 pass", " 15 pass"),
            log.replace(" 0 fail", " 0 fail\n 1 filtered out"),
            log.replace("(pass) a.rs", "(skip) a.rs"),
            log.replace("(pass) the corpus", "(todo) the corpus"),
            log.replace(" 16 pass", "(pass)\n 16 pass"),
        ] {
            assert!(script::extract(&node, &bad).is_err(), "{bad}");
        }
        node.controls.push("missing control".into());
        assert!(script::extract(&node, &log).is_err());
        Ok(())
    }

    #[test]
    fn archive_membership_requires_unique_regular_files() -> Result<()> {
        let mut pick = Selection::default();
        pick.case("sample.rs")?;
        for (kinds, ok) in [
            (vec![tar::EntryType::Regular], true),
            (vec![tar::EntryType::Regular; 2], false),
            (vec![tar::EntryType::Symlink], false),
            (vec![tar::EntryType::Directory], false),
            (vec![], false),
        ] {
            let mut tar = tar::Builder::new(Vec::new());
            for kind in kinds {
                let mut h = tar::Header::new_gnu();
                h.set_size(0);
                h.set_entry_type(kind);
                h.set_mode(0o644);
                tar.append_data(&mut h, "test/corpus/sample.rs", std::io::empty())?;
            }
            assert_eq!(pick.resolve(&tar.into_inner()?).is_ok(), ok);
        }
        Ok(())
    }

    #[test]
    fn membership_is_exact_even_when_the_worker_reports_success() {
        let expected = ["a.rs".to_owned(), "b.rs".to_owned()];
        let fixtures: Vec<(bool, String)> =
            serde_json::from_str(include_str!("../tests/corpus-receipts.json")).unwrap();
        for (valid, output) in fixtures {
            let log = format!("{output}\nVerified 2 corpus cases\n");
            assert_eq!(verify(&expected, &log).is_ok(), valid, "{log}");
        }
        let passes = "(pass) a.rs\n(pass) b.rs\n 0 fail\n";
        assert!(verify(&expected, passes).is_err());
        assert!(verify(&expected, &format!("{passes}Verified 3 corpus cases")).is_err());
    }

    #[test]
    fn every_case_once_without_double_sharding() -> Result<()> {
        let all: BTreeSet<_> = (0..17).map(|n| format!("test{n:02}.rs")).collect();
        for count in 1..=all.len() {
            let mut seen = BTreeSet::new();
            for index in 1..=count {
                let mut selected = Selection::default();
                selected.shard(&format!("{index}/{count}"))?;
                for (k, name) in selected.select(all.clone())?.into_iter().enumerate() {
                    assert_eq!(name, format!("test{:02}.rs", index - 1 + count * k));
                    assert!(seen.insert(name));
                }
            }
            assert_eq!(all, seen);
        }
        Ok(())
    }
    #[test]
    fn reject_ambiguous_or_empty_selection() -> Result<()> {
        let mut pick = Selection::default();
        assert!(pick.resolve(&[]).is_err());
        for bad in ["", "0/1", "2/1", "1/0", "2/3/4", "-1/2"] {
            assert!(pick.shard(bad).is_err());
        }
        for bad in [
            "",
            "../file.rs",
            "test/corpus/../file.rs",
            "/file.rs",
            "a.rs\nb.rs",
            "a.js",
            "a*.rs",
        ] {
            assert!(pick.case(bad).is_err());
        }
        pick.case("test/corpus/a.rs")?;
        assert!(pick.case("a.rs").is_err());
        assert!(pick.shard("1/2").is_err());
        assert!(pick.select(BTreeSet::new()).is_err());
        Ok(())
    }
}
