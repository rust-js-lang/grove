mod boot;
mod cases;
mod compiler;
mod coordinator;
#[cfg(test)]
mod hosted;
mod inputs;
mod inspect;
mod javascript;
mod link;
mod pair;
mod plan;
mod provision;
mod qualification;
mod remote;
mod report;
mod runner;
mod script;
mod source;
mod test_files;
mod transport;
mod wire;
use anyhow::{Context, Result, ensure};
use runner::Runner;
use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf, time::Duration};

fn home() -> Result<PathBuf> {
    Ok(match std::env::var_os("GROVE_HOME") {
        Some(p) => PathBuf::from(p),
        None => {
            PathBuf::from(std::env::var_os("HOME").context("missing HOME")?).join(".grove-local")
        }
    })
}

fn main() -> Result<()> {
    let result = cli();
    report::finish();
    result
}

fn take_sha(
    args: &mut std::iter::Peekable<impl Iterator<Item = String>>,
) -> Result<Option<String>> {
    args.next_if(|s| s == "--sha")
        .map(|_| args.next().context("missing commit after --sha"))
        .transpose()
}

fn cli() -> Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    let mut command = args.next().unwrap_or_default();
    if command == "__vm" {
        return runner::helper(
            args.next().context("missing parent")?.parse()?,
            args.next().as_deref() == Some("large"),
        );
    }
    if matches!(command.as_str(), "" | "--help" | "-h") {
        println!(
            "grove migrate inspect [--sha COMMIT]\ngrove dev | stage NAME | plan NAME | run NAME [--listen IP:PORT WORKER.der] | status [ID] | cancel ID | recover [--listen IP:PORT WORKER.der]\ngrove identity > PUBLIC.der | worker IP:PORT [COORDINATOR.der]\ngrove runner add NAME [--workspace] --listen IP:PORT | recover --runner NAME IP:PORT\ngrove qualify NAME [--workspace] --listen IP:PORT WORKER.der | runners | retire NAME\ngrove run PROFILE --runner NAME IP:PORT\ngrove run rust-js-tests --file NAME.test.ts ... [--runner NAME IP:PORT]\ngrove run rust-js-cases (--all | (--case NAME.rs ... | --shard INDEX/COUNT) [--with-controls]) [--parts N] [--runner NAME IP:PORT]\ngrove run rust-js-cases SELECTION --parts N [--local] --pool IP:PORT NAME...\ngrove run rust-js-shards [--local] --pool IP:PORT NAME...\nFor stage, plan and run, put [--sha COMMIT] immediately after NAME. Use a full local commit ID.\nUse rust-js for the built-in standalone Rust.js profile. Run from a trusted Git repository."
        );
        return Ok(());
    }
    if command == "migrate" {
        ensure!(
            args.next().as_deref() == Some("inspect"),
            "usage: grove migrate inspect [--sha COMMIT]"
        );
        let sha = take_sha(&mut args)?;
        ensure!(
            args.next().is_none(),
            "usage: grove migrate inspect [--sha COMMIT]"
        );
        runner::signals();
        return inspect::run(sha.as_deref());
    }
    if command == "pair" {
        let address = args
            .next()
            .context("missing coordinator address")?
            .parse()?;
        let name = args.next().context("missing worker name")?;
        let request = args.next().context("missing pairing request")?;
        let pin = args.next().context("missing coordinator pin")?;
        ensure!(args.next().is_none(), "unexpected argument");
        runner::signals();
        return pair::join(&home()?, address, name, request, pin);
    }
    let adding = command == "runner" && args.next_if(|v| v == "add").is_some();
    let qualify = if command == "qualify" || adding {
        command = "run".into();
        Some(args.next().context("missing worker name")?)
    } else {
        None
    };
    let workspace = qualify.is_some() && args.next_if(|arg| arg == "--workspace").is_some();
    let arg = if workspace {
        Some("rust-js-check".to_owned())
    } else if qualify.is_some() {
        Some("rust-js-compiler".to_string())
    } else {
        (command != "recover").then(|| args.next()).flatten()
    };
    // Resolve the embedded workflow once. A repository-local workflow
    // named "cases" must not gain admission to a named worker.
    let builtin = match arg.as_deref() {
        Some("rust-js") => Some("check"),
        Some("rust-js-shards") => Some("shards"),
        Some("rust-js-compiler") => Some("compiler"),
        Some("rust-js-types") => Some("types"),
        Some("rust-js-check") => Some("development"),
        Some("rust-js-cases") => Some("cases"),
        Some("rust-js-tests") => Some("tests"),
        _ => None,
    };
    let sha = if qualify.is_none() && matches!(command.as_str(), "run" | "stage" | "plan") {
        take_sha(&mut args)?
    } else {
        None
    };
    let mut tests = test_files::Selection::default();
    if matches!(command.as_str(), "run" | "plan") && builtin == Some("tests") {
        while args.next_if(|s| s == "--file").is_some() {
            tests.add(&args.next().context("missing test file")?)?;
        }
    }
    let mut cases = cases::Selection::default();
    let selecting_cases = matches!(command.as_str(), "run" | "plan") && builtin == Some("cases");
    let all_cases = selecting_cases && args.next_if(|s| s == "--all").is_some();
    if all_cases {
        cases.shard("1/1")?;
    } else if selecting_cases {
        while let Some(flag) = args.next_if(|s| matches!(s.as_str(), "--case" | "--shard")) {
            let value = args.next().context("missing selection")?;
            if flag == "--case" {
                cases.case(&value)?;
            } else {
                cases.shard(&value)?;
            }
        }
    }
    let controls =
        all_cases || (selecting_cases && args.next_if(|s| s == "--with-controls").is_some());
    let parts = if selecting_cases && args.next_if(|s| s == "--parts").is_some() {
        let n = args
            .next()
            .context("missing part count")?
            .parse::<usize>()?;
        ensure!((2..=4).contains(&n), "select two to four parts");
        n
    } else {
        1
    };
    let poolable = command == "run" && (builtin == Some("shards") || parts > 1);
    let mut named = None;
    let mut invitation = None;
    let mut pool = None;
    let with_local = poolable && args.next_if(|s| s == "--local").is_some();
    ensure!(
        !with_local || args.peek().is_some_and(|s| s == "--pool"),
        "--local requires --pool"
    );
    let listen = if matches!(command.as_str(), "run" | "recover") {
        match args.next().as_deref() {
            None => None,
            Some("--pool") if poolable => {
                let address = args.next().context("missing pool address")?.parse()?;
                let names: Vec<_> = args.by_ref().collect();
                let count = names.len() + usize::from(with_local);
                ensure!(
                    (2..=4).contains(&count),
                    "select two to four distinct runners"
                );
                ensure!(
                    parts == 1 || count == parts,
                    "select one runner per corpus part"
                );
                for name in &names {
                    qualification::valid_name(name)?;
                }
                pool = Some((address, names));
                None
            }
            Some("--runner") if qualify.is_none() => {
                named = Some((
                    args.next().context("missing worker name")?,
                    args.next().context("missing address")?.parse()?,
                ));
                None
            }
            Some("--listen") if adding => {
                invitation = Some(args.next().context("missing address")?.parse()?);
                None
            }
            Some("--listen") => Some((
                args.next().context("missing address")?.parse()?,
                PathBuf::from(args.next().context("missing worker certificate")?),
            )),
            _ => anyhow::bail!("expected --listen ADDRESS WORKER.der"),
        }
    } else {
        None
    };
    ensure!(
        qualify.is_none() || listen.is_some() || invitation.is_some(),
        "qualify requires --listen ADDRESS WORKER.der"
    );
    ensure!(
        command == "recover" || named.is_none() || builtin.is_some(),
        "named workers require a built-in Rust.js profile"
    );
    let peer = if command == "worker" {
        args.next().map(PathBuf::from)
    } else {
        None
    };
    ensure!(args.next().is_none(), "unexpected argument");
    let resolve = |slot: Option<&fs::File>| -> Result<_> {
        let name = builtin.or(arg.as_deref()).unwrap_or("check");
        let src = source::Source::capture(builtin.is_some(), slot, sha.as_deref())?;
        let mut graph = if selecting_cases {
            cases.plan(&src, controls, all_cases, parts)?
        } else {
            plan::compile(&src.files, name)?
        };
        if builtin == Some("tests") && command != "stage" {
            ensure!(
                graph.len() == 1 && graph[0].rust && graph[0].javascript,
                "invalid workspace selection plan"
            );
            graph[0].test_files = tests.resolve(&src.tar)?;
        }
        Ok((src, graph))
    };
    if command == "plan" {
        use std::io::Write;
        writeln!(
            std::io::stdout().lock(),
            "{}",
            serde_json::to_string_pretty(&resolve(None)?.1)?
        )?;
        return Ok(());
    }
    let provisioning = matches!(command.as_str(), "dev" | "stage");
    runner::signals();
    if provisioning && !provision::leader() {
        return provision::launch(std::env::args().skip(1));
    }
    let root = home()?;
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&root)?;
    let root = root.canonicalize()?;
    let db = coordinator::open(&root)?;
    qualification::init(&db)?;
    if command == "identity" && arg.is_none() {
        return link::export(&root);
    }
    if command == "worker" {
        let _slot = runner::lock(&root.join("slot.lock"))?;
        return link::worker(
            &root,
            arg.context("missing coordinator address")?.parse()?,
            match peer {
                Some(path) => link::peer(&path)?,
                None => pair::controller(&root)?,
            },
        );
    }
    match command.as_str() {
        "status" => return coordinator::status(&db, arg.map(|n| n.parse()).transpose()?),
        "cancel" => return coordinator::cancel(&db, arg.context("specify run ID")?.parse()?),
        "runners" if arg.is_none() => return qualification::list(&db, &link::build_digest()?),
        "retire" if arg.is_some() => {}
        "dev" | "recover" if arg.is_none() => {}
        "run" => {}
        "stage"
            if matches!(
                builtin,
                Some("compiler" | "types" | "development" | "cases" | "tests")
            ) => {}
        _ => anyhow::bail!("invalid invocation, see grove --help"),
    }
    let slot = runner::lock(&root.join("slot.lock"))?;
    let local = runner::Local {
        executable: std::env::current_exe()?,
        root: &root,
        inputs: inputs::Store::Disk(root.join("inputs")),
        id: coordinator::identity(&db)?,
    };
    coordinator::reconcile(&local, &db)?;
    if command == "retire" {
        return qualification::retire(&db, arg.as_ref().unwrap());
    }
    if command == "stage" {
        let (src, graph) = resolve(Some(&slot))?;
        return provision::with_workspace(&root, |tmp| {
            inputs::install(&root.join("inputs"), tmp)?;
            if graph.iter().any(|n| n.rust) {
                compiler::stage(&root, &src, tmp)?;
            }
            if graph.iter().any(|n| n.javascript) {
                let js = tmp.join("javascript");
                fs::create_dir(&js)?;
                javascript::stage(&root, &src, &js)?;
            }
            Ok(())
        });
    }
    if command == "run" {
        // Validate the operator's pin once under the slot. A valid request
        // supersedes the prior grant even if snapshot or staging checks fail.
        let requested = if let Some((addr, path)) = listen {
            let pin = link::external_peer(&root, &path)?;
            if let Some(ref name) = qualify {
                qualification::start(&db, name, &pin)?;
            } else {
                qualification::unmanaged(&db, &pin)?;
            }
            Some((addr, pin))
        } else {
            None
        };
        let (src, graph) = resolve(Some(&slot))?;
        let vendor = graph
            .iter()
            .any(|n| n.rust)
            .then(|| compiler::bundle(&root, &src))
            .transpose()?;
        let modules = graph
            .iter()
            .any(|n| n.javascript)
            .then(|| javascript::bundle(&root, &src))
            .transpose()?;
        let pack = matches!(builtin, Some("development" | "cases" | "tests"))
            .then(|| src.pack(&slot))
            .transpose()?;
        let qualification_inputs = if named.is_some() || qualify.is_some() || pool.is_some() {
            let build = link::build_digest()?;
            let env = vendor
                .as_deref()
                .map(|bytes| qualification::environment(&build, bytes));
            Some((build, env, modules.as_deref().map(inputs::digest)))
        } else {
            None
        };
        let bundles = runner::Bundles {
            vendor: vendor.as_deref(),
            modules: modules.as_deref(),
            git: pack.as_deref().map(|p| (src.revision.as_str(), p)),
        };
        if let Some((addr, names)) = pool {
            let corpus = parts > 1;
            ensure!(
                !corpus
                    || (graph.len() == parts
                        && bundles.git.is_some()
                        && vendor.is_some()
                        && modules.is_some()),
                "incomplete corpus inputs"
            );
            ensure!(
                graph.iter().all(|n| n.bun
                    && n.rust == corpus
                    && n.javascript == corpus
                    && (!corpus || !n.cases.is_empty())
                    && n.needs.is_empty()
                    && n.outputs.is_empty()
                    && !n.barrier()),
                "pool needs independent jobs with matching tools"
            );
            ensure!(
                !with_local || local.supports(true, corpus, corpus),
                "stage the profile for local inputs"
            );
            let (build, environment, js) = qualification_inputs
                .as_ref()
                .context("missing build identity")?;
            let pins = names
                .iter()
                .map(|name| {
                    qualification::select(&db, name, build, environment.as_deref(), js.as_deref())
                })
                .collect::<Result<Vec<_>>>()?;
            let remotes = link::pool(&root, addr, pins, &graph)?;
            let outcome = (|| -> Result<()> {
                let mut workers: Vec<&dyn Runner> = Vec::new();
                if with_local {
                    workers.push(&local);
                }
                for worker in &remotes {
                    coordinator::reconcile(worker, &db)?;
                    workers.push(worker);
                }
                coordinator::run(&workers, &db, &src, &graph, bundles)?;
                Ok(())
            })();
            for worker in &remotes {
                let _ = worker.close();
            }
            return outcome;
        }
        let remote = if let Some(addr) = invitation {
            Some(pair::add(
                &root,
                &db,
                qualify.as_deref().context("missing name")?,
                addr,
                &graph,
            )?)
        } else if let Some((addr, pin)) = requested {
            Some(link::listen(&root, addr, pin, Some(&graph))?)
        } else if let Some((name, addr)) = named {
            let (build, environment, js) = qualification_inputs
                .as_ref()
                .context("missing build identity")?;
            let pin =
                qualification::select(&db, &name, build, environment.as_deref(), js.as_deref())?;
            Some(link::listen(&root, addr, pin, Some(&graph))?)
        } else {
            None
        };
        let selected: &dyn Runner = if let Some(ref target) = remote {
            coordinator::reconcile(target, &db)?;
            target
        } else {
            &local
        };
        let result = (|| -> Result<_> {
            // For a workspace grant, prove the compiler first on the same
            // authenticated session and source, with its own guest and lease.
            let compiler_proof = if workspace {
                let compiler = plan::compile(&src.files, "compiler")?;
                let run = coordinator::run(
                    &[selected],
                    &db,
                    &src,
                    &compiler,
                    runner::Bundles {
                        vendor: vendor.as_deref(),
                        ..Default::default()
                    },
                )?;
                qualification::check_compiler(&db, selected.id(), run)?;
                Some(run)
            } else {
                None
            };
            let run = coordinator::run(&[selected], &db, &src, &graph, bundles)?;
            Ok((compiler_proof, run))
        })();
        if let Some(ref target) = remote {
            let _ = target.close();
        }
        let (compiler_proof, run) = result?;
        if let Some(name) = qualify {
            let (build, environment, js) =
                qualification_inputs.context("missing build identity")?;
            qualification::grant(
                &db,
                &name,
                selected.id(),
                compiler_proof.unwrap_or(run),
                js.as_deref().map(|digest| (run, digest)),
                &build,
                environment
                    .as_deref()
                    .context("missing qualification inputs")?,
            )?;
        }
        return Ok(());
    }
    if command == "recover" {
        let recovery = match (named, listen) {
            (Some((name, addr)), _) => Some((addr, qualification::certificate(&db, &name)?)),
            (_, Some((addr, path))) => Some((addr, link::peer(&path)?)),
            _ => None,
        };
        if let Some((addr, pin)) = recovery {
            let target = link::listen(&root, addr, pin, None)?;
            coordinator::reconcile(&target, &db)?;
            target.close()?;
        }
        let unresolved: i64 =
            db.query_row("SELECT COUNT(*) FROM attempts WHERE clean=0", [], |row| {
                row.get(0)
            })?;
        ensure!(
            unresolved == 0,
            "remote teardown pending, reconnect the assigned runner"
        );
        println!("cleanup=verified");
        return Ok(());
    }
    provision::with_workspace(&root, |tmp| inputs::install(&root.join("inputs"), tmp))?;
    let proof = local.dispatch(
        runner::Attempt {
            id: "qualification",
            progress: &|_| {},
            source: &[0; 1024],
            script: "/grove-bun --version",
            bun: true,
            bundles: Default::default(),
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
