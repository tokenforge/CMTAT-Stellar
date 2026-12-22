//! Conformance suite — indexed by CMTAT specification item.
//!
//! **Authority: the specification.** Every test here enforces a sentence of the
//! CMTAT Framework Functional Specifications (June 2026), quoted in a comment
//! above the test so a reviewer can check the test against its source without
//! leaving the file. Where a test rests on a *reading* of ambiguous wording
//! rather than the wording itself, the comment says so and names the row in
//! `docs/conformance.md` that records the reading.
//!
//! # How to work with this file
//!
//! - **The numbering is CMTA's, not ours.** The spec numbers its functionalities
//!   1-42 continuously across §3, so `item_09_deactivate_blocks_mint` leads a
//!   reviewer straight to the paragraph it enforces. CMTA's *equivalency*
//!   assessment uses a different numbering, 1-61; `docs/conformance.md` carries
//!   both columns.
//! - **Many tests per item.** The prefix says which requirement a test belongs
//!   to, not how many that requirement needs. An item is `covered` when **every
//!   requirement sentence in it** is covered — not when it has a test.
//! - **All 42 items have tests in the tree**, so the whole specification is
//!   visible there. None is `#[ignore]`d, and a test is never deleted or
//!   ignored to get a green run.
//! - **Coverage is counted in items, not tests** — "N of 42". `cargo test`
//!   cannot report it: an item is covered only when every requirement sentence
//!   in it is, which a pass count does not show; `docs/conformance.md` is the
//!   register.
//!
//! # These tests do not bend
//!
//! Once written from the spec, a failure means **the code is wrong**. Fix the
//! implementation, not the test. Do not loosen an assertion, narrow the input,
//! split a failing case out, or re-ignore a test to get a green run — a suite
//! adjusted to fit the implementation proves nothing about the specification,
//! which is the only thing it exists to prove.
//!
//! A conformance test may be changed for exactly one reason: **the reading of
//! the spec was wrong.** That is a finding, not a cleanup. Quote the wording
//! supporting the new reading, record the change in `docs/conformance.md`, and
//! if the wording is genuinely ambiguous add the question to
//! `docs/open-questions.md` for the CMTAT author.
//!
//! # What does *not* belong here
//!
//! Anything drawn from the reference implementation or from our own design
//! rather than from the spec text. Those are unit tests, or ported reference
//! tests (`reference.rs`), or conformance tests only once the reading is
//! recorded in `docs/conformance.md`. Two worked examples, both mistakes to
//! avoid:
//!
//! - `item_09_deactivate_rejected_while_supply_nonzero` would be wrong. The
//!   spec says tokens must be destroyed "before deactivation of the contract or
//!   during the operation" — two permitted designs, and the reference enforces
//!   neither. That name silently commits us to the stricter reading.
//! - `item_09_deactivate_requires_admin_role` would be wrong. Item 9 names no
//!   role; the admin requirement comes from the reference and from equivalency
//!   ID 17, and the role provider is optional anyway.

#![cfg(test)]

#[path = "common/mod.rs"]
mod common;

// One module per spec module. The `#[path]` attributes are required because
// this file is the test crate's root: without them Rust looks for
// `tests/base.rs` rather than `tests/conformance/base.rs`. (rustfmt sorts these
// declarations; the specification's own order is preserved inside each file.)
#[path = "conformance/attributes.rs"]
mod attributes;
#[path = "conformance/authorization.rs"]
mod authorization;
#[path = "conformance/base.rs"]
mod base;
// Items 33-36 exist only in the Standard+Debt variant.
#[cfg(feature = "debt")]
#[path = "conformance/debt.rs"]
mod debt;
#[path = "conformance/distribution.rs"]
mod distribution;
#[path = "conformance/enforcement_mandatory.rs"]
mod enforcement_mandatory;
#[path = "conformance/enforcement_optional.rs"]
mod enforcement_optional;
#[path = "conformance/snapshot.rs"]
mod snapshot;
// Items 21-23 need an engine bound, and only Standard has `set_rule_engine`.
// The rules themselves are separate contracts and are unaffected — what Light
// lacks is any way to reach them (`conformance.md`, "Coverage is per variant").
#[cfg(feature = "standard")]
#[path = "conformance/validation.rs"]
mod validation;

// ---------------------------------------------------------------------------
// The registration guard
// ---------------------------------------------------------------------------

// The sibling of `reference.rs`'s guard, and here for the same reason: an
// undeclared `#[path]` module is dead code that reads as coverage. The
// structure is identical to the reference suite's, and the rule is to guard
// every member of a class rather than one instance.
//
// It matters more here, if anything: `docs/conformance.md` counts spec items
// as covered on the strength of these files, so a suite that silently stopped
// running would overstate conformance rather than merely lose a test.
#[test]
fn every_conformance_suite_is_registered() {
    use std::collections::BTreeSet;

    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/conformance");
    let declared = include_str!("conformance.rs");

    let mut missing: BTreeSet<String> = BTreeSet::new();
    for entry in std::fs::read_dir(dir).expect("tests/conformance must exist") {
        let path = entry.expect("readable dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let name = path.file_name().and_then(|n| n.to_str()).expect("utf8 file name").to_owned();
        if !declared.contains(&format!("conformance/{name}")) {
            missing.insert(name);
        }
    }

    assert!(
        missing.is_empty(),
        "these conformance suites exist but are not declared in tests/conformance.rs, \
         so none of their tests run: {missing:?}"
    );
}

// ---------------------------------------------------------------------------
// The gate audit — what this profile is *not* running
// ---------------------------------------------------------------------------

// The guard above checks the declaration **text**, via `include_str!`. Under
// the variant profiles that is not sufficient: a
// `#[cfg(feature = "standard")]` leaves the `#[path]` string exactly where it
// is, so the registration guard keeps passing while the module is not compiled
// at all. The hole it exists to close — dead code that reads as coverage —
// reopens in a new form.
//
// **What this can check, and what it cannot.** It can check that every gate
// names a real feature, and that the *full* profile runs everything. It cannot
// check that a gate is deserved: gating a suite that would have compiled fine in
// Light silently narrows coverage and no test can see it, because a module that
// is not compiled leaves no trace to assert against. That residual risk is
// carried by `docs/reference-tests.md`, which records the profile each suite
// runs in, and by review.
//
// The printed split is deliberate. A reduced profile should say out loud what it
// skipped, so a run that quietly halved is visible in the log rather than only
// in a count nobody compares.
#[test]
fn gates_name_real_features_and_the_full_profile_runs_everything() {
    let declared = include_str!("conformance.rs");

    let mut active = Vec::new();
    let mut skipped = Vec::new();
    let mut pending_gate: Option<String> = None;

    for line in declared.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("#[cfg(feature = \"") {
            if let Some(feat) = rest.split('"').next() {
                pending_gate = Some(feat.to_owned());
            }
            continue;
        }
        if let Some(rest) = t.strip_prefix("#[path = \"conformance/") {
            let file = rest.split('"').next().expect("a quoted path").to_owned();
            match pending_gate.take() {
                None => active.push(file),
                Some(feat) => {
                    let on = match feat.as_str() {
                        "standard" => cfg!(feature = "standard"),
                        "debt" => cfg!(feature = "debt"),
                        other => panic!(
                            "suite {file} is gated on `{other}`, which is not a feature of this \
                             crate — check Cargo.toml's [features]"
                        ),
                    };
                    if on {
                        active.push(file)
                    } else {
                        skipped.push(file)
                    }
                }
            }
            continue;
        }
        // Any other non-attribute line ends an attribute run.
        if !t.starts_with("#[") && !t.starts_with("//") && !t.is_empty() {
            pending_gate = None;
        }
    }

    println!("profile runs {} suite(s); skips {}: {skipped:?}", active.len(), skipped.len());

    if cfg!(feature = "standard") && cfg!(feature = "debt") {
        assert!(
            skipped.is_empty(),
            "the full profile must run every suite, but these are gated out: {skipped:?}"
        );
    }
    assert!(!active.is_empty(), "no suite is active — the parser above is broken");
}
