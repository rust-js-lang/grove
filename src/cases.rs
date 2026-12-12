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
                || path.extension().is_none_or(|s| s != "rs")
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
