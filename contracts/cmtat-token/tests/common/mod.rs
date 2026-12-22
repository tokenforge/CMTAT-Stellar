//! Shared test harness.
//!
//! Every suite in this directory builds its world through [`TestEnv`]. Two
//! things it does that are easy to skip and expensive to retrofit:
//!
//! - **Both authorisation paths.** The token has built-in roles *and*
//!   an optional role provider, and every privileged action is tested in
//!   both configurations. [`TestEnv::grant_role`] grants through the
//!   token's own `grant_role` by default; [`TestEnv::builder`] takes
//!   `.with_role_provider()`, and [`MockRoleProvider`] lets a test grant an
//!   arbitrary role to an arbitrary address.
//! - **Both settings of every config flag.** Where the spec delegates a choice
//!   to the issuer, conformance owes coverage of *both* settings, so the
//!   builder exposes each flag rather than baking in the reference setting.
//!
//! Auths are mocked by default (`mock_all_auths`), which is what you want for
//! behavioural tests. Tests that are *about* authorisation call
//! [`TestEnvBuilder::without_mocked_auths`] and assert on the auth failure
//! instead.

#![allow(dead_code)] // Harness surface: each suite uses a different part of it.

use soroban_sdk::{
    contract, contractimpl,
    testutils::{Address as _, Events as _, Ledger as _},
    Address, Env, String, Symbol, TryFromVal, Val, Vec,
};

use cmtat_token::{CmtatToken, CmtatTokenClient, TokenAttributes, TokenConfig};
use cmtat_types::roles;
use snapshot_engine::{SnapshotEngineContract, SnapshotEngineContractClient};

/// Assert that a `try_*` client call failed with a specific contract error.
///
/// ```ignore
/// assert_err!(env.token.try_upgrade(&hash, &outsider), Error::Unauthorised);
/// ```
#[macro_export]
macro_rules! assert_err {
    ($result:expr, $error:expr) => {
        assert_eq!($result, Err(Ok($error)), "expected contract error {:?}", $error)
    };
}

/// Assert that a `try_*` call failed for want of **authorisation**, not for
/// want of a role.
///
/// Use after [`TestEnv::stop_mocking_auths`]. A missing authorisation aborts in
/// the host rather than returning one of `cmtat_token::Error`'s variants, so it
/// surfaces as `Err(Err(_))` — an invocation error — where a contract error
/// surfaces as `Err(Ok(Error::X))`. Matching on the outer shape is what
/// distinguishes the two, and the distinction is the point: a test asserting
/// `Unauthorised` proves the *role* gate works, and says nothing about whether
/// `require_auth` was ever called.
///
/// ```ignore
/// env.stop_mocking_auths();
/// assert_auth_required!(env.token.try_mint(&to, &10, &env.owner));
/// ```
///
/// For the SEP-41 trait members, which return `()` rather than `Result`, use
/// [`assert_void_auth_required!`] — same split as [`assert_err!`] versus
/// [`assert_void_err!`], and for the same reason.
#[macro_export]
macro_rules! assert_auth_required {
    ($result:expr) => {{
        let result = $result;
        assert!(
            matches!(result, Err(Err(_))),
            "expected an authorisation failure; got {:?} — an Err(Ok(..)) here is a *contract* \
             error, which proves a role gate fired, not that require_auth was called at all",
            result
        )
    }};
}

/// [`assert_auth_required!`] for a `()`-returning SEP-41 trait member.
///
/// A missing authorisation surfaces here as `Err(Ok(soroban_sdk::Error))`
/// carrying a **host** error (`Error(Context, InvalidAction)`), whereas a guard
/// rejection carries a **contract** error. The two are the same outer shape, so
/// the discriminator is the error's type, not the shape.
#[macro_export]
macro_rules! assert_void_auth_required {
    ($result:expr) => {
        match $result {
            Err(Ok(e)) => assert!(
                !e.is_type(soroban_sdk::xdr::ScErrorType::Contract),
                "expected an authorisation failure, but got contract error {:?} — that proves a \
                 guard fired, not that require_auth was called at all",
                e
            ),
            other => panic!("expected an authorisation failure; got {:?}", other),
        }
    };
}

/// Assert that a `try_*` call on a `()`-returning entry point failed with a
/// specific contract error.
///
/// `soroban_sdk::token::TokenInterface`'s methods (`transfer`, `transfer_from`,
/// `approve`, `burn`, `burn_from`) cannot return `Result` — their signatures
/// come straight from the SDK, which is the point (`CONTRIBUTING.md`'s SEP-41 hard
/// constraint) — so a failed guard surfaces via `panic_with_error!` instead.
/// The generated `try_*` client for a `()`-returning function therefore cannot
/// resolve its `Err` payload to `cmtat_token::Error` the way [`assert_err!`]
/// relies on for a `Result`-returning one: it only knows the raw
/// `soroban_sdk::Error` a panic surfaced. This converts a named contract error
/// to that raw form before comparing.
///
/// ```ignore
/// assert_void_err!(env.token.try_burn(&alice, &10), Error::SelfBurnNotPermitted);
/// ```
#[macro_export]
macro_rules! assert_void_err {
    ($result:expr, $error:expr) => {
        assert_eq!(
            $result,
            Err(Ok(soroban_sdk::Error::from_contract_error($error as u32))),
            "expected contract error {:?}",
            $error
        )
    };
}

/// Every `transfer` event of the last invocation, oldest first, as
/// `(from, to, amount)`.
///
/// [`last_event`] is not enough for a batch: one invocation emits an event per
/// item (divergence D-19), and the reference asserts all of them. Same timing
/// rule as `last_event` — read immediately after the call, before any other
/// invocation clears the buffer.
pub fn transfer_events(env: &Env) -> std::vec::Vec<(Address, Address, i128)> {
    use soroban_sdk::xdr;

    let mut out = std::vec::Vec::new();
    for ev in env.events().all().events().iter() {
        let xdr::ContractEventBody::V0(body) = &ev.body;
        let mut topics = Vec::<Val>::new(env);
        for t in body.topics.iter() {
            topics.push_back(Val::try_from_val(env, t).unwrap());
        }
        if topics.len() < 3 || topic_symbol(env, &topics, 0) != Symbol::new(env, "transfer") {
            continue;
        }
        out.push((
            Address::try_from_val(env, &topics.get(1).unwrap()).unwrap(),
            Address::try_from_val(env, &topics.get(2).unwrap()).unwrap(),
            i128::try_from_val(env, &Val::try_from_val(env, &body.data).unwrap()).unwrap(),
        ));
    }
    out
}

/// The last event published, decoded to `(topics, data)` — the shape every
/// `#[contractevent]` struct's `Event::topics`/`Event::data` produce, so an
/// event-shape assertion can compare field by field without needing the
/// (private) event type from `cmtat-token::events`.
///
/// # Call this before any other contract call, including a read
///
/// `Events::all()` returns only what **the last contract invocation**
/// published, and every client method — `balance()`, `allowance()`, `terms()` —
/// is an invocation. So this:
///
/// ```ignore
/// env.token.transfer(&alice, &to, &1);
/// assert_eq!(env.token.balance(&alice), 31);   // <- clears the event buffer
/// let (topics, data) = last_event(&env.env);   // <- panics: "no event was published"
/// ```
///
/// fails, and the failure looks like the contract not emitting rather than the
/// test asking at the wrong moment. Assert the event first, then the state.
///
/// `Events::all()` returns `ContractEvents`, which — unlike the plain `Vec`
/// older SDK releases returned — exposes only the raw XDR form
/// (`ContractEvents::events()`) plus a handful of `PartialEq` impls; there is
/// no `.last()`/`.get()`. This decodes the XDR back into `Val`s via the same
/// `Val: TryFromVal<Env, xdr::ScVal>` conversion the host itself uses.
pub fn last_event(env: &Env) -> (Vec<Val>, Val) {
    use soroban_sdk::xdr;

    let raw = env.events().all();
    let last = raw.events().last().expect("no event was published");
    let xdr::ContractEventBody::V0(body) = &last.body;

    let mut topics = Vec::<Val>::new(env);
    for topic in body.topics.iter() {
        topics.push_back(Val::try_from_val(env, topic).unwrap());
    }
    let data = Val::try_from_val(env, &body.data).unwrap();
    (topics, data)
}

/// The amount a SEP-41 `transfer`, `mint`, `burn` or `clawback` event carries,
/// in whichever of SEP-41's two data forms it was emitted: a bare `i128`, or a
/// map with an `amount` key. SEP-41 obliges consumers to accept both, so a test
/// of SEP-41 conformance must too; which form each event uses is pinned by the
/// unit tests in `src/test.rs` and by `variant_wasm.rs`.
pub fn sep41_amount(env: &Env, data: &Val) -> i128 {
    if let Ok(amount) = i128::try_from_val(env, data) {
        return amount;
    }
    let map = soroban_sdk::Map::<Symbol, Val>::try_from_val(env, data)
        .expect("SEP-41 event data is neither an i128 nor a map");
    i128::try_from_val(env, &map.get(Symbol::new(env, "amount")).expect("no `amount` key")).unwrap()
}

/// `(amount, live_until_ledger)` from a SEP-41 `approve` event, in either of
/// SEP-41's data forms: the vec `[amount, live_until_ledger]` or the map
/// `{ amount, live_until_ledger }`. See [`sep41_amount`] for why both.
pub fn sep41_approve(env: &Env, data: &Val) -> (i128, u32) {
    if let Ok(fields) = Vec::<Val>::try_from_val(env, data) {
        assert_eq!(fields.len(), 2, "SEP-41 approve vec data has two fields");
        return (
            i128::try_from_val(env, &fields.get(0).unwrap()).unwrap(),
            u32::try_from_val(env, &fields.get(1).unwrap()).unwrap(),
        );
    }
    let map = soroban_sdk::Map::<Symbol, Val>::try_from_val(env, data)
        .expect("SEP-41 approve data is neither a vec nor a map");
    let field = |key: &str| map.get(Symbol::new(env, key)).expect("missing approve field");
    (
        i128::try_from_val(env, &field("amount")).unwrap(),
        u32::try_from_val(env, &field("live_until_ledger")).unwrap(),
    )
}

/// The token's permanent name for `role_id`. Panics for an id the token does
/// not name (`ADMIN`, and the roles only satellite contracts check).
pub fn role_symbol(env: &Env, role_id: u64) -> Symbol {
    Symbol::new(env, roles::name_of(role_id).expect("role has no token name"))
}

/// The `Symbol` at `topics[index]` — almost always index 0, the event name.
pub fn topic_symbol(env: &Env, topics: &Vec<Val>, index: u32) -> Symbol {
    Symbol::try_from_val(env, &topics.get(index).unwrap()).unwrap()
}

/// A stand-in for `p55-adapter`.
///
/// Answers the one question the token asks — `has_role(account, role_id)` — and
/// nothing else, which is the point of a neutral interface: a provider does
/// not have to be an ERC-1155 contract to be usable. The real adapter,
/// `p55-adapter`, translates the same call into
/// `permission55.balance_of(account, composite_role_id) > 0`.
#[contract]
pub struct MockRoleProvider;

#[contractimpl]
impl MockRoleProvider {
    /// Grant or revoke `role_id` for `account`.
    pub fn set_role(e: Env, account: Address, role_id: u64, granted: bool) {
        e.storage().persistent().set(&(account, role_id), &granted);
    }

    pub fn has_role(e: Env, account: Address, role_id: u64) -> bool {
        e.storage().persistent().get(&(account, role_id)).unwrap_or(false)
    }
}

/// The real `permission55`, loaded from the committed fixture
/// (`fixtures/README.md`) — not a mock. Used only where a test's whole point
/// is proving the three contracts (token, `p55-adapter`, `permission55`)
/// agree about what a role is (items 24-25): a mock would agree with
/// whatever composite id the adapter computes and prove nothing.
///
/// `sha256` pins this to the committed file, matching `fixtures/README.md`.
mod permission55 {
    soroban_sdk::contractimport!(
        file = "../../fixtures/permission55.wasm",
        sha256 = "94d2e132de909dcd4e78d3d944126eb5ec21e0166955eebf0845370f54db8614",
    );
}

/// Matches `permission55::permission_roles::ROLE_ID_STRIDE`, duplicated here
/// (as `p55-adapter`'s own tests do) to compute the ids
/// [`TestEnv::grant_role`]/[`TestEnv::revoke_role`] mint or burn directly.
const P55_ROLE_ID_STRIDE: u64 = 1000;

/// The real `p55-adapter` + `permission55` stack, when a test built against
/// it instead of [`MockRoleProvider`] via [`TestEnvBuilder::with_p55_stack`].
pub struct P55Stack {
    pub permission55: permission55::Client<'static>,
    pub adapter: p55_adapter::P55AdapterClient<'static>,
    permission_set_id: u64,
    /// Authorised to mint and burn every role on `permission55` — the real
    /// contract's own access control, separate from CMTAT's roles.
    operator: Address,
}

/// A deployed token and the addresses a test needs.
pub struct TestEnv {
    pub env: Env,
    pub token: CmtatTokenClient<'static>,
    pub token_address: Address,
    /// The admin. Holds every role when no provider is configured, grants
    /// the rest, and is the upgrade authority always.
    pub owner: Address,
    /// Holds no role and is not the admin. Every privileged action should
    /// reject this address.
    pub outsider: Address,
    /// Ordinary holders.
    pub alice: Address,
    pub bob: Address,
    /// The role provider, when one was configured via
    /// [`TestEnvBuilder::with_role_provider`].
    pub provider: Option<MockRoleProviderClient<'static>>,
    /// The real `p55-adapter` + `permission55` stack, when one was configured
    /// via [`TestEnvBuilder::with_p55_stack`]. Mutually exclusive with
    /// `provider` — the token takes exactly one role provider address.
    pub p55: Option<P55Stack>,
    /// The snapshot engine (items 15-20), deployed and attached unless
    /// the test opted out with [`TestEnvBuilder::without_snapshot_engine`].
    ///
    /// **Attached by default, and that is deliberate.** Items 15-20 live
    /// outside the token, so a harness that made an engine opt-in would quietly
    /// stop exercising the write path in every suite that did not ask for one —
    /// and the write path is where the pre-state recording lives.
    pub engine: SnapshotEngineContractClient<'static>,
    pub engine_address: Address,
}

impl TestEnv {
    /// Default token: no role provider (the admin holds every role), `decimals = 0`, reference-matching
    /// config (the issuer's mint and burn permitted while paused, self-burn refused).
    pub fn default() -> Self {
        Self::builder().build()
    }

    pub fn builder() -> TestEnvBuilder {
        TestEnvBuilder {
            decimals: 0,
            name: "Test Security Token",
            symbol: "TST",
            token_id: "",
            config: TokenConfig::reference_default(),
            with_provider: false,
            with_p55_stack: false,
            with_snapshot_engine: true,
            mock_auths: true,
        }
    }

    /// Grant `role_id` to `account`.
    ///
    /// Works through whichever authority the token was built with —
    /// `MockRoleProvider`, the real `p55-adapter` + `permission55` stack, or, with
    /// neither, the token's own `grant_role` called by the admin — so a
    /// test written against one reads the same against another. With no
    /// provider only a role the token names can be granted; `ADMIN` is the
    /// admin itself and has no name.
    pub fn grant_role(&self, account: &Address, role_id: u64) {
        if let Some(provider) = &self.provider {
            provider.set_role(account, &role_id, &true);
        } else if let Some(p55) = &self.p55 {
            let id = p55.permission_set_id * P55_ROLE_ID_STRIDE + role_id;
            p55.permission55.mint(&p55.operator, account, &id);
        } else {
            self.token.grant_role(account, &self.role_name(role_id), &self.owner);
        }
    }

    pub fn revoke_role(&self, account: &Address, role_id: u64) {
        if let Some(provider) = &self.provider {
            provider.set_role(account, &role_id, &false);
        } else if let Some(p55) = &self.p55 {
            let id = p55.permission_set_id * P55_ROLE_ID_STRIDE + role_id;
            p55.permission55.burn(&p55.operator, account, &id);
        } else {
            self.token.revoke_role(account, &self.role_name(role_id), &self.owner);
        }
    }

    /// The token's name for `role_id`, as `grant_role` and `has_role` take it.
    pub fn role_name(&self, role_id: u64) -> Symbol {
        role_symbol(&self.env, role_id)
    }

    /// Whether the token reports `account` as holding `role_id`: item 26.
    pub fn holds_role(&self, account: &Address, role_id: u64) -> bool {
        self.token.has_role(account, &self.role_name(role_id)).is_some()
    }

    /// Move the ledger clock forward. Snapshot scheduling (items 15-18) is
    /// expressed in **time**, not ledger sequence.
    pub fn advance_time(&self, seconds: u64) {
        let now = self.env.ledger().timestamp();
        self.env.ledger().set_timestamp(now + seconds);
    }

    /// Move the ledger sequence forward. Allowance expiry (item 42) is
    /// expressed in **ledger sequence**, not time.
    pub fn advance_ledgers(&self, ledgers: u32) {
        let now = self.env.ledger().sequence();
        self.env.ledger().set_sequence_number(now + ledgers);
    }

    /// Stop mocking authorisations, so the **next** call must carry a real one.
    ///
    /// The harness mocks all auths by default, which is what behavioural tests
    /// want — but it means a test cannot tell a function that calls
    /// `require_auth` from one that forgot to. Removing `from.require_auth()`
    /// from `transfer` would leave every mocked test passing.
    ///
    /// So: build and fund the world with mocking on, call this, then attempt
    /// the operation and assert it fails. `set_auths(&[])` supplies an empty
    /// set of authorisation entries and, per the SDK, "if mocking of auths is
    /// enabled, calling `set_auths` disables any mocking" — so the failure can
    /// only come from the missing authorisation.
    ///
    /// Pair with [`assert_auth_required!`]. This is distinct from a *role*
    /// rejection, which is a contract error and asserted with
    /// [`assert_err!`] / [`assert_void_err!`].
    pub fn stop_mocking_auths(&self) {
        self.env.set_auths(&[]);
    }
}

pub struct TestEnvBuilder {
    decimals: u32,
    name: &'static str,
    symbol: &'static str,
    token_id: &'static str,
    config: TokenConfig,
    with_provider: bool,
    with_p55_stack: bool,
    with_snapshot_engine: bool,
    mock_auths: bool,
}

impl TestEnvBuilder {
    /// Item 11. The harness builds 0 unless told otherwise; the spec requires 0
    /// unless the governing law permits fractions. Irrevocable once constructed.
    pub fn decimals(mut self, decimals: u32) -> Self {
        self.decimals = decimals;
        self
    }

    pub fn name(mut self, name: &'static str) -> Self {
        self.name = name;
        self
    }

    pub fn symbol(mut self, symbol: &'static str) -> Self {
        self.symbol = symbol;
        self
    }

    /// ISIN or other identifier (equivalency ID 5).
    pub fn token_id(mut self, token_id: &'static str) -> Self {
        self.token_id = token_id;
        self
    }

    /// Item 6, mint half. `true` means the pause blocks minting — the
    /// non-reference setting.
    pub fn pause_affects_mint(mut self, value: bool) -> Self {
        self.config.pause_affects_mint = value;
        self
    }

    /// Item 6, burn half.
    pub fn pause_affects_burn(mut self, value: bool) -> Self {
        self.config.pause_affects_burn = value;
        self
    }

    /// Item 41. `true` lets an ordinary holder cancel their own tokens — not
    /// the reference setting; an issuer selects it when their legal context
    /// permits it.
    pub fn allow_self_burn(mut self, value: bool) -> Self {
        self.config.allow_self_burn = value;
        self
    }

    /// Deploy a role provider and configure the token to use it.
    ///
    /// Without this the token runs on its built-in roles — the configuration a
    /// mandatory-modules-only deployment uses, which must work.
    pub fn with_role_provider(mut self) -> Self {
        self.with_provider = true;
        self
    }

    /// Deploy the real `p55-adapter` + `permission55` stack and configure the
    /// token to use it, instead of [`MockRoleProvider`].
    ///
    /// For items 24-25: granting and revoking a role happen on `permission55`
    /// itself, not on the token, so proving the token's `has_role` reflects a
    /// grant — and that it confers the capability — needs the genuine stack.
    /// A mock would agree with whatever composite id the adapter computes and
    /// prove nothing about the arithmetic connecting them.
    ///
    /// Mutually exclusive with [`Self::with_role_provider`] — the token takes
    /// exactly one role provider address.
    pub fn with_p55_stack(mut self) -> Self {
        self.with_p55_stack = true;
        self
    }

    /// Do not mock authorisations. Use for tests that assert on `require_auth`.
    pub fn without_mocked_auths(mut self) -> Self {
        self.mock_auths = false;
        self
    }

    /// Build with **no** snapshot engine attached.
    ///
    /// For the tests that are *about* the unattached state — that a token
    /// records nothing without an engine, and that detaching one holding
    /// history is refused. `TestEnv::engine` is still deployed so those tests
    /// can attach it themselves; it is simply not wired to the token.
    pub fn without_snapshot_engine(mut self) -> Self {
        self.with_snapshot_engine = false;
        self
    }

    pub fn build(self) -> TestEnv {
        assert!(
            !(self.with_provider && self.with_p55_stack),
            "cannot configure both .with_role_provider() and .with_p55_stack() — the token \
             takes exactly one role provider address"
        );

        let env = Env::default();
        if self.mock_auths {
            env.mock_all_auths();
        }

        let owner = Address::generate(&env);
        let outsider = Address::generate(&env);
        let alice = Address::generate(&env);
        let bob = Address::generate(&env);

        let (provider_address, provider, p55) = if self.with_p55_stack {
            let p55_admin = Address::generate(&env);
            let operator = Address::generate(&env);

            let permission55_address = env.register(permission55::WASM, (p55_admin,));
            let permission55_client = permission55::Client::new(&env, &permission55_address);
            permission55_client.set_minter(&operator, &true);
            permission55_client.set_burner(&operator, &true);

            let permission_set_id: u64 = 1;
            let adapter_address =
                env.register(p55_adapter::P55Adapter, (permission55_address, permission_set_id));
            let adapter = p55_adapter::P55AdapterClient::new(&env, &adapter_address);

            let stack = P55Stack {
                permission55: permission55_client,
                adapter,
                permission_set_id,
                operator,
            };
            (Some(adapter_address), None, Some(stack))
        } else if self.with_provider {
            let addr = env.register(MockRoleProvider, ());
            let provider = MockRoleProviderClient::new(&env, &addr);
            (Some(addr), Some(provider), None)
        } else {
            (None, None, None)
        };

        let attributes = TokenAttributes {
            name: String::from_str(&env, self.name),
            symbol: String::from_str(&env, self.symbol),
            decimals: self.decimals,
            token_id: String::from_str(&env, self.token_id),
        };

        let token_address = env.register(
            CmtatToken,
            (owner.clone(), provider_address.clone(), attributes, self.config),
        );

        let token = CmtatTokenClient::new(&env, &token_address);

        // Deployed either way, so a test that opted out can still attach it.
        // Bound to the token irrevocably at construction, as CMTA's
        // `SnapshotEngineBase` binds its ERC-20.
        let engine_address = env.register(
            SnapshotEngineContract,
            (owner.clone(), provider_address.clone(), token_address.clone()),
        );
        let engine = SnapshotEngineContractClient::new(&env, &engine_address);
        if self.with_snapshot_engine {
            // Two things make this setup call awkward, and both are the
            // harness's problem rather than the contract's.
            //
            // **Auth.** The suites that are *about* authorisation build
            // `.without_mocked_auths()`, where the owner's signature is not
            // implied and this call would fail. Mock for the wiring, then hand
            // the test back the enforcing environment it asked for.
            //
            // **The role.** `set_snapshot_engine` is `SNAPSHOOTER`, matching
            // the reference's `onlySnapshooter`. With a provider configured the
            // owner holds nothing by default, so the grant is made for
            // the duration of the wiring and withdrawn immediately — several
            // suites assert what the owner does *not* hold, and leaving a
            // standing grant behind would quietly rewrite their premise.
            if !self.mock_auths {
                env.mock_all_auths();
            }
            let borrowed_role = provider_address.is_some();
            if borrowed_role {
                grant(&env, &provider, &p55, &owner, roles::SNAPSHOOTER, true);
            }
            token.set_snapshot_engine(&owner, &Some(engine_address.clone()));
            if borrowed_role {
                grant(&env, &provider, &p55, &owner, roles::SNAPSHOOTER, false);
            }
            if !self.mock_auths {
                env.set_auths(&[]);
            }
        }

        TestEnv {
            token,
            token_address,
            owner,
            outsider,
            alice,
            bob,
            provider,
            p55,
            engine,
            engine_address,
            env,
        }
    }
}

// ---------------------------------------------------------------------------
// A rule engine that records the operator, for the ported spender-propagation
// suites
// ---------------------------------------------------------------------------
//
// The reference's `transferred(spender, from, to, value)` carries the operator
// on every path, and for a mint `from` is the zero address so `spender` *is*
// the minter — which is how `RuleMintAllowance` knows whose quota to debit.
// Soroban has no zero-address sentinel, so ours arrives as
// `TransferKind::Operator(minter)`. These tests are what prove the replacement
// carries the same information.

/// Records the last `TransferKind` seen, and can be restricted to authorise a
/// single operator or spender so a rejection is attributable to its identity
/// rather than to anything else.
#[contract]
pub struct RecordingEngine;

fn kind_key(e: &Env) -> Symbol {
    Symbol::new(e, "kind")
}
fn op_count_key(e: &Env) -> Symbol {
    Symbol::new(e, "opcount")
}
fn allowed_key(e: &Env) -> Symbol {
    Symbol::new(e, "allowed")
}

#[contractimpl]
impl RecordingEngine {
    /// Restrict every check to this operator or spender. Unset means allow
    /// everyone.
    pub fn only_allow(e: Env, operator: Address) {
        e.storage().instance().set(&allowed_key(&e), &operator);
    }
    /// The kind carried by the last notify call, if any.
    pub fn last_kind(e: Env) -> Option<cmtat_types::TransferKind> {
        e.storage().instance().get(&kind_key(&e))
    }
    /// How many notify calls carried a `TransferKind::Operator`.
    ///
    /// `last_kind` alone cannot cover `burn_and_mint`, which notifies twice —
    /// a burn then a mint — so a per-half regression hides behind whichever
    /// ran last. Counting is what makes both halves observable.
    pub fn operator_notifications(e: Env) -> u32 {
        e.storage().instance().get(&op_count_key(&e)).unwrap_or(0)
    }
}

fn permitted(e: &Env, kind: &cmtat_types::TransferKind) -> bool {
    match e.storage().instance().get::<_, Address>(&allowed_key(e)) {
        None => true,
        Some(allowed) => matches!(
            kind,
            cmtat_types::TransferKind::Operator(op) | cmtat_types::TransferKind::Delegated(op)
                if *op == allowed
        ),
    }
}

fn record(e: &Env, kind: &cmtat_types::TransferKind) {
    e.storage().instance().set(&kind_key(e), kind);
    if matches!(kind, cmtat_types::TransferKind::Operator(_)) {
        let n: u32 = e.storage().instance().get(&op_count_key(e)).unwrap_or(0);
        e.storage().instance().set(&op_count_key(e), &(n + 1));
    }
}

#[contractimpl]
impl cmtat_types::RuleEngine for RecordingEngine {
    fn can_transfer(
        e: Env,
        _token: Address,
        _from: cmtat_types::AccountSnapshot,
        _to: cmtat_types::AccountSnapshot,
        _amount: i128,
        kind: cmtat_types::TransferKind,
    ) -> bool {
        permitted(&e, &kind)
    }
    fn can_create(
        e: Env,
        _token: Address,
        _to: cmtat_types::AccountSnapshot,
        _amount: i128,
        kind: cmtat_types::TransferKind,
    ) -> bool {
        permitted(&e, &kind)
    }
    fn can_destroy(
        e: Env,
        _token: Address,
        _from: cmtat_types::AccountSnapshot,
        _amount: i128,
        kind: cmtat_types::TransferKind,
    ) -> bool {
        permitted(&e, &kind)
    }
    fn transferred(
        e: Env,
        token: Address,
        _from: cmtat_types::AccountSnapshot,
        _to: cmtat_types::AccountSnapshot,
        _amount: i128,
        kind: cmtat_types::TransferKind,
    ) {
        token.require_auth();
        record(&e, &kind);
    }
    fn created(
        e: Env,
        token: Address,
        _to: cmtat_types::AccountSnapshot,
        _amount: i128,
        kind: cmtat_types::TransferKind,
    ) {
        token.require_auth();
        record(&e, &kind);
    }
    fn destroyed(
        e: Env,
        token: Address,
        _from: cmtat_types::AccountSnapshot,
        _amount: i128,
        kind: cmtat_types::TransferKind,
    ) {
        token.require_auth();
        record(&e, &kind);
    }
}

// ---------------------------------------------------------------------------
// The distribution vault (items 27-32) — only `tests/conformance/distribution.rs`
// needs this; every other suite exercises the token alone.
// ---------------------------------------------------------------------------

/// A deployed `distribution-vault`, bound to `env`'s **snapshot engine**, with
/// its own owner as sole authority — a separate deployable, so it takes its
/// own owner rather than sharing the token's, matching how
/// `distribution-vault`'s own tests build it.
///
/// The vault uses that address only for `SnapshotReader`'s three reads,
/// which the engine answers, so pointing it at the token would name a contract
/// it never calls.
pub struct Vault {
    pub client: distribution_vault::DistributionVaultContractClient<'static>,
    pub owner: Address,
}

pub fn deploy_vault(env: &TestEnv) -> Vault {
    let owner = Address::generate(&env.env);
    let address = env.env.register(
        distribution_vault::DistributionVaultContract,
        (owner.clone(), Option::<Address>::None, env.engine_address.clone()),
    );
    Vault {
        client: distribution_vault::DistributionVaultContractClient::new(&env.env, &address),
        owner,
    }
}

/// A fresh Stellar Asset Contract to use as a settlement token, and its
/// admin — matches `distribution-vault`'s own `settlement_token` helper.
pub fn settlement_token(env: &TestEnv) -> (Address, Address) {
    let admin = Address::generate(&env.env);
    let sac = env.env.register_stellar_asset_contract_v2(admin.clone());
    (sac.address(), admin)
}

// Standard only: `set_rule_engine` is the Validation module's, and Light has
// no way to attach an engine (`reference-divergence.md` D-0).
#[cfg(feature = "standard")]
/// Attach a [`RecordingEngine`] to `env`'s token and return its address.
pub fn attach_recording_engine(env: &TestEnv) -> Address {
    let addr = env.env.register(RecordingEngine, ());
    // With a role provider configured the owner holds no roles, so the
    // grant is required before the owner can attach an engine. Without a
    // provider the owner is the sole authority and needs nothing.
    if env.provider.is_some() {
        env.grant_role(&env.owner, cmtat_types::roles::RULE_ENGINE_MANAGER);
    }
    env.token.set_rule_engine(&env.owner, &Some(addr.clone()));
    addr
}

// ---------------------------------------------------------------------------
// The document registry — `tests/reference/document_module_common.rs`
// ---------------------------------------------------------------------------

/// A deployed `document-registry`, bound to `env`'s token.
///
/// Used by `tests/reference/document_module_common.rs`. There is no document
/// coverage under `tests/conformance/` and there should not be — the registry
/// has no numbered spec item, so an `item_NN_*` test would smuggle a
/// beyond-spec feature into the conformance count.
///
/// **Its own owner, deliberately.** The registry is a separate deployable with
/// its own authority structure, and a caller writing a document through
/// the token needs the `DOCUMENT` role on *both* contracts. Sharing one owner
/// in the harness would hide that, and it is the property most likely to
/// surprise an operator — so the helper grants the token's owner the role on
/// the registry explicitly rather than making them the registry's owner.
#[cfg(feature = "standard")]
pub struct Registry {
    pub client: document_registry::DocumentRegistryContractClient<'static>,
    pub address: Address,
    pub owner: Address,
}

/// Deploy a registry, attach it to `env`'s token, and authorise `env.owner`
/// to write documents through the token.
// Standard only: the ERC-1643 forwarding surface.
#[cfg(feature = "standard")]
pub fn attach_registry(env: &TestEnv) -> Registry {
    let owner = Address::generate(&env.env);
    let address = env.env.register(
        document_registry::DocumentRegistryContract,
        (owner.clone(), Option::<Address>::None),
    );

    // Token side: with a provider configured the owner holds no roles.
    //
    // ⚠ **`ADMIN` is granted only long enough to bind, then revoked.**
    //
    // Granting it for the duration would make every positive test in this
    // suite meaningless. `ADMIN` is a fallback for **every** role check, so a
    // caller holding it passes every gate and no test can distinguish which
    // gate it passed.
    //
    // A rejection test cannot pin a role either — it only shows *some* check
    // fired. Pinning a gate needs a caller holding exactly that role and
    // nothing else, which is what revoking here makes possible.
    if env.provider.is_some() {
        env.grant_role(&env.owner, cmtat_types::roles::ADMIN);
        env.token.set_document_registry(&env.owner, &Some(address.clone()));
        env.revoke_role(&env.owner, cmtat_types::roles::ADMIN);
        env.grant_role(&env.owner, cmtat_types::roles::DOCUMENT);
    } else {
        env.token.set_document_registry(&env.owner, &Some(address.clone()));
    }

    let client = document_registry::DocumentRegistryContractClient::new(&env.env, &address);
    // Registry side: the token's owner is a stranger here until the registry's
    // own owner says otherwise. No role provider on the registry, so the only
    // way to authorise a second writer is to hand over ownership — which is
    // what an issuer running both contracts under one key would do.
    client.transfer_ownership(&owner, &env.owner, &(client.env.ledger().sequence() + 1_000));
    client.accept_ownership(&env.owner);

    Registry { client, address, owner: env.owner.clone() }
}

/// A 32-byte document name from a short label — the reference's
/// `ethers.encodeBytes32String('doc1')`, right-padded with zeros.
#[cfg(feature = "standard")]
pub fn doc_name(env: &Env, label: &str) -> soroban_sdk::BytesN<32> {
    let mut bytes = [0u8; 32];
    bytes[..label.len()].copy_from_slice(label.as_bytes());
    soroban_sdk::BytesN::from_array(env, &bytes)
}

/// A 32-byte document hash from a single repeated byte.
#[cfg(feature = "standard")]
pub fn doc_hash(env: &Env, byte: u8) -> soroban_sdk::BytesN<32> {
    soroban_sdk::BytesN::from_array(env, &[byte; 32])
}

// `TestEnv::grant_role` needs a built `TestEnv`; the snapshot-engine wiring in
// `build` happens before there is one. Same two mechanisms, factored out.
fn grant(
    _e: &Env,
    provider: &Option<MockRoleProviderClient<'static>>,
    p55: &Option<P55Stack>,
    account: &Address,
    role_id: u64,
    granted: bool,
) {
    if let Some(provider) = provider {
        provider.set_role(account, &role_id, &granted);
    } else if let Some(p55) = p55 {
        let id = p55.permission_set_id * P55_ROLE_ID_STRIDE + role_id;
        if granted {
            p55.permission55.mint(&p55.operator, account, &id);
        } else {
            p55.permission55.burn(&p55.operator, account, &id);
        }
    }
}
