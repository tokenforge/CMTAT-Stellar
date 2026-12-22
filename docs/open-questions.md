# Questions open with CMTA

Readings of the specification and the equivalency criteria that this
implementation has taken but that only CMTA can confirm. Each says what the
spec or criteria say, what the reference does, and what this implementation
does. `docs/conformance.md` marks the items they affect.

- **Does item 9 require the contract to *enforce* that supply is zero before
  deactivation?** The sentence is *"Tokens must be destroyed/cancelled before
  deactivation **or during the operation**"*, which permits two designs, and
  `CMTAT`'s `deactivateContract()` enforces **neither** — it requires only that
  the contract be paused. Ours matches the reference exactly. So the question is
  whether the sentence binds the *contract* or the *issuer's process*: if the
  former, the contract needs a check; if the latter, the sentence needs no code. **One of three open
  readings on mandatory items**, with item 6's on the SEP-41 burn paths and
  item 14's on archived freezes, below (`conformance.md` marks item 9 "covered
  with open readings" because of it).

- **Does deactivation have to stop `forced_burn`?** Item 9 says *"the issuer can
  no longer create or cancel tokens"*, and `forced_burn` still cancels after
  deactivation — matching the reference, which keeps `forcedBurn` alive per
  ERC-8343 (divergence D-7). A court order does not stop
  applying because an issuer wound the contract down, which is the argument for
  the reference's behaviour; the spec sentence is unqualified, which is the
  argument against. The second of item 9's two open sentences.

- **Does item 31's "based on the token attributes" require the contract to
  derive the schedule?** Item 31 reads *"Define a schedule for interest
  payments [and repayment of the par value at maturity], based on the token
  attributes."* Our `schedule_distributions` takes the dates and amounts from
  the issuer, and basing them on the instrument's terms is the issuer's
  obligation (`conformance.md`, readings table). The attributes a derivation
  would need (`issuance_date`, `maturity_date`, `interest_payment_date`,
  `coupon_payment_frequency`, `interest_schedule_format`,
  `day_count_convention`, `business_day_convention`) are free text, following
  CMTAT Solidity's `ICMTATDebt`; `interest_rate` and `par_value` are
  numbers, but with no dates nothing can be derived from them. Typed date
  attributes were a design option and were not taken. If CMTA reads item 31 as
  an on-chain derivation, criterion 42 is `partial` in every variant. On
  Standard+Debt the remedy is typed date attributes, a departure from
  `ICMTATDebt`; Light and Standard carry no debt attributes, so for them there
  is none short of adding some. The assessment answers `y` under our reading.

- **Must a distribution on a debt token settle in its "Currency of
  payments"?** Item 27 defines the settlement token per distribution;
  §3.1.1 lists *"Currency of payments (if applicable)"* as a debt attribute,
  which CMTAT Solidity's `ICMTATDebt` types as `currency` and
  `currencyContract`. Our vault takes any settlement token and does not compare
  it with `currency_contract`: we read the attribute as descriptive
  (`conformance.md`, readings table). If CMTA reads it as binding, the vault
  would refuse a mismatched settlement token on a debt token, a cross-contract
  read that ties the vault to the debt ABI, and the vault has no `upgrade`.

- **Item 28: when is the eligibility flag evaluated, and against what is a
  holder's share computed?** Items 28-30 name no time for the flag, and §3.2.4
  ties eligibility to *"a snapshot carried out at the moment the legal
  entitlement to the distribution arises"*; item 29's *"to token holders
  flagged as eligible"* can be read as the deposit being for the eligible
  holders alone. Ours reads the flag at each payout, computes every share
  against the snapshot's whole supply, and holds an excluded share in the
  vault, paid on re-admission and swept by `reclaim` after the claim deadline
  (`conformance.md` readings table). `IncomeVault` v2.0.0-rc0 does the
  same. Its amendment C-4 (`CMTA/IncomeVault` `doc/cmtat-standard/CMTAT-Distribution-Amendments.md`) asks the timing half (*"Say whether eligibility is
  per distribution or per address, and when it is evaluated"*); the
  denominator half is ours. The vault has no `upgrade`, so a different answer
  needs a new vault.

- **Item 28: must an issuer be able to withhold one distribution from a
  holder while paying them another?** Ours, like `IncomeVault`, flags an
  address, so an exclusion covers every distribution of the vault and a
  re-admission releases every held share at once. Where two distributions'
  windows overlap, or one has no deadline, a court order on one coupon cannot
  be expressed in the vault. This is the
  per-distribution half of C-4. A per-distribution exclusion would be a new
  entry point and a key per distribution and holder.

- **Does item 6's delegation cover SEP-41's `burn` and `burn_from`?** *"It is
  up to the issuer to decide whether token creation and deletion operations are
  also affected by the pause."* Ours lets the issuer decide for `issuer_burn`,
  `batch_burn` and `burn_and_mint`, and stops `burn` and `burn_from` whenever
  the token is paused, as CMTAT Solidity's `whenNotPaused` on `burn(uint256)`
  and `burnFrom` does. The sentence draws no line between cancellation paths,
  so if the delegation covers every one, both implementations hardcode part of
  it (`conformance.md` item 6).

- **Does an archived freeze entry satisfy criterion 21?** The criterion
  (mandatory, template v0.4.0) reads *"Any person MUST be able to determine
  whether a given address is frozen."* A freeze is a persistent entry whose TTL
  is extended only by a successful transaction that touches it: one with fewer
  than 90 days left is extended to 120. Every transfer, mint or burn that reads
  a frozen address's entry fails, and a failed transaction extends nothing, so
  the holder's activity cannot keep it live. The entry archives 90 to 120 days
  after the issuer last wrote it, unless something successful reads it, such as
  a submitted `is_frozen`. Many freezes, court orders and sanctions among them,
  last longer, and no extension reaches past the network's maximum of about 180
  days. On-chain this fails closed: a transaction touching an archived entry
  either restores it or fails, so the address stays frozen. Off-chain, an
  archived entry has stayed readable so far: the testnet archival probe
  (`runbook.md`, `CCJLCEIM…TBU2`), whose TTL ended at ledger 4,431,088
  (2026-08-31), still reads present by ledger key at ledger 5,516,911
  (2026-11-02), and a simulated read returns its value with no restore. Whether
  an entry can become unreadable, so that a freeze would look like no freeze, is
  unverified: full eviction has not been observed. If it cannot, a simulated
  `is_frozen` answers criterion 21; if it can, the issuer's tooling must keep
  every freeze live. `cmtat-cli refresh` does, for every address the account
  index has seen in a freeze event and every holder it lists, given an index
  kept current from the token's deployment (`runbook.md` §1). What remains is a
  freeze outside that index, or one the operator does not refresh. It is the
  caveat archived snapshot data carries under item 20, readable by anyone with
  the tooling or willing to run the restore, applied to a mandatory criterion. Removing the
  entry when an address is unfrozen does not change it: an address never frozen
  has no entry either.

- **Do items 15 and 17's ordering constraints bind every entry point, or only
  the spec's own functions?** Item 15's time *"cannot be before the time of the
  latest scheduled, but not yet created, snapshot"*; item 17's *"must be the last
  scheduled snapshot"*. The reference ships generic variants that do both of the
  forbidden things — `scheduleSnapshotNotOptimized` and
  `unscheduleSnapshotNotOptimized` — and we carry both. Neither can reach a
  *created* snapshot (both revert unless `time > now`), so they only ever rewrite
  the pending tail, which is our reading. Note the asymmetry: **equivalency ID 34
  lists the generic unschedule as an accepted alternative, and no ID lists a
  generic schedule at all**, so `schedule_snapshot_not_optimized` has no
  equivalency cover. If CMTA reads the constraints strictly, we remove
  `schedule_snapshot_not_optimized`.

- **Does an issuer need both `information` and `meta_data`?** Both are free-text
  fields on the token with no spec item and no equivalency ID, and the reference
  keeps them in two separate ERC-7201 slots — so this is faithful, not
  duplication we invented. The distinction we document is that `information`
  describes *the token* while `meta_data` points *at a document*
  (`IERC7551Document`: "the metadata string (e.g. a URL or reference hash)").
  Confirm CMTA reads it the same way; an issuer who conflates them will populate
  the wrong one and nothing on-chain can catch it.

- **Should a document engine restrict writes to its bound token?** Ours does not
  — a registry `DOCUMENT` holder can write directly, and the token then serves
  that document with no token-side event, so the ERC-1643 re-emission guarantee
  is operational rather than enforced (D-43). The reference's document engine
  in `CMTA/CMTAT` is `DocumentEngineMock`, which leaves access control to the
  token ("the CMTAT token already enforces `DOCUMENT_ENGINE_ROLE` before
  forwarding"). Should an engine bind its token? The answer decides whether we
  add a binding of the `rule-whitelist` `bind_executor` shape.

- **Does item 21 require a holder-initiated request at all?** The spec marks it
  a *User* function — *"Send a request for validation of a particular transfer
  **to the issuer**"* — so the holder asks and the issuer decides. But
  `CMTA/Rules`' `RuleConditionalTransferLight` has no holder-side request
  function, only an operator-initiated `approveTransfer` incrementing a
  counter. We have built both layers: requests for item 21, and the
  reference's fungible approval counts underneath (D-37; see
  `rule-conditional-transfer`). Is the request layer what CMTA expects for
  item 21?
- **Is equivalency ID 50 satisfied by `tokenId()` plus
  `terms().doc.documentHash`?** ID 50 is "Unique identifier / hash" (the spec's
  bullet adds "if applicable"), a debt attribute with no spec item number.
  `conformance.md` records that mapping, and it is questionable — a debt
  instrument's unique identifier is arguably neither the token's ISIN nor the
  hash of its terms document. If they disagree we need a dedicated field; if
  they agree, the reading is confirmed in writing rather than assumed.
- **Forced operations after deactivation — both of them.** The reference keeps
  `forcedBurn` *and* `forcedTransfer` available, citing ERC-8343 ("the
  enforcer's regulatory tool … remains available after deactivation"). Spec
  item 9 says the *issuer* can no longer create or cancel tokens, and says
  nothing about an enforcer transferring. Which governs? See divergence D-7.
- **Snapshot basis under partial freeze** — total or active balance? Item 20
  reads as total and the pro-rata arithmetic requires it, but it is not stated.
- **Item 27's "(past or future) block time/height."** Our reading: an
  already-created snapshot, or one still scheduled. A genuinely retroactive
  record date is impossible under any design and items 15–17 are forward-only.
- **Will template v0.4.0 be tagged?** We assess against `bac6380`, the head of
  `CMTAT-equivalency-assessment`, which labels itself v0.4.0 in its Document
  Version table; the latest tag is v0.3.0, whose criteria and IDs it keeps.
  The criteria map against CMTAT v3.3.0-rc3, SnapshotEngine v0.5.0,
  RuleEngine v3.0.0-rc6 and Rules v0.6.0, the versions this repository is
  pinned to (`reference-checkouts.md`).
- **An opt-in role provider that replaces the token's roles (D-11).** CMTA
  removed the external `AuthorizationEngine` in v3.0.0, judging it "better to
  manage access control directly in CMTAT". Our token does by default, with the
  reference's model; attaching `permission55` replaces the built-in roles
  entirely and the token's grant functions then refuse. Is that acceptable for
  equivalency, or should the provider be presented as outside the CMTAT
  assessment?

- **`tokenId` and `version` — a targeted SHOULD we honour.** Both are optional
  criteria (IDs 5 and 6), and the criteria add: "For CMTAT reference
  implementations, `tokenId` and `version` SHOULD both be included." We build
  both in every variant; confirm they read "reference implementation" as
  covering this one.
