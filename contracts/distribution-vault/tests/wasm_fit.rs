//! `open_claims` with every contract running as Wasm: excluding accounts does
//! not change what it reads.
//!
//! The denominator is the snapshot's whole supply, one read of the
//! engine, so `open_claims` reads no excluded account. Each excluded account
//! is one flag entry, read only when that account is paid. This is the
//! property that lets the vault exclude any number of accounts: past a
//! network limit, a funded distribution with no `claim_deadline` could be
//! neither opened nor reclaimed (`security-notes.md` SN-22), so the test holds
//! it against the compiled contracts rather than the natively registered ones
//! the unit tests use.
//!
//! # This requires a prior wasm build
//!
//! `include_bytes!` reads `target/`, which `scripts/check.sh` builds before it
//! runs the tests.

use cmtat_token::{CmtatTokenClient, TokenAttributes, TokenConfig};
use distribution_vault::DistributionVaultContractClient;
use soroban_sdk::testutils::{Address as _, Ledger as _};
use soroban_sdk::{token, Address, Env, MuxedAddress, String};

const TOKEN: &[u8] =
    include_bytes!("../../../target/wasm32v1-none/release/cmtat_token_standard_debt.wasm");
const ENGINE: &[u8] = include_bytes!("../../../target/wasm32v1-none/release/snapshot_engine.wasm");
const VAULT: &[u8] =
    include_bytes!("../../../target/wasm32v1-none/release/distribution_vault.wasm");

const TX_MEMORY_LIMIT: i64 = 41_943_040;
const TX_INSTRUCTION_LIMIT: i64 = 400_000_000;
const TX_FOOTPRINT_LIMIT: u32 = 400;

struct Measured {
    footprint: u32,
    mem_bytes: i64,
    instructions: i64,
}

/// `open_claims` with `excluded` funded accounts flagged ineligible, every
/// contract as Wasm.
fn open_claims_with_excluded(excluded: u32) -> Measured {
    let env = Env::default();
    env.mock_all_auths();
    env.cost_estimate().budget().reset_unlimited();
    let owner = Address::generate(&env);
    let attributes = TokenAttributes {
        name: String::from_str(&env, "T"),
        symbol: String::from_str(&env, "T"),
        decimals: 0,
        token_id: String::from_str(&env, "id"),
    };
    let token = env.register(
        TOKEN,
        (owner.clone(), None::<Address>, attributes, TokenConfig::reference_default()),
    );
    let engine = env.register(ENGINE, (owner.clone(), None::<Address>, token.clone()));
    let token_client = CmtatTokenClient::new(&env, &token);
    token_client.set_snapshot_engine(&owner, &Some(engine.clone()));
    env.ledger().set_timestamp(500);
    snapshot_engine::SnapshotEngineContractClient::new(&env, &engine)
        .schedule_snapshot(&owner, &1_000);

    let vault = env.register(VAULT, (owner.clone(), None::<Address>, engine.clone()));
    let client = DistributionVaultContractClient::new(&env, &vault);
    let settlement = env.register_stellar_asset_contract_v2(Address::generate(&env)).address();
    token::StellarAssetClient::new(&env, &settlement).mint(&owner, &1_000_000);

    let holder = Address::generate(&env);
    token_client.mint(MuxedAddress::from(holder), &1_000, &owner);
    let id = client.create_distribution(&owner, &settlement, &1_000, &1_000, &None);
    client.deposit(&owner, &id);
    for _ in 0..excluded {
        let account = Address::generate(&env);
        env.cost_estimate().budget().reset_unlimited();
        token_client.mint(MuxedAddress::from(account.clone()), &1, &owner);
        client.set_eligibility(&owner, &account, &false);
    }
    env.ledger().set_timestamp(1_001);

    env.cost_estimate().budget().reset_unlimited();
    client.open_claims(&owner, &id);
    let r = env.cost_estimate().resources();
    Measured {
        footprint: r.disk_read_entries + r.memory_read_entries + r.write_entries,
        mem_bytes: r.mem_bytes,
        instructions: r.instructions,
    }
}

#[test]
fn open_claims_reads_no_excluded_account_with_every_contract_as_wasm() {
    extern crate std;

    let none = open_claims_with_excluded(0);
    let many = open_claims_with_excluded(200);
    std::println!(
        "open_claims, all Wasm: 0 excluded footprint {}, 200 excluded footprint {} \
         ({} bytes, {} instructions)",
        none.footprint,
        many.footprint,
        many.mem_bytes,
        many.instructions
    );

    assert_eq!(none.footprint, many.footprint, "an excluded account must cost open_claims nothing");
    assert!(many.footprint <= TX_FOOTPRINT_LIMIT);
    // Memory and instructions grow in this harness with all the state the test
    // has written, not only with what the call reads; held to the limits, not
    // compared.
    assert!(many.mem_bytes <= TX_MEMORY_LIMIT, "memory {}", many.mem_bytes);
    assert!(many.instructions <= TX_INSTRUCTION_LIMIT, "instructions {}", many.instructions);
}
