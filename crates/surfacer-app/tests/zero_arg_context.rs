//! What a bare `surfacer` does, run as the real binary.
//!
//! The unit tests in `cli.rs` cover which context is detected. These cover what
//! the command actually does about it, which is the half that carries the
//! restriction: a zero-argument invocation must never write to the user's
//! machine. `install` creates `~/.surfacer`, compiles a binary, and puts it on
//! the PATH, and none of that may happen because someone typed one word.

use std::path::PathBuf;
use std::process::{Command, Output};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_surfacer")
}

fn example_ir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/news-ycombinator-com.surfacer.json")
}

/// A scratch directory plus a private HOME, so a test never reads or writes the
/// real `~/.surfacer`. Pointing HOME at the scratch dir is what makes the
/// "wrote nothing" assertion meaningful: if the command did write, it would
/// land here where the test can see it.
fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("surfacer-zero-arg-it-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn run_in(dir: &PathBuf, home: &PathBuf) -> Output {
    Command::new(bin())
        .current_dir(dir)
        .env("HOME", home)
        .env("NO_COLOR", "1")
        .output()
        .expect("the binary under test must run")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

#[test]
fn zero_arg_with_one_descriptor_lints_it_and_names_the_next_command() {
    let dir = scratch("one");
    let home = scratch("one-home");
    std::fs::copy(example_ir(), dir.join("news.surfacer.json")).expect("copy IR");

    let out = run_in(&dir, &home);
    assert!(out.status.success(), "a bare invocation must succeed");

    // Stdout is a pipe here, so the result is data.
    let parsed: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("piped zero-arg must emit JSON");
    assert_eq!(parsed["context"], "descriptor");
    assert!(
        parsed["next"].as_str().unwrap_or_default().contains("lint"),
        "the next command must be the read-only one, got {:?}",
        parsed["next"]
    );
}

/// The restriction, stated as a test: a bare invocation writes nothing.
///
/// This is the rule that separates this design from `vercel`, whose zero-arg
/// deploys. Linting is read-only; installing is not, so the install is printed
/// and never run.
#[test]
fn zero_arg_installs_nothing() {
    let dir = scratch("no-write");
    let home = scratch("no-write-home");
    std::fs::copy(example_ir(), dir.join("news.surfacer.json")).expect("copy IR");

    let before = home.join(".surfacer").exists();
    let out = run_in(&dir, &home);
    assert!(out.status.success());

    assert!(!before, "precondition: no surfacer home before the run");
    assert!(
        !home.join(".surfacer").exists(),
        "a bare invocation must not create ~/.surfacer"
    );
    assert!(
        !home.join(".local/bin").exists(),
        "a bare invocation must not place a binary on the PATH"
    );

    // And it must not have written anything into the working directory either,
    // beyond the descriptor the test put there.
    let entries: Vec<_> = std::fs::read_dir(&dir)
        .expect("read scratch")
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(entries.len(), 1, "the working directory must be untouched, got {entries:?}");
}

#[test]
fn zero_arg_with_several_descriptors_asks_which() {
    let dir = scratch("many");
    let home = scratch("many-home");
    std::fs::copy(example_ir(), dir.join("a.surfacer.json")).expect("copy a");
    std::fs::copy(example_ir(), dir.join("b.surfacer.json")).expect("copy b");

    let out = run_in(&dir, &home);
    assert!(out.status.success());

    let parsed: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("piped zero-arg must emit JSON");
    assert_eq!(parsed["context"], "descriptors");
    assert_eq!(
        parsed["descriptors"].as_array().expect("descriptors array").len(),
        2,
        "both descriptors must be listed rather than one chosen"
    );
}

#[test]
fn zero_arg_in_an_empty_directory_says_how_to_get_an_ir() {
    let dir = scratch("empty");
    let home = scratch("empty-home");

    let out = run_in(&dir, &home);
    assert!(out.status.success(), "having nothing to do is not a failure");

    let parsed: serde_json::Value =
        serde_json::from_str(&stdout(&out)).expect("piped zero-arg must emit JSON");
    assert_eq!(parsed["context"], "empty");
    assert!(
        parsed["next"].as_str().unwrap_or_default().contains("skills"),
        "the empty state must point at the manual, got {:?}",
        parsed["next"]
    );
}

/// Rule carried over from `agent_first_rules`: narration never reaches stdout.
///
/// A bare invocation is the newest place narration was added, so it is the
/// likeliest place for that rule to break.
#[test]
fn zero_arg_keeps_narration_off_stdout() {
    let dir = scratch("pipe");
    let home = scratch("pipe-home");
    std::fs::copy(example_ir(), dir.join("news.surfacer.json")).expect("copy IR");

    let out = run_in(&dir, &home);
    let text = stdout(&out);
    assert!(
        serde_json::from_str::<serde_json::Value>(&text).is_ok(),
        "stdout must parse as one JSON document, got: {text}"
    );
    for narration in ["Install it as a command", "Valid IR", "✓"] {
        assert!(
            !text.contains(narration),
            "narration `{narration}` leaked into stdout: {text}"
        );
    }
}

/// Every command carries a description, so `--help` is not a list of bare
/// verbs. This was the measured state before: 7 of 9 listed empty.
#[test]
fn help_describes_every_command() {
    let out = Command::new(bin())
        .arg("--help")
        .env("NO_COLOR", "1")
        .output()
        .expect("run help");
    let text = String::from_utf8_lossy(&out.stdout).to_string();

    for command in [
        "emit", "install", "lint", "exec", "auth", "check", "shell", "skills", "schema",
    ] {
        let line = text
            .lines()
            .find(|l| l.trim_start().starts_with(command))
            .unwrap_or_else(|| panic!("`{command}` must appear in help:\n{text}"));
        let description = line.trim_start().trim_start_matches(command).trim();
        assert!(
            !description.is_empty(),
            "`{command}` is listed with no description: {line:?}"
        );
    }
}

/// A drift report that cannot name the version that produced it is not a
/// report anyone can act on: the first question about any surfacer output is
/// which binary emitted it. `--version` is also the one flag every install
/// script and bug template calls before anything else.
#[test]
fn the_binary_reports_its_own_version() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_surfacer"))
        .arg("--version")
        .output()
        .expect("surfacer binary runs");

    assert!(
        output.status.success(),
        "--version must succeed, got {:?}",
        output.status.code()
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(env!("CARGO_PKG_VERSION")),
        "--version must print the crate version, got: {stdout}"
    );
}

/// `--help` and `schema` describe the same binary to two different readers, so
/// a command missing from one is a surface an agent cannot discover. `diff`
/// shipped in help before it shipped in schema, which is exactly the drift this
/// guards.
#[test]
fn schema_lists_every_command_help_lists() {
    let bin = env!("CARGO_BIN_EXE_surfacer");

    let help = String::from_utf8_lossy(
        &std::process::Command::new(bin)
            .arg("--help")
            .output()
            .expect("surfacer runs")
            .stdout,
    )
    .to_string();

    let schema_out = std::process::Command::new(bin)
        .arg("schema")
        .output()
        .expect("surfacer runs");
    let schema: serde_json::Value =
        serde_json::from_slice(&schema_out.stdout).expect("schema emits JSON");

    let listed: Vec<String> = schema["commands"]
        .as_array()
        .expect("schema carries a commands array")
        .iter()
        .filter_map(|c| c["name"].as_str().map(str::to_string))
        .collect();

    // `help` is clap's own entry and has nothing to introspect, so it is the
    // one command schema is not expected to carry.
    for command in help
        .lines()
        .skip_while(|l| !l.starts_with("Commands:"))
        .skip(1)
        .take_while(|l| !l.trim().is_empty())
        .filter_map(|l| l.split_whitespace().next())
        .filter(|c| *c != "help")
    {
        assert!(
            listed.iter().any(|c| c == command),
            "`{command}` is in --help but not in `schema`: an agent reading the \
             surface as data would never find it. Listed: {listed:?}"
        );
    }
}
