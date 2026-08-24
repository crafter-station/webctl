//! What changed between two versions of a surface.
//!
//! `check` answers whether a site drifted by fingerprinting three canary
//! endpoints, which is enough to raise an alarm and not enough to act on: it
//! cannot say which operation moved, or whether the thing that changed is one
//! a caller built on. Regenerating on top of an unread change is how generated
//! code silently stops matching the code written against it.
//!
//! This compares two descriptors operation by operation. The unit is the
//! command path because `lint_ir` already guarantees it is unique within a
//! descriptor, so it is the one identifier that survives reordering, an
//! endpoint being reindexed, or the surface growing.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::{HttpEndpoint, OperationDescriptor, OperationTransport, SiteDescriptor};

/// How an operation's callable shape changed.
///
/// Only differences a caller can observe are listed. A reworded description or
/// a summary edit is not a change to the contract, and reporting it would train
/// the reader to skim past the ones that are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SignatureChange {
    /// The HTTP method changed. Every existing call becomes wrong at once.
    Method { before: String, after: String },
    /// The path changed. The old URL may still resolve, which is what makes
    /// this worth reporting rather than leaving to the next request to find.
    Path { before: String, after: String },
    /// A parameter the caller could pass is gone.
    ParamRemoved { name: String },
    /// A parameter appeared. Not breaking on its own, but it can mean the
    /// endpoint now expects something a caller does not send.
    ParamAdded { name: String },
    /// The auth mode changed, so a caller's credentials may no longer fit.
    Auth { before: String, after: String },
}

impl SignatureChange {
    /// Whether this change breaks a caller that was written against the old
    /// shape.
    ///
    /// An added parameter is the one non-breaking case: existing calls keep the
    /// meaning they had. Everything else invalidates a call that used to work,
    /// so the two are separated rather than counted together.
    pub fn is_breaking(&self) -> bool {
        !matches!(self, SignatureChange::ParamAdded { .. })
    }
}

/// One operation whose shape changed between the two descriptors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedOperation {
    pub command: String,
    pub changes: Vec<SignatureChange>,
}

/// The difference between two descriptors of the same site.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IrDiff {
    /// Commands present in the new descriptor and absent from the old one.
    pub added: Vec<String>,
    /// Commands present in the old descriptor and absent from the new one.
    ///
    /// This is the field that matters most: code written against a removed
    /// command still compiles against the old module and breaks the moment it
    /// is regenerated.
    pub removed: Vec<String>,
    /// Commands present in both whose callable shape differs.
    pub changed: Vec<ChangedOperation>,
}

impl IrDiff {
    /// True when nothing a caller depends on moved.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }

    /// True when something that used to work no longer does.
    ///
    /// A removal always breaks. An addition never does. A modification breaks
    /// only if one of its parts does, which is why the check delegates rather
    /// than assuming any change is fatal.
    pub fn is_breaking(&self) -> bool {
        !self.removed.is_empty()
            || self
                .changed
                .iter()
                .any(|op| op.changes.iter().any(SignatureChange::is_breaking))
    }
}

/// The endpoint an operation resolves to, if it has one.
///
/// An index that does not resolve yields `None` rather than panicking: a
/// descriptor can be hand-written, `lint_ir` does not check that transport
/// indices are in range, and a diff refusing to run is worse than a diff that
/// reports what it can see.
fn endpoint_of<'a>(
    descriptor: &'a SiteDescriptor,
    op: &OperationDescriptor,
) -> Option<&'a HttpEndpoint> {
    match &op.transport {
        OperationTransport::Http(http) => descriptor
            .http
            .as_ref()
            .and_then(|surface| surface.endpoints.get(http.endpoint_index)),
        OperationTransport::Ax(_) => None,
    }
}

/// The auth mode's tag, for comparison and for display.
///
/// Only the discriminant is compared. Two OAuth2 modes differing in scope are
/// a real difference, but naming it needs field-by-field rendering that would
/// have to grow with every future auth variant; the tag catches the change a
/// caller feels first, which is that its credentials no longer fit at all.
fn auth_label(op: &OperationDescriptor) -> String {
    match &op.auth {
        None => "inherit".to_string(),
        Some(mode) => serde_json::to_value(mode)
            .ok()
            .and_then(|v| {
                v.get("kind")
                    .and_then(|k| k.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| "unknown".to_string()),
    }
}

fn params_of(endpoint: Option<&HttpEndpoint>) -> Vec<String> {
    endpoint
        .map(|e| e.params.iter().map(|p| p.name.clone()).collect())
        .unwrap_or_default()
}

/// Index a descriptor's operations by command path.
///
/// `lint_ir` rejects duplicate command paths, so collecting into a map cannot
/// lose an operation in a descriptor that passed linting. A descriptor that did
/// not pass would lose the earlier of two duplicates here, which is the same
/// operation the emitters would drop.
fn by_command(descriptor: &SiteDescriptor) -> BTreeMap<String, &OperationDescriptor> {
    descriptor
        .operations
        .iter()
        .map(|op| (op.command_path.join(" "), op))
        .collect()
}

/// Compare two descriptors of the same site.
///
/// The two are assumed to describe the same target; comparing unrelated sites
/// reports every command as removed and every other command as added, which is
/// accurate but not useful. The caller owns that check because only it knows
/// whether a renamed site is a new target or the same one.
pub fn diff_ir(before: &SiteDescriptor, after: &SiteDescriptor) -> IrDiff {
    let old_ops = by_command(before);
    let new_ops = by_command(after);

    let added: Vec<String> = new_ops
        .keys()
        .filter(|k| !old_ops.contains_key(*k))
        .cloned()
        .collect();

    let removed: Vec<String> = old_ops
        .keys()
        .filter(|k| !new_ops.contains_key(*k))
        .cloned()
        .collect();

    let mut changed = Vec::new();
    for (command, old_op) in &old_ops {
        let Some(new_op) = new_ops.get(command) else {
            continue;
        };

        let old_endpoint = endpoint_of(before, old_op);
        let new_endpoint = endpoint_of(after, new_op);
        let mut changes = Vec::new();

        if let (Some(old), Some(new)) = (old_endpoint, new_endpoint) {
            let old_method = format!("{:?}", old.method).to_uppercase();
            let new_method = format!("{:?}", new.method).to_uppercase();
            if old_method != new_method {
                changes.push(SignatureChange::Method {
                    before: old_method,
                    after: new_method,
                });
            }
            if old.path != new.path {
                changes.push(SignatureChange::Path {
                    before: old.path.clone(),
                    after: new.path.clone(),
                });
            }
        }

        let old_params = params_of(old_endpoint);
        let new_params = params_of(new_endpoint);
        for name in &old_params {
            if !new_params.contains(name) {
                changes.push(SignatureChange::ParamRemoved { name: name.clone() });
            }
        }
        for name in &new_params {
            if !old_params.contains(name) {
                changes.push(SignatureChange::ParamAdded { name: name.clone() });
            }
        }

        let old_auth = auth_label(old_op);
        let new_auth = auth_label(new_op);
        if old_auth != new_auth {
            changes.push(SignatureChange::Auth {
                before: old_auth,
                after: new_auth,
            });
        }

        if !changes.is_empty() {
            changed.push(ChangedOperation {
                command: command.clone(),
                changes,
            });
        }
    }

    IrDiff {
        added,
        removed,
        changed,
    }
}
