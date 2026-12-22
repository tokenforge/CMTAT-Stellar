//! Ported CMTAT Solidity test suite.
//!
//! **Authority: `CMTA/CMTAT`'s own tests**, pinned at `v3.3.0-rc3`
//! (`658672f1`). A different question from the conformance suite:
//!
//! | Layer | Question | Source |
//! | --- | --- | --- |
//! | `conformance.rs` | Does this satisfy the CMTAT *specification*? | Spec text, items 1-42 |
//! | **this file** | Does this *behave like* CMTAT Solidity? | `CMTA/CMTAT` `test/` |
//! | inline `#[cfg(test)]` | Does this work? | Ours |
//!
//! # Why this is the strongest equivalency evidence available
//!
//! It makes the equivalency argument executable: *we ported CMTA's own test
//! suite, our contract passes it, except for these specific cases, each a
//! recorded divergence with a reason*. An assessor can run that. They have to
//! take a filled-in checklist on trust.
//!
//! It also answers what the code cannot. **Contracts encode what was
//! implemented; tests encode what was intended.** Several questions —
//! which base carries which feature, whether `forcedTransfer` burns, whether
//! mint is permitted while paused — are settled faster and more reliably from
//! `test/common/` than from tracing `override` chains.
//!
//! # Conventions
//!
//! 1. **One Rust module per reference file**, named after it in snake case:
//!    `ERC20MintModuleCommon.js` -> `erc20_mint_module_common.rs`.
//! 2. **Keep the reference's test names**, snake-cased:
//!    `testCannotMintByNonMinter` -> `test_cannot_mint_by_non_minter`. The two
//!    suites can then be diffed mechanically, and a reviewer holding the JS
//!    file open can find any test by name.
//! 3. **Every module carries a header** naming the source file and the pinned
//!    commit, per `CONTRIBUTING.md`'s attribution rule. "Ported from the reference"
//!    is not evidence unless it says *which* reference.
//! 4. **Preserve meaning, not form.** Chai's `expect(...).to.be.revertedWith`
//!    becomes `assert_err!`; `ethers` fixtures become [`TestEnv`]. Do not
//!    reproduce JS structure in Rust.
//! 5. **A test that cannot pass is a finding**, never a silent drop. Either our
//!    implementation is wrong — fix it — or the behaviour is a deliberate
//!    divergence, which needs a row in `docs/reference-divergence.md`. Never
//!    weaken a ported test to make it pass.
//! 6. **Platform-meaningless tests are skipped with a recorded reason**, not
//!    deleted: proxy and UUPS deployment, ERC-2771 meta-transactions,
//!    gas-specific assertions, and the rule-engine reentrancy suite (Soroban
//!    forbids reentrancy outright, so the hazard it guards against does not
//!    exist here). Mark them `#[ignore = "platform: <reason>"]` and record them
//!    in `docs/reference-tests.md`, the register of what was skipped and why.
//!
//! Distinguish the two `#[ignore]` reasons at a glance:
//! `#[ignore = "not implemented"]` is work outstanding;
//! `#[ignore = "platform: …"]` is work that will never be done, deliberately.
//!
//! `docs/reference-tests.md` maps all 121 reference files to their status.

#![cfg(test)]

#[path = "common/mod.rs"]
mod common;

#[path = "reference/erc20_base_module_common.rs"]
mod erc20_base_module_common;

#[path = "reference/erc20_burn_module_common.rs"]
mod erc20_burn_module_common;

#[path = "reference/erc20_mint_module_common.rs"]
mod erc20_mint_module_common;

// SEP-41's `burn` and `burn_from`, which every variant has; the reference's
// cross-chain contexts are skipped stubs. Two rule-engine tests are Standard's.
#[path = "reference/erc20_cross_chain_module_common.rs"]
mod erc20_cross_chain_module_common;

#[path = "reference/enforcement_module_common.rs"]
mod enforcement_module_common;

// ERC20EnforcementModule — Standard only; `CMTATBaseCore` does not inherit it.
#[cfg(feature = "standard")]
#[path = "reference/erc20_enforcement_module_common.rs"]
mod erc20_enforcement_module_common;

// same module, ERC-7551 event shapes.
#[cfg(feature = "standard")]
#[path = "reference/erc20_enforcement_erc7551_module_common.rs"]
mod erc20_enforcement_erc7551_module_common;

#[path = "reference/pause_module_common.rs"]
mod pause_module_common;

// ExtraInformationModule. Every variant: `token_id` and `terms` are in Light
// too (divergences D-57, D-67); the `information` tests are Standard's.
#[path = "reference/extra_info_module_common.rs"]
mod extra_info_module_common;

// Items 33-36 — Standard+Debt only.
#[cfg(feature = "debt")]
#[path = "reference/debt_module_common.rs"]
mod debt_module_common;

#[path = "reference/version_module_common.rs"]
mod version_module_common;

// the rule-engine setter — Standard only.
#[cfg(feature = "standard")]
#[path = "reference/validation_module_set_rule_engine_common.rs"]
mod validation_module_set_rule_engine_common;

// drives a bound rule engine — Standard only.
#[cfg(feature = "standard")]
#[path = "reference/rule_engine_spender_dispatch_common.rs"]
mod rule_engine_spender_dispatch_common;

#[path = "reference/snapshot_scheduling.rs"]
mod snapshot_scheduling;

#[path = "reference/snapshot_rescheduling.rs"]
mod snapshot_rescheduling;

#[path = "reference/snapshot_unschedule.rs"]
mod snapshot_unschedule;

#[path = "reference/snapshot_get_next.rs"]
mod snapshot_get_next;

#[path = "reference/snapshot_zero_planned.rs"]
mod snapshot_zero_planned;

#[path = "reference/snapshot_one_planned.rs"]
mod snapshot_one_planned;

#[path = "reference/snapshot_multiple_planned.rs"]
mod snapshot_multiple_planned;

#[path = "reference/snapshot_exact.rs"]
mod snapshot_exact;

// Items 15-20 are their own deployable; three of this file's six tests port.
#[path = "reference/snapshot_set_engine.rs"]
mod snapshot_set_engine;

// ERC-1643 forwarding — Standard only.
#[cfg(feature = "standard")]
#[path = "reference/document_module_common.rs"]
mod document_module_common;

// the ERC-7551 document surface — Standard only.
#[cfg(feature = "standard")]
#[path = "reference/erc7551_module_common.rs"]
mod erc7551_module_common;

// `ValidationModuleCommon.js` — the rule-engine variant, Standard only. The
// reference splits this itself: `validation_module_common_core.rs` is the port
// of `ValidationModuleCommonCore.js`, `CMTATBaseCore`'s half, and it runs in
// every profile.
#[cfg(feature = "standard")]
#[path = "reference/validation_module_common.rs"]
mod validation_module_common;

#[path = "reference/validation_module_common_core.rs"]
mod validation_module_common_core;

#[path = "reference/authorization_module_common.rs"]
mod authorization_module_common;

#[path = "reference/cmtat_integration_common.rs"]
mod cmtat_integration_common;

// ---------------------------------------------------------------------------
// The registration guard
// ---------------------------------------------------------------------------

// A ported suite that is not declared above is **dead code that looks like
// coverage**: it compiles nowhere, asserts nothing, and reads in review as
// finished work, and the total test count can go *up* at the same time, so
// nothing looks wrong.
//
// `#[path]` modules give the compiler no way to notice the omission, so the
// check has to be a test. It reads the directory at run time rather than at
// compile time, which is what makes it able to see a file nobody declared.
#[test]
fn every_ported_suite_is_registered() {
    use std::collections::BTreeSet;

    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/reference");
    let declared = include_str!("reference.rs");

    let mut missing: BTreeSet<String> = BTreeSet::new();
    for entry in std::fs::read_dir(dir).expect("tests/reference must exist") {
        let path = entry.expect("readable dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let name = path.file_name().and_then(|n| n.to_str()).expect("utf8 file name").to_owned();
        // The declaration this looks for is the exact `#[path]` string, so a
        // renamed file with a stale declaration fails here too.
        if !declared.contains(&format!("reference/{name}")) {
            missing.insert(name);
        }
    }

    assert!(
        missing.is_empty(),
        "these ported suites exist but are not declared in tests/reference.rs, \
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
    let declared = include_str!("reference.rs");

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
        if let Some(rest) = t.strip_prefix("#[path = \"reference/") {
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
