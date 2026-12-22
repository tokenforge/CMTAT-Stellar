//! Does each variant's *built wasm* actually run?
//!
//! Every other suite in this directory registers `CmtatToken` — the native Rust
//! type, linked from the core `rlib`. None of them executes the artifact that
//! gets deployed, and a struct field moved between Rust and the CLI's
//! hand-built constructor arguments passes every one of them while failing the
//! first deploy transaction, or succeeding with the field silently dropped
//! (CAP-86; `scripts/cli-struct-status.sh`).
//!
//! The variant split widens that gap. `stellar contract info interface` reads
//! `contractspecv0`, which is **data** — it proves the ABI was declared, never
//! that the code came across the rlib → cdylib boundary. A wrapper can export
//! every entry point while carrying a fraction of the core's code section,
//! which is what a wasm that deploys and traps on first call looks like (the
//! core crate's `[lib]` block says why LTO matters here).
//!
//! So: register each variant's wasm in the test VM and drive it through a
//! constructor, a storage read, a mint and a guarded transfer. The same file
//! reads each variant's `contractspecv0` and pins the OpenZeppelin RWA
//! signatures and event layouts.
//!
//! # This requires a prior wasm build
//!
//! `include_bytes!` fails at compile time if the artifact is absent, which is
//! why `scripts/check.sh` builds the wasm **before** running the suite.

use soroban_sdk::{
    testutils::Address as _, Address, BytesN, Env, InvokeError, MuxedAddress, String, Symbol, Val,
    Vec,
};

const LIGHT: &[u8] = include_bytes!("../../../target/wasm32v1-none/release/cmtat_token_light.wasm");
const STANDARD: &[u8] =
    include_bytes!("../../../target/wasm32v1-none/release/cmtat_token_standard.wasm");
const STANDARD_DEBT: &[u8] =
    include_bytes!("../../../target/wasm32v1-none/release/cmtat_token_standard_debt.wasm");

// The paths every variant has, whatever else it drops. Deliberately not the
// whole surface — the point here is "does this bytecode execute", and what each
// variant is *allowed* to export is `variant-abi-status.sh`'s question.
fn exercise(wasm: &[u8], label: &str) {
    let env = Env::default();
    env.mock_all_auths();

    let owner = Address::generate(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    let attributes = cmtat_token::TokenAttributes {
        name: String::from_str(&env, "Test"),
        symbol: String::from_str(&env, "TST"),
        decimals: 0,
        token_id: String::from_str(&env, "id"),
    };

    let id = env.register(
        wasm,
        (owner.clone(), None::<Address>, attributes, cmtat_token::TokenConfig::reference_default()),
    );
    let token = cmtat_token::CmtatTokenClient::new(&env, &id);

    // Storage the constructor wrote.
    assert_eq!(token.get_admin(), Some(owner.clone()), "{label}: admin");
    assert_eq!(token.symbol(), String::from_str(&env, "TST"), "{label}: symbol");

    // A write path, and then a transfer — which is the one call that runs the
    // whole guard pipeline rather than a single entry point.
    token.mint(&alice, &100, &owner);
    assert_eq!(token.balance(&alice), 100, "{label}: minted balance");

    let to: MuxedAddress = bob.clone().into();
    token.transfer(&alice, &to, &40);
    assert_eq!(token.balance(&bob), 40, "{label}: recipient balance");
    assert_eq!(token.balance(&alice), 60, "{label}: sender balance");
}

#[test]
fn light_variant_wasm_executes() {
    exercise(LIGHT, "light");
}

// Absence is a requirement, and it is the one nothing else tests by execution.
//
// Pointed at `STANDARD_DEBT`, which does carry the module, it fails with the
// message below. A negative test that cannot fail asserts nothing.
//
// `docs/abi/light.abi` records that `debt` is not in the variant's surface, and
// `variant-abi-status.sh` fails if that stops being true — but both read the
// *declared* interface, which does not by itself show what the code does.
// This asks the bytecode.
fn assert_absent(wasm: &[u8], label: &str, absent: &[&str]) {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);

    let id = env.register(
        wasm,
        (
            owner.clone(),
            None::<Address>,
            cmtat_token::TokenAttributes {
                name: String::from_str(&env, "Test"),
                symbol: String::from_str(&env, "TST"),
                decimals: 0,
                token_id: String::from_str(&env, "id"),
            },
            cmtat_token::TokenConfig::reference_default(),
        ),
    );

    // Arguments are deliberately not supplied: a missing export fails before
    // argument decoding, so an empty `Vec` is enough to tell "no such function"
    // from "function ran". Anything that *is* present rejects on arity instead,
    // which is still `Ok` at this layer and fails the assertion.
    for name in absent {
        let called: Result<Result<Val, _>, Result<soroban_sdk::Error, InvokeError>> =
            env.try_invoke_contract::<Val, soroban_sdk::Error>(
                &id,
                &Symbol::new(&env, name),
                Vec::new(&env),
            );
        assert!(
            called.is_err(),
            "{label}: `{name}` answered, but this variant is defined not to have it"
        );
    }
}

// One name per gated module rather than every absent function, because the
// register is what enumerates a variant's surface exhaustively. This asks the
// narrower question the register cannot: is the code actually gone?
// `attributes.rs` and `forced.rs` gate function by function rather than as a
// module, so each of their Standard-only functions is listed.
const DEBT: &[&str] = &["debt", "credit_events", "set_debt"];
const STANDARD_ONLY: &[&str] = &[
    // rule engine
    "rule_engine",
    "set_rule_engine",
    // ERC-1643 forwarding and ERC-7551
    "get_document",
    "set_document",
    "document_registry",
    "meta_data",
    "set_meta_data",
    // ExtraInformationModule, less `terms` and `set_terms` (D-67), and the
    // ERC-7551 functions that share `terms`' storage key
    "information",
    "set_information",
    "terms_hash",
    "set_terms_document",
    // ERC20EnforcementModule; `forced.rs` gates function by function too
    "forced_transfer",
    "batch_forced_transfer",
    "recover_balance",
    "freeze_partial_tokens",
    "set_frozen_tokens",
    "get_active_balance",
];

#[test]
fn light_has_no_debt_module() {
    assert_absent(LIGHT, "light", DEBT);
}

#[test]
fn standard_has_no_debt_module() {
    assert_absent(STANDARD, "standard", DEBT);
}

#[test]
fn light_has_none_of_the_standard_modules() {
    assert_absent(LIGHT, "light", STANDARD_ONLY);
}

// The counterpart that keeps the pair honest: Light does have `forced_burn`,
// and `forced_transfer` above proves the enforcement *module* is gone rather
// than the whole forced surface. The reference splits these across its two
// bases in exactly this direction (`0_CMTATBaseCore.sol:240`); ours nest
// because `forced_burn` and `forced_transfer` ship together.
#[test]
fn light_keeps_forced_burn() {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let alice = Address::generate(&env);

    let id = env.register(
        LIGHT,
        (
            owner.clone(),
            None::<Address>,
            cmtat_token::TokenAttributes {
                name: String::from_str(&env, "Test"),
                symbol: String::from_str(&env, "TST"),
                decimals: 0,
                token_id: String::from_str(&env, "id"),
            },
            cmtat_token::TokenConfig::reference_default(),
        ),
    );
    let token = cmtat_token::CmtatTokenClient::new(&env, &id);

    token.mint(&alice, &100, &owner);
    // Frozen first: `forced_burn` is the frozen-position escape hatch, not a
    // general cancellation tool, and rejects an unfrozen target.
    token.set_address_frozen(&alice, &true, &owner);
    token.forced_burn(&owner, &alice, &40);
    assert_eq!(token.balance(&alice), 60, "light: forced_burn did not burn");
}

// And Light does have `terms`, which criterion 2 makes mandatory, although the
// reference's Light does not inherit `ExtraInformationModule` (divergence D-67).
// `STANDARD_ONLY` above proves the functions beside it stay out.
#[test]
fn light_keeps_terms() {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);

    let id = env.register(
        LIGHT,
        (
            owner.clone(),
            None::<Address>,
            cmtat_token::TokenAttributes {
                name: String::from_str(&env, "Test"),
                symbol: String::from_str(&env, "TST"),
                decimals: 0,
                token_id: String::from_str(&env, "id"),
            },
            cmtat_token::TokenConfig::reference_default(),
        ),
    );
    let token = cmtat_token::CmtatTokenClient::new(&env, &id);

    assert_eq!(token.terms(), None, "light: terms set before any set_terms");
    let name = String::from_str(&env, "Prospectus");
    let uri = String::from_str(&env, "https://example.invalid/p.pdf");
    let hash = BytesN::from_array(&env, &[3u8; 32]);
    token.set_terms(&owner, &name, &uri, &hash);
    let stored = token.terms().expect("light: set_terms stored nothing");
    assert_eq!((stored.name, stored.uri, stored.hash), (name, uri, hash));
}

// Code rent is the operator's: the constructor and the entry points
// extend the instance and never the code. Measured on the compiled wasm.
// Each natively registered contract has its own code entry (soroban-sdk 28
// release notes, #2014), so a
// native form of this check could cover every contract, not only the token's
// variants — `scripts/code-extension-status.sh` is a source check for the others. The
// code is given 100 days and both are aged 40 days, so each sits under the
// 90-day threshold the instance extension uses: the instance must come back to
// 120 days and the code must not move, through a read and a write.
fn assert_entry_points_leave_the_code_alone(wasm: &[u8], label: &str) {
    use soroban_sdk::testutils::{Deployer as _, Ledger as _};
    const DAY: u32 = 17_280;

    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| {
        l.min_persistent_entry_ttl = 10;
        l.max_entry_ttl = 200 * DAY;
    });
    let owner = Address::generate(&env);
    let id = env.register(
        wasm,
        (
            owner.clone(),
            None::<Address>,
            cmtat_token::TokenAttributes {
                name: String::from_str(&env, "Test"),
                symbol: String::from_str(&env, "TST"),
                decimals: 0,
                token_id: String::from_str(&env, "id"),
            },
            cmtat_token::TokenConfig::reference_default(),
        ),
    );
    assert!(
        env.deployer().get_contract_code_ttl(&id) < 90 * DAY,
        "{label}: the constructor extended the code; that is the operator's"
    );
    env.deployer().extend_ttl_for_code(id.clone(), 100 * DAY, 100 * DAY);
    env.ledger().with_mut(|l| l.sequence_number += 40 * DAY);

    let code_before = env.deployer().get_contract_code_ttl(&id);
    let token = cmtat_token::CmtatTokenClient::new(&env, &id);
    token.name();
    token.mint(Address::generate(&env), &1, &owner);

    assert_eq!(
        env.deployer().get_contract_instance_ttl(&id),
        120 * DAY,
        "{label}: the entry point did not extend the instance"
    );
    assert_eq!(
        env.deployer().get_contract_code_ttl(&id),
        code_before,
        "{label}: the entry point extended the code; that is the operator's"
    );
}

#[test]
fn entry_points_extend_the_instance_and_never_the_code() {
    assert_entry_points_leave_the_code_alone(LIGHT, "light");
    assert_entry_points_leave_the_code_alone(STANDARD, "standard");
    assert_entry_points_leave_the_code_alone(STANDARD_DEBT, "standard-debt");
}

#[test]
fn standard_variant_wasm_executes() {
    exercise(STANDARD, "standard");
}

#[test]
fn standard_debt_variant_wasm_executes() {
    exercise(STANDARD_DEBT, "standard-debt");
}

// ---------------------------------------------------------------------------
// The OpenZeppelin RWA signatures, read off the deployed bytecode
// ---------------------------------------------------------------------------
//
// T-REX (ERC-3643) tooling on Stellar is written against OpenZeppelin's RWA
// token, so the functions and events listed below must have its exact
// signature: name, argument names (generated clients pass arguments by name),
// argument order and types, event topics and data layout. These expectations
// were taken from `stellar contract info interface` on OpenZeppelin
// `stellar-contracts` `examples/rwa/token` at `ce5c568`, identical in the v0.8.0
// release (`ddc327e`; `scripts/oz-rwa-compat.sh`). The crate-level doc
// comment in `lib.rs` names the two shared functions that deliberately do
// not match — `burn` and SEP-41's argument names — and why.
//
// They are read from `contractspecv0` rather than from the Rust source because
// the spec is what a client generator and an indexer actually see.

use soroban_sdk::xdr::{
    Limited, Limits, ReadXdr, ScSpecEntry, ScSpecEventDataFormat, ScSpecEventParamLocationV0,
    ScSpecTypeDef,
};

/// The payload of the wasm custom section named `contractspecv0`.
fn spec_section(wasm: &[u8]) -> &[u8] {
    fn leb(b: &[u8], i: &mut usize) -> usize {
        let (mut v, mut shift) = (0usize, 0);
        loop {
            let byte = b[*i];
            *i += 1;
            v |= ((byte & 0x7f) as usize) << shift;
            if byte & 0x80 == 0 {
                return v;
            }
            shift += 7;
        }
    }
    let mut i = 8; // magic and version
    while i < wasm.len() {
        let id = wasm[i];
        i += 1;
        let size = leb(wasm, &mut i);
        let end = i + size;
        if id == 0 {
            let mut j = i;
            let name_len = leb(wasm, &mut j);
            if &wasm[j..j + name_len] == b"contractspecv0" {
                return &wasm[j + name_len..end];
            }
        }
        i = end;
    }
    panic!("no contractspecv0 section");
}

fn spec(wasm: &[u8]) -> std::vec::Vec<ScSpecEntry> {
    let mut r = Limited::new(std::io::Cursor::new(spec_section(wasm)), Limits::none());
    ScSpecEntry::read_xdr_iter(&mut r).map(|e| e.unwrap()).collect()
}

fn ty(t: &ScSpecTypeDef) -> std::string::String {
    match t {
        ScSpecTypeDef::Address => "address".into(),
        ScSpecTypeDef::MuxedAddress => "muxed_address".into(),
        ScSpecTypeDef::I128 => "i128".into(),
        ScSpecTypeDef::Bool => "bool".into(),
        ScSpecTypeDef::Symbol => "symbol".into(),
        ScSpecTypeDef::U32 => "u32".into(),
        ScSpecTypeDef::Option(o) => format!("Option<{}>", ty(&o.value_type)),
        ScSpecTypeDef::Void => "void".into(),
        ScSpecTypeDef::Result(r) => format!("Result<{}, {}>", ty(&r.ok_type), ty(&r.error_type)),
        ScSpecTypeDef::Error => "error".into(),
        ScSpecTypeDef::Vec(v) => format!("Vec<{}>", ty(&v.element_type)),
        ScSpecTypeDef::BytesN(b) => format!("BytesN<{}>", b.n),
        other => format!("{other:?}"),
    }
}

/// `name(arg: type, ...)`, outputs left out: ours return `Result` where the
/// RWA token returns `()`, which is the same on the wire when the call
/// succeeds.
fn functions(wasm: &[u8]) -> std::vec::Vec<std::string::String> {
    spec(wasm)
        .iter()
        .filter_map(|e| match e {
            ScSpecEntry::FunctionV0(f) => {
                let args: std::vec::Vec<_> = f
                    .inputs
                    .iter()
                    .map(|a| format!("{}: {}", a.name.to_utf8_string_lossy(), ty(&a.type_)))
                    .collect();
                Some(format!("{}({})", f.name.0.to_utf8_string_lossy(), args.join(", ")))
            }
            _ => None,
        })
        .collect()
}

// `mint`'s recipient is `MuxedAddress` here and `Address` in the RWA token. A
// `MuxedAddress` parameter accepts a plain address, so a call written for the
// RWA token reaches this one unchanged.
const RWA_FUNCTIONS: &[&str] = &[
    "batch_burn(user_addresses: Vec<address>, amounts: Vec<i128>, operator: address)",
    "batch_mint(to_list: Vec<address>, amounts: Vec<i128>, operator: address)",
    "batch_set_address_frozen(user_addresses: Vec<address>, freeze_list: Vec<bool>, operator: address)",
    "batch_transfer(from: address, recipients: Vec<address>, amounts: Vec<i128>)",
    "decimals()",
    "is_frozen(user_address: address)",
    "mint(to: muxed_address, amount: i128, operator: address)",
    "name()",
    "pause(caller: address)",
    "paused()",
    "set_address_frozen(user_address: address, freeze: bool, operator: address)",
    "symbol()",
    "total_supply()",
    "transfer(from: address, to: muxed_address, amount: i128)",
    "transfer_from(spender: address, from: address, to: address, amount: i128)",
    "unpause(caller: address)",
    "version()",
];

// OpenZeppelin's access control, which the RWA token carries and every variant
// here carries too: `stellar-contracts` `packages/access/src/
// access_control/mod.rs` at `ce5c568`, identical at the v0.8.0 release
// (`ddc327e`). Roles are `Symbol` names.
const ACCESS_CONTROL_FUNCTIONS: &[&str] = &[
    "has_role(account: address, role: symbol)",
    "get_existing_roles()",
    "get_role_member_count(role: symbol)",
    "get_role_member(role: symbol, index: u32)",
    "get_role_admin(role: symbol)",
    "get_admin()",
    "grant_role(account: address, role: symbol, caller: address)",
    "revoke_role(account: address, role: symbol, caller: address)",
    "renounce_role(role: symbol, caller: address)",
    "set_role_admin(role: symbol, admin_role: symbol)",
    "transfer_admin_role(new_admin: address, live_until_ledger: u32)",
    "accept_admin_transfer()",
    "renounce_admin()",
];

// OpenZeppelin's `Upgradeable` trait, `stellar-contracts` `packages/
// contract-utils/src/upgradeable/mod.rs` at the v0.8.0 release (`ddc327e`).
// The RWA token does not carry it; an upgrader or governance contract written
// against its `UpgradeableClient` does.
const UPGRADEABLE_FUNCTIONS: &[&str] = &["upgrade(new_wasm_hash: BytesN<32>, operator: address)"];

// Standard's ERC-20 enforcement module; Light has none of it.
const RWA_FUNCTIONS_STANDARD: &[&str] = &[
    "batch_forced_transfer(from_list: Vec<address>, to_list: Vec<address>, amounts: Vec<i128>, operator: address)",
    "batch_freeze_partial_tokens(user_addresses: Vec<address>, amounts: Vec<i128>, operator: address)",
    "batch_unfreeze_partial_tokens(user_addresses: Vec<address>, amounts: Vec<i128>, operator: address)",
    "forced_transfer(from: address, to: address, amount: i128, operator: address)",
    "freeze_partial_tokens(user_address: address, amount: i128, operator: address)",
    "get_frozen_tokens(user_address: address)",
    "recover_balance(old_account: address, new_account: address, operator: address)",
    "unfreeze_partial_tokens(user_address: address, amount: i128, operator: address)",
];

fn assert_rwa_functions(wasm: &[u8], label: &str, expected: &[&[&str]]) {
    let ours = functions(wasm);
    for sig in expected.iter().flat_map(|s| s.iter()) {
        assert!(
            ours.iter().any(|f| f == sig),
            "{label}: no `{sig}`; the RWA token's signature is the contract here"
        );
    }
}

#[test]
fn light_has_the_rwa_signatures_it_carries() {
    assert_rwa_functions(
        LIGHT,
        "light",
        &[RWA_FUNCTIONS, ACCESS_CONTROL_FUNCTIONS, UPGRADEABLE_FUNCTIONS],
    );
}

#[test]
fn standard_has_the_rwa_signatures() {
    assert_rwa_functions(
        STANDARD,
        "standard",
        &[RWA_FUNCTIONS, RWA_FUNCTIONS_STANDARD, ACCESS_CONTROL_FUNCTIONS, UPGRADEABLE_FUNCTIONS],
    );
}

#[test]
fn standard_debt_has_the_rwa_signatures() {
    assert_rwa_functions(
        STANDARD_DEBT,
        "standard-debt",
        &[RWA_FUNCTIONS, RWA_FUNCTIONS_STANDARD, ACCESS_CONTROL_FUNCTIONS, UPGRADEABLE_FUNCTIONS],
    );
}

// What `functions()` leaves out: the outputs. OpenZeppelin's module returns the
// bare type or nothing and panics on refusal; ours return `Result` with the
// token's `Error`, so a generated binding sees the wrapper. `has_role` and
// `get_admin` are the two that stay bare.
const ACCESS_CONTROL_OUTPUTS: &[(&str, &str)] = &[
    ("has_role", "Option<u32>"),
    ("get_existing_roles", "Result<Vec<symbol>, error>"),
    ("get_role_member_count", "Result<u32, error>"),
    ("get_role_member", "Result<address, error>"),
    ("get_role_admin", "Result<Option<symbol>, error>"),
    ("get_admin", "Option<address>"),
    ("grant_role", "Result<void, error>"),
    ("revoke_role", "Result<void, error>"),
    ("renounce_role", "Result<void, error>"),
    ("set_role_admin", "Result<void, error>"),
    ("transfer_admin_role", "Result<void, error>"),
    ("accept_admin_transfer", "Result<void, error>"),
    ("renounce_admin", "Result<void, error>"),
];

fn output_of(wasm: &[u8], function: &str) -> std::string::String {
    spec(wasm)
        .iter()
        .find_map(|e| match e {
            ScSpecEntry::FunctionV0(f) if f.name.0.to_utf8_string_lossy() == function => {
                Some(f.outputs.iter().map(ty).collect::<std::vec::Vec<_>>().join(", "))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no `{function}`"))
}

#[test]
fn every_variant_returns_the_access_control_outputs_it_documents() {
    for (label, wasm) in
        [("light", LIGHT), ("standard", STANDARD), ("standard-debt", STANDARD_DEBT)]
    {
        for (function, output) in ACCESS_CONTROL_OUTPUTS {
            assert_eq!(output_of(wasm, function), *output, "{label}: `{function}` output");
        }
    }
}

#[test]
fn no_variant_exports_owner_or_ownership_transfer_calls() {
    for (label, wasm) in
        [("light", LIGHT), ("standard", STANDARD), ("standard-debt", STANDARD_DEBT)]
    {
        let ours = functions(wasm);
        for gone in ["owner(", "pending_owner(", "transfer_ownership(", "accept_ownership("] {
            assert!(!ours.iter().any(|f| f.starts_with(gone)), "{label}: exports `{gone}`");
        }
    }
}

/// The RWA token's layout for one event: its struct name, topic types after the
/// event name, data format, and data keys. Topics must match exactly: Stellar
/// RPC topic filters match on the number of topics, so an extra one hides the
/// event from a filter written for the RWA token. Data keys may be added — a
/// map consumer ignores keys it does not know — but none of these dropped.
struct RwaEvent {
    name: &'static str,
    prefix: &'static str,
    topics: &'static [&'static str],
    format: ScSpecEventDataFormat,
    data: &'static [&'static str],
}

const RWA_EVENTS: &[RwaEvent] = &[
    RwaEvent {
        name: "Transfer",
        prefix: "transfer",
        topics: &["address", "address"],
        format: ScSpecEventDataFormat::SingleValue,
        data: &["amount"],
    },
    RwaEvent {
        name: "MuxedTransfer",
        prefix: "transfer",
        topics: &["address", "address"],
        format: ScSpecEventDataFormat::Map,
        data: &["amount", "to_muxed_id"],
    },
    RwaEvent {
        name: "Approve",
        prefix: "approve",
        topics: &["address", "address"],
        format: ScSpecEventDataFormat::Map,
        data: &["amount", "live_until_ledger"],
    },
    RwaEvent {
        name: "Mint",
        prefix: "mint",
        topics: &["address"],
        format: ScSpecEventDataFormat::Map,
        data: &["amount"],
    },
    RwaEvent {
        name: "Burn",
        prefix: "burn",
        topics: &["address"],
        format: ScSpecEventDataFormat::Map,
        data: &["amount"],
    },
    RwaEvent {
        name: "AddressFrozen",
        prefix: "address_frozen",
        topics: &["address", "bool"],
        format: ScSpecEventDataFormat::Map,
        data: &[],
    },
    RwaEvent {
        name: "Paused",
        prefix: "paused",
        topics: &[],
        format: ScSpecEventDataFormat::Map,
        data: &[],
    },
    RwaEvent {
        name: "Unpaused",
        prefix: "unpaused",
        topics: &[],
        format: ScSpecEventDataFormat::Map,
        data: &[],
    },
];

// The six access-control events, from the same OpenZeppelin module.
const ACCESS_CONTROL_EVENTS: &[RwaEvent] = &[
    RwaEvent {
        name: "RoleGranted",
        prefix: "role_granted",
        topics: &["symbol", "address"],
        format: ScSpecEventDataFormat::Map,
        data: &["caller"],
    },
    RwaEvent {
        name: "RoleRevoked",
        prefix: "role_revoked",
        topics: &["symbol", "address"],
        format: ScSpecEventDataFormat::Map,
        data: &["caller"],
    },
    RwaEvent {
        name: "RoleAdminChanged",
        prefix: "role_admin_changed",
        topics: &["symbol"],
        format: ScSpecEventDataFormat::Map,
        data: &["previous_admin_role", "new_admin_role"],
    },
    RwaEvent {
        name: "AdminTransferInitiated",
        prefix: "admin_transfer_initiated",
        topics: &["address"],
        format: ScSpecEventDataFormat::Map,
        data: &["new_admin", "live_until_ledger"],
    },
    RwaEvent {
        name: "AdminTransferCompleted",
        prefix: "admin_transfer_completed",
        topics: &["address"],
        format: ScSpecEventDataFormat::Map,
        data: &["previous_admin"],
    },
    RwaEvent {
        name: "AdminRenounced",
        prefix: "admin_renounced",
        topics: &["address"],
        format: ScSpecEventDataFormat::Map,
        data: &[],
    },
];

const RWA_EVENTS_STANDARD: &[RwaEvent] = &[
    RwaEvent {
        name: "TokensFrozen",
        prefix: "tokens_frozen",
        topics: &["address"],
        format: ScSpecEventDataFormat::Map,
        data: &["amount"],
    },
    RwaEvent {
        name: "TokensUnfrozen",
        prefix: "tokens_unfrozen",
        topics: &["address"],
        format: ScSpecEventDataFormat::Map,
        data: &["amount"],
    },
    RwaEvent {
        name: "RecoverySuccess",
        prefix: "recovery_success",
        topics: &["address", "address"],
        format: ScSpecEventDataFormat::Map,
        data: &[],
    },
];

fn assert_rwa_events(wasm: &[u8], label: &str, expected: &[&[RwaEvent]]) {
    let entries = spec(wasm);
    for want in expected.iter().flat_map(|s| s.iter()) {
        let ev = entries
            .iter()
            .find_map(|e| match e {
                ScSpecEntry::EventV0(ev) if ev.name.0.to_utf8_string_lossy() == want.name => {
                    Some(ev)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label}: no `{}` event", want.name));
        let prefix: std::vec::Vec<_> =
            ev.prefix_topics.iter().map(|t| t.0.to_utf8_string_lossy()).collect();
        assert_eq!(prefix, [want.prefix], "{label}: `{}` event name", want.name);
        let topics: std::vec::Vec<_> = ev
            .params
            .iter()
            .filter(|p| p.location == ScSpecEventParamLocationV0::TopicList)
            .map(|p| ty(&p.type_))
            .collect();
        assert!(
            topics == want.topics.iter().map(|t| t.to_string()).collect::<std::vec::Vec<_>>(),
            "{label}: `{}` topics are {topics:?}, the RWA token's are {:?}",
            want.name,
            want.topics
        );
        assert_eq!(ev.data_format, want.format, "{label}: `{}` data format", want.name);
        let data: std::vec::Vec<_> = ev
            .params
            .iter()
            .filter(|p| p.location == ScSpecEventParamLocationV0::Data)
            .map(|p| p.name.to_utf8_string_lossy())
            .collect();
        for key in want.data {
            assert!(data.iter().any(|d| d == key), "{label}: `{}` data has no `{key}`", want.name);
        }
    }
}

#[test]
fn light_has_the_rwa_event_layouts_it_carries() {
    assert_rwa_events(LIGHT, "light", &[RWA_EVENTS, ACCESS_CONTROL_EVENTS]);
}

#[test]
fn standard_has_the_rwa_event_layouts() {
    assert_rwa_events(
        STANDARD,
        "standard",
        &[RWA_EVENTS, RWA_EVENTS_STANDARD, ACCESS_CONTROL_EVENTS],
    );
}

#[test]
fn standard_debt_has_the_rwa_event_layouts() {
    assert_rwa_events(
        STANDARD_DEBT,
        "standard-debt",
        &[RWA_EVENTS, RWA_EVENTS_STANDARD, ACCESS_CONTROL_EVENTS],
    );
}

// `upgrade` does not check the stored layout version. Against the real
// wasm, with the stored version older and then newer than the build's, the
// upgrade goes through and the new code runs — so a version check refusing an
// older or a newer layout, as a contract error or a panic, fails this.
#[test]
fn upgrade_goes_through_whatever_storage_version_is_stored() {
    for stored in [0u32, 2] {
        let env = Env::default();
        env.mock_all_auths();
        let owner = Address::generate(&env);
        let attributes = cmtat_token::TokenAttributes {
            name: String::from_str(&env, "Test"),
            symbol: String::from_str(&env, "TST"),
            decimals: 0,
            token_id: String::from_str(&env, "id"),
        };
        let id = env.register(
            LIGHT,
            (
                owner.clone(),
                None::<Address>,
                attributes,
                cmtat_token::TokenConfig::reference_default(),
            ),
        );
        let token = cmtat_token::CmtatTokenClient::new(&env, &id);
        // `InstanceKey::StorageVersion`, a unit variant: encoded as a one-symbol vec.
        let key: Vec<Symbol> = soroban_sdk::vec![&env, Symbol::new(&env, "StorageVersion")];
        env.as_contract(&id, || env.storage().instance().set(&key, &stored));
        assert_eq!(token.storage_version(), stored);

        let standard = env.deployer().upload_contract_wasm(STANDARD);
        token.upgrade(&standard, &owner);
        assert_eq!(
            id.executable(),
            Some(soroban_sdk::Executable::Wasm(standard)),
            "stored {stored}: the token now runs the new code"
        );
        assert_eq!(
            token.storage_version(),
            stored,
            "the stored version is a label, left as written"
        );
        token.mint(&owner, &5, &owner);
        assert_eq!(token.balance(&owner), 5, "stored {stored}: and the new code runs");
    }
}

const VARIANTS: &[(&str, &[u8])] =
    &[("light", LIGHT), ("standard", STANDARD), ("standard_debt", STANDARD_DEBT)];

fn test_attributes(env: &Env) -> cmtat_token::TokenAttributes {
    cmtat_token::TokenAttributes {
        name: String::from_str(env, "Bond 2031"),
        symbol: String::from_str(env, "B31"),
        decimals: 2,
        token_id: String::from_str(env, "CH0012345678"),
    }
}

// Construction announces the configuration, the code the
// contract runs and the three attributes, in that order. Built by hand rather
// than from the event structs, so this pins the wire shape an indexer reads
// in each shipped build: a renamed field or topic fails it.
#[test]
fn every_variant_announces_its_construction_and_code() {
    use soroban_sdk::{testutils::Events as _, IntoVal, Map};

    for (label, wasm) in VARIANTS {
        let env = Env::default();
        env.mock_all_auths();
        let owner = Address::generate(&env);
        let attributes = test_attributes(&env);
        let config = cmtat_token::TokenConfig {
            pause_affects_mint: true,
            pause_affects_burn: false,
            allow_self_burn: true,
        };
        let hash: BytesN<32> = env.deployer().upload_contract_wasm(*wasm);
        let id = env.register(*wasm, (owner.clone(), None::<Address>, attributes, config));

        let event = |name: &str, fields: &[(&str, Val)]| {
            let mut data: Map<Symbol, Val> = Map::new(&env);
            for (key, value) in fields {
                data.set(Symbol::new(&env, key), *value);
            }
            let topics: Vec<Val> = soroban_sdk::vec![&env, Symbol::new(&env, name).into_val(&env)];
            (topics, data.into_val(&env))
        };
        let (mut constructed_topics, constructed_data) = event(
            "constructed",
            &[
                ("role_provider", ().into_val(&env)),
                ("decimals", 2u32.into_val(&env)),
                ("pause_affects_mint", true.into_val(&env)),
                ("pause_affects_burn", false.into_val(&env)),
                ("allow_self_burn", true.into_val(&env)),
                ("wasm_hash", hash.into_val(&env)),
            ],
        );
        constructed_topics.push_back(owner.into_val(&env));
        let (name_topics, name_data) =
            event("name", &[("name", String::from_str(&env, "Bond 2031").into_val(&env))]);
        let (symbol_topics, symbol_data) =
            event("symbol", &[("symbol", String::from_str(&env, "B31").into_val(&env))]);
        let (id_topics, id_data) = event(
            "token_id",
            &[("token_id", String::from_str(&env, "CH0012345678").into_val(&env))],
        );

        let expected: Vec<(Address, Vec<Val>, Val)> = soroban_sdk::vec![
            &env,
            (id.clone(), constructed_topics, constructed_data),
            (id.clone(), name_topics, name_data),
            (id.clone(), symbol_topics, symbol_data),
            (id, id_topics, id_data),
        ];
        assert_eq!(env.events().all(), expected, "{label}");
    }
}

// A wasm swap takes effect only once the invocation completes, so
// `Upgraded` is published by the outgoing code. It must name what was
// installed, by hash, and label the version it carries as the replaced one.
// Built by hand rather than from the event struct, so this pins the wire
// shape an indexer reads: `["upgraded", new_wasm_hash]`, data
// `{ previous_version }`. Every build carries the same `CONTRACT_VERSION`, so
// this cannot tell the previous version from the new one; nothing running in
// the outgoing code could emit the new one anyway. The hash is what differs.
// Each variant is the outgoing build once, since each emits its own event.
#[test]
fn upgraded_names_the_installed_code_and_the_replaced_version() {
    use soroban_sdk::{testutils::Events as _, IntoVal, Map};

    for (i, (label, outgoing)) in VARIANTS.iter().enumerate() {
        let (_, incoming) = VARIANTS[(i + 1) % VARIANTS.len()];
        let env = Env::default();
        env.mock_all_auths();
        let owner = Address::generate(&env);
        let id = env.register(
            *outgoing,
            (
                owner.clone(),
                None::<Address>,
                test_attributes(&env),
                cmtat_token::TokenConfig::reference_default(),
            ),
        );
        let token = cmtat_token::CmtatTokenClient::new(&env, &id);

        let installed: BytesN<32> = env.deployer().upload_contract_wasm(incoming);
        token.upgrade(&installed, &owner);

        let topics: Vec<Val> = soroban_sdk::vec![
            &env,
            Symbol::new(&env, "upgraded").into_val(&env),
            installed.into_val(&env)
        ];
        let mut data: Map<Symbol, Val> = Map::new(&env);
        data.set(
            Symbol::new(&env, "previous_version"),
            String::from_str(&env, cmtat_token::CONTRACT_VERSION).into_val(&env),
        );
        let expected: Vec<(Address, Vec<Val>, Val)> =
            soroban_sdk::vec![&env, (id.clone(), topics, data.into_val(&env))];
        assert_eq!(env.events().all(), expected, "outgoing {label}");
    }
}
