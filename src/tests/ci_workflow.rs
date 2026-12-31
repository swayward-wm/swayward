//! Guards the `randomized-tests` CI job against silently losing coverage.
//!
//! That job no longer re-runs the whole suite in `--release`; it names the
//! randomized and `RUN_SLOW_TESTS`-gated tests explicitly. An explicit list
//! goes stale the moment someone adds a `proptest!` block or a slow gate, and
//! the failure mode is invisible: CI stays green while the new test never gets
//! a deep run. So derive the expected list from the sources and compare.
//!
//! The comparison is on fully qualified test paths, the same strings the job
//! passes to `cargo test -- --exact`, across every crate in the workspace and
//! every test target in them (lib, bins, `tests/*.rs`). A randomized test that
//! lands in a crate or target the job does not even build is a miss the job
//! cannot report, so it is called out separately.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const WORKFLOW: &str = include_str!("../../.github/workflows/ci.yml");

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// A cargo test target: one test binary, and the flags that select it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Target {
    /// What `-p` has to name.
    package: String,
    /// What selects the target: `--lib`, `--bin <name>`, `--test <name>`.
    selector: String,
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "-p {} {}", self.package, self.selector)
    }
}

/// Every workspace crate, as `(package name, directory)`.
fn packages() -> Vec<(String, PathBuf)> {
    let root = root();
    let mut packages = vec![("swayward".to_owned(), root.clone())];
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let (_, rest) = manifest.split_once("members = [").unwrap();
    let (members, _) = rest.split_once(']').unwrap();
    for member in members.lines() {
        let member = member.trim().trim_end_matches(',').trim_matches('"');
        if member.is_empty() {
            continue;
        }
        packages.push((member.to_owned(), root.join(member)));
    }
    assert!(
        packages.len() >= 4,
        "only found {packages:?} in the workspace; the manifest scan is broken"
    );
    packages
}

/// Every `.rs` file under `dir`, recursively.
fn rs_files(dir: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, into: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, into);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                into.push(path);
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, &mut files);
    files.sort();
    files
}

/// Every test target in the workspace, as `(target, root file, member files)`.
///
/// Targets follow cargo's layout conventions: `src/lib.rs` plus everything else
/// under `src/` is the lib, `src/main.rs` and `src/bin/*.rs` are bins, and each
/// `tests/*.rs` is its own integration target.
fn targets() -> Vec<(Target, PathBuf, Vec<PathBuf>)> {
    let mut targets = Vec::new();
    for (package, dir) in packages() {
        let src = dir.join("src");
        let main = src.join("main.rs");
        let bin_dir = src.join("bin");

        let mut bins = Vec::new();
        if main.is_file() {
            bins.push((package.clone(), main.clone()));
        }
        for file in rs_files(&bin_dir) {
            let name = file.file_stem().unwrap().to_string_lossy().into_owned();
            bins.push((name, file));
        }

        let lib = src.join("lib.rs");
        if lib.is_file() {
            // Everything under src/ that is not a bin belongs to the lib.
            let files = rs_files(&src)
                .into_iter()
                .filter(|file| *file != main && !file.starts_with(&bin_dir))
                .collect();
            targets.push((
                Target {
                    package: package.clone(),
                    selector: "--lib".to_owned(),
                },
                lib,
                files,
            ));
        }

        for (name, file) in bins {
            targets.push((
                Target {
                    package: package.clone(),
                    selector: format!("--bin {name}"),
                },
                file.clone(),
                target_files(&file),
            ));
        }

        for file in rs_files(&dir.join("tests")) {
            // Only the top level of tests/ declares targets; tests/foo/ holds
            // the submodules of tests/foo.rs.
            if file.parent() != Some(dir.join("tests").as_path()) {
                continue;
            }
            let name = file.file_stem().unwrap().to_string_lossy().into_owned();
            targets.push((
                Target {
                    package: package.clone(),
                    selector: format!("--test {name}"),
                },
                file.clone(),
                target_files(&file),
            ));
        }
    }
    targets
}

/// A non-lib target's root file, its named submodule directory, and any sibling
/// `mod foo;` files/directories declared directly in the root file (such as
/// `tests/review_target.rs` declaring `mod review_helper;` in `tests/review_helper/mod.rs`).
fn target_files(root_file: &Path) -> Vec<PathBuf> {
    let mut files = vec![root_file.to_owned()];
    files.extend(rs_files(&root_file.with_extension("")));
    if let (Some(parent), Ok(text)) = (root_file.parent(), std::fs::read_to_string(root_file)) {
        for line in text.lines() {
            let trimmed = line.trim();
            let Some(rest) = ["mod ", "pub mod ", "pub(crate) mod ", "pub(super) mod "]
                .iter()
                .find_map(|prefix| trimmed.strip_prefix(prefix))
            else {
                continue;
            };
            let Some(name) = rest.strip_suffix(';').map(str::trim) else {
                continue;
            };
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                continue;
            }
            let sibling_file = parent.join(format!("{name}.rs"));
            if sibling_file.is_file() && !files.contains(&sibling_file) {
                files.push(sibling_file);
            }
            let sibling_dir = parent.join(name);
            if sibling_dir.is_dir() {
                for f in rs_files(&sibling_dir) {
                    if !files.contains(&f) {
                        files.push(f);
                    }
                }
            }
        }
    }
    files
}

/// The `a::b` module path of `file` inside the target rooted at `root_file`.
fn module_path(file: &Path, root_file: &Path) -> String {
    if file == root_file {
        return String::new();
    }
    let stem = root_file
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    // lib.rs/main.rs/mod.rs own the directory they sit in; any other root file
    // owns the directory named after it, or its parent directory for sibling
    // `mod helper;` files/directories.
    let named_base = root_file.with_extension("");
    let parent_base = root_file.parent().unwrap().to_owned();
    let relative = if ["lib", "main", "mod"].contains(&stem.as_str()) {
        file.strip_prefix(&parent_base)
    } else {
        file.strip_prefix(&named_base)
            .or_else(|_| file.strip_prefix(&parent_base))
    }
    .unwrap_or_else(|_| {
        panic!("{} is not under {}", file.display(), root_file.display());
    });
    let mut parts = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let last = parts.pop().unwrap();
    let last = last.strip_suffix(".rs").unwrap();
    if last != "mod" {
        parts.push(last.to_owned());
    }
    parts.join("::")
}

/// `(name, declaration_line, end_of_body_line)` for every `#[test]` fn.
fn test_fns(lines: &[&str]) -> Vec<(String, usize, usize)> {
    let mut found: Vec<(String, usize)> = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        if line.trim() != "#[test]" {
            continue;
        }
        if let Some((at, name)) = lines[at..].iter().enumerate().find_map(|(offset, line)| {
            let line = line.trim();
            ["fn ", "pub(super) fn ", "pub(crate) fn ", "pub fn "]
                .iter()
                .find_map(|prefix| line.strip_prefix(prefix))
                .map(|rest| {
                    (
                        at + offset,
                        rest.split('(').next().unwrap().trim().to_owned(),
                    )
                })
        }) {
            found.push((name, at));
        }
    }
    (0..found.len())
        .map(|index| {
            let end = found
                .get(index + 1)
                .map_or(lines.len(), |(_, start)| *start);
            (found[index].0.clone(), found[index].1, end)
        })
        .collect()
}

/// Line ranges of the blocks opened by lines matching `opens`, by brace
/// counting, as `(label, first_line, last_line)`.
fn blocks(lines: &[&str], opens: impl Fn(&str) -> Option<String>) -> Vec<(String, usize, usize)> {
    let mut found = Vec::new();
    for (start, line) in lines.iter().enumerate() {
        let Some(label) = opens(line) else {
            continue;
        };
        let mut depth = 0i32;
        for (at, line) in lines[start..].iter().enumerate() {
            depth += line.matches('{').count() as i32;
            depth -= line.matches('}').count() as i32;
            if depth <= 0 {
                found.push((label, start, start + at));
                break;
            }
        }
    }
    found
}

/// Line ranges covered by `proptest! { ... }` blocks.
fn proptest_blocks(lines: &[&str]) -> Vec<(String, usize, usize)> {
    blocks(lines, |line| {
        line.contains("proptest! {")
            .then(|| String::from("proptest"))
    })
}

/// Line ranges and names of inline `mod name { ... }` blocks.
fn inline_modules(lines: &[&str]) -> Vec<(String, usize, usize)> {
    blocks(lines, |line| {
        let mut line = line.trim();
        for prefix in ["pub(crate) ", "pub(super) ", "pub(self) ", "pub "] {
            line = line.strip_prefix(prefix).unwrap_or(line);
        }
        let rest = line.strip_prefix("mod ")?;
        let (name, rest) = rest.split_once('{')?;
        rest.trim().is_empty().then(|| name.trim().to_owned())
    })
}

/// The fully qualified paths of the randomized and slow tests in one file.
///
/// Randomized means a `#[test]` inside a `proptest!` block; slow means its body
/// reads `RUN_SLOW_TESTS`.
fn randomized_tests_in(text: &str, module: &str) -> Vec<String> {
    let lines = text.lines().collect::<Vec<_>>();
    let proptests = proptest_blocks(&lines);
    let modules = inline_modules(&lines);
    let mut found = Vec::new();
    for (name, start, end) in test_fns(&lines) {
        let in_proptest = proptests
            .iter()
            .any(|(_, open, close)| *open < start && start < *close);
        let slow_gated = (start..end).any(|at| {
            lines[at].contains("RUN_SLOW_TESTS")
                && !lines[at].trim_start().starts_with("//")
                // A `proptest_config` gate belongs to its own block, not to
                // whichever plain test happens to sit above it.
                && !proptests.iter().any(|(_, open, close)| *open <= at && at <= *close)
        });
        if !(in_proptest || slow_gated) {
            continue;
        }
        let mut path = module
            .split("::")
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        path.extend(
            modules
                .iter()
                .filter(|(_, open, close)| *open < start && start < *close)
                .map(|(name, _, _)| name.clone()),
        );
        path.push(name);
        found.push(path.join("::"));
    }
    found
}

/// Every randomized or slow test in the workspace, by the target it lives in.
fn randomized_tests() -> BTreeMap<Target, BTreeSet<String>> {
    let mut found = BTreeMap::<Target, BTreeSet<String>>::new();
    for (target, root_file, files) in targets() {
        for file in files {
            // This file quotes both markers in prose and in assertions.
            if file.ends_with("tests/ci_workflow.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&file).unwrap();
            let module = module_path(&file, &root_file);
            let tests = randomized_tests_in(&text, &module);
            if !tests.is_empty() {
                found.entry(target.clone()).or_default().extend(tests);
            }
        }
    }
    found
}

/// The `randomized-tests` job's cargo invocation: what it builds, and the
/// `--exact` test paths it passes, in order and with duplicates kept.
fn workflow_invocation() -> (Target, Vec<String>) {
    let line = WORKFLOW
        .lines()
        .position(|line| {
            let line = line.trim();
            line.starts_with("cargo test") && line.contains("--exact")
        })
        .expect("randomized-tests runs an --exact filter list");
    let lines = WORKFLOW.lines().collect::<Vec<_>>();

    let command = lines[line].trim().trim_end_matches('\\');
    let words = command.split_whitespace().collect::<Vec<_>>();
    let sep = words.iter().position(|word| *word == "--").unwrap();
    let before_args = &words[..sep];
    let mut after_args: Vec<String> = words[sep + 1..].iter().map(|s| (*s).to_owned()).collect();

    let package = before_args
        .iter()
        .position(|word| *word == "-p" || *word == "--package")
        .map(|at| before_args[at + 1].to_owned())
        .expect("the job must name the package it tests");
    let selector = before_args
        .iter()
        .position(|word| ["--lib", "--bins", "--tests", "--bin", "--test"].contains(word))
        .map(|at| match before_args[at] {
            "--bin" | "--test" => format!("{} {}", before_args[at], before_args[at + 1]),
            other => other.to_owned(),
        })
        .expect("the job must name the target it tests");

    // Collect every token after `--` across shell continuation lines.
    let mut continues = lines[line].trim_end().ends_with('\\');
    for line in &lines[line + 1..] {
        if !continues {
            break;
        }
        let raw = line.trim_end();
        continues = raw.ends_with('\\');
        let chunk = raw.trim().trim_end_matches('\\').trim();
        if chunk.is_empty() {
            break;
        }
        after_args.extend(chunk.split_whitespace().map(str::to_owned));
    }

    let mut filters = Vec::new();
    for token in after_args {
        if token == "--exact" || token == "--nocapture" {
            continue;
        }
        assert!(
            !token.starts_with('-'),
            "unexpected libtest flag `{token}` in randomized-tests invocation \
             (flags like --skip or --ignored can silently suppress listed filters)"
        );
        filters.push(token);
    }

    (Target { package, selector }, filters)
}

#[test]
fn randomized_test_job_names_every_proptest_and_slow_test() {
    let (job, filters) = workflow_invocation();
    assert!(!filters.is_empty(), "no filters parsed out of ci.yml");

    let mut duplicates = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for filter in &filters {
        if !seen.insert(filter.clone()) {
            duplicates.insert(filter.clone());
        }
    }
    assert!(
        duplicates.is_empty(),
        "the randomized-tests job lists these --exact filters more than once, \
         which hides a deleted one: {duplicates:?}"
    );

    let found = randomized_tests();
    let total = found.values().map(BTreeSet::len).sum::<usize>();
    assert!(
        total >= 10,
        "source scan found only {found:?}; the scan itself is broken"
    );

    let unreachable = found
        .iter()
        .filter(|(target, _)| **target != job)
        .map(|(target, tests)| format!("{target}: {tests:?}"))
        .collect::<Vec<_>>();
    assert!(
        unreachable.is_empty(),
        "the randomized-tests job only runs `{job}`, so these randomized/slow \
         tests get no deep run at all; add their target to the job in \
         .github/workflows/ci.yml: {unreachable:?}"
    );

    let expected = found.get(&job).cloned().unwrap_or_default();

    let missing = expected.difference(&seen).collect::<Vec<_>>();
    assert!(
        missing.is_empty(),
        "these randomized/slow tests are not in the randomized-tests job in \
         .github/workflows/ci.yml, so they never get a deep run: {missing:?}"
    );

    let stale = seen.difference(&expected).collect::<Vec<_>>();
    assert!(
        stale.is_empty(),
        "the randomized-tests job filters on tests that do not exist, or are \
         no longer randomized or slow-gated: {stale:?}"
    );
}

/// Pushes and pull requests must not pay for a 200000-case sweep, and the
/// schedule/dispatch runs must still get one.
#[test]
fn randomized_test_job_keeps_deep_fuzzing_on_a_schedule() {
    assert!(
        WORKFLOW.contains("cases=4096"),
        "pull requests must run a reduced proptest budget"
    );
    assert!(
        WORKFLOW.contains("cases=200000"),
        "deep fuzzing must survive somewhere"
    );
    assert!(
        WORKFLOW.contains("github.event_name == 'schedule'")
            && WORKFLOW.contains("github.event_name == 'workflow_dispatch'"),
        "deep fuzzing must be reachable from the schedule and by hand"
    );
    assert!(
        WORKFLOW.contains("  schedule:"),
        "the workflow needs a schedule trigger for the deep run"
    );
    for key in [
        "PROPTEST_CASES",
        "PROPTEST_MAX_LOCAL_REJECTS",
        "PROPTEST_MAX_GLOBAL_REJECTS",
        "PROPTEST_MAX_SHRINK_ITERS",
    ] {
        assert!(
            WORKFLOW.contains(&format!("{key}=$cases")),
            "{key} must follow the same budget"
        );
    }
}

/// The scanner is the only thing standing between a new proptest and a job that
/// never runs it, so pin its parsing on hand-written sources.
#[test]
fn the_source_scan_finds_tests_through_modules_and_blocks() {
    let source = r#"
mod outer {
    pub mod inner {
        proptest! {
            #[test]
            fn randomized(x in 0u8..) { let _ = x; }
        }

        #[test]
        fn plain() {}
    }

    #[test]
    fn slow() {
        if std::env::var_os("RUN_SLOW_TESTS").is_none() {
            return;
        }
    }

    #[test]
    fn commented() {
        // RUN_SLOW_TESTS is only mentioned here.
    }
}

#[test]
fn at_the_root() {
    let _ = "RUN_SLOW_TESTS";
}
"#;
    assert_eq!(
        randomized_tests_in(source, "a::b"),
        [
            "a::b::outer::inner::randomized",
            "a::b::outer::slow",
            "a::b::at_the_root",
        ]
    );
    assert_eq!(
        randomized_tests_in(source, ""),
        ["outer::inner::randomized", "outer::slow", "at_the_root"]
    );
}

#[test]
fn module_paths_follow_cargos_layout() {
    let lib = root().join("src/lib.rs");
    assert_eq!(module_path(&lib, &lib), "");
    assert_eq!(
        module_path(&root().join("src/utils/region.rs"), &lib),
        "utils::region"
    );
    assert_eq!(
        module_path(&root().join("src/layout/mod.rs"), &lib),
        "layout"
    );
    assert_eq!(
        module_path(
            &root().join("src/layout/tiling_tree/tests/properties.rs"),
            &lib
        ),
        "layout::tiling_tree::tests::properties"
    );

    let integration = root().join("swayward-config/tests/translator.rs");
    assert_eq!(module_path(&integration, &integration), "");
    assert_eq!(
        module_path(
            &root().join("swayward-config/tests/translator/rows.rs"),
            &integration
        ),
        "rows"
    );
}
