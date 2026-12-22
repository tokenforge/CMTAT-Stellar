//! Creation and cancellation of tokens by the issuer. Items 4, 5, and the
//! atomic burn-and-mint spec §2.1 contemplates.
//!
//! # Not SEP-41
//!
//! None of the six functions here are `TokenInterface` members — item 4's own
//! text says so: *"There are no functions in the token interface for
//! minting."* They are platform additions in a second `#[contractimpl]` block
//! against `CmtatToken`, the same composition mechanism `attributes.rs` and
//! `sep41.rs`'s `total_supply` use. Because they are not trait members
//! they **do** return `Result`, unlike every `sep41.rs` entry point — callers
//! assert with `assert_err!`, not `assert_void_err!`.
//!
//! # Why the issuer's burn is called `issuer_burn`, not `burn`
//!
//! The reference's role-gated burn is `ERC20BurnModule.burn(address account,
//! uint256 value)`, `onlyBurner`: a burner cancelling *someone else's* tokens,
//! with no holder consent. Its shape `(address, uint256)` is exactly SEP-41's
//! `burn(from, amount)`, which is *holder*-authorised. Three facts collide:
//! SEP-41 signature compatibility is a hard constraint, so `sep41::burn(from,
//! amount)` must keep that shape; Soroban has no `msg.sender`, so a role-gated
//! function must take the authorising address as a parameter and therefore
//! cannot have SEP-41's two-argument shape; and Soroban has no overloading. So
//! the role-gated path takes a different name, and the name is CMTA's own —
//! equivalency ID 11's note reads *"Implementations SHOULD use a dedicated
//! issuer/authorized burn path for forced cancellation scenarios."*
//!
//! The batch is `batch_burn`, and it batches `issuer_burn`, not SEP-41's
//! `burn`. No name collides here — SEP-41 has no batch form — and `batch_burn`
//! is both the reference's `batchBurn` and the name OpenZeppelin's RWA token
//! and T-REX tooling call. The trailing `operator` argument is what tells it
//! apart from a holder burn, which takes none (divergence D-17).
//!
//! # `burn_and_mint` requires both `BURNER` and `MINTER`
//!
//! The reference composes rather than reimplements: `burnAndMint` is
//! `ERC20BurnModule.burn(from, amountToBurn, data);
//! ERC20MintModule.mint(to, amountToMint, data);` verbatim
//! (`0_CMTATBaseCore.sol:226`) — each call carrying its **own** `onlyBurner`
//! / `onlyMinter` modifier, so the caller needs both roles, not an admin
//! override. `ERC20BurnModuleCommon.js`'s `testCannotBurnAndMintWithoutMinterRole`
//! and `testCannotBurnAndMintWithoutBurnerRole` each grant exactly one role and
//! assert the missing one is what is reported, confirming there is no single
//! combined role. This file mirrors that with a **single** `caller.require_auth()`
//! followed by two `auth::has_role` checks, one per role, rather than
//! inventing a combined permission — deliberately *not* two calls to
//! [`auth::require_role`], each of which calls `require_auth()` on its own:
//! calling `require_auth()` twice for the same address in the same invocation
//! frame is rejected by the host ("frame is already authorized"). One
//! authorisation, two role checks, is the correct shape for
//! "the same caller needs two roles at once" on this platform, and it matches
//! the reference's *intent* — both roles required — without reproducing its
//! two-modifier-stack *mechanism*, which assumes `msg.sender` can be
//! re-authorised implicitly on every call.
//!
//! # Batches emit one SEP-41 event per item — deliberate divergence
//!
//! The reference emits a single batch-level event (`BatchMint`, `BatchBurn`).
//! SEP-41 requires a `mint`/`burn` event **per** minting/burning action, and a
//! batch to N recipients is N such actions; a single batch-level event would
//! leave every Stellar wallet and indexer blind to N issuances, which breaks
//! the hard SEP-41 event-shape constraint. The cost lands on batch size instead
//! of event correctness: `tx_max_contract_events_size_bytes` is 16,384, so
//! per-item events bound how large a batch an issuer can submit in one
//! transaction. No additional batch-level CMTAT event is added on top.
//! CMTAT-specific events accompany SEP-41 ones on the **forced** paths, which
//! carry the enforcer, and not here — see divergence D-23 for that asymmetry
//! and why it is a judgement rather than a derivation.
//!
//! # Every balance change still goes through `balance::update`
//!
//! Same discipline as `sep41.rs`: snapshot before mutation, validate with the
//! named `validate_*` function, mutate, then emit. The caller emits, `update`
//! never does.

use soroban_sdk::{contractimpl, Address, Env, MuxedAddress, Vec};

use cmtat_types::{roles, TransferKind};

use crate::errors::Error;
use crate::{auth, balance, events, ttl, validate, CmtatToken, CmtatTokenArgs, CmtatTokenClient};

/// A batch's two lists must be the same length. An empty batch is a no-op and
/// a batch of any size is accepted, as in OpenZeppelin's RWA token (divergences
/// D-22 and D-55): the network's per-transaction limits bound it.
fn require_matching_batch(accounts_len: u32, amounts_len: u32) -> Result<(), Error> {
    if accounts_len != amounts_len {
        return Err(Error::InvalidBatch);
    }
    Ok(())
}

#[contractimpl]
impl CmtatToken {
    // Mint's guard path is not the transfer path: it never checks partial
    // freeze — the recipient's existing frozen amount has nothing to do with
    // tokens being created. Consequence, confirmed by the reference's own
    // suite: a frozen **minter** can still mint
    // (`testFrozenMinterCanStillMint`) — freezing an address blocks its
    // tokens, not its role.
    /// Issue `amount` new tokens to `to`. Item 4. Requires the `MINTER` role.
    ///
    /// Rejects a deactivated contract and a frozen recipient. Also rejected
    /// while paused, but only if the issuer set `pause_affects_mint`; the
    /// reference permits minting while paused.
    pub fn mint(e: Env, to: MuxedAddress, amount: i128, operator: Address) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &operator, roles::MINTER)?;

        // Resolved before any guard, same discipline as `sep41::transfer`: a
        // muxed recipient must not escape enforcement, and the id has to
        // survive to the event or the off-chain sub-account attribution is
        // lost.
        let to_addr = to.address();
        let to_muxed_id = to.id();

        let to_snapshot = balance::account_snapshot(&e, &to_addr);
        validate::validate_mint(
            &e,
            &to_snapshot,
            amount,
            &TransferKind::Operator(operator.clone()),
        )?;
        balance::update(&e, None, Some(&to_addr), amount)?;
        events::mint(&e, &to_addr, amount, to_muxed_id);
        Ok(())
    }

    // No muxed recipients: batching is a platform addition with no reference
    // or SEP-41 counterpart to constrain its shape, and `Vec<Address>` keeps
    // it simple.
    /// Issue tokens to several recipients in one call. Item 4, batched.
    /// Requires the `MINTER` role.
    ///
    /// `to_list` and `amounts` must be the same length
    /// ([`Error::InvalidBatch`]). One `mint` event is emitted per recipient,
    /// not one batch-level event (see the module doc comment). No muxed
    /// recipients — call [`Self::mint`] individually for those.
    pub fn batch_mint(
        e: Env,
        to_list: Vec<Address>,
        amounts: Vec<i128>,
        operator: Address,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &operator, roles::MINTER)?;
        require_matching_batch(to_list.len(), amounts.len())?;

        for i in 0..to_list.len() {
            let account = to_list.get(i).unwrap();
            let amount = amounts.get(i).unwrap();
            let snapshot = balance::account_snapshot(&e, &account);
            validate::validate_mint(
                &e,
                &snapshot,
                amount,
                &TransferKind::Operator(operator.clone()),
            )?;
            balance::update(&e, None, Some(&account), amount)?;
            events::mint(&e, &account, amount, None);
        }
        Ok(())
    }

    // **`MINTER`, not the holder — and that is the reference's choice, not
    // ours.** `batchTransfer` is declared in `ERC20MintModule.sol` with
    // `onlyMinter`, and it moves the *caller's own* tokens: the minter
    // distributing an allocation it holds, in one transaction. It is not a
    // batched `transfer` for ordinary holders, and naming it as though it were
    // would invite exactly that use.
    //
    // The spender threaded to the rule engine is the caller, matching the
    // reference's `_minterTransferOverride`, whose own comment gives the
    // reason: "A minter transfer moves the minter's own tokens, so
    // `from == _msgSender()`; threading the spender keeps the spender-aware
    // validation surface uniform" (NM-5, a Nethermind AuditAgent finding;
    // CMTAT's
    // `doc/security/tools/nethermind-audit-agent/v3.3.0-rc2/audit_agent_report_v3.3.0-rc2-feedback.md`).
    // `TransferKind::Operator` is that
    // shape here — `Standard` carries no identity for a rule to read, and
    // `Delegated` would assert an allowance relationship that does not exist.
    //
    // The sender's snapshot is re-read on every iteration, not hoisted. The
    // reference re-enters the whole transfer path per item, and the reason it
    // matters here is narrower than it looks.
    //
    // A stale snapshot is invisible while the caller has **nothing frozen**:
    // `require_sufficient_active_balance` short-circuits on `frozen == 0`
    // (D-52 records the same short-circuit from the pre-flight side), so the
    // snapshot's balance is never read, and the real shortfall is caught by
    // `balance::update`, which re-reads the balance itself.
    //
    // Under a **partial freeze** it is a live defect. Hoisting validates every
    // item against the active balance the caller had before the batch started,
    // so a caller holding 100 with 50 frozen can send 30 + 30: both items pass
    // a check made against `free() == 50`, and `balance::update` allows them
    // because the raw balance covers each. The batch ends with balance 40
    // against 50 frozen — `frozen > balance`, the invariant the reference's
    // reentrancy guard exists to protect. Pinned by
    // `batch_transfer_rejects_a_second_item_that_exceeds_the_active_balance`.
    /// Move the caller's own tokens to several recipients in one call.
    /// Requires the `MINTER` role.
    ///
    /// `recipients` and `amounts` must be the same length
    /// ([`Error::InvalidBatch`]). Each item is validated and applied in turn,
    /// so a rejection anywhere reverts the whole call. One `transfer` event
    /// per recipient. No muxed recipients — call `transfer` for those.
    pub fn batch_transfer(
        e: Env,
        from: Address,
        recipients: Vec<Address>,
        amounts: Vec<i128>,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &from, roles::MINTER)?;
        require_matching_batch(recipients.len(), amounts.len())?;

        for i in 0..recipients.len() {
            let account = recipients.get(i).unwrap();
            let amount = amounts.get(i).unwrap();
            let from_snapshot = balance::account_snapshot(&e, &from);
            let to_snapshot = balance::account_snapshot(&e, &account);
            validate::validate_transfer(
                &e,
                &from_snapshot,
                &to_snapshot,
                amount,
                &TransferKind::Operator(from.clone()),
            )?;
            balance::update(&e, Some(&from), Some(&account), amount)?;
            events::transfer(&e, &from, &account, amount, None);
        }
        Ok(())
    }

    // `always_paused: false` is passed to `validate_burn`: the role was just
    // checked, `allow_self_burn` does not apply, and the pause follows
    // `pause_affects_burn`. The frozen-address rejection is CMTA's MUST NOT — "In the
    // standard burn function, tokens from a frozen wallet MUST NOT be
    // burnable" — enforced via `validate_burn`'s `require_can_send`.
    // [`crate::forced`]'s `forced_burn` reaches what this path cannot: a
    // frozen holder's tokens, and on Standard the frozen part of any holder's
    // balance without releasing the freeze first (D-68).
    /// Cancel `amount` tokens from `account` on the issuer's authority,
    /// without that holder's consent. Item 5. Requires the `BURNER` role.
    ///
    /// Not [`crate::sep41::TokenInterface::burn`] — see the module doc
    /// comment on the naming. Rejects a frozen `account`; the
    /// `allow_self_burn` config does not apply here — an authorised burner
    /// burns by role, not by allowance.
    pub fn issuer_burn(
        e: Env,
        caller: Address,
        account: Address,
        amount: i128,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &caller, roles::BURNER)?;

        let snapshot = balance::account_snapshot(&e, &account);
        validate::validate_burn(
            &e,
            &snapshot,
            amount,
            false,
            &TransferKind::Operator(caller.clone()),
        )?;
        balance::update(&e, Some(&account), None, amount)?;
        events::burn(&e, &account, amount);
        Ok(())
    }

    /// Cancel tokens from several holders in one call. Item 5, batched.
    /// Requires the `BURNER` role.
    ///
    /// `user_addresses` and `amounts` must be the same length
    /// ([`Error::InvalidBatch`]). Rejects a frozen holder (see
    /// [`Self::issuer_burn`]). One `burn` event per holder, not a
    /// batch-level event — see the module doc comment.
    pub fn batch_burn(
        e: Env,
        user_addresses: Vec<Address>,
        amounts: Vec<i128>,
        operator: Address,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        auth::require_role(&e, &operator, roles::BURNER)?;
        require_matching_batch(user_addresses.len(), amounts.len())?;

        for i in 0..user_addresses.len() {
            let account = user_addresses.get(i).unwrap();
            let amount = amounts.get(i).unwrap();
            let snapshot = balance::account_snapshot(&e, &account);
            validate::validate_burn(
                &e,
                &snapshot,
                amount,
                false,
                &TransferKind::Operator(operator.clone()),
            )?;
            balance::update(&e, Some(&account), None, amount)?;
            events::burn(&e, &account, amount);
        }
        Ok(())
    }

    // Ported from `0_CMTATBaseCore.sol:226`'s `burnAndMint` — see the module
    // doc comment for the dual-role rationale. Composed from
    // [`Self::issuer_burn`] and [`Self::mint`]'s own internals rather than
    // delegated to them, so both guard sets apply exactly as they would
    // standalone: the burn half rejects a frozen `from` and an over-amount
    // burn, the mint half rejects a frozen `to` and respects
    // `pause_affects_mint` independently of `pause_affects_burn`. "You can
    // mint more tokens than [were] burnt" (the reference's own comment) —
    // the two amounts are unrelated by design, e.g. a share-class
    // conversion. Atomicity is the platform's, not this function's: a
    // Soroban invocation that returns `Err` rolls back every storage write
    // made during it, so if the mint half fails after the burn half already
    // ran, the burn is undone along with it — there is no manual rollback to
    // write.
    /// Cancel `amount_to_burn` from `from` and issue `amount_to_mint` to
    /// `to`, atomically. Spec §2.1's atomic burn-and-mint. Requires **both**
    /// `BURNER` and `MINTER`.
    ///
    /// Rejects a frozen `from` or `to`. The two amounts are independent —
    /// you may mint more than you burn. If either half fails, the whole
    /// call reverts.
    pub fn burn_and_mint(
        e: Env,
        caller: Address,
        from: Address,
        to: Address,
        amount_to_burn: i128,
        amount_to_mint: i128,
    ) -> Result<(), Error> {
        ttl::extend_instance(&e);
        // One `require_auth()`, not two `auth::require_role` calls — see the
        // module doc comment on why a second `require_auth()` for the same
        // caller in this frame does not work on this platform.
        caller.require_auth();
        if !auth::has_role(&e, &caller, roles::BURNER) {
            return Err(Error::Unauthorised);
        }
        if !auth::has_role(&e, &caller, roles::MINTER) {
            return Err(Error::Unauthorised);
        }

        let from_snapshot = balance::account_snapshot(&e, &from);
        validate::validate_burn(
            &e,
            &from_snapshot,
            amount_to_burn,
            false,
            &TransferKind::Operator(caller.clone()),
        )?;
        balance::update(&e, Some(&from), None, amount_to_burn)?;
        events::burn(&e, &from, amount_to_burn);

        // Read after the burn above has already applied: if `from == to`,
        // this must see the post-burn balance, not a stale pre-burn one.
        let to_snapshot = balance::account_snapshot(&e, &to);
        validate::validate_mint(
            &e,
            &to_snapshot,
            amount_to_mint,
            &TransferKind::Operator(caller.clone()),
        )?;
        balance::update(&e, None, Some(&to), amount_to_mint)?;
        events::mint(&e, &to, amount_to_mint, None);

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------
//
// Conformance for items 4, 5 and 41 lives in `tests/conformance/base.rs` and
// `tests/conformance/enforcement_optional.rs`; the reference ports live in
// `tests/reference/erc20_mint_module_common.rs` and
// `erc20_burn_module_common.rs`. What belongs here is what those suites
// cannot own from inside the library crate: both authorisation paths for
// every role-gated function, batch rejection shapes, and `burn_and_mint`'s
// atomicity and dual-role requirement.

#[cfg(test)]
mod test {
    use soroban_sdk::{testutils::Address as _, vec, Address, Env, String};

    use cmtat_types::roles;

    use crate::config::{TokenAttributes, TokenConfig};
    use crate::errors::Error;
    use crate::{balance, CmtatToken, CmtatTokenClient};

    /// A stand-in for `p55-adapter`, local to this module — mirrors
    /// `sep41.rs`'s and `attributes.rs`'s copies exactly: a provider only ever
    /// answers `has_role`.
    #[soroban_sdk::contract]
    struct MockRoleProvider;

    #[soroban_sdk::contractimpl]
    impl MockRoleProvider {
        pub fn set_role(e: Env, account: Address, role_id: u64, granted: bool) {
            e.storage().persistent().set(&(account, role_id), &granted);
        }

        pub fn has_role(e: Env, account: Address, role_id: u64) -> bool {
            e.storage().persistent().get(&(account, role_id)).unwrap_or(false)
        }
    }

    struct World {
        env: Env,
        token: Address,
        owner: Address,
        provider: Option<Address>,
    }

    fn deploy(config: TokenConfig, with_provider: bool) -> World {
        let env = Env::default();
        env.mock_all_auths();
        let owner = Address::generate(&env);
        let provider = if with_provider { Some(env.register(MockRoleProvider, ())) } else { None };
        let attributes = TokenAttributes {
            name: String::from_str(&env, "Test"),
            symbol: String::from_str(&env, "TST"),
            decimals: 0,
            token_id: String::from_str(&env, ""),
        };
        let token = env.register(CmtatToken, (owner.clone(), provider.clone(), attributes, config));
        World { env, token, owner, provider }
    }

    fn grant(w: &World, account: &Address, role_id: u64) {
        let provider = w.provider.as_ref().expect("built without a role provider");
        w.env.as_contract(provider, || {
            MockRoleProvider::set_role(w.env.clone(), account.clone(), role_id, true);
        });
    }

    // -----------------------------------------------------------------------
    // mint — both authorisation paths
    // -----------------------------------------------------------------------

    #[test]
    fn mint_succeeds_with_no_role_provider_configured() {
        // With no provider, the owner is the sole authority and is
        // therefore the minter.
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let to: soroban_sdk::MuxedAddress = alice.clone().into();

        client.mint(&to, &100, &w.owner);

        assert_eq!(client.balance(&alice), 100);
        assert_eq!(client.total_supply(), 100);
    }

    #[test]
    fn mint_succeeds_with_a_role_provider_configured() {
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let minter = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        grant(&w, &minter, roles::MINTER);
        let to: soroban_sdk::MuxedAddress = alice.clone().into();

        client.mint(&to, &50, &minter);

        assert_eq!(client.balance(&alice), 50);
    }

    #[test]
    fn mint_by_a_non_minter_is_rejected() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        let to: soroban_sdk::MuxedAddress = alice.clone().into();

        assert_eq!(client.try_mint(&to, &100, &outsider), Err(Ok(Error::Unauthorised)));
        assert_eq!(client.balance(&alice), 0);
    }

    // -----------------------------------------------------------------------
    // batch_mint — rejection shapes and success
    // -----------------------------------------------------------------------

    // As OpenZeppelin's RWA token does; the reference rejects it (D-22).
    #[test]
    fn batch_mint_accepts_an_empty_batch_as_a_no_op() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        assert_eq!(client.try_batch_mint(&vec![&w.env], &vec![&w.env], &w.owner), Ok(Ok(())));
        use soroban_sdk::testutils::Events as _;
        assert!(w.env.events().all().events().is_empty());
        assert_eq!(client.total_supply(), 0);
    }

    // The role check runs before the shape check, as in OpenZeppelin's RWA
    // token: a caller without the role learns nothing about the batch. An
    // empty batch cannot show the order, so a mismatched one does.
    #[test]
    fn the_issuance_batches_check_the_role_before_the_batch_shape() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        let two = vec![&w.env, Address::generate(&w.env), Address::generate(&w.env)];
        let one = vec![&w.env, 10i128];
        assert_eq!(client.try_batch_mint(&two, &one, &outsider), Err(Ok(Error::Unauthorised)));
        assert_eq!(client.try_batch_burn(&two, &one, &outsider), Err(Ok(Error::Unauthorised)));
        assert_eq!(client.try_batch_transfer(&outsider, &two, &one), Err(Ok(Error::Unauthorised)));
    }

    #[test]
    fn batch_mint_rejects_a_length_mismatch() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        assert_eq!(
            client.try_batch_mint(&vec![&w.env, alice, bob], &vec![&w.env, 10], &w.owner),
            Err(Ok(Error::InvalidBatch))
        );
    }

    #[test]
    fn batch_mint_credits_every_recipient() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);

        client.batch_mint(
            &vec![&w.env, alice.clone(), bob.clone()],
            &vec![&w.env, 10, 20],
            &w.owner,
        );

        assert_eq!(client.balance(&alice), 10);
        assert_eq!(client.balance(&bob), 20);
        assert_eq!(client.total_supply(), 30);
    }

    // -----------------------------------------------------------------------
    // issuer_burn — both authorisation paths, and the frozen-address MUST NOT
    // -----------------------------------------------------------------------

    fn seed(w: &World, account: &Address, amount: i128) {
        w.env.as_contract(&w.token, || {
            balance::update(&w.env, None, Some(account), amount).unwrap();
        });
    }

    #[test]
    fn issuer_burn_succeeds_with_no_role_provider_configured() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);

        client.issuer_burn(&w.owner, &alice, &40);

        assert_eq!(client.balance(&alice), 60);
        assert_eq!(client.total_supply(), 60);
    }

    #[test]
    fn issuer_burn_succeeds_with_a_role_provider_configured() {
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let burner = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        grant(&w, &burner, roles::BURNER);
        seed(&w, &alice, 100);

        client.issuer_burn(&burner, &alice, &40);

        assert_eq!(client.balance(&alice), 60);
    }

    #[test]
    fn issuer_burn_by_a_non_burner_is_rejected() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);

        assert_eq!(client.try_issuer_burn(&outsider, &alice, &10), Err(Ok(Error::Unauthorised)));
        assert_eq!(client.balance(&alice), 100);
    }

    #[test]
    fn issuer_burn_ignores_the_allow_self_burn_setting() {
        // The role was just checked, so the flag is irrelevant either way — an
        // authorised burner burns by role, not by allowance.
        let config = TokenConfig { allow_self_burn: false, ..TokenConfig::reference_default() };
        let w = deploy(config, false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);

        client.issuer_burn(&w.owner, &alice, &10);

        assert_eq!(client.balance(&alice), 90);
    }

    // -----------------------------------------------------------------------
    // batch_burn — rejection shapes and success
    // -----------------------------------------------------------------------

    // As OpenZeppelin's RWA token does; the reference rejects it (D-22).
    #[test]
    fn batch_burn_accepts_an_empty_batch_as_a_no_op() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        assert_eq!(client.try_batch_burn(&vec![&w.env], &vec![&w.env], &w.owner), Ok(Ok(())));
        use soroban_sdk::testutils::Events as _;
        assert!(w.env.events().all().events().is_empty());
    }

    #[test]
    fn batch_burn_rejects_a_length_mismatch() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        seed(&w, &alice, 100);
        assert_eq!(
            client.try_batch_burn(&vec![&w.env, alice], &vec![&w.env, 10, 20], &w.owner),
            Err(Ok(Error::InvalidBatch))
        );
    }

    #[test]
    fn batch_burn_debits_every_holder() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        seed(&w, &alice, 100);
        seed(&w, &bob, 100);

        client.batch_burn(
            &vec![&w.env, alice.clone(), bob.clone()],
            &vec![&w.env, 10, 20],
            &w.owner,
        );

        assert_eq!(client.balance(&alice), 90);
        assert_eq!(client.balance(&bob), 80);
        assert_eq!(client.total_supply(), 170);
    }

    // -----------------------------------------------------------------------
    // burn_and_mint — dual role requirement, supply accounting, atomicity
    // -----------------------------------------------------------------------

    #[test]
    fn burn_and_mint_requires_the_burner_role() {
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let operator = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        grant(&w, &operator, roles::MINTER);
        seed(&w, &alice, 100);

        assert_eq!(
            client.try_burn_and_mint(&operator, &alice, &bob, &10, &5),
            Err(Ok(Error::Unauthorised))
        );
        // Neither half applied.
        assert_eq!(client.balance(&alice), 100);
        assert_eq!(client.balance(&bob), 0);
    }

    // -----------------------------------------------------------------------
    // batch_transfer — which role, and the per-item balance re-read
    // -----------------------------------------------------------------------

    // The reference's `batchTransfer` context has no access-control test at
    // all: `onlyMinter` is taken on trust there because it is asserted on
    // `mint`. That leaves the role gate on this path unpinned, and an
    // authorisation mutation survives any number of green tests for want of a
    // caller holding *exactly* the role under test. So the three below are ours, not ports — a positive case with only
    // `MINTER`, a negative with a different role, and a negative with none.

    #[test]
    fn batch_transfer_requires_the_minter_role() {
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let operator = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        // A different role, deliberately — not `ADMIN`, which is a fallback for
        // every check and would pass regardless of what this gate names.
        grant(&w, &operator, roles::BURNER);
        seed(&w, &operator, 100);

        assert_eq!(
            client.try_batch_transfer(
                &operator,
                &vec![&w.env, alice.clone()],
                &vec![&w.env, 10i128]
            ),
            Err(Ok(Error::Unauthorised))
        );
        assert_eq!(client.balance(&alice), 0);
    }

    #[test]
    fn batch_transfer_rejects_a_caller_with_no_role_at_all() {
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let outsider = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        seed(&w, &outsider, 100);

        assert_eq!(
            client.try_batch_transfer(
                &outsider,
                &vec![&w.env, alice.clone()],
                &vec![&w.env, 10i128]
            ),
            Err(Ok(Error::Unauthorised))
        );
        assert_eq!(client.balance(&alice), 0);
    }

    #[test]
    fn batch_transfer_succeeds_for_a_caller_holding_only_minter() {
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let operator = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        grant(&w, &operator, roles::MINTER);
        seed(&w, &operator, 100);

        client.batch_transfer(
            &operator,
            &vec![&w.env, alice.clone(), bob.clone()],
            &vec![&w.env, 10i128, 20],
        );

        assert_eq!(client.balance(&alice), 10);
        assert_eq!(client.balance(&bob), 20);
        assert_eq!(client.balance(&operator), 70);
    }

    // A shortfall on a later item is rejected and the whole batch reverts.
    //
    // Named for what it actually pins, which is **not** the per-item snapshot:
    // this passes with the snapshot hoisted out of the loop, because
    // `balance::update` re-reads the raw balance itself. The snapshot's own
    // per-item freshness is pinned by the partial-freeze test below — the two
    // look like the same test and are not.
    #[test]
    fn batch_transfer_reverts_when_a_later_item_exceeds_the_balance() {
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let operator = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        grant(&w, &operator, roles::MINTER);
        seed(&w, &operator, 100);

        assert_eq!(
            client.try_batch_transfer(
                &operator,
                &vec![&w.env, alice.clone(), bob.clone()],
                &vec![&w.env, 60i128, 60]
            ),
            Err(Ok(Error::InsufficientBalance))
        );
        // Nothing applied: the whole call reverted, first item included.
        assert_eq!(client.balance(&operator), 100);
        assert_eq!(client.balance(&alice), 0);
    }

    #[cfg(feature = "standard")]
    /// **The test that pins the per-item snapshot**, and the only one that
    /// does.
    ///
    /// The minter holds 100 with 50 frozen, so its active balance is 50. Two
    /// items of 30 must leave the second rejected: by then the raw balance is
    /// 70 and the active balance 20. Validate both against one snapshot taken
    /// before the loop and both pass — `balance::update` waves them through
    /// because 100 and 70 each cover 30 — leaving balance 40 under 50 frozen.
    #[test]
    fn batch_transfer_rejects_a_second_item_that_exceeds_the_active_balance() {
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let operator = Address::generate(&w.env);
        let enforcer = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        grant(&w, &operator, roles::MINTER);
        grant(&w, &enforcer, roles::ERC20_ENFORCER);
        seed(&w, &operator, 100);
        client.freeze_partial_tokens(&operator, &50, &enforcer);

        assert_eq!(
            client.try_batch_transfer(
                &operator,
                &vec![&w.env, alice.clone(), bob.clone()],
                &vec![&w.env, 30i128, 30]
            ),
            Err(Ok(Error::InsufficientActiveBalance))
        );

        // The whole batch reverted, so the invariant holds rather than merely
        // being restored: the frozen amount never exceeds the balance.
        assert_eq!(client.balance(&operator), 100);
        assert_eq!(client.get_frozen_tokens(&operator), 50);
        assert_eq!(client.balance(&alice), 0);
    }

    #[test]
    fn burn_and_mint_requires_the_minter_role() {
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let operator = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        grant(&w, &operator, roles::BURNER);
        seed(&w, &alice, 100);

        assert_eq!(
            client.try_burn_and_mint(&operator, &alice, &bob, &10, &5),
            Err(Ok(Error::Unauthorised))
        );
        assert_eq!(client.balance(&alice), 100);
        assert_eq!(client.balance(&bob), 0);
    }

    #[test]
    fn burn_and_mint_moves_both_amounts_atomically() {
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let operator = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        grant(&w, &operator, roles::BURNER);
        grant(&w, &operator, roles::MINTER);
        seed(&w, &alice, 100);

        client.burn_and_mint(&operator, &alice, &bob, &20, &15);

        assert_eq!(client.balance(&alice), 80);
        assert_eq!(client.balance(&bob), 15);
        // "You can mint more tokens than [were] burnt" — the reference's own
        // comment: the two amounts are unrelated, so supply moves by the
        // difference, not by zero.
        assert_eq!(client.total_supply(), 95);
    }

    #[test]
    fn burn_and_mint_rolls_back_the_burn_when_the_mint_half_fails() {
        // The mint half is made to fail on its own guard (a negative amount),
        // proving the platform's atomicity rather than assuming it: if the
        // burn's `balance::update` had actually committed, `alice`'s balance
        // would read 80 here instead of the original 100.
        let w = deploy(TokenConfig::reference_default(), true);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let operator = Address::generate(&w.env);
        let alice = Address::generate(&w.env);
        let bob = Address::generate(&w.env);
        grant(&w, &operator, roles::BURNER);
        grant(&w, &operator, roles::MINTER);
        seed(&w, &alice, 100);

        assert_eq!(
            client.try_burn_and_mint(&operator, &alice, &bob, &20, &-1),
            Err(Ok(Error::NegativeAmount))
        );
        assert_eq!(client.balance(&alice), 100);
        assert_eq!(client.balance(&bob), 0);
        assert_eq!(client.total_supply(), 100);
    }

    // -----------------------------------------------------------------------
    // Batch size — bounded by the network, not by the token (D-55)
    // -----------------------------------------------------------------------
    //
    // As in OpenZeppelin's RWA token, no batch entry point caps its length. An
    // oversized batch fails atomically, in simulation, with the network limit
    // it exceeded. D-55 carries the measured fits, taken with every contract
    // registered as Wasm. These tests register contracts natively, which starts
    // no Wasm instance and reads no code entry, so they pin the footprint,
    // event and write costs and a native instruction count, not the fits:
    // deployed, a full pending queue makes the instruction limit bind sooner.
    //
    // `batch_set_address_frozen`'s copy of these lives in `freeze.rs`.

    fn addresses(e: &Env, n: u32) -> soroban_sdk::Vec<Address> {
        let mut v = soroban_sdk::Vec::new(e);
        for _ in 0..n {
            v.push_back(Address::generate(e));
        }
        v
    }

    fn tens(e: &Env, n: u32) -> soroban_sdk::Vec<i128> {
        let mut v = soroban_sdk::Vec::new(e);
        for _ in 0..n {
            v.push_back(10);
        }
        v
    }

    // No cap: sixty items go through on each issuance batch.
    // `batch_forced_transfer` is bounded lower, by the event limit (`forced.rs`).
    #[test]
    fn batch_mint_burn_and_transfer_take_sixty_items() {
        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let n = 60;
        let to = addresses(&w.env, n);
        let amounts = tens(&w.env, n);
        w.env.cost_estimate().budget().reset_unlimited();

        client.batch_mint(&to, &amounts, &w.owner);
        assert_eq!(client.total_supply(), i128::from(n) * 10);
        client.batch_burn(&to, &amounts, &w.owner);
        assert_eq!(client.total_supply(), 0);
        let to_owner: soroban_sdk::MuxedAddress = w.owner.clone().into();
        client.mint(&to_owner, &1_000_000, &w.owner);
        client.batch_transfer(&w.owner, &to, &amounts);
        assert_eq!(client.balance(&to.get(n - 1).unwrap()), 10);
    }

    // Run against the normal CMTAT deployment — snapshot engine attached, a
    // snapshot pending, so every item pays the engine's per-account write — at
    // 29 items, inside the 48 that fit with the contracts as Wasm (D-55).
    //
    // The host enforces the network's `InvocationResourceLimits` and
    // **panics** if a limit is exceeded; that enforcement is live here because
    // `disable_resource_limits` is not called. The budget is raised first,
    // past every real limit: the harness meters `mock_all_auths`' own
    // bookkeeping into the same budget, which would false-fail this while the
    // invocation's reported cost sits well inside the network's. Raising it
    // moves the measurement onto `resources()`, which reports what a real
    // transaction would be charged.
    #[test]
    fn a_batch_with_a_snapshot_due_stays_within_the_write_and_instruction_limits() {
        use snapshot_engine::{SnapshotEngineContract, SnapshotEngineContractClient};
        use soroban_sdk::testutils::Ledger as _;

        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let engine_address = w
            .env
            .register(SnapshotEngineContract, (w.owner.clone(), None::<Address>, w.token.clone()));
        client.set_snapshot_engine(&w.owner, &Some(engine_address.clone()));
        w.env.ledger().set_timestamp(1_000);
        SnapshotEngineContractClient::new(&w.env, &engine_address)
            .schedule_snapshot(&w.owner, &2_000);
        w.env.ledger().set_timestamp(3_000);

        let n = 29;
        let to = addresses(&w.env, n);
        let amounts = tens(&w.env, n);

        w.env.cost_estimate().budget().reset_limits(u64::MAX, u64::MAX);

        // Panics if any per-transaction ledger-entry limit is exceeded.
        client.batch_mint(&to, &amounts, &w.owner);

        let used = w.env.cost_estimate().resources();
        assert!(
            used.write_entries <= 200,
            "tx_max_write_ledger_entries — got {}",
            used.write_entries
        );
        assert!(
            used.instructions <= 400_000_000,
            "tx_max_instructions — got {}",
            used.instructions
        );
        assert_eq!(client.total_supply(), i128::from(n) * 10);
    }
    // -----------------------------------------------------------------------
    // SN-15 — the pending queue and the batch share one footprint (measured)
    // -----------------------------------------------------------------------
    //
    // `footprint = 6 + 4·items + 1·pending` with snapshots pending and none due
    // (`10 + 8·items` with a snapshot due), read from `resources()`. Against the
    // engine's 190-snapshot ceiling, 40 items is `6 + 160 + 190 = 356` of 400,
    // 51 is the most the footprint allows (400), and the host refuses 52 (404).
    // Natively registered: a deployed batch also reads the code entry of every
    // contract it calls, so the network's figures are higher; not measured.
    // Deployed, instructions bind before the footprint at this queue depth, at
    // 35 items (D-55).
    //
    // A probe that keeps `Env`'s default test budget, which is far below
    // mainnet, reports limits well below what the network accepts
    // (`probe_largest_executable_batch`, ignored). These tests read
    // `resources()` instead, and fail if the model stops holding.

    /// A token with an engine attached and `n` snapshots queued **in the
    /// future** — the state `a_batch_with_a_snapshot_due_stays_within_the_write_and_instruction_limits`
    /// does not reach, because it advances the clock past its one snapshot.
    fn deploy_with_pending(n: u32) -> (World, CmtatTokenClient<'static>) {
        use snapshot_engine::{SnapshotEngineContract, SnapshotEngineContractClient};
        use soroban_sdk::testutils::Ledger as _;

        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let engine = w
            .env
            .register(SnapshotEngineContract, (w.owner.clone(), None::<Address>, w.token.clone()));
        client.set_snapshot_engine(&w.owner, &Some(engine.clone()));
        let engine_client = SnapshotEngineContractClient::new(&w.env, &engine);
        if n > 100 {
            engine_client.set_max_pending_snapshots(&w.owner, &n);
        }
        w.env.ledger().set_timestamp(1_000);
        for i in 0..n {
            engine_client.schedule_snapshot(&w.owner, &(1_000_000 + u64::from(i)));
        }
        (w, client)
    }

    /// The footprint of forty items against the engine's ceiling, read from
    /// `resources()`. Footprint only: with the contracts as Wasm, instructions
    /// bind first, at 35 items (D-55).
    ///
    /// ⚠ Nothing runs between the call and the measurement. `resources()`
    /// reports the *most recent* invocation, so a `total_supply()` read in
    /// between would measure the read — "2 footprint entries" — and make the
    /// `<= 400` assertion vacuous at any batch size.
    #[test]
    fn the_footprint_model_holds_at_the_engines_maximum_queue_depth() {
        extern crate std;
        let (w, client) = deploy_with_pending(190);
        let n = 40;
        w.env.cost_estimate().budget().reset_unlimited();
        client.batch_mint(&addresses(&w.env, n), &tens(&w.env, n), &w.owner);
        let r = w.env.cost_estimate().resources();
        let footprint = r.disk_read_entries + r.memory_read_entries + r.write_entries;

        assert_eq!(client.total_supply(), i128::from(n) * 10, "and it actually minted");
        std::println!("40 items x 190 pending: {footprint} footprint entries of 400");
        assert_eq!(footprint, 6 + 4 * n + 190, "the measured model must predict it exactly");
        assert!(footprint <= 400, "and it must fit: got {footprint}");
    }

    /// **The host's footprint limit, reached.** With no cap on the token, a batch
    /// past the network's 400 entries goes to the host and the host refuses it:
    /// 51 items against the engine's ceiling is 400 and executes, 52 is 404 and
    /// does not. Natively registered contracts start no Wasm instance, which is
    /// what isolates the footprint here; deployed, the footprint binds at 48
    /// items with a snapshot due and the instruction limit at 34–35 at this
    /// queue depth (D-55). The budget is unlimited, so the only limit left to
    /// fail is the footprint.
    #[test]
    fn the_host_refuses_a_batch_past_the_footprint_limit() {
        extern crate std;
        let (w, client) = deploy_with_pending(190);
        w.env.cost_estimate().budget().reset_unlimited();
        client.batch_mint(&addresses(&w.env, 51), &tens(&w.env, 51), &w.owner);
        let r = w.env.cost_estimate().resources();
        assert_eq!(r.disk_read_entries + r.memory_read_entries + r.write_entries, 400);

        let (w, client) = deploy_with_pending(190);
        w.env.cost_estimate().budget().reset_unlimited();
        let to = addresses(&w.env, 52);
        let amounts = tens(&w.env, 52);
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            client.batch_mint(&to, &amounts, &w.owner);
        }))
        .expect_err("52 items against 190 pending is 404 footprint entries");
        let message = refused
            .downcast_ref::<std::string::String>()
            .cloned()
            .or_else(|| refused.downcast_ref::<&str>().map(|s| std::string::String::from(*s)))
            .unwrap_or_default();
        assert!(
            message.contains("total footprint ledger entries: 404 > 400"),
            "refused for the footprint limit, not another: {message}"
        );
    }

    /// The model itself, so a change to it is caught rather than discovered:
    /// `6 + 4·items + pending`.
    #[test]
    fn the_footprint_model_still_holds() {
        let (w, client) = deploy_with_pending(50);
        w.env.cost_estimate().budget().reset_unlimited();
        client.batch_mint(&addresses(&w.env, 20), &tens(&w.env, 20), &w.owner);
        let r = w.env.cost_estimate().resources();
        let footprint = r.disk_read_entries + r.memory_read_entries + r.write_entries;
        assert_eq!(footprint, 6 + 4 * 20 + 50, "the measured footprint model has moved");
    }

    /// The model when a snapshot is **due**: every item also records the
    /// pre-state of both accounts, so the footprint is `10 + 8·items` and the
    /// pending term drops out (the queue holds only the due snapshot).
    #[test]
    fn the_footprint_model_with_a_snapshot_due() {
        use snapshot_engine::{SnapshotEngineContract, SnapshotEngineContractClient};
        use soroban_sdk::testutils::Ledger as _;

        let w = deploy(TokenConfig::reference_default(), false);
        let client = CmtatTokenClient::new(&w.env, &w.token);
        let engine = w
            .env
            .register(SnapshotEngineContract, (w.owner.clone(), None::<Address>, w.token.clone()));
        client.set_snapshot_engine(&w.owner, &Some(engine.clone()));
        w.env.ledger().set_timestamp(1_000);
        SnapshotEngineContractClient::new(&w.env, &engine).schedule_snapshot(&w.owner, &2_000);
        w.env.ledger().set_timestamp(3_000);

        w.env.cost_estimate().budget().reset_unlimited();
        client.batch_mint(&addresses(&w.env, 20), &tens(&w.env, 20), &w.owner);
        let r = w.env.cost_estimate().resources();
        let footprint = r.disk_read_entries + r.memory_read_entries + r.write_entries;
        assert_eq!(footprint, 10 + 8 * 20, "the measured footprint model has moved");
    }

    /// Probe: the largest batch that executes at a given queue depth, by
    /// binary search.
    ///
    /// ⚠ **Ignored: it measures the test harness, not the network.**
    /// It does not reset `Env`'s default budget, which is far below mainnet, so
    /// the limits it finds are the harness's: its maximum falls as the queue
    /// grows, while 40 items in fact execute with 190 pending. Inferring a limit from
    /// *where execution fails* is only as good as the limits being enforced;
    /// reading `resources()` directly, as the two tests above do, does not have
    /// that failure mode. It shows why those tests read `resources()`.
    #[test]
    #[ignore = "measures the default test budget, not the network — see the doc comment"]
    fn probe_largest_executable_batch() {
        extern crate std;
        for pending in [0u32, 50, 100] {
            let mut best = 0;
            for n in 1..=48u32 {
                let (w, client) = deploy_with_pending(pending);
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    client.batch_mint(&addresses(&w.env, n), &tens(&w.env, n), &w.owner);
                }));
                if r.is_ok() {
                    best = n;
                } else {
                    break;
                }
            }
            std::println!("pending={pending:4}  largest executable batch = {best}");
        }
    }

    /// A batch with an engine attached and an empty queue executes.
    #[test]
    fn a_batch_executes_with_an_engine_and_an_empty_queue() {
        let (w, client) = deploy_with_pending(0);
        let n = 20;
        client.batch_mint(&addresses(&w.env, n), &tens(&w.env, n), &w.owner);
        assert_eq!(client.total_supply(), i128::from(n) * 10);
    }

    /// A mid-sized batch against a deep queue executes.
    #[test]
    fn a_mid_sized_batch_executes_against_a_deep_queue() {
        let (w, client) = deploy_with_pending(100);
        client.batch_mint(&addresses(&w.env, 13), &tens(&w.env, 13), &w.owner);
        assert_eq!(client.total_supply(), 13 * 10);
    }
}
