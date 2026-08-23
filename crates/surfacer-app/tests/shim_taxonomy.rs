//! The shim's exit codes and `schema`, verified through the compiled binary.
//!
//! The shim delegates both to `surfacer exec` rather than implementing them,
//! because both answers require the descriptor and the shim holds only a site
//! name. That makes these tests the proof of the delegation: they run the shim
//! and assert what `exec` decided, so a change to either side that breaks the
//! agreement fails here.
//!
//! The taxonomy matches the emitted TypeScript CLI (`runtime/ts/params.ts`
//! defines EX_USAGE as 64, and `ts_cli.rs` returns 127 for an unknown command).
//! One surface, two interfaces, one set of codes.

use std::path::PathBuf;
use std::process::{Command, Output};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_surfacer")
}

fn example_ir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/news-ycombinator-com.surfacer.json")
}

/// Install the example IR under a private HOME and return that HOME.
///
/// A private HOME keeps the test off the developer's real `~/.surfacer`, which
/// otherwise would be mutated by running the suite.
fn install_example(tag: &str) -> Option<PathBuf> {
    // The install compiles the shim with rustc. Without a toolchain there is
    // nothing to test, and skipping is honest where a fabricated pass is not.
    if Command::new("rustc").arg("--version").output().is_err() {
        return None;
    }

    let home = std::env::temp_dir().join(format!("surfacer-shim-home-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("home dir");

    let dest = home.join("bin");
    let out = Command::new(bin())
        .args(["install", example_ir().to_str().unwrap(), "--dest"])
        .arg(&dest)
        .env("HOME", &home)
        .env("NO_COLOR", "1")
        .output()
        .expect("install must run");
    assert!(
        out.status.success(),
        "install failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(home)
}

fn run_shim(home: &PathBuf, args: &[&str]) -> Output {
    let shim = home.join("bin").join("news-ycombinator-com");
    Command::new(&shim)
        .args(args)
        .env("HOME", home)
        .env("NO_COLOR", "1")
        // The shim shells to `surfacer` by name, so the binary under test has
        // to be the one it finds rather than whatever is installed globally.
        .env(
            "PATH",
            format!(
                "{}:{}",
                PathBuf::from(bin()).parent().unwrap().display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .output()
        .expect("shim must run")
}

#[test]
fn shim_answers_schema_with_the_same_shape_as_the_ts_cli() {
    let Some(home) = install_example("schema") else {
        return;
    };

    let out = run_shim(&home, &["schema"]);
    assert!(
        out.status.success(),
        "schema must exit zero: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout)
        .expect("schema must emit one JSON document on stdout");

    assert_eq!(parsed["name"], "news-ycombinator-com");
    assert!(
        parsed["version"].is_string(),
        "a caller detects a regenerated contract by version"
    );
    assert!(parsed["description"].is_string());

    let commands = parsed["commands"].as_array().expect("commands array");
    assert!(!commands.is_empty(), "the surface must list its operations");
    for command in commands {
        assert!(command["name"].is_string(), "every command needs a name");
        assert!(
            command["params"].is_array(),
            "every command reports its params, even when empty"
        );
    }

    // The taxonomy is part of the surface, so an agent learns it as data
    // instead of discovering it by failing.
    assert_eq!(parsed["exitCodes"]["127"], "unknown command");
    assert!(
        parsed["exitCodes"]["64"]
            .as_str()
            .unwrap_or_default()
            .contains("EX_USAGE")
    );
}

#[test]
fn an_unknown_command_through_the_shim_exits_127() {
    let Some(home) = install_example("unknown") else {
        return;
    };

    let out = run_shim(&home, &["definitely-not-a-command"]);
    assert_eq!(
        out.status.code(),
        Some(127),
        "an unknown command is 127, the same code the ts-cli returns. stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // The error still names what to run next.
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("--help"),
        "the error must name the command that lists the alternatives: {stderr}"
    );
}

#[test]
fn a_missing_parameter_through_the_shim_exits_64() {
    let Some(home) = install_example("usage") else {
        return;
    };

    // `user` is an operation whose endpoint was observed carrying `id` on every
    // request, so calling it bare is a malformed invocation rather than an
    // unknown command.
    let out = run_shim(&home, &["user"]);
    assert_eq!(
        out.status.code(),
        Some(64),
        "a missing required parameter is EX_USAGE. stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("id="),
        "the error must show how to supply the parameter: {stderr}"
    );
}

/// The two failures must not collapse into one code.
///
/// This is the whole point of the taxonomy: an agent that cannot tell "no such
/// command" from "you called it wrong" retries the wrong one.
#[test]
fn the_two_failure_modes_are_distinguishable() {
    let Some(home) = install_example("distinct") else {
        return;
    };

    let unknown = run_shim(&home, &["nope"]).status.code();
    let usage = run_shim(&home, &["user"]).status.code();

    assert_ne!(unknown, usage);
    assert_eq!(unknown, Some(127));
    assert_eq!(usage, Some(64));
}
