//! The stored layout: it changes only by addition.
//!
//! `upgrade` does not check a layout version, and a struct read is tolerant
//! (CAP-86), so a layout break is silent until a live token misreads its own
//! storage. This test is what stands in the way: it renders every type the
//! token stores, from each type's own contract-spec entry, and compares it
//! with the register checked in beside this crate, `storage-layout.txt`.
//!
//! - Identical: passes.
//! - Additive — a new storage key, a new enum variant, or a new `Option` field
//!   on a stored struct that is neither an argument nor part of a key: fails,
//!   and says to re-run with `UPDATE_STORAGE_LAYOUT=1`, which rewrites the
//!   register so the addition is reviewed as a diff.
//! - Anything else — a removed or renamed field or variant, a changed type, a
//!   non-`Option` field, any field added to a struct that is passed in or is
//!   part of a key (a key is matched by its exact encoding, so a new field
//!   orphans every entry under it): fails, and the register is not rewritten.
//!   That change needs a migration design first.
//!
//! Which value type is stored under which key is not in any spec entry, so
//! `KEY_VALUES` lists it, and `every_key_holds_what_the_register_names` holds
//! that list to the code: it drives every setter and checks the encoding of
//! what each key then holds. A renamed type, or `T` widened to `option<T>`, is
//! refused although old data would read; the register is then edited by hand,
//! which shows in its diff.
//!
//! Run only with `standard` and `debt` on, the fullest variant: Light and
//! Standard store a subset of these keys and types.

extern crate std;

use std::collections::BTreeMap;
use std::format;
use std::string::{String, ToString};
use std::vec::Vec;

use soroban_sdk::xdr::{Limits, ReadXdr, ScSpecEntry, ScSpecTypeDef, ScSpecUdtUnionCaseV0};

use crate::allowance::Allowance;
use crate::config::{
    CreditEvents, CurrencyContract, DebtIdentifier, DebtInformation, DebtInstrument, Document,
    TokenAttributes, TokenConfig,
};
use crate::storage::{AllowanceKey, DataKey, InstanceKey};

/// Stored structs that are also contract arguments, directly or nested: they
/// take no new field at all (D-26).
const ARGUMENT_STRUCTS: &[&str] = &[
    "TokenConfig",
    "TokenAttributes",
    "CreditEvents",
    "DebtInformation",
    "DebtInstrument",
    "DebtIdentifier",
];

/// The value stored under each key, by hand: no spec entry records it.
const KEY_VALUES: &[(&str, &str)] = &[
    ("InstanceKey::StorageVersion", "u32"),
    ("InstanceKey::Owner", "address"),
    ("InstanceKey::PendingOwner", "(address, u32)"),
    ("InstanceKey::RoleProvider", "option<address>"),
    ("InstanceKey::Config", "TokenConfig"),
    ("InstanceKey::Attributes", "TokenAttributes"),
    ("InstanceKey::Paused", "bool"),
    ("InstanceKey::Deactivated", "bool"),
    ("InstanceKey::TotalSupply", "i128"),
    ("InstanceKey::RuleEngine", "option<address>"),
    ("InstanceKey::Terms", "Document"),
    ("InstanceKey::Information", "string"),
    ("InstanceKey::MetaData", "string"),
    ("InstanceKey::Debt", "DebtInformation"),
    ("InstanceKey::CreditEvents", "CreditEvents"),
    ("InstanceKey::SnapshotEngine", "option<address>"),
    ("InstanceKey::SnapshotEngineBoundSince", "u64"),
    ("InstanceKey::DocumentRegistry", "option<address>"),
    ("DataKey::Balance", "i128"),
    ("DataKey::FrozenTokens", "i128"),
    ("DataKey::AddressFrozen", "bool"),
    ("DataKey::Allowance", "Allowance"),
    ("DataKey::RoleMember", "u32"),
    ("DataKey::RoleAccount", "address"),
    ("DataKey::RoleCount", "u32"),
    ("DataKey::RoleAdmin", "u64"),
];

fn ty(t: &ScSpecTypeDef) -> String {
    match t {
        ScSpecTypeDef::Bool => "bool".into(),
        ScSpecTypeDef::U32 => "u32".into(),
        ScSpecTypeDef::I32 => "i32".into(),
        ScSpecTypeDef::U64 => "u64".into(),
        ScSpecTypeDef::I64 => "i64".into(),
        ScSpecTypeDef::U128 => "u128".into(),
        ScSpecTypeDef::I128 => "i128".into(),
        ScSpecTypeDef::String => "string".into(),
        ScSpecTypeDef::Symbol => "symbol".into(),
        ScSpecTypeDef::Bytes => "bytes".into(),
        ScSpecTypeDef::Address => "address".into(),
        ScSpecTypeDef::BytesN(b) => format!("bytes<{}>", b.n),
        ScSpecTypeDef::Option(o) => format!("option<{}>", ty(&o.value_type)),
        ScSpecTypeDef::Vec(v) => format!("vec<{}>", ty(&v.element_type)),
        ScSpecTypeDef::Map(m) => format!("map<{}, {}>", ty(&m.key_type), ty(&m.value_type)),
        ScSpecTypeDef::Tuple(t) => {
            format!("({})", t.value_types.iter().map(ty).collect::<Vec<_>>().join(", "))
        }
        ScSpecTypeDef::Udt(u) => u.name.to_utf8_string_lossy(),
        other => format!("{other:?}"),
    }
}

/// `name -> (kind, member -> type)`, from one type's spec entry.
type Layout = BTreeMap<String, (String, BTreeMap<String, String>)>;

fn add(layout: &mut Layout, xdr: &[u8]) {
    let entry = ScSpecEntry::from_xdr(xdr, Limits::none()).expect("a contract-spec entry");
    let (name, kind, members) = match entry {
        ScSpecEntry::UdtStructV0(s) => (
            s.name.to_utf8_string_lossy(),
            "struct",
            s.fields.iter().map(|f| (f.name.to_utf8_string_lossy(), ty(&f.type_))).collect(),
        ),
        ScSpecEntry::UdtUnionV0(u) => (
            u.name.to_utf8_string_lossy(),
            "enum",
            u.cases
                .iter()
                .map(|c| match c {
                    ScSpecUdtUnionCaseV0::VoidV0(v) => {
                        (v.name.to_utf8_string_lossy(), String::new())
                    }
                    ScSpecUdtUnionCaseV0::TupleV0(t) => (
                        t.name.to_utf8_string_lossy(),
                        t.type_.iter().map(ty).collect::<Vec<_>>().join(", "),
                    ),
                })
                .collect(),
        ),
        other => panic!("unexpected spec entry {other:?}"),
    };
    layout.insert(name, (kind.to_string(), members));
}

fn current() -> Layout {
    let mut l = Layout::new();
    add(&mut l, &InstanceKey::spec_xdr());
    add(&mut l, &DataKey::spec_xdr());
    add(&mut l, &AllowanceKey::spec_xdr());
    add(&mut l, &Allowance::spec_xdr());
    add(&mut l, &TokenConfig::spec_xdr());
    add(&mut l, &TokenAttributes::spec_xdr());
    add(&mut l, &Document::spec_xdr());
    add(&mut l, &CreditEvents::spec_xdr());
    add(&mut l, &DebtIdentifier::spec_xdr());
    add(&mut l, &DebtInstrument::spec_xdr());
    add(&mut l, &CurrencyContract::spec_xdr());
    add(&mut l, &DebtInformation::spec_xdr());
    let keys = KEY_VALUES.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    l.insert("(key values)".into(), ("map".into(), keys));
    closed(&l);
    l
}

/// User-defined type names in a rendered type.
fn udts(t: &str) -> Vec<String> {
    t.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|w| w.chars().next().is_some_and(|c| c.is_ascii_uppercase()))
        .map(|w| w.to_string())
        .collect()
}

/// The register covers every type it names, and every key variant has a value.
fn closed(l: &Layout) {
    for (name, (_, members)) in l {
        for (m, t) in members {
            for u in
                udts(t).into_iter().chain(if name == "(key values)" { udts(t) } else { Vec::new() })
            {
                assert!(
                    l.contains_key(&u),
                    "{name}.{m} names {u}, which the register does not render"
                );
            }
        }
    }
    let values = &l["(key values)"].1;
    for keys in ["InstanceKey", "DataKey"] {
        for variant in l[keys].1.keys() {
            assert!(
                values.contains_key(&format!("{keys}::{variant}")),
                "{keys}::{variant} has no row in KEY_VALUES"
            );
        }
    }
}

/// Structs inside a storage key, found from the key enums' payloads.
fn key_structs(l: &Layout) -> Vec<String> {
    let mut out = Vec::new();
    for keys in ["InstanceKey", "DataKey"] {
        if let Some((_, cases)) = l.get(keys) {
            for t in cases.values() {
                out.extend(udts(t));
            }
        }
    }
    out
}

fn render(l: &Layout) -> String {
    let mut out = String::from(
        "# The token's stored layout. Generated by `storage_layout.rs`; rewrite\n\
         # only with UPDATE_STORAGE_LAYOUT=1, which refuses a non-additive change.\n",
    );
    for (name, (kind, members)) in l {
        out += &format!("\n{kind} {name}\n");
        for (m, t) in members {
            out += &if t.is_empty() { format!("  {m}\n") } else { format!("  {m}: {t}\n") };
        }
    }
    out
}

fn parse(text: &str) -> Layout {
    let mut l = Layout::new();
    let mut at: Option<String> = None;
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if let Some(m) = line.strip_prefix("  ") {
            let (name, t) = m.split_once(": ").unwrap_or((m, ""));
            l.get_mut(at.as_ref().unwrap()).unwrap().1.insert(name.into(), t.into());
        } else {
            let (kind, name) = line.split_once(' ').expect("`kind name`");
            l.insert(name.into(), (kind.into(), BTreeMap::new()));
            at = Some(name.into());
        }
    }
    l
}

/// Why `now` is not an additive change from `was`, if it is not.
fn breaks(was: &Layout, now: &Layout) -> Vec<String> {
    let mut out = Vec::new();
    for (name, (kind, members)) in was {
        let Some((now_kind, now_members)) = now.get(name) else {
            out.push(format!("{name} is no longer stored"));
            continue;
        };
        if kind != now_kind {
            out.push(format!("{name} changed from {kind} to {now_kind}"));
        }
        for (m, t) in members {
            match now_members.get(m) {
                None => out.push(format!("{name}.{m} was removed or renamed")),
                Some(n) if n != t => out.push(format!("{name}.{m} changed type: {t} -> {n}")),
                _ => {}
            }
        }
        for (m, t) in now_members.iter().filter(|(m, _)| !members.contains_key(*m)) {
            if kind != "struct" {
                continue;
            }
            if ARGUMENT_STRUCTS.contains(&name.as_str()) {
                out.push(format!("{name}.{m} added to a struct that is also an argument"));
            } else if key_structs(was).contains(name) {
                out.push(format!("{name}.{m} added to a struct that is part of a storage key"));
            } else if !t.starts_with("option<") {
                out.push(format!("{name}.{m} added as {t}, not an option"));
            }
        }
    }
    out
}

#[test]
fn the_stored_layout_changes_only_by_addition() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/storage-layout.txt");
    let now = current();
    let text = render(&now);
    let was = std::fs::read_to_string(path).map(|t| parse(&t)).unwrap_or_default();
    if was == now {
        return;
    }
    let broken = breaks(&was, &now);
    assert!(
        broken.is_empty(),
        "the stored layout changed in a way an older build cannot read:\n  {}\n\
         That needs a migration design first; the register is not rewritten.",
        broken.join("\n  ")
    );
    if std::env::var("UPDATE_STORAGE_LAYOUT").is_ok() {
        std::fs::write(path, &text).unwrap();
        return;
    }
    panic!(
        "the stored layout has an additive change; review it and re-run with \
         UPDATE_STORAGE_LAYOUT=1 to update storage-layout.txt"
    );
}

#[test]
fn a_removed_field_a_changed_type_and_a_field_on_an_argument_struct_are_refused() {
    let was = parse("struct Allowance\n  amount: i128\n\nstruct TokenConfig\n  a: bool\n");
    let ok = parse(
        "struct Allowance\n  amount: i128\n  memo: option<string>\n\nstruct TokenConfig\n  a: bool\n",
    );
    assert!(breaks(&was, &ok).is_empty());
    for bad in [
        "struct Allowance\n  amount: u64\n\nstruct TokenConfig\n  a: bool\n",
        "struct Allowance\n  value: i128\n\nstruct TokenConfig\n  a: bool\n",
        "struct Allowance\n  amount: i128\n  memo: string\n\nstruct TokenConfig\n  a: bool\n",
        "struct Allowance\n  amount: i128\n\nstruct TokenConfig\n  a: bool\n  b: option<bool>\n",
    ] {
        assert!(!breaks(&was, &parse(bad)).is_empty(), "{bad}");
    }
}

#[test]
fn a_field_on_a_key_struct_is_refused() {
    let was =
        parse("enum DataKey\n  Allowance: AllowanceKey\n\nstruct AllowanceKey\n  owner: address\n");
    let now = parse(
        "enum DataKey\n  Allowance: AllowanceKey\n\nstruct AllowanceKey\n  memo: option<u32>\n  owner: address\n",
    );
    assert!(!breaks(&was, &now).is_empty());
}

/// What each key holds once every setter has run, against `KEY_VALUES`.
fn holds(expected: &str, v: &soroban_sdk::xdr::ScVal, l: &Layout) -> bool {
    use soroban_sdk::xdr::ScVal;
    if let Some(inner) = expected.strip_prefix("option<").and_then(|s| s.strip_suffix('>')) {
        return matches!(v, ScVal::Void) || holds(inner, v, l);
    }
    if let Some(inner) = expected.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(", ").collect();
        return match v {
            ScVal::Vec(Some(items)) => {
                items.len() == parts.len() && items.iter().zip(&parts).all(|(i, p)| holds(p, i, l))
            }
            _ => false,
        };
    }
    match (expected, v) {
        ("bool", ScVal::Bool(_))
        | ("u32", ScVal::U32(_))
        | ("u64", ScVal::U64(_))
        | ("i128", ScVal::I128(_))
        | ("address", ScVal::Address(_))
        | ("string", ScVal::String(_)) => true,
        (udt, ScVal::Map(Some(map))) => match l.get(udt) {
            Some((kind, fields)) if kind == "struct" => {
                let keys: Vec<String> = map
                    .iter()
                    .map(|e| match &e.key {
                        ScVal::Symbol(s) => s.to_utf8_string_lossy(),
                        other => format!("{other:?}"),
                    })
                    .collect();
                keys.len() == fields.len() && keys.iter().all(|k| fields.contains_key(k))
            }
            _ => false,
        },
        (udt, ScVal::Vec(Some(items))) => match (l.get(udt), items.first()) {
            (Some((kind, cases)), Some(ScVal::Symbol(s))) if kind == "enum" => {
                cases.contains_key(&s.to_utf8_string_lossy())
            }
            _ => false,
        },
        _ => false,
    }
}

#[test]
fn every_key_holds_what_the_register_names() {
    use crate::config::DebtInformation;
    use crate::{CmtatToken, CmtatTokenClient};
    use soroban_sdk::testutils::Address as _;
    use soroban_sdk::xdr::ScVal;
    use soroban_sdk::{Address, BytesN, Env, IntoVal, MuxedAddress, Symbol, TryFromVal, Val};

    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let attributes = TokenAttributes {
        name: soroban_sdk::String::from_str(&env, "Test"),
        symbol: soroban_sdk::String::from_str(&env, "TST"),
        decimals: 0,
        token_id: soroban_sdk::String::from_str(&env, "id"),
    };
    let id = env.register(
        CmtatToken,
        (owner.clone(), None::<Address>, attributes, TokenConfig::reference_default()),
    );
    let t = CmtatTokenClient::new(&env, &id);
    let s = |v: &str| soroban_sdk::String::from_str(&env, v);
    let (alice, bob, carol, dave, eve) = (
        Address::generate(&env),
        Address::generate(&env),
        Address::generate(&env),
        Address::generate(&env),
        Address::generate(&env),
    );
    let ledger = env.ledger().sequence();

    t.mint(MuxedAddress::from(alice.clone()), &100, &owner);
    t.approve(&alice, &bob, &10, &(ledger + 100));
    t.set_address_frozen(&carol, &true, &owner);
    t.freeze_partial_tokens(&alice, &5, &owner);
    t.grant_role(&dave, &Symbol::new(&env, "minter"), &owner);
    t.set_role_admin(&Symbol::new(&env, "minter"), &Symbol::new(&env, "pauser"));
    t.set_terms(&owner, &s("terms"), &s("uri"), &BytesN::from_array(&env, &[1; 32]));
    t.set_information(&owner, &s("info"));
    t.set_meta_data(&owner, &s("meta"));
    let mut debt = DebtInformation::empty(&env);
    debt.debt_instrument.currency_contract = CurrencyContract::Contract(Address::generate(&env));
    t.set_debt(&owner, &debt);
    t.set_credit_events(
        &owner,
        &CreditEvents { flag_default: true, flag_redeemed: false, rating: s("A") },
    );
    t.set_rule_engine(&owner, &Some(Address::generate(&env)));
    t.set_document_registry(&owner, &Some(Address::generate(&env)));
    let engine = env.register(
        snapshot_engine::SnapshotEngineContract,
        (owner.clone(), None::<Address>, id.clone()),
    );
    t.set_snapshot_engine(&owner, &Some(engine));
    t.transfer_admin_role(&eve, &(ledger + 100));
    t.pause(&owner);
    t.deactivate_contract(&owner);

    let role = cmtat_types::roles::MINTER;
    let instance = |k: InstanceKey| -> Val { k.into_val(&env) };
    let data = |k: DataKey| -> Val { k.into_val(&env) };
    let keys: Vec<(&str, Val, bool)> = std::vec![
        ("InstanceKey::StorageVersion", instance(InstanceKey::StorageVersion), true),
        ("InstanceKey::Owner", instance(InstanceKey::Owner), true),
        ("InstanceKey::PendingOwner", instance(InstanceKey::PendingOwner), true),
        ("InstanceKey::RoleProvider", instance(InstanceKey::RoleProvider), true),
        ("InstanceKey::Config", instance(InstanceKey::Config), true),
        ("InstanceKey::Attributes", instance(InstanceKey::Attributes), true),
        ("InstanceKey::Paused", instance(InstanceKey::Paused), true),
        ("InstanceKey::Deactivated", instance(InstanceKey::Deactivated), true),
        ("InstanceKey::TotalSupply", instance(InstanceKey::TotalSupply), true),
        ("InstanceKey::RuleEngine", instance(InstanceKey::RuleEngine), true),
        ("InstanceKey::Terms", instance(InstanceKey::Terms), true),
        ("InstanceKey::Information", instance(InstanceKey::Information), true),
        ("InstanceKey::MetaData", instance(InstanceKey::MetaData), true),
        ("InstanceKey::Debt", instance(InstanceKey::Debt), true),
        ("InstanceKey::CreditEvents", instance(InstanceKey::CreditEvents), true),
        ("InstanceKey::SnapshotEngine", instance(InstanceKey::SnapshotEngine), true),
        (
            "InstanceKey::SnapshotEngineBoundSince",
            instance(InstanceKey::SnapshotEngineBoundSince),
            true
        ),
        ("InstanceKey::DocumentRegistry", instance(InstanceKey::DocumentRegistry), true),
        ("DataKey::Balance", data(DataKey::Balance(alice.clone())), false),
        ("DataKey::FrozenTokens", data(DataKey::FrozenTokens(alice.clone())), false),
        ("DataKey::AddressFrozen", data(DataKey::AddressFrozen(carol.clone())), false),
        (
            "DataKey::Allowance",
            data(DataKey::Allowance(AllowanceKey { owner: alice.clone(), spender: bob.clone() })),
            false,
        ),
        ("DataKey::RoleMember", data(DataKey::RoleMember(dave.clone(), role)), false),
        ("DataKey::RoleAccount", data(DataKey::RoleAccount(role, 0)), false),
        ("DataKey::RoleCount", data(DataKey::RoleCount(role)), false),
        ("DataKey::RoleAdmin", data(DataKey::RoleAdmin(role)), false),
    ];
    let checked: Vec<&str> = keys.iter().map(|(n, _, _)| *n).collect();
    let listed: Vec<&str> = KEY_VALUES.iter().map(|(n, _)| *n).collect();
    assert_eq!(checked, listed, "every KEY_VALUES row is exercised here, in order");

    let layout = current();
    for ((name, key, in_instance), (_, expected)) in keys.iter().zip(KEY_VALUES) {
        let raw: Option<Val> = env.as_contract(&id, || {
            if *in_instance {
                env.storage().instance().get(key)
            } else {
                env.storage().persistent().get(key)
            }
        });
        let raw = raw.unwrap_or_else(|| panic!("{name}: nothing stored after every setter ran"));
        let v = ScVal::try_from_val(&env, &raw).unwrap();
        assert!(holds(expected, &v, &layout), "{name} holds {v:?}, not the register's {expected}");
    }
}
