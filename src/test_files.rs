//! Explicit Rust.js Bun test files, always relative to the selected archive.
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeSet, path::Path};

#[derive(Default)]
pub struct Selection(BTreeSet<String>);

impl Selection {
    pub fn add(&mut self, arg: &str) -> Result<()> {
        let name = arg.strip_prefix("test/").unwrap_or(arg);
        ensure!(
            name.ends_with(".test.ts")
                && name
                    .as_bytes()
                    .first()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c)),
            "expected a top-level test/NAME.test.ts file"
        );
        ensure!(
            self.0.insert(format!("test/{name}")),
            "duplicate test file {arg}"
        );
        Ok(())
    }

    pub fn resolve(&self, archive: &[u8]) -> Result<Vec<String>> {
        ensure!(
            !self.0.is_empty(),
            "select at least one --file NAME.test.ts"
        );
        let mut found = BTreeSet::new();
        for entry in tar::Archive::new(archive).entries()? {
            let entry = entry?;
            let path = entry.path()?;
            if path.parent() != Some(Path::new("test")) {
                continue;
            }
            if let Some(file) = path.to_str()
                && self.0.contains(file)
            {
                ensure!(
                    entry.header().entry_type().is_file() && found.insert(file.to_owned()),
                    "expected one regular file for {file}"
                );
            }
        }
        if let Some(missing) = self.0.difference(&found).next() {
            anyhow::bail!("missing test file {missing} at selected revision");
        }
        Ok(found.into_iter().collect())
    }
}

// Check both the path and independent counts from each Bun process.
// Ignore unrelated workspace setup lines before the first file.
pub fn verify<'a>(files: &[String], log: &'a str) -> Result<Vec<&'a str>> {
    let mut titles = Vec::new();
    let mut lines = log
        .lines()
        .map(str::trim_start)
        .skip_while(|l| !l.starts_with("GROVE_TEST_"));
    for file in files {
        let begin = format!("GROVE_TEST_BEGIN {file}");
        ensure!(
            lines.next() == Some(&begin),
            "missing or out-of-order test file {file}"
        );
        let mut header = false;
        let mut passes = 0;
        let mut count = false;
        let mut zero_fail = false;
        let mut ran = false;
        loop {
            let line = lines.next().context("missing end of test file")?;
            if line.starts_with("GROVE_TEST_") {
                ensure!(
                    line == format!("GROVE_TEST_END {file}"),
                    "unexpected test marker"
                );
                break;
            }
            ensure!(
                !ran || line.is_empty(),
                "unexpected output after Bun summary"
            );
            if line.ends_with(".test.ts:") {
                ensure!(
                    !header && line.strip_suffix(':') == Some(file),
                    "unexpected suite {line}"
                );
                header = true;
            } else if let Some(title) = line.strip_prefix("(pass) ") {
                ensure!(
                    header && !count && !title.trim().is_empty(),
                    "invalid test result"
                );
                titles.push(crate::cases::title(title));
                passes += 1;
            } else if line.starts_with("(pass)") {
                anyhow::bail!("malformed passing result in {file}");
            } else if line.starts_with("Ran ") {
                let noun = if passes == 1 { "test" } else { "tests" };
                ensure!(
                    zero_fail
                        && !ran
                        && crate::cases::title(line)
                            == format!("Ran {passes} {noun} across 1 file."),
                    "inconsistent suite total for {file}"
                );
                ran = true;
            } else if line.starts_with('(')
                && ["(fail)", "(skip)", "(todo)", "(error)"]
                    .iter()
                    .any(|s| line.starts_with(s))
            {
                anyhow::bail!("non-passing result in {file}");
            } else if let Some((number, result)) = line.split_once(' ')
                && number.bytes().all(|b| b.is_ascii_digit())
            {
                match result.trim_start() {
                    "pass" => {
                        ensure!(
                            !count && passes > 0 && number == passes.to_string(),
                            "inconsistent pass count for {file}"
                        );
                        count = true;
                    }
                    "fail" => {
                        ensure!(
                            count && !zero_fail && number == "0",
                            "unexpected failure count for {file}"
                        );
                        zero_fail = true;
                    }
                    "skip" | "skipped" | "todo" | "filtered out" | "error" | "errors" => {
                        anyhow::bail!("incomplete test file {file}")
                    }
                    _ => {}
                }
            }
        }
        ensure!(ran, "incomplete results for {file}");
    }
    ensure!(
        lines.all(str::is_empty),
        "unexpected output after test files"
    );
    Ok(titles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_unsafe_duplicate_missing_or_indirect_files() -> Result<()> {
        for name in [
            "",
            "test/../f.test.ts",
            "./test/f.test.ts",
            "x/y.test.ts",
            "a.test.js",
            "-b.test.ts",
            "a*.test.ts",
            "a\nb.test.ts",
            "a'.test.ts",
        ] {
            assert!(Selection::default().add(name).is_err(), "{name:?}");
        }
        let mut files = Selection::default();
        files.add("test/a.test.ts")?;
        assert!(files.add("a.test.ts").is_err());
        for (entries, valid) in [
            (vec![], false),
            (vec![tar::EntryType::Symlink], false),
            (vec![tar::EntryType::Regular; 2], false),
            (vec![tar::EntryType::Regular], true),
        ] {
            let mut builder = tar::Builder::new(Vec::new());
            for entry in entries {
                let mut header = tar::Header::new_gnu();
                header.set_size(0);
                header.set_entry_type(entry);
                builder.append_data(&mut header, "test/a.test.ts", std::io::empty())?;
            }
            assert_eq!(files.resolve(&builder.into_inner()?).is_ok(), valid);
        }
        Ok(())
    }

    #[test]
    fn evidence_requires_each_named_file_and_consistent_bun_totals() {
        let files = ["test/a.test.ts".into(), "test/b.test.ts".into()];
        let a = "GROVE_TEST_BEGIN test/a.test.ts\nbun test v1.4.5\n\ntest/a.test.ts:\n(pass) one [2ms]\n 1 pass\n 0 fail\n 1 expect() calls\nRan 1 test across 1 file. [2.00ms]\nGROVE_TEST_END test/a.test.ts\n";
        let b = a
            .replace("a.test.ts", "b.test.ts")
            .replace(" 1 pass", "(pass) two\n 2 pass")
            .replace("Ran 1 test ", "Ran 2 tests ");
        let complete = format!("build complete\n{a}{b}");
        verify(&files, &complete).unwrap();
        for bad in [
            a.to_owned(),
            format!("{a}{a}"),
            format!("{b}{a}"),
            format!("{complete}{a}"),
            complete.replace("a.test.ts:", "a.test.ts unrelated.test.ts:"),
            complete.replace(" 0 fail", " 0 fail\n 1 fail"),
            complete.replace(" 0 fail", " 0 fail\n 1 filtered out"),
            complete.replace("(pass) two", "(skip) two"),
            complete.replace(" 1 pass", " 1 pass\n(todo) extra"),
            complete.replace(" 1 pass", " 1 pass\n(fail) extra"),
            complete.replace(" 1 pass", " 0 pass"),
            complete.replace(" 2 pass", " 1 pass"),
            complete.replace("Ran 1 test", "Ran 2 tests"),
            complete.replace("1 file.", "2 files."),
            complete.replace("GROVE_TEST_END test/b.test.ts", ""),
            format!("{complete}(fail) extra\n"),
        ] {
            assert!(verify(&files, &bad).is_err(), "{bad}");
        }
    }
}
