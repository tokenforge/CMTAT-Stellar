//! What the issuer chooses at construction.
//!
//! # Configure behaviours, never the pipeline
//!
//! Two things look alike and are not:
//!
//! - **Which guards apply to which operation is static.** A transfer always
//!   checks pause, freeze, partial freeze and validation; a mint never checks
//!   partial freeze. That is not a deployment choice and lives as literal code
//!   in [`crate::validate`], where an auditor can read it.
//! - **Whether a spec-delegated behaviour is enabled is runtime**, and the set
//!   is small. Each flag below exists because the specification hands that
//!   choice to the issuer, and such a choice is exposed rather than
//!   hardcoded to one reading.
//!
//! There is no data-driven guard registry (a stored list of guard ids per
//! operation): that would make the security boundary mutable state and leave
//! an auditor unable to tell from the source what runs on a transfer.
//!
//! Every flag here needs conformance coverage in **both** settings.

use soroban_sdk::{contractimpl, contracttype, BytesN, Env, String};
// Used only by `DebtInstrument::currency_contract`, which is gated with it.
#[cfg(feature = "debt")]
use soroban_sdk::Address;

use crate::errors::Error;

// ---------------------------------------------------------------------------
// Input bounds
// ---------------------------------------------------------------------------
//
// `MAX_STRING_LEN` bounds *stored* input, in instance storage, which every
// entry point reads on every call. It is load-bearing: an oversized string is
// paid for by every caller, forever, and cannot be got rid of.
//
// **Batch length is not bounded here**, as in OpenZeppelin's RWA token
// (divergence D-55). An oversized batch writes nothing — the transaction fails
// atomically, in simulation before it is ever submitted — and what fits depends
// on what the issuer attaches: a snapshot engine and its pending queue, a rule
// engine and its rules. No constant here could know that, so a cap would
// promise a fit it cannot deliver. The per-transaction network limits are the
// bound, and the measured fits per entry point and configuration are in D-55.

// Where 300 comes from: it is `document-registry`'s `MAX_URI_LEN`, and
// deliberately the same number (D-44). OpenZeppelin's `doc_manager` carries
// both a count cap and a URI cap, and both apply here. It is worth saying why
// 300 and not something derived per field:
//
// - The values are of one kind. `terms.uri` and `meta_data` are URIs, and 300
//   is what an IPFS CID behind a gateway with a path actually needs. `name`,
//   `symbol`, `token_id` and the debt attributes are identifiers and dates,
//   which are far shorter. One number is easier to honour than seven, and a
//   per-field table would imply a precision none of these have.
// - The ceiling that matters is the **instance entry**, not any one field.
//   `contract_data_entry_size_bytes` is 65,536, and instance storage holds
//   **20** strings across `Attributes`, `Terms`, `Information`, `MetaData`,
//   `Debt` and `CreditEvents`. 20 x 300 = 6,000 bytes, under a tenth of the
//   entry — so no combination of maximally long strings can approach the
//   ceiling, which is the property being bought.
//
// **`information` is the field this constrains most**, and that is accepted
// rather than overlooked: the reference treats it as free text with no bound.
// An issuer wanting prose has `terms`, `meta_data` and the document registry,
// all of which point *at* a document rather than inlining it into the
// entry every caller reads. Recorded as divergence D-56.
/// Maximum length, in bytes, of any string stored in instance storage.
///
/// The same figure as `document-registry`'s `MAX_URI_LEN`, on the same
/// reasoning — see the block above (D-44, divergence D-56).
pub const MAX_STRING_LEN: u32 = 300;

/// Reject `s` if it is longer than [`MAX_STRING_LEN`].
pub fn require_string_len(s: &String) -> Result<(), Error> {
    if s.len() > MAX_STRING_LEN {
        return Err(Error::StringTooLong);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The batch footprint, measured
// ---------------------------------------------------------------------------
//
// `batch_mint`'s footprint, against the network's 400 ledger entries, with a
// snapshot engine attached, measured on natively registered contracts (a
// deployed batch also reads the code entry of every contract it calls, so the
// network's figures are higher; not measured):
//
//     snapshots pending, none due:  6 + 4·items + 1·pending
//     a snapshot due:               10 + 8·items
//
// With a snapshot due, every item also records both accounts' pre-state.
// Exact, not fitted — `resources()` reports the footprint directly, and items
// and pending were varied independently. Pinned by
// `the_footprint_model_still_holds`,
// `the_footprint_model_holds_at_the_engines_maximum_queue_depth` and
// `the_footprint_model_with_a_snapshot_due` in `issuance.rs`.
//
// Footprint is one limit of several, and with the token alone it is the one
// that binds `batch_mint`, `batch_burn` and `batch_transfer`. The freeze
// batches and `batch_forced_transfer` meet the 16,384-byte event limit first.
// Once a snapshot engine is attached, footprint and instructions bind
// instead; with rule engines, every item calls each rule, and memory binds.
// D-55 carries the measured fits.

/// Maximum `decimals` accepted at construction.
///
/// The spec requires zero — "decimal numbers must be set to zero …
/// unless the law governing the tokenized security allows the transfer of
/// fractions" — and Stellar classic assets carry 7. This is a sanity bound on
/// an irrevocable value, not a recommendation: 10^18 already consumes a fifth
/// of `i128`'s range before a single whole token is issued.
pub const MAX_DECIMALS: u32 = 18;

/// The issuer's runtime choices. Set at construction, stored in instance
/// storage, read inside the validators.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenConfig {
    // Spec item 6 explicitly delegates this to the issuer: "It is up to the
    // issuer to decide whether token creation and deletion operations are
    // also affected by the pause." Explicitly delegated, so hardcoding
    // either behaviour would fail the spec even though both are
    // individually defensible. `false` matches every CMTAT
    // Solidity variant (`_canMintByModuleAndRevert` checks deactivation and
    // frozen status, never `paused()`) and the equivalency criteria's "Mint
    // while pause ✔"; a deployment that sets this true diverges from the
    // reference deliberately (divergence D-12).
    /// Does the pause block **minting**? (item 6)
    ///
    /// Set `false` to match CMTAT Solidity, which permits mint while paused.
    pub pause_affects_mint: bool,

    // Same delegation as `pause_affects_mint`, the same reference setting,
    // `false`, and the same reference behaviour ("Burn while pause ✔", for the
    // role-restricted burn).
    // SEP-41's `burn` and `burn_from` are outside it: the reference's
    // `burnFrom` and self-`burn` are `whenNotPaused`, and ours stop whenever the
    // token is paused (open for CMTA).
    /// Does the pause block the **issuer's** burning, `issuer_burn`,
    /// `batch_burn` and `burn_and_mint`? (item 6)
    ///
    /// Set `false` to match CMTAT Solidity, where the issuer burns while
    /// paused. A holder's `burn` and a spender's `burn_from` stop while paused
    /// in either setting.
    pub pause_affects_burn: bool,

    // In CMTAT Solidity only the issuer and the addresses it authorises cancel,
    // which the equivalency criteria say "reflects legal requirements in
    // several jurisdictions". Item 41 permits holder cancellation and the
    // criteria say an implementation MAY offer it where its legal or business
    // context allows, so the issuer, who knows their legal structure, decides.
    // The reference setting, `false`, diverges from SEP-41, which
    // declares `burn` holder-authorised (divergence D-14). The flag is the
    // reference's `BURNER_SELF_ROLE` granted to every holder.
    /// May every holder cancel their own tokens through `burn`? (item 41)
    ///
    /// Set `false` to match CMTAT Solidity: `burn` then rejects a holder
    /// without the `burner_self` role with
    /// [`crate::errors::Error::SelfBurnNotPermitted`]. `true` lets
    /// every holder do so. `burn_from` is unaffected: it needs a spender with
    /// the `burner_from` role.
    pub allow_self_burn: bool,
}

impl TokenConfig {
    /// The reference-matching configuration: the issuer's mint and burn
    /// permitted while paused, self-burn refused.
    pub fn reference_default() -> Self {
        Self { pause_affects_mint: false, pause_affects_burn: false, allow_self_burn: false }
    }
}

// Used for `terms` (equivalency ID 2, mandatory) and by the
// multi-document registry. One definition, so the mandatory
// attribute and the optional registry cannot describe a document
// differently. Shape matches ERC-1643's `Document` type.
/// A reference to a document, e.g. legally required documentation (spec
/// §3.1.1).
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    // Human-readable name, e.g. "Tokenization Terms".
    pub name: String,
    // Where the document can be fetched.
    pub uri: String,
    // Hash of the document's content, so a reader can verify what they
    // fetched is what the issuer referenced.
    pub hash: BytesN<32>,
    // This is why the setters take the other three fields individually
    // rather than this struct: a caller-supplied value would let an issuer
    // backdate a change to the terms of a security.
    //
    // Both authorities carry it. CMTA: `IERC1643.Document` is
    // `{ uri, documentHash, lastModified }`, stamped `block.timestamp` in
    // `ExtraInformationModule._setTerms` and `DocumentERC1643Module`.
    // OpenZeppelin's Soroban `rwa/extensions/doc_manager` — which the document
    // registry adapts — stores `{ uri, document_hash, timestamp }`
    // with `timestamp = e.ledger().timestamp()`.
    // Ledger timestamp of the last on-chain modification.
    //
    // Set by the contract, never supplied by the caller — evidencing *when*
    // the reference changed is the only thing this field is for.
    pub last_modified: u64,
}

// The reference's constructor field is literally named `decimalsIrrevocable`,
// and changing decimals on a live security token silently reinterprets every
// balance already recorded (divergence D-10). `name` and `symbol` are
// mutable by role, as in the reference (`TokenAttributeModule`).
/// Attributes fixed at construction. `decimals` is **irrevocable**.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenAttributes {
    // Equivalency ID 1.
    /// Mandatory (spec §3.1.1).
    pub name: String,
    // Equivalency ID 4, optional, as in the spec; the criteria add that an
    // official CMTAT implementation SHOULD provide one.
    /// Ticker symbol. Optional per spec §3.1.1, but required by SEP-41's
    /// `symbol()`.
    pub symbol: String,
    /// Item 11. Cannot be changed afterwards. 0 unless the governing law
    /// permits fractions (spec §3.1.1).
    pub decimals: u32,
    // Equivalency ID 5, optional, but the criteria add: "For CMTAT
    // reference implementations, `tokenId` and `version` SHOULD both be
    // included." We include both (`docs/open-questions.md` asks whether
    // this project counts as one).
    /// ISIN or other identifier (spec §3.1.1). Empty string means unset.
    pub token_id: String,
}

impl TokenAttributes {
    /// Reject any field longer than [`MAX_STRING_LEN`].
    pub fn require_string_lens(&self) -> Result<(), Error> {
        require_string_len(&self.name)?;
        require_string_len(&self.symbol)?;
        require_string_len(&self.token_id)
    }
}

// ---------------------------------------------------------------------------
// Debt — spec items 33-36 and the §3.1.1 debt attributes
// ---------------------------------------------------------------------------
//
// Field names are the reference's (`ICMTATCreditEvents.CreditEvents`,
// `ICMTATDebt.DebtIdentifier`/`DebtInstrument`/`DebtInformation` in
// `contracts/interfaces/tokenization/ICMTAT.sol`), snake-cased. Dates,
// frequencies and conventions are `String` and nothing computes with them:
// the reference stores them as free text, and an on-chain interest engine was
// never part of CMTAT.

// `ICMTATCreditEvents.CreditEvents` in the reference.
/// Items 33-35: the default flag, the redeemed flag, and the rating.
#[cfg(feature = "debt")]
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditEvents {
    // Item 33/34: flagged as defaulted, and cleared. There is no separate
    // entry point for either — both are `set_credit_events` with this field
    // set accordingly.
    pub flag_default: bool,
    // Item 35: flagged as redeemed.
    pub flag_redeemed: bool,
    // Item 36: the rating. Empty string means unset.
    pub rating: String,
}

#[cfg(feature = "debt")]
impl CreditEvents {
    /// The unset value a fresh token's `credit_events()` reads back — never
    /// stored, only synthesised for the getter. Every field is the reference's
    /// own Solidity zero value: `false` for the two flags, `""` for `rating`.
    pub fn empty(e: &Env) -> Self {
        Self { flag_default: false, flag_redeemed: false, rating: String::from_str(e, "") }
    }

    /// Reject any field longer than [`MAX_STRING_LEN`].
    pub fn require_string_lens(&self) -> Result<(), Error> {
        require_string_len(&self.rating)
    }
}

// `ICMTATDebt.DebtIdentifier` in the reference. Only `guarantor` and `debt_holder` are spec attributes (§3.1.1's debt
// list, equivalency IDs 48-49). `issuer_name` and `issuer_description` are
// reference-derived extras with no spec bullet and no equivalency ID.
/// "Information on the issuer and other persons involved."
#[cfg(feature = "debt")]
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DebtIdentifier {
    pub issuer_name: String,
    pub issuer_description: String,
    // "Guarantor identifier (if applicable)".
    pub guarantor: String,
    // "Debtholder representative identifier (if applicable)".
    pub debt_holder: String,
}

#[cfg(feature = "debt")]
impl DebtIdentifier {
    pub fn empty(e: &Env) -> Self {
        let s = String::from_str(e, "");
        Self {
            issuer_name: s.clone(),
            issuer_description: s.clone(),
            guarantor: s.clone(),
            debt_holder: s,
        }
    }

    /// Reject any field longer than [`MAX_STRING_LEN`].
    pub fn require_string_lens(&self) -> Result<(), Error> {
        require_string_len(&self.issuer_name)?;
        require_string_len(&self.issuer_description)?;
        require_string_len(&self.guarantor)?;
        require_string_len(&self.debt_holder)
    }
}

// `ICMTATDebt.DebtInstrument` in the reference.
/// "Information on the Instruments." Every field maps to a spec §3.1.1
/// debt-attribute bullet.
#[cfg(feature = "debt")]
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DebtInstrument {
    // Reference: `uint256`. Example scale: the JS test fixture uses `500`
    // for 5.00%.
    // Basis points-like integer. Nothing here interprets the scale — that
    // reading is the caller's.
    pub interest_rate: i128,
    // Reference: `uint256`.
    // Principal amount.
    pub par_value: i128,
    // Reference: `uint256`.
    pub minimum_denomination: i128,
    pub issuance_date: String,
    pub maturity_date: String,
    pub coupon_payment_frequency: String,
    // See `ICMTATDebt.sol`'s own doc comment for the three permitted
    // free-text formats (A/B/C).
    // "Interest schedule format (if any)." Free text; stored as supplied
    // by the issuer, not validated.
    pub interest_schedule_format: String,
    pub interest_payment_date: String,
    pub day_count_convention: String,
    pub business_day_convention: String,
    // "Currency of payments (if applicable)".
    pub currency: String,
    // Reference: `address`, using `address(0)` as an "unset" sentinel.
    // Soroban's `Address` has no zero value, so "unset" is a variant of its
    // own (divergence D-26). Not `Option<Address>`: a struct argument decodes
    // tolerantly from soroban-sdk 28 (CAP-86), so a misspelt `Option` key
    // would read as `None` with no error, where a misspelt key for this field
    // fails the call.
    pub currency_contract: CurrencyContract,
}

/// The token contract a debt instrument's payments are stated to settle in,
/// if any. Descriptive: the token does not use it, and a distribution vault
/// does not check it.
#[cfg(feature = "debt")]
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CurrencyContract {
    /// No settlement token is set.
    Unset,
    /// Payments are stated to settle in this token contract.
    Contract(Address),
}

#[cfg(feature = "debt")]
impl DebtInstrument {
    pub fn empty(e: &Env) -> Self {
        let s = String::from_str(e, "");
        Self {
            interest_rate: 0,
            par_value: 0,
            minimum_denomination: 0,
            issuance_date: s.clone(),
            maturity_date: s.clone(),
            coupon_payment_frequency: s.clone(),
            interest_schedule_format: s.clone(),
            interest_payment_date: s.clone(),
            day_count_convention: s.clone(),
            business_day_convention: s.clone(),
            currency: s,
            currency_contract: CurrencyContract::Unset,
        }
    }

    /// Reject any field longer than [`MAX_STRING_LEN`].
    pub fn require_string_lens(&self) -> Result<(), Error> {
        require_string_len(&self.issuance_date)?;
        require_string_len(&self.maturity_date)?;
        require_string_len(&self.coupon_payment_frequency)?;
        require_string_len(&self.interest_schedule_format)?;
        require_string_len(&self.interest_payment_date)?;
        require_string_len(&self.day_count_convention)?;
        require_string_len(&self.business_day_convention)?;
        require_string_len(&self.currency)
    }
}

// `ICMTATDebt.DebtInformation` in the reference; the split-update behaviour
// lives in `debt.rs`.
/// The whole debt attribute set, as stored. `set_debt_instrument` replaces
/// only the `debt_instrument` half, leaving `debt_identifier` unchanged.
#[cfg(feature = "debt")]
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DebtInformation {
    pub debt_identifier: DebtIdentifier,
    pub debt_instrument: DebtInstrument,
}

#[cfg(feature = "debt")]
impl DebtInformation {
    /// The unset value a fresh (or non-debt) token's `debt()` reads back.
    /// Spec §3.1.1's debt bullets are all "(if applicable)" — a non-debt
    /// token leaves them unset, and reading must not fail.
    pub fn empty(e: &Env) -> Self {
        Self {
            debt_identifier: DebtIdentifier::empty(e),
            debt_instrument: DebtInstrument::empty(e),
        }
    }

    /// Reject any field of either half longer than [`MAX_STRING_LEN`].
    pub fn require_string_lens(&self) -> Result<(), Error> {
        self.debt_identifier.require_string_lens()?;
        self.debt_instrument.require_string_lens()
    }
}

// **Returns the whole config, not just one field.** A single-field getter
// would fix one unreadable setting rather than the class. The pending-snapshot
// cap lives in `snapshot-engine`, which carries its own reader for the same
// reason; what is here is the three settings that are genuinely this
// contract's policy.
//
// All three are policy an integrator must be able to read to behave correctly,
// not curiosities. `allow_self_burn` decides whether SEP-41's `burn` reverts
// for every holder without `burner_self` (divergence D-14), so a wallet
// cannot otherwise tell whether to offer the action; `has_role` answers for one
// holder. The two pause flags decide whether issuance continues while paused,
// which item 6 delegates to the issuer explicitly.
// Where the spec delegates a choice to the issuer, the choice is exposed —
// choices settable at initialisation and readable nowhere would honour half
// of it.
//
// Deliberately no setter. These three are irrevocable by design — an issuer
// commits to them for the life of the token, as `decimals` is — and this
// getter must not read as an invitation to add one.
use crate::storage::{get_instance, InstanceKey};
use crate::{ttl, CmtatToken, CmtatTokenArgs, CmtatTokenClient};

#[contractimpl]
impl CmtatToken {
    /// The issuer's configuration, fixed at initialisation. Public: these
    /// decide whether every holder may `burn` (one holder may also hold
    /// `burner_self`) and whether the issuer mints and burns while paused, so
    /// a caller needs them to predict behaviour.
    pub fn token_config(e: Env) -> TokenConfig {
        ttl::extend_instance(&e);
        get_instance(&e, &InstanceKey::Config).unwrap_or_else(TokenConfig::reference_default)
    }
}
