//! Distribution module — optional. Spec §3.2.4, items 27-32.
//!
//! > "if the issuer intends to carry out such distributions on-chain, this may
//! > require the distribution of new tokens to existing token holders, on the
//! > basis of a snapshot carried out at the moment the legal entitlement to the
//! > distribution arises as not all token holders may be eligible for
//! > distributions."
//!
//! # These run against the vault, not the token
//!
//! The Distribution module is a **separate deployable**: item 27 has the
//! contract take custody of a third-party settlement token, which is a
//! materially different risk profile from a securities ledger. Folding it into
//! the token would make every token upgrade an upgrade to a vault holding other
//! people's money. CMTA reached the same conclusion — their prototype for these
//! items is `IncomeVault`, a separate contract.
//!
//! They live here so the whole specification is visible in one tree, and they
//! exercise the vault against a deployed token through the harness's vault
//! builder.
//!
//! **No CMTAT Solidity equivalent exists for any of 27-32.** The equivalency
//! criteria attach one note to the whole table: "No direct CMTAT Solidity
//! equivalent is currently defined for these items; they are
//! implementation-specific." So there is no reference behaviour to port here —
//! the spec text is the only authority, which raises the bar on these comments.

#![allow(unused_imports)]

use soroban_sdk::{testutils::Address as _, token, Address, MuxedAddress, String, Vec};

#[cfg(feature = "debt")]
use cmtat_token::DebtInstrument;
use distribution_vault::{DistributionState, Error as VaultError, ScheduledPayment};

use crate::common::{deploy_vault, settlement_token, TestEnv};

/// Fund `id` with `amount` of `settlement`, minting it to the vault's owner
/// first — `deposit` moves an already-held balance, it does not mint one.
fn fund(env: &TestEnv, vault: &crate::common::Vault, settlement: &Address, id: u64, amount: i128) {
    token::StellarAssetClient::new(&env.env, settlement).mint(&vault.owner, &amount);
    vault.client.deposit(&vault.owner, &id);
}

/// Mint `amount` of the CMTAT token to `to`. Wraps the `MuxedAddress`
/// conversion `CmtatTokenClient::mint`'s SEP-41 signature requires.
fn mint(env: &TestEnv, to: &Address, amount: i128) {
    let to: MuxedAddress = to.clone().into();
    env.token.mint(&to, &amount, &env.owner);
}

// ===========================================================================
// Item 27 — Distribution create parameters
// ===========================================================================
// "Define settlement token (i.e. the token that is to be distributed), identify
//  a (past or future) block time/height for distribution snapshot, and amount
//  to be distributed."

#[test]
fn item_27_create_records_the_settlement_token() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let (settlement, _admin) = settlement_token(&env);
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);

    let id = vault.client.create_distribution(&vault.owner, &settlement, &t, &100, &None);
    assert_eq!(vault.client.distribution(&id).settlement_token, settlement);
}

/// "identify a (past or future) block time/height for distribution snapshot".
/// **Recorded reading** (`docs/conformance.md`): this identifies a snapshot
/// already created, or one still scheduled — not an arbitrary past moment. The
/// verb is *identify*, items 15-17 are forward-only, and no design can
/// reconstruct a record date that predates its own scheduling. **Open for
/// CMTA.**
#[test]
fn item_27_create_identifies_an_existing_or_scheduled_snapshot() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let (settlement, _admin) = settlement_token(&env);

    // A still-pending scheduled time — item 27 explicitly permits a future
    // one, and this is what "identify ... a scheduled snapshot" accepts.
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    let id = vault.client.create_distribution(&vault.owner, &settlement, &t, &100, &None);
    assert_eq!(vault.client.distribution(&id).snapshot_time, t);

    // A time never scheduled at all is not an identifiable snapshot.
    let unscheduled = t + 1;
    assert_eq!(
        vault.client.try_create_distribution(&vault.owner, &settlement, &unscheduled, &100, &None),
        Err(Ok(VaultError::SnapshotNotScheduled))
    );

    // And the "past" half of the spec's "(past or future)", which the two
    // cases above do not reach: a snapshot whose time has already arrived is
    // still identifiable, so a distribution may be created against a record
    // date that has already happened. Without this the test name promises
    // "existing or scheduled" while exercising only "scheduled".
    env.advance_time(20);
    assert!(env.engine.snapshot_exists(&t), "t is now a created snapshot, not a pending one");
    let past = vault.client.create_distribution(&vault.owner, &settlement, &t, &100, &None);
    assert_eq!(vault.client.distribution(&past).snapshot_time, t);
}

#[test]
fn item_27_create_records_the_amount_to_be_distributed() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let (settlement, _admin) = settlement_token(&env);
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);

    let id = vault.client.create_distribution(&vault.owner, &settlement, &t, &12_345, &None);
    assert_eq!(vault.client.distribution(&id).amount, 12_345);
}

// ===========================================================================
// Item 28 — Distribution set eligibility
// ===========================================================================
// "Flag a given users' tokens as being eligible or non-eligible to receive
//  distributions (default: eligible)."

/// "(default: eligible)" — stated explicitly, so the absence of a flag is a
/// positive requirement rather than an implementation convenience.
#[test]
fn item_28_accounts_are_eligible_by_default() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let alice = Address::generate(&env.env);
    assert!(vault.client.is_eligible(&alice));
}

#[test]
fn item_28_a_non_eligible_account_cannot_claim() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let alice = Address::generate(&env.env);
    let bob = Address::generate(&env.env); // eligible, keeps the pool non-empty
    mint(&env, &alice, 100);
    mint(&env, &bob, 100);

    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);

    let (settlement, _admin) = settlement_token(&env);
    let id = vault.client.create_distribution(&vault.owner, &settlement, &t, &100, &None);
    fund(&env, &vault, &settlement, id, 100);

    vault.client.set_eligibility(&vault.owner, &alice, &false);
    env.advance_time(20);
    vault.client.open_claims(&vault.owner, &id);

    assert_eq!(vault.client.try_claim(&alice, &id), Err(Ok(VaultError::NotEligible)));
}

/// **Reading taken, open with CMTA** (`docs/conformance.md`, the item 28-30
/// denominator row): a holder's share is their snapshot balance over the
/// snapshot's whole supply — item 30's "their share of a deposit ...
/// according to the token balance at the snapshot" — so excluding one holder
/// does not enlarge the others' shares. Item 29's "to token holders flagged
/// as eligible" admits the other reading; the reference prototype takes this
/// one. The excluded share is held, and paid if the holder is flagged
/// eligible again.
#[test]
fn item_28_an_excluded_share_is_held_and_paid_if_readmitted() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let alice = Address::generate(&env.env);
    let bob = Address::generate(&env.env);
    let carol = Address::generate(&env.env); // excluded
    mint(&env, &alice, 300);
    mint(&env, &bob, 300);
    mint(&env, &carol, 300);

    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    vault.client.set_eligibility(&vault.owner, &carol, &false);

    let (settlement, _admin) = settlement_token(&env);
    let id = vault.client.create_distribution(&vault.owner, &settlement, &t, &900, &None);
    fund(&env, &vault, &settlement, id, 900);

    env.advance_time(20);
    vault.client.open_claims(&vault.owner, &id);

    assert_eq!(vault.client.claim(&alice, &id), 300);
    assert_eq!(vault.client.claim(&bob, &id), 300);
    assert_eq!(vault.client.try_claim(&carol, &id), Err(Ok(VaultError::NotEligible)));
    assert_eq!(token::TokenClient::new(&env.env, &settlement).balance(&vault.client.address), 300);

    vault.client.set_eligibility(&vault.owner, &carol, &true);
    assert_eq!(vault.client.claim(&carol, &id), 300);
}

/// **Reading taken** (`docs/conformance.md`): "flag a given users' tokens" is
/// account-level, not a quantity of tokens carrying ineligibility with it on
/// transfer. §3.2.4's rationale attaches the flag to a party — "as not all
/// token *holders* may be eligible" — and the account reading needs no
/// token-side state where the token reading would.
///
/// **And the flag is read when a payout is made — a reading, open with CMTA**
/// (the item-28 timing row). Items 28-30 name no time for the flag; the
/// reference prototype refuses at payout, whenever the holder was flagged.
/// Balances are read as of the snapshot; the flag, at payout. So a holder
/// flagged ineligible after claims open cannot claim, and one flagged
/// eligible again can.
#[test]
fn item_28_eligibility_is_evaluated_at_payout() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let alice = Address::generate(&env.env);
    let bob = Address::generate(&env.env);
    mint(&env, &alice, 100);
    mint(&env, &bob, 100);

    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);

    let (settlement, _admin) = settlement_token(&env);
    let id = vault.client.create_distribution(&vault.owner, &settlement, &t, &100, &None);
    fund(&env, &vault, &settlement, id, 100);
    env.advance_time(20);
    vault.client.open_claims(&vault.owner, &id);

    // Eligible when claims opened, flagged ineligible before claiming.
    vault.client.set_eligibility(&vault.owner, &alice, &false);
    assert_eq!(vault.client.try_claim(&alice, &id), Err(Ok(VaultError::NotEligible)));

    // Flagged eligible again: the payout follows the flag.
    vault.client.set_eligibility(&vault.owner, &alice, &true);
    assert_eq!(vault.client.claim(&alice, &id), 50);
}

// ===========================================================================
// Item 29 — Distribution set deposit
// ===========================================================================
// "Send deposit amount for claiming settlement tokens to token holders flagged
//  as eligible."

#[test]
fn item_29_deposit_moves_settlement_tokens_into_the_distribution() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let (settlement, _admin) = settlement_token(&env);
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    let id = vault.client.create_distribution(&vault.owner, &settlement, &t, &500, &None);

    let token_client = token::TokenClient::new(&env.env, &settlement);
    fund(&env, &vault, &settlement, id, 500);

    assert_eq!(
        token_client.balance(&vault.client.address),
        500,
        "the vault must hold the deposited settlement tokens"
    );
    assert_eq!(
        token_client.balance(&vault.owner),
        0,
        "the deposit must move the depositor's balance, not merely mint a fresh one"
    );
}

#[test]
fn item_29_a_claim_is_not_payable_before_the_deposit() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let (settlement, _admin) = settlement_token(&env);
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    let id = vault.client.create_distribution(&vault.owner, &settlement, &t, &100, &None);

    // Never deposited — claims cannot open on an unfunded distribution, so no
    // claim against it can ever be payable.
    env.advance_time(20);
    assert_eq!(vault.client.try_open_claims(&vault.owner, &id), Err(Ok(VaultError::NotFunded)));
}

/// "Send deposit amount for claiming settlement tokens to token holders
/// flagged as eligible." The operator's push is a send to token holders, so it
/// must pass over a holder flagged ineligible, by either push path, including
/// one flagged after claims open (the item-28 timing reading), and pay the
/// others.
#[test]
fn item_29_a_push_does_not_send_to_a_holder_flagged_ineligible() {
    for best_effort in [false, true] {
        let env = TestEnv::default();
        let vault = deploy_vault(&env);
        let alice = Address::generate(&env.env);
        let bob = Address::generate(&env.env);
        mint(&env, &alice, 100);
        mint(&env, &bob, 100);

        let t = env.env.ledger().timestamp() + 10;
        env.engine.schedule_snapshot(&env.owner, &t);
        let (settlement, _admin) = settlement_token(&env);
        let id = vault.client.create_distribution(&vault.owner, &settlement, &t, &100, &None);
        fund(&env, &vault, &settlement, id, 100);
        env.advance_time(20);
        vault.client.open_claims(&vault.owner, &id);

        vault.client.set_eligibility(&vault.owner, &alice, &false);
        let holders = Vec::from_array(&env.env, [alice.clone(), bob.clone()]);
        if best_effort {
            vault.client.distribute_best_effort(&vault.owner, &id, &holders);
        } else {
            vault.client.distribute(&vault.owner, &id, &holders);
        }

        let paid = token::TokenClient::new(&env.env, &settlement);
        assert_eq!(paid.balance(&alice), 0, "best_effort: {best_effort}");
        assert_eq!(paid.balance(&bob), 50, "best_effort: {best_effort}");
        assert!(!vault.client.has_claimed(&id, &alice));
    }
}

// ===========================================================================
// Item 30 — Distribution claim deposit
// ===========================================================================
// "Allow token holders to claim their share of a deposit, identified by a
//  deposit Identification, according to the token balance at the snapshot
//  created at the defined time/height."

/// "according to the token balance at the snapshot" — pro rata, against the
/// snapshot balance and the snapshot total supply, not current figures.
#[test]
fn item_30_claim_pays_pro_rata_to_the_snapshot_balance() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let alice = Address::generate(&env.env);
    let bob = Address::generate(&env.env);
    mint(&env, &alice, 300);
    mint(&env, &bob, 600);

    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);

    let (settlement, _admin) = settlement_token(&env);
    let id = vault.client.create_distribution(&vault.owner, &settlement, &t, &900, &None);
    fund(&env, &vault, &settlement, id, 900);

    env.advance_time(20);
    vault.client.open_claims(&vault.owner, &id);

    // Move the holdings *after* the record date, so current balances no longer
    // match snapshot balances. Without this the two assertions below would hold
    // just as well under an implementation that read the *current* balance —
    // the test would pin the pro-rata arithmetic but not the "at the snapshot"
    // half of the requirement it is named for.
    let to_bob: MuxedAddress = bob.clone().into();
    env.token.transfer(&alice, &to_bob, &300);
    assert_eq!(env.token.balance(&alice), 0);
    assert_eq!(env.token.balance(&bob), 900);

    assert_eq!(vault.client.claim(&alice, &id), 300, "900 * 300 / 900, at the snapshot");
    assert_eq!(vault.client.claim(&bob, &id), 600, "900 * 600 / 900, at the snapshot");
}

/// §3.2.1's guarantee, which this item delivers: "each token benefits once (but
/// only once) from the corporate action."
#[test]
fn item_30_a_holder_cannot_claim_twice() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let alice = Address::generate(&env.env);
    mint(&env, &alice, 100);

    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);

    let (settlement, _admin) = settlement_token(&env);
    let id = vault.client.create_distribution(&vault.owner, &settlement, &t, &100, &None);
    fund(&env, &vault, &settlement, id, 100);

    env.advance_time(20);
    vault.client.open_claims(&vault.owner, &id);

    vault.client.claim(&alice, &id);
    assert_eq!(vault.client.try_claim(&alice, &id), Err(Ok(VaultError::AlreadyClaimed)));
}

/// The case the whole module exists for: entitlement crystallises at the record
/// date, so a holder who has since sold everything still claims, and the buyer
/// — who bought ex-dividend — does not.
#[test]
fn item_30_a_holder_who_has_since_sold_still_claims_their_snapshot_share() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let alice = Address::generate(&env.env);
    let bob = Address::generate(&env.env);
    mint(&env, &alice, 100);

    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);

    let (settlement, _admin) = settlement_token(&env);
    let id = vault.client.create_distribution(&vault.owner, &settlement, &t, &100, &None);
    fund(&env, &vault, &settlement, id, 100);

    env.advance_time(20); // past the record date

    // Alice sells her whole position to Bob *after* the record date — bob
    // bought ex-dividend.
    let to_bob: MuxedAddress = bob.clone().into();
    env.token.transfer(&alice, &to_bob, &100);
    assert_eq!(env.token.balance(&alice), 0);
    assert_eq!(env.token.balance(&bob), 100);

    vault.client.open_claims(&vault.owner, &id);

    assert_eq!(
        vault.client.claim(&alice, &id),
        100,
        "entitlement crystallises at the record date, regardless of a later sale"
    );
    assert_eq!(
        vault.client.try_claim(&bob, &id),
        Err(Ok(VaultError::NoSnapshotBalance)),
        "bob bought ex-dividend and held nothing at the snapshot"
    );
}

#[test]
fn item_30_an_address_with_no_snapshot_balance_claims_nothing() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let alice = Address::generate(&env.env);
    let outsider = Address::generate(&env.env); // never held the token
    mint(&env, &alice, 100);

    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);

    let (settlement, _admin) = settlement_token(&env);
    let id = vault.client.create_distribution(&vault.owner, &settlement, &t, &100, &None);
    fund(&env, &vault, &settlement, id, 100);

    env.advance_time(20);
    vault.client.open_claims(&vault.owner, &id);

    assert_eq!(vault.client.try_claim(&outsider, &id), Err(Ok(VaultError::NoSnapshotBalance)));
}

// ===========================================================================
// Items 31-32 — Distribution schedule / unschedule
// ===========================================================================
// 31: "Define a schedule for interest payments [and repayment of the par value
//      at maturity], based on the token attributes."
// 32: "Cancel the previously set schedule for interest payments [and repayment
//      of the principal amount at maturity]."
//
// "Additional use cases for tokens representing debt instruments" — these two
// are debt-specific, and "based on the token attributes" ties them to the debt
// attributes in §3.1.1.

#[test]
fn item_31_a_schedule_can_be_defined_for_interest_payments() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let (settlement, _admin) = settlement_token(&env);

    let t1 = env.env.ledger().timestamp() + 10;
    let t2 = env.env.ledger().timestamp() + 20;
    env.engine.schedule_snapshot(&env.owner, &t1);
    env.engine.schedule_snapshot(&env.owner, &t2);

    let payments = Vec::from_array(
        &env.env,
        [
            ScheduledPayment { snapshot_time: t1, amount: 100 },
            ScheduledPayment { snapshot_time: t2, amount: 200 },
        ],
    );
    let schedule_id =
        vault.client.schedule_distributions(&vault.owner, &settlement, &payments, &None);

    let ids = vault.client.schedule(&schedule_id);
    assert_eq!(ids.len(), 2);
    assert_eq!(vault.client.distribution(&ids.get(0).unwrap()).amount, 100);
    assert_eq!(vault.client.distribution(&ids.get(1).unwrap()).amount, 200);
}

#[cfg(feature = "debt")]
// Item 31's "based on the token attributes" is the issuer's obligation,
// discharged off-chain: the debt attributes are free text following the
// reference's `ICMTATDebt`, so nothing here computes with them. The
// reading is recorded in `docs/conformance.md`'s readings table.
#[test]
fn item_31_schedule_amounts_are_supplied_not_derived() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let (settlement, _admin) = settlement_token(&env);

    // The token carries debt attributes with a definite interest rate and par
    // value ...
    let instrument = DebtInstrument {
        interest_rate: 500,
        par_value: 1_000_000,
        minimum_denomination: 0,
        issuance_date: String::from_str(&env.env, "2024-01-01"),
        maturity_date: String::from_str(&env.env, "2025-12-31"),
        coupon_payment_frequency: String::from_str(&env.env, "Semi-Annual"),
        interest_schedule_format: String::from_str(&env.env, "Semi-Annual"),
        interest_payment_date: String::from_str(&env.env, "2024-06-30"),
        day_count_convention: String::from_str(&env.env, "30/360"),
        business_day_convention: String::from_str(&env.env, "Following"),
        currency: String::from_str(&env.env, ""),
        currency_contract: cmtat_token::CurrencyContract::Unset,
    };
    env.token.set_debt_instrument(&env.owner, &instrument);

    // ... but the schedule itself is exactly the issuer-supplied payment, not
    // anything computed off `instrument`.
    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    let payments =
        Vec::from_array(&env.env, [ScheduledPayment { snapshot_time: t, amount: 12_345 }]);
    let schedule_id =
        vault.client.schedule_distributions(&vault.owner, &settlement, &payments, &None);
    let id = vault.client.schedule(&schedule_id).get(0).unwrap();

    assert_eq!(
        vault.client.distribution(&id).amount,
        12_345,
        "the recorded amount is exactly what was supplied, not derived from interest_rate/par_value"
    );
    assert_eq!(
        env.token.debt().debt_instrument,
        instrument,
        "the attributes remain descriptive — scheduling must not read, let alone change, them"
    );
}

#[test]
fn item_32_a_schedule_can_be_cancelled() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let (settlement, _admin) = settlement_token(&env);

    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    let payments = Vec::from_array(&env.env, [ScheduledPayment { snapshot_time: t, amount: 100 }]);
    let schedule_id =
        vault.client.schedule_distributions(&vault.owner, &settlement, &payments, &None);
    let id = vault.client.schedule(&schedule_id).get(0).unwrap();

    let cancelled = vault.client.unschedule_distributions(&vault.owner, &schedule_id);
    assert_eq!(cancelled, 1);
    assert_eq!(vault.client.distribution(&id).state, DistributionState::Cancelled);
}

/// The substantive one: cancelling must foreclose every path to a payment,
/// not merely flip a flag nothing else consults.
#[test]
fn item_32_a_cancelled_future_dated_member_produces_no_further_payments() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let (settlement, _admin) = settlement_token(&env);

    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    let payments = Vec::from_array(&env.env, [ScheduledPayment { snapshot_time: t, amount: 100 }]);
    let schedule_id =
        vault.client.schedule_distributions(&vault.owner, &settlement, &payments, &None);
    let id = vault.client.schedule(&schedule_id).get(0).unwrap();

    vault.client.unschedule_distributions(&vault.owner, &schedule_id);

    // Cancelled: it can never be funded ...
    token::StellarAssetClient::new(&env.env, &settlement).mint(&vault.owner, &100);
    assert_eq!(
        vault.client.try_deposit(&vault.owner, &id),
        Err(Ok(VaultError::DistributionCancelled))
    );

    // ... and with nothing ever funded, claims can never open, so no payment
    // can ever result.
    env.advance_time(20);
    assert_eq!(
        vault.client.try_open_claims(&vault.owner, &id),
        Err(Ok(VaultError::DistributionCancelled))
    );
}

/// **The case the test above does not reach.**
///
/// `unschedule_distributions` cancels only members still `Created` *and*
/// future-dated — `schedule.rs`'s `record.snapshot_time > now`. A member whose
/// record date has already passed is left `Created`.
///
/// **That is deliberate, and it is not a payment that escaped.** A scheduled
/// member is a plan, not a commitment: it holds no money, and the ordinary way
/// to not pay it is simply not to fund it. `deposit` is `DEPOSITOR`-gated and
/// requires the `Created` state, so nothing here can pay out without someone
/// deciding to fund it first.
///
/// What leaving it alone buys is optionality over a record date that cannot be
/// recreated. Snapshots are forward-only — the moment has passed and its
/// balances are fixed — so an issuer who later decides to pay that date still
/// can. Cancelling would not destroy that (item 27 permits a distribution
/// against an already-passed snapshot, and `create_distribution` applies no
/// `now` check), but it would throw away a standing plan for no gain.
#[test]
fn item_32_a_member_whose_record_date_has_passed_is_not_cancelled() {
    let env = TestEnv::default();
    let vault = deploy_vault(&env);
    let (settlement, _admin) = settlement_token(&env);

    let t = env.env.ledger().timestamp() + 10;
    env.engine.schedule_snapshot(&env.owner, &t);
    let payments = Vec::from_array(&env.env, [ScheduledPayment { snapshot_time: t, amount: 100 }]);
    let schedule_id =
        vault.client.schedule_distributions(&vault.owner, &settlement, &payments, &None);
    let id = vault.client.schedule(&schedule_id).get(0).unwrap();

    // The record date passes before the operator unschedules.
    env.advance_time(20);
    let cancelled = vault.client.unschedule_distributions(&vault.owner, &schedule_id);

    // Nothing was cancelled, and the count is the only signal an operator gets.
    assert_eq!(cancelled, 0, "a past-dated member is left alone");
    assert_eq!(vault.client.distribution(&id).state, DistributionState::Created);

    // It remains fundable — so the schedule can still pay out after being
    // "unscheduled".
    token::StellarAssetClient::new(&env.env, &settlement).mint(&vault.owner, &100);
    vault.client.deposit(&vault.owner, &id);
    assert_eq!(vault.client.distribution(&id).state, DistributionState::Funded);
}
