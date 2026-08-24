//! A diff exists so a human can decide whether regenerating is safe. These
//! pin the distinction that decision rests on: what breaks a caller written
//! against the old surface, and what merely adds to it.

use surfacer_ir::{SignatureChange, SiteDescriptor, diff_ir};

fn descriptor(ops: &[(&str, &str, &str, &[&str])]) -> SiteDescriptor {
    let endpoints: Vec<_> = ops
        .iter()
        .map(|(_, method, path, params)| {
            serde_json::json!({
                "namespace": ["v1"],
                "method": method,
                "path": path,
                "description": "endpoint",
                "operationKind": "read",
                "params": params.iter().map(|p| serde_json::json!({
                    "name": p, "varies": true, "observations": 2
                })).collect::<Vec<_>>()
            })
        })
        .collect();

    let operations: Vec<_> = ops
        .iter()
        .enumerate()
        .map(|(i, (command, _, _, _))| {
            serde_json::json!({
                "commandPath": command.split(' ').collect::<Vec<_>>(),
                "summary": command,
                "description": command,
                "operationKind": "read",
                "transport": { "kind": "http", "endpointIndex": i }
            })
        })
        .collect();

    serde_json::from_value(serde_json::json!({
        "meta": {
            "siteName": "example-com",
            "displayName": "Example",
            "sourceUrl": "https://example.com",
            "irVersion": "0.1.0"
        },
        "provenance": {
            "generatedAt": "2026-08-24T00:00:00Z",
            "technique": "http",
            "classifierBucket": "HttpOnly",
            "probeDurationSec": 1
        },
        "operations": operations,
        "http": { "endpoints": endpoints }
    }))
    .expect("fixture is a valid descriptor")
}

#[test]
fn an_identical_descriptor_reports_nothing() {
    let ir = descriptor(&[("list", "GET", "/list", &[])]);
    let diff = diff_ir(&ir, &ir);

    assert!(diff.is_empty(), "identical descriptors must not differ");
    assert!(!diff.is_breaking());
}

#[test]
fn a_removed_operation_is_breaking() {
    let before = descriptor(&[("list", "GET", "/list", &[]), ("show", "GET", "/show", &[])]);
    let after = descriptor(&[("list", "GET", "/list", &[])]);
    let diff = diff_ir(&before, &after);

    assert_eq!(diff.removed, vec!["show"]);
    assert!(
        diff.is_breaking(),
        "code calling a removed operation stops working"
    );
}

#[test]
fn an_added_operation_is_not_breaking() {
    let before = descriptor(&[("list", "GET", "/list", &[])]);
    let after = descriptor(&[("list", "GET", "/list", &[]), ("show", "GET", "/show", &[])]);
    let diff = diff_ir(&before, &after);

    assert_eq!(diff.added, vec!["show"]);
    assert!(
        !diff.is_breaking(),
        "every call that worked before still works, so this must not gate a regeneration"
    );
}

#[test]
fn a_changed_method_is_breaking() {
    let before = descriptor(&[("list", "GET", "/list", &[])]);
    let after = descriptor(&[("list", "POST", "/list", &[])]);
    let diff = diff_ir(&before, &after);

    assert_eq!(diff.changed.len(), 1);
    assert_eq!(
        diff.changed[0].changes,
        vec![SignatureChange::Method {
            before: "GET".into(),
            after: "POST".into()
        }]
    );
    assert!(diff.is_breaking());
}

#[test]
fn a_removed_param_is_breaking_but_an_added_one_is_not() {
    let before = descriptor(&[("list", "GET", "/list", &["page"])]);
    let after = descriptor(&[("list", "GET", "/list", &["cursor"])]);
    let diff = diff_ir(&before, &after);

    let changes = &diff.changed[0].changes;
    assert!(changes.contains(&SignatureChange::ParamRemoved {
        name: "page".into()
    }));
    assert!(changes.contains(&SignatureChange::ParamAdded {
        name: "cursor".into()
    }));
    assert!(diff.is_breaking(), "the removed param decides the verdict");

    // Isolated, the addition alone must not gate anything.
    let only_added = descriptor(&[("list", "GET", "/list", &["page", "cursor"])]);
    assert!(!diff_ir(&before, &only_added).is_breaking());
}

/// Command path is the identity, so an operation whose endpoint moved to a
/// different index is the same operation. Comparing by index would report every
/// reordering as a wholesale replacement.
#[test]
fn reordering_operations_is_not_a_change() {
    let before = descriptor(&[("list", "GET", "/list", &[]), ("show", "GET", "/show", &[])]);
    let after = descriptor(&[("show", "GET", "/show", &[]), ("list", "GET", "/list", &[])]);
    let diff = diff_ir(&before, &after);

    assert!(
        diff.is_empty(),
        "the same operations in a different order are the same surface"
    );
}
