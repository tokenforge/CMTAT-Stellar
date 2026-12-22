//! **Measurement probe: the largest batch that fits, with every contract as
//! Wasm.** Not a gate. It produces the figures `security-notes.md` SN-22 and
//! `reference-divergence.md` D-55 quote, from the artifacts this tree builds,
//! so they can be re-measured by anyone rather than taken on trust:
//!
//! ```sh
//! ./scripts/build-wasm.sh
//! cargo test -p cmtat-token --test wasm_fit_probe -- --ignored --nocapture
//! ```
//!
//! # Method
//!
//! Every contract runs as its compiled Wasm — the Standard+Debt token, the
//! snapshot engine, the vault, the rule engine and its rules — because each
//! cross-contract call starts a Wasm instance whose memory a natively
//! registered contract does not pay (SN-22). For each scenario and size `n`, a
//! fresh environment is built, the call is made with the budget unlimited and
//! resource enforcement off, and its resources are compared with
//! `InvocationResourceLimits::mainnet()` exactly as the host compares them
//! (`soroban-env-host` `invocation_metering.rs`): instructions, memory, the
//! footprint (disk reads + in-memory reads + writes), disk reads, write entries
//! and bytes, and contract events. The largest `n` within every limit is the
//! fit; the limit `n + 1` exceeds is the one that binds.
//!
//! Holders are funded before any snapshot falls due and do not move again, so
//! a read falls through to the token: the costlier path on memory and
//! instructions, but the cheapest on the footprint. An account with a long
//! snapshot history reads one more ledger entry per doubling of that history,
//! so against long histories the footprint binds below these figures.
//!
//! **Excluded accounts.** Each holder in a push reads its own eligibility
//! flag, one entry whether set or absent, and an excluded holder is skipped
//! before any transfer, so the costliest batch is one where nobody is
//! excluded: that is what is measured. `open_claims` reads no excluded
//! account; it is measured with none and with a hundred.
//!
//! Needs the wasm built first, like `variant_wasm.rs`.

#![cfg(feature = "standard")]

extern crate std;

use cmtat_token::{CmtatTokenClient, TokenAttributes, TokenConfig};
use distribution_vault::{DistributionVaultContractClient, ScheduledPayment};
use rule_engine::RuleEngineContractClient;
use rule_whitelist::RuleWhitelistContractClient;
use snapshot_engine::SnapshotEngineContractClient;
use soroban_sdk::testutils::{Address as _, Ledger as _};
use soroban_sdk::xdr::{AccountId, PublicKey, ScAddress, Uint256};
use soroban_sdk::{token, Address, Env, MuxedAddress, String, TryFromVal, Vec};
use std::format;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::println;
use std::string::String as StdString;

const TOKEN: &[u8] =
    include_bytes!("../../../target/wasm32v1-none/release/cmtat_token_standard_debt.wasm");
const ENGINE: &[u8] = include_bytes!("../../../target/wasm32v1-none/release/snapshot_engine.wasm");
const VAULT: &[u8] =
    include_bytes!("../../../target/wasm32v1-none/release/distribution_vault.wasm");
const RULE_ENGINE: &[u8] = include_bytes!("../../../target/wasm32v1-none/release/rule_engine.wasm");
const WHITELIST: &[u8] =
    include_bytes!("../../../target/wasm32v1-none/release/rule_whitelist.wasm");

// `InvocationResourceLimits::mainnet()` in soroban-sdk 28.0.0.
const INSTRUCTIONS: i64 = 400_000_000;
const MEMORY: i64 = 41_943_040;
const LEDGER_ENTRIES: u32 = 400;
const DISK_READ_ENTRIES: u32 = 200;
const DISK_READ_BYTES: u32 = 200_000;
const WRITE_ENTRIES: u32 = 200;
const WRITE_BYTES: u32 = 132_096;
const EVENTS: u32 = 16_384;

/// One measured call: whether it ran, and what it used.
struct Outcome {
    ran: bool,
    mem: i64,
    instructions: i64,
    /// The first limit exceeded, in the host's order; `None` when it fits.
    exceeded: Option<&'static str>,
}

impl Outcome {
    fn fits(&self) -> bool {
        self.ran && self.exceeded.is_none()
    }
}

/// Run `call` with the budget unlimited and enforcement off, and judge its
/// resources as the host would.
fn measure(env: &Env, call: impl FnOnce()) -> Outcome {
    env.cost_estimate().disable_resource_limits();
    env.cost_estimate().budget().reset_unlimited();
    let ran = catch_unwind(AssertUnwindSafe(call)).is_ok();
    let r = env.cost_estimate().resources();
    let footprint = r.disk_read_entries + r.memory_read_entries + r.write_entries;
    let exceeded = if r.instructions > INSTRUCTIONS {
        Some("instructions")
    } else if r.mem_bytes > MEMORY {
        Some("memory")
    } else if footprint > LEDGER_ENTRIES {
        Some("footprint")
    } else if r.disk_read_entries > DISK_READ_ENTRIES || r.disk_read_bytes > DISK_READ_BYTES {
        Some("disk reads")
    } else if r.write_entries > WRITE_ENTRIES || r.write_bytes > WRITE_BYTES {
        Some("writes")
    } else if r.contract_events_size_bytes > EVENTS {
        Some("events")
    } else {
        None
    };
    Outcome { ran, mem: r.mem_bytes, instructions: r.instructions, exceeded }
}

/// The largest `n` in `1..=max` that fits, and the limit `n + 1` exceeds.
/// Fits are monotone in `n`, so a doubling search then a bisection.
fn largest_fit(max: u32, probe: &dyn Fn(u32) -> Outcome) -> (u32, StdString) {
    let mut lo = 0;
    let mut hi = 1;
    while hi <= max && probe(hi).fits() {
        lo = hi;
        hi *= 2;
    }
    let mut hi = hi.min(max + 1);
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if probe(mid).fits() {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let why = if hi > max {
        format!("≥ {max}, not reached")
    } else {
        let o = probe(hi);
        if !o.ran {
            StdString::from("call refused")
        } else {
            StdString::from(o.exceeded.unwrap_or("?"))
        }
    };
    (lo, why)
}

fn report(label: &str, max: u32, probe: &dyn Fn(u32) -> Outcome) -> u32 {
    let (n, why) = largest_fit(max, probe);
    println!("FIT  {label:<62} {n:>4}  ({why})");
    n
}

// ---------------------------------------------------------------------------
// The stack.

struct Stack {
    env: Env,
    owner: Address,
    token: Address,
}

impl Stack {
    fn new() -> Self {
        let env = Env::default();
        env.mock_all_auths();
        env.cost_estimate().disable_resource_limits();
        env.cost_estimate().budget().reset_unlimited();
        let owner = Address::generate(&env);
        let token = register_token(&env, &owner);
        env.ledger().set_timestamp(500);
        Stack { env, owner, token }
    }

    fn token(&self) -> CmtatTokenClient<'_> {
        CmtatTokenClient::new(&self.env, &self.token)
    }

    fn mint(&self, to: &Address, amount: i128) {
        self.env.cost_estimate().budget().reset_unlimited();
        self.token().mint(MuxedAddress::from(to.clone()), &amount, &self.owner);
    }

    /// A snapshot engine on the token, with `pending` future snapshots.
    fn engine(&self, pending: u32) -> Address {
        let engine =
            self.env.register(ENGINE, (self.owner.clone(), None::<Address>, self.token.clone()));
        self.token().set_snapshot_engine(&self.owner, &Some(engine.clone()));
        let client = SnapshotEngineContractClient::new(&self.env, &engine);
        if pending > 100 {
            client.set_max_pending_snapshots(&self.owner, &pending);
        }
        for i in 0..pending {
            self.env.cost_estimate().budget().reset_unlimited();
            client.schedule_snapshot(&self.owner, &(1_000_000 + u64::from(i)));
        }
        engine
    }

    /// A rule engine with `rules` whitelist rules, every account in `allow`
    /// listed on each.
    fn rules(&self, rules: u32, allow: &Vec<Address>) {
        let engine = self.env.register(RULE_ENGINE, (self.owner.clone(), None::<Address>));
        let engine_client = RuleEngineContractClient::new(&self.env, &engine);
        for _ in 0..rules {
            let rule = self.env.register(WHITELIST, (self.owner.clone(), None::<Address>));
            let rule_client = RuleWhitelistContractClient::new(&self.env, &rule);
            rule_client.add_to_whitelist(&self.owner, allow);
            rule_client.bind_executor(&self.owner, &engine);
            engine_client.add_rule(&self.owner, &rule);
        }
        engine_client.bind_token(&self.owner, &self.token);
        self.token().set_rule_engine(&self.owner, &Some(engine));
    }
}

fn register_token(env: &Env, owner: &Address) -> Address {
    let attributes = TokenAttributes {
        name: String::from_str(env, "T"),
        symbol: String::from_str(env, "T"),
        decimals: 0,
        token_id: String::from_str(env, "id"),
    };
    env.register(
        TOKEN,
        (owner.clone(), None::<Address>, attributes, TokenConfig::reference_default()),
    )
}

fn accounts(env: &Env, n: u32) -> Vec<Address> {
    let mut v = Vec::new(env);
    for _ in 0..n {
        v.push_back(Address::generate(env));
    }
    v
}

/// Classic accounts with no trustline: a Stellar Asset Contract refuses them.
fn classic_accounts(env: &Env, n: u32) -> Vec<Address> {
    let mut v = Vec::new(env);
    for i in 0..n {
        let mut key = [0u8; 32];
        key[0] = (i % 251) as u8 + 1;
        key[1] = (i / 251) as u8 + 1;
        let account = ScAddress::Account(AccountId(PublicKey::PublicKeyTypeEd25519(Uint256(key))));
        v.push_back(Address::try_from_val(env, &account).expect("a classic account"));
    }
    v
}

fn ones(env: &Env, n: u32, value: i128) -> Vec<i128> {
    let mut v = Vec::new(env);
    for _ in 0..n {
        v.push_back(value);
    }
    v
}

/// Where the engine sits for a token batch: none, a snapshot due, or 190 pending.
#[derive(Clone, Copy)]
enum Engine {
    None,
    Due,
    Pending190,
}

impl Engine {
    fn label(self) -> &'static str {
        match self {
            Engine::None => "token alone",
            Engine::Due => "snapshot engine, a snapshot due",
            Engine::Pending190 => "snapshot engine, 190 pending",
        }
    }

    /// Attach the engine, fund `holders` with `amount` each first, and make a
    /// snapshot due if asked.
    fn prepare(self, s: &Stack, holders: &Vec<Address>, amount: i128) {
        match self {
            Engine::None => {
                for h in holders.iter() {
                    s.mint(&h, amount);
                }
            }
            Engine::Pending190 => {
                for h in holders.iter() {
                    s.mint(&h, amount);
                }
                s.engine(190);
            }
            Engine::Due => {
                let engine = s.engine(0);
                for h in holders.iter() {
                    s.mint(&h, amount);
                }
                SnapshotEngineContractClient::new(&s.env, &engine)
                    .schedule_snapshot(&s.owner, &1_000);
                s.env.ledger().set_timestamp(1_001);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Token batches (D-55's table).

fn token_batch(engine: Engine, op: &str, n: u32) -> Outcome {
    let s = Stack::new();
    let t = s.token();
    match op {
        "batch_mint" => {
            let to = accounts(&s.env, n);
            engine.prepare(&s, &to, 10);
            let amounts = ones(&s.env, n, 10);
            measure(&s.env, || t.batch_mint(&to, &amounts, &s.owner))
        }
        "batch_burn" => {
            let from = accounts(&s.env, n);
            engine.prepare(&s, &from, 10);
            let amounts = ones(&s.env, n, 10);
            measure(&s.env, || t.batch_burn(&from, &amounts, &s.owner))
        }
        "batch_transfer" => {
            let mut funded = Vec::new(&s.env);
            funded.push_back(s.owner.clone());
            engine.prepare(&s, &funded, 1_000_000);
            let to = accounts(&s.env, n);
            let amounts = ones(&s.env, n, 10);
            measure(&s.env, || t.batch_transfer(&s.owner, &to, &amounts))
        }
        "batch_forced_transfer" => {
            let from = accounts(&s.env, n);
            engine.prepare(&s, &from, 10);
            let to = accounts(&s.env, n);
            let amounts = ones(&s.env, n, 10);
            measure(&s.env, || t.batch_forced_transfer(&from, &to, &amounts, &s.owner))
        }
        "batch_set_address_frozen" => {
            let who = accounts(&s.env, n);
            engine.prepare(&s, &who, 10);
            let mut flags = Vec::new(&s.env);
            for _ in 0..n {
                flags.push_back(true);
            }
            measure(&s.env, || t.batch_set_address_frozen(&who, &flags, &s.owner))
        }
        "batch_freeze_partial_tokens" => {
            let who = accounts(&s.env, n);
            engine.prepare(&s, &who, 10);
            let amounts = ones(&s.env, n, 5);
            measure(&s.env, || t.batch_freeze_partial_tokens(&who, &amounts, &s.owner))
        }
        "batch_unfreeze_partial_tokens" => {
            let who = accounts(&s.env, n);
            engine.prepare(&s, &who, 10);
            let amounts = ones(&s.env, n, 5);
            s.env.cost_estimate().budget().reset_unlimited();
            t.batch_freeze_partial_tokens(&who, &amounts, &s.owner);
            measure(&s.env, || t.batch_unfreeze_partial_tokens(&who, &amounts, &s.owner))
        }
        other => panic!("unknown op {other}"),
    }
}

/// `batch_mint` / `batch_transfer` with `rules` whitelist rules and no
/// snapshot engine.
fn ruled_batch(op: &str, rules: u32, n: u32) -> Outcome {
    let s = Stack::new();
    let t = s.token();
    let to = accounts(&s.env, n);
    let mut allow = to.clone();
    allow.push_back(s.owner.clone());
    s.rules(rules, &allow);
    let amounts = ones(&s.env, n, 10);
    match op {
        "batch_mint" => measure(&s.env, || t.batch_mint(&to, &amounts, &s.owner)),
        "batch_transfer" => {
            s.mint(&s.owner, 1_000_000);
            measure(&s.env, || t.batch_transfer(&s.owner, &to, &amounts))
        }
        other => panic!("unknown op {other}"),
    }
}

// ---------------------------------------------------------------------------
// The vault.

struct VaultStack {
    s: Stack,
    vault: Address,
    engine: Address,
}

impl VaultStack {
    /// Token, engine and vault, with a snapshot at 1,000 scheduled.
    fn new() -> Self {
        let s = Stack::new();
        let engine = s.engine(0);
        SnapshotEngineContractClient::new(&s.env, &engine).schedule_snapshot(&s.owner, &1_000);
        let vault = s.env.register(VAULT, (s.owner.clone(), None::<Address>, engine.clone()));
        VaultStack { s, vault, engine }
    }

    fn client(&self) -> DistributionVaultContractClient<'_> {
        DistributionVaultContractClient::new(&self.s.env, &self.vault)
    }

    /// A Stellar Asset Contract as settlement asset, `amount` minted to the owner.
    fn sac(&self, amount: i128) -> Address {
        let sac =
            self.s.env.register_stellar_asset_contract_v2(Address::generate(&self.s.env)).address();
        token::StellarAssetClient::new(&self.s.env, &sac).mint(&self.s.owner, &amount);
        sac
    }

    /// A second CMTAT token as settlement asset, `amount` minted to the owner.
    fn cmtat_settlement(&self, amount: i128) -> Address {
        let settlement = register_token(&self.s.env, &self.s.owner);
        self.s.env.cost_estimate().budget().reset_unlimited();
        CmtatTokenClient::new(&self.s.env, &settlement).mint(
            MuxedAddress::from(self.s.owner.clone()),
            &amount,
            &self.s.owner,
        );
        settlement
    }

    /// Fund `holders`, create, fund and open a distribution of `amount`
    /// against the snapshot at 1,000.
    fn opened(&self, holders: &Vec<Address>, settlement: &Address, amount: i128) -> u64 {
        let c = self.client();
        for h in holders.iter() {
            self.s.mint(&h, 10);
        }
        self.s.env.cost_estimate().budget().reset_unlimited();
        let id = c.create_distribution(&self.s.owner, settlement, &1_000, &amount, &None);
        c.deposit(&self.s.owner, &id);
        self.s.env.ledger().set_timestamp(1_001);
        self.s.env.cost_estimate().budget().reset_unlimited();
        c.open_claims(&self.s.owner, &id);
        id
    }
}

fn distribute(n: u32, cmtat: bool, best_effort_refused: bool) -> Outcome {
    let v = VaultStack::new();
    let amount = 1_000_000;
    let settlement = if cmtat { v.cmtat_settlement(amount) } else { v.sac(amount) };
    let holders =
        if best_effort_refused { classic_accounts(&v.s.env, n) } else { accounts(&v.s.env, n) };
    let id = v.opened(&holders, &settlement, amount);
    let c = v.client();
    if best_effort_refused {
        measure(&v.s.env, || {
            c.distribute_best_effort(&v.s.owner, &id, &holders);
        })
    } else {
        measure(&v.s.env, || c.distribute(&v.s.owner, &id, &holders))
    }
}

fn schedule(n: u32) -> Outcome {
    let v = VaultStack::new();
    let engine = SnapshotEngineContractClient::new(&v.s.env, &v.engine);
    let mut payments = Vec::new(&v.s.env);
    for i in 0..n {
        let t = 2_000 + u64::from(i) * 100;
        v.s.env.cost_estimate().budget().reset_unlimited();
        engine.schedule_snapshot(&v.s.owner, &t);
        payments.push_back(ScheduledPayment { snapshot_time: t, amount: 10 });
    }
    let settlement = v.sac(1_000_000);
    let c = v.client();
    measure(&v.s.env, || {
        c.schedule_distributions(&v.s.owner, &settlement, &payments, &None);
    })
}

fn open_claims(excluded: u32) -> Outcome {
    let v = VaultStack::new();
    let settlement = v.sac(1_000_000);
    let c = v.client();
    let holder = Address::generate(&v.s.env);
    v.s.mint(&holder, 1_000);
    for _ in 0..excluded {
        let a = Address::generate(&v.s.env);
        v.s.mint(&a, 1);
        v.s.env.cost_estimate().budget().reset_unlimited();
        c.set_eligibility(&v.s.owner, &a, &false);
    }
    v.s.env.cost_estimate().budget().reset_unlimited();
    let id = c.create_distribution(&v.s.owner, &settlement, &1_000, &1_000, &None);
    c.deposit(&v.s.owner, &id);
    v.s.env.ledger().set_timestamp(1_001);
    measure(&v.s.env, || c.open_claims(&v.s.owner, &id))
}

#[test]
#[ignore = "measurement probe: run with --ignored --nocapture, see the module header"]
fn measure_wasm_fits() {
    // Token batches, D-55.
    for engine in [Engine::None, Engine::Due, Engine::Pending190] {
        for op in [
            "batch_mint",
            "batch_burn",
            "batch_transfer",
            "batch_forced_transfer",
            "batch_set_address_frozen",
            "batch_freeze_partial_tokens",
            "batch_unfreeze_partial_tokens",
        ] {
            report(&format!("{op}, {}", engine.label()), 256, &|n| token_batch(engine, op, n));
        }
    }

    // Rules, SN-22.
    for rules in [1, 10] {
        for op in ["batch_mint", "batch_transfer"] {
            report(&format!("{op}, {rules} whitelist rule(s), no snapshot engine"), 256, &|n| {
                ruled_batch(op, rules, n)
            });
        }
    }
    let one = ruled_batch("batch_transfer", 10, 1);
    println!(
        "MEAS {:<62} {:>10} bytes of {MEMORY}, ran {}",
        "a single transfer with 10 whitelist rules", one.mem, one.ran
    );

    // The vault, SN-22.
    report("distribute, holders, SAC settlement", 256, &|n| distribute(n, false, false));
    report("distribute, holders, CMTAT-token settlement", 256, &|n| distribute(n, true, false));
    report("distribute_best_effort, holders, every one refused", 256, &|n| {
        distribute(n, false, true)
    });
    report("schedule_distributions, payments", 256, &|n| schedule(n));

    // open_claims reads no excluded account.
    for excluded in [0, 100] {
        let o = open_claims(excluded);
        println!(
            "MEAS {:<62} {:>10} bytes, {} instructions, fits {}",
            format!("open_claims, {excluded} accounts excluded"),
            o.mem,
            o.instructions,
            o.fits()
        );
    }
}
