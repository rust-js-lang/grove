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
                anyhow::bail!("unknown corpus case {missing} at HEAD");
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

// Verify the transcript again at the coordinator so a success status
// cannot replace case membership evidence, including on a named worker.
pub fn verify(expected: &[String], log: &str) -> Result<()> {
    let mut names = Vec::new();
    for line in log.lines().filter_map(|s| s.strip_prefix("(pass) ")) {
        let name = line.split_whitespace().next().context("empty case name")?;
        validate(name)?;
        names.push(name);
    }
    names.sort_unstable();
    ensure!(
        names == expected,
        "corpus receipt differs from planned cases"
    );
    let summary = format!("Verified {} corpus cases", expected.len());
    ensure!(
        log.lines().any(|s| s.trim() == summary),
        "missing corpus summary"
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
        let complete = "(pass) b.rs [20ms]\n(pass) a.rs\nVerified 2 corpus cases\n";
        verify(&expected, complete).unwrap();
        for incomplete in [
            complete.replace("b.rs", "a.rs"),
            complete.replace("b.rs", "x.rs"),
            complete.replace("(pass) b", "(skip) b"),
            complete.replace("Verified 2", "Verified 1"),
            format!("{complete}(pass) c.rs\n"),
        ] {
            assert!(verify(&expected, &incomplete).is_err());
        }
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
