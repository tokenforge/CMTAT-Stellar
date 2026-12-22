# Conformance register

Maps every CMTAT specification functionality to its tests and status, and to
CMTA's equivalency ID. It is the evidence behind the equivalency assessment
(`docs/equivalency-assessment.md`).

**Authorities:** [specification][spec] (functionalities numbered 1–42 in §3) ·
[equivalency criteria][equiv] (its own numbering, 1–61, at template v0.4.0,
`bac6380`; `reference-checkouts.md`).

[spec]: https://cmta.ch/content/8cad806da33b5cd9a43849f6d0bafe5f/cmtat-framework-functional-specifications-june-2026.pdf
[equiv]: https://github.com/CMTA/CMTAT-equivalency-assessment

## Coverage, in one line

**Standard+Debt: 41 of 42 items covered. Standard 37, Light 30. Item 9 is
covered with two open readings in all three**, and not counted — read "Coverage
is per variant" below before quoting any number from this file. Several counted
items, among them 6, 14 and 28, rest on a reading open with CMTA; the readings
table at the end of this file names each.

Item 9 — deactivation, equivalency ID 17, and **mandatory** — is built, tested
and behaves as the reference does, for a token deployed from a wasm hash. One
deployed from an executable reference (CAP-85) can have its code replaced after
deactivation by the reference's owner, which no contract can prevent or detect
(security-notes TA-6). What is unsettled is what two of its
requirement *sentences* demand, and both are open questions for CMTA rather than
defects (`open-questions.md`). It is counted separately rather than
folded into the total, because an assessor is entitled to know which items rest
on an unconfirmed reading.

Live tests are not covered sentences — `conformance-status.sh` explicitly warns
they are not the same thing, and that distinction is what this whole file exists
to make.

## Coverage is per variant

The token ships as three deployment variants. **A coverage figure is meaningless without saying which**, and every
table below this section describes **Standard+Debt** unless a row says
otherwise.

Light dropping numbered spec items is not a shortfall. It is what the
reference's own Light does, and the items it drops are precisely the ones
`CMTATBaseCore` has no module for — this file would be wrong, not generous, to
report 42/42 against the fullest variant and leave the reader to assume it holds
for all three.

| | items covered | what it lacks, and why |
| --- | --- | --- |
| Light | **30**, plus item 9 | 21, 22, 23 — no `set_rule_engine`, so no engine can ever be bound; 33-36 — debt; 37 — `forced_transfer`; 38, 39, 40 — `ERC20EnforcementModule` |
| Standard | **37**, plus item 9 | 33-36 — debt |
| Standard+Debt | **41**, plus item 9 | — |

⚠ **All three figures exclude item 9, on the same basis.** It is not
variant-gated — `deactivate_contract` is in all three ABIs — so its open
readings apply identically to every variant. Counting it as covered in some
variants and not others would make the three figures incomparable.

**Item 37 is the one worth reading twice.** Light loses "Enforce a transfer" but
keeps `forced_burn`, which is **not** one of the 42. So an issuer on Light
can still retire a security held at a frozen address — the capability CMTA's
guidance is most insistent about — and what it loses is the numbered *transfer*
form. The reference splits the pair the same way and in the same direction:
`forcedBurn` is defined at `0_CMTATBaseCore.sol:240` and nowhere else, so
upstream it is Light-only and Standard is the variant that lacks it. Ours nest
because we carry both wherever either appears (`reference-divergence.md`
D-18).

**Items 15-20 and 27-32 are covered by all three — with two tests short.** The
snapshot engine and the
distribution vault are separate deployables, and every variant can bind them —
Light included (`reference-divergence.md` D-58).

**Items 21-23 are listed as absent from Light rather than as failures.** The
rules themselves are separate contracts and unaffected; what Light lacks is any
way to attach the engine that runs them. The distinction matters to an assessor:
the code covering those items exists, passes and is unchanged — it is simply
unreachable from this variant.

**The mechanical check is `docs/abi/{light,standard,standard-debt}.abi`**, each
the exact exported surface of its variant, regenerated and diffed by
`scripts/variant-abi-status.sh` on every `check.sh` run. If this section and
those files ever disagree, the files are right.

### † Two items are covered in every variant, but not by every test

Items 20 and 31 are reachable from all three variants and are *covered* in all
three. Two of their tests are not compiled in the thinner ones, because the
behaviour they assert needs surface that variant lacks:

| test | needs | why |
| --- | --- | --- |
| `item_20_snapshot_balance_records_the_total_not_the_active_balance` | `standard` | it must partially freeze an account to make total and active differ, and Light has no partial freeze. In Light the two are identical, so the distinction the test draws cannot arise |
| `item_31_schedule_amounts_are_supplied_not_derived` | `debt` | it schedules against a debt attribute to show the amount is supplied rather than derived from one |

Neither is a coverage gap: in the variants where the test is absent, so is the
state it exists to rule out. Recorded because this file is the equivalency
artifact and a reader counting tests per item should not have to find it in
`reference-tests.md` §A.1.

### The items each variant lacks, and where their tests went

The per-item tables below are annotated **Light ✘** or **Light ✘ Standard ✘**
where an item is not in a variant. **An unannotated row in *these* tables is in
all three** — but that rule is local to the numbered-item tables, and does not
extend to the Attributes table, the CMTAT Extended form or the surface tables
further down, which describe **Standard+Debt** as the preamble above says.

A conformance test for an absent item is not deleted and not ignored — it is
compiled only in the profiles where the item exists, by a `#[cfg(feature = …)]`
on the test or on its suite's declaration. **`CONTRIBUTING.md`'s rule that a stub is
never deleted and a passing test never re-ignored is unaffected**: every test
below still runs, in every profile where the functionality it enforces is
present, and `cargo test -p cmtat-token` — the full profile — runs all of them.

| Item | Not in | Where the tests are |
| --- | --- | --- |
| 21, 22, 23 | Light | `conformance/validation.rs`, whole suite gated `standard` |
| 33, 34, 35, 36 | Light, Standard | `conformance/debt.rs`, whole suite gated `debt` |
| 37, 38, 39, 40 | Light | 19 tests in `conformance/enforcement_optional.rs`, gated individually: 8+5+4+2 for items 37-40 (the file's 20th `#[cfg(feature = "standard")]` gates the `all_events` helper). In every variant, in the same file: item 37's `forced_burn` consent test, since Light has `forced_burn`, and items 41 and 42, 1+8+12 = 21 ungated |

**The three profiles are run separately in `check.sh`**, because
`cargo test --workspace` unifies Cargo features and therefore always produces
the full variant. A single workspace run says nothing about Light.

## How to use this file

- Test names carry the spec item number: `item_09_deactivate_blocks_mint`.
- **Many tests per item.** An item is `covered` only when *every requirement
  sentence in it* is covered — not when it has a test. See `CONTRIBUTING.md`.
- Coverage is counted in **items**, not tests: "N of 42". A test tally is
  meaningless when items carry different numbers of tests.
- Statuses: `not started` · `in progress` · `covered` · `config-dependent`
  (covered, but behaviour varies by configuration — both settings must be
  tested) · `covered with open readings` · `blocked` · `not implemented`
  (deliberate, with a reason).
- **`covered with open readings`** means the code is built and its tests pass,
  but what one or more of the item's requirement *sentences* demands is not
  settled — the ambiguity is in the spec, not in us. It counts separately from
  the covered total, because an assessor is entitled to know which items rest on
  an unconfirmed reading. Item 9 is the only one.
- **`blocked`** means every requirement sentence this item can currently reach
  is covered and passing, and what remains needs a function belonging to a
  *different* item that is not yet built. The blocking item is named in the row.
  Distinct from `in progress`, which means work on **this** item is outstanding.
  A `blocked` item does **not** count toward the covered total.

## Section headings here follow the spec, not the assessment form

This file is organised by the spec's module structure (§3.1.1 Base, §3.1.2
Enforcement, then the optional modules). CMTA's checklist groups the same
functions differently — its 19 mandatory criteria are spread across **five**
sections: Token Attributes (IDs 1–3), Token module (7–11), **Pause module**
(14–18, which is where spec item 9 "deactivate" lives, not under Base),
Enforcement (19–21) and **Access Control (29–31)**. The last are mandatory in the
criteria while their spec items, 24–26, form the optional Authorization module;
all three variants carry them.

The ID column maps each row here to its criterion in the assessment.

## The two numbering schemes do not align

Where a correspondence exists it is **one-to-one**, and every spec item has an
ID. The complication is the **gap in the other direction** and the order, which
together mean the assessment cannot be mechanically derived from spec numbers.

- **Equivalency IDs with no spec item number:** 1, 2, 4, 5 (token attributes,
  which the spec states as unnumbered prose in §3.1.1), 6 (the version, which
  the spec names only in §4.1's module list) and 48–61 (the debt attributes,
  stated as prose like the others). **ID 3 is the exception among the
  attributes** — it is "Decimals (no fractions by default)", which *does* have a
  spec item, number 11.
- **The order differs:** spec item 41 (user-approved cancel) is ID 12, items
  37–40 (the optional enforcement functions) are IDs 22–25, and item 42
  (approve) is ID 13.
Two further wrinkles, neither of which affects the spec↔ID correspondence but
both of which matter when filling the form:

- **Several IDs sharing one reference function:** IDs 44–47 map one-to-one onto
  spec items 33–36, but all four resolve to the same
  `setCreditEvents(CreditEvents)` — ID 45 is "Same function as ID 44 with a
  different value".
- **One ID spanning two of our fields:** ID 50 ("Unique identifier / hash")
  resolves to `tokenId()` *and* `terms().doc.documentHash`. It is a debt
  attribute with no spec item number.

> The ID column below is checked name by name against `bac6380`. A template
> release can renumber, so repeat the check on each one.

## Attributes (spec §3.1.1 prose, and §4.1's version)

⚠ **Four of these rows are Standard-and-above and one is Standard+Debt only
(the debt attributes).** `terms`/`set_terms`, equivalency **ID 2, Mandatory:
yes**, is in every variant. CMTAT Light has neither, since
`ExtraInformationModule` is not in `CMTATBaseCore`, so ours diverges there
(D-67), as CMTA/CMTAT#406 proposes for the reference. #406 would also keep
token id out of Light, which ours carries (D-57). The `Light` column below
says which rows hold for Light.

| Attribute | Equivalency ID | Mandatory | Light | Tests | Status |
| --- | --- | --- | --- | --- | --- |
| Name (`name`, `set_name`) | 1 | yes | yes | `attr_name_is_readable`; mutation in `src/attributes.rs` unit tests | covered |
| Ticker symbol (`symbol`, `set_symbol`) | 4 | optional, but SHOULD be provided — see below | yes | `attr_symbol_is_readable`; mutation in `src/attributes.rs` unit tests | covered |
| Reference to legal documentation (`terms`, `set_terms`) | 2 | yes | yes (D-67) | `attr_terms_is_readable`, `attr_terms_can_be_updated_by_the_issuer`; ported `extra_info_module_common.rs` | covered |
| Decimals, no fractions by default (`decimals`) | 3 | yes (= spec item 11) | yes | see Base module item 11 | covered |
| Token ID / ISIN (`token_id`, `set_token_id`) | 5 | optional, but SHOULD be included — see below | yes | `attr_token_id_is_readable`; ported `extra_info_module_common.rs` | covered |
| Version (`version`) | 6 | optional, but SHOULD be included — see below | yes | ported `version_module_common.rs` | covered — a constant of the code, as in the reference |
| `information` (`information`, `set_information`) | — | no counterpart | **no** | `attr_information_is_readable`; ported `extra_info_module_common.rs` | covered |
| `meta_data` / `set_meta_data` | — | no counterpart | **no** | ported `erc7551_module_common.rs` (`test_admin_can_update_metadata`, `test_cannot_non_admin_update_metadata`), `meta_data_and_information_are_independent` | covered |
| `terms_hash` | 50 in part | no counterpart | **no** | ported `erc7551_module_common.rs`; `terms_hash_always_agrees_with_terms`, `terms_hash_is_absent_before_terms_are_set` | covered |
| `set_terms_document` | — | no counterpart | **no** | ported `test_erc7551_set_terms_preserves_document_name` (NM-22, a Nethermind AuditAgent finding; CMTAT's `doc/security/tools/nethermind-audit-agent/v3.3.0-rc2/audit_agent_report_v3.3.0-rc2-feedback.md`), `set_terms_document_restamps_last_modified`, `set_terms_document_rejects_when_no_terms_exist` | covered |
| Debt attributes (`debt`, `set_debt`, `credit_events`, `set_credit_events`) | 48–61 | conditional | **no** (nor Standard) | `attr_debt_instrument_attributes_are_readable`, `attr_debt_identifier_attributes_are_readable`, `attr_debt_attributes_are_absent_by_default`; ported `debt_module_common.rs` | covered |

**Every attribute above is length-capped at `MAX_STRING_LEN` = 300 bytes**,
raising `StringTooLong` — the setters, the ERC-7551 `set_terms_document`
overload, the debt setters, and the constructor. All of them write into
*instance* storage, which every entry point reads on every call, so an
unbounded one is a permanent cost to every caller rather than to whoever wrote
it. The reference caps none of them; divergence D-56 carries the reasoning and
the arithmetic against the 64 KiB instance-entry ceiling. Pinned by
`every_instance_string_setter_rejects_an_over_long_value`,
`set_terms_document_rejects_an_over_long_uri`,
`a_string_of_exactly_the_maximum_length_is_accepted` and
`the_constructor_rejects_an_over_long_attribute_string`.

`information` is a free descriptive field on `ICMTATBase` with its own event. It
has no spec attribute bullet and no equivalency ID, so it is a
reference-derived extra and is documented as a platform-specific addition per
`CONTRIBUTING.md`'s mapping rule. Two fields of `DebtIdentifier` —
`issuerName` and `issuerDescription` — are in the same position: the spec's debt
list and IDs 48–49 cover only `guarantor` and `debtHolder`.

**Three optional attributes are recommended for us specifically.** The
criteria: "For CMTAT reference implementations, `tokenId` and `version` SHOULD
both be included", and "An official CMTAT implementation SHOULD provide a ticker
symbol (criterion 4)". We build all three in every variant, and SEP-41 requires
`symbol()` regardless.

## Base module — mandatory (spec §3.1.1)

| # | Functionality | Equiv ID | Tests | Status |
| --- | --- | --- | --- | --- |
| 1 | Know total supply | 7 | all 5 `item_01_*` | covered |
| 2 | Know balance | 8 | all 3 `item_02_*` | covered |
| 3 | Transfer tokens | 9 | all 7 `item_03_*`, incl. `..._requires_the_senders_authorisation` and the muxed-id event assertion | covered |
| 4 | Create tokens (`mint`, `batch_mint`) | 10 | all 5 `item_04_*` | covered |
| 5 | Cancel tokens | 11 | all 6 `item_05_*` | covered |
| 6 | Pause tokens | 14 | all 7 `item_06_*` | `config-dependent` — covered, **both** settings of `pause_affects_mint` and `pause_affects_burn` tested; SEP-41's `burn` and `burn_from` stop while paused in either setting (reading below, open for CMTA) |
| 7 | Unpause tokens | 15 | both `item_07_*` | covered |
| 8 | Know pause status | 16 | both `item_08_*`, the access one built `.without_mocked_auths()` | covered |
| 9 | Deactivate contract (`deactivate_contract`) | 17 | all 5 `item_09_*` | **covered with two open readings** — see below. All five tests pass and the behaviour matches the reference; what is unresolved is what two of the item's sentences *require*; `equivalency-assessment.md` answers criterion 17 `partial`, since the forced operations still cancel tokens after deactivation |
| 10 | Know deactivate status (`deactivated`) | 18 | all 3 `item_10_*`, the access one built `.without_mocked_auths()` | covered |
| 11 | Know decimals | 3 | all 4 `item_11_*` | covered |

**Item 9 is where the paused-first precondition shows.** `deactivate_contract`
rejects with `NotPaused` unless the contract is already paused, which is
what makes `PauseModuleCommon.js`'s `testCannotDeactivatedIfNotInPause` a real
passing ported test rather than a recorded skip. `item_09_deactivate_cannot_be_undone`
asserts that **`unpause` reverts** once deactivated — the reference's actual
irreversibility mechanism — not merely that the flag persists.

⚠ **Item 9 is the one mandatory item not unambiguously covered.** Items 6 and 14 are covered, each with a reading open
with CMTA (criteria 14 and 21, `open-questions.md`), and item 28 with
three (criterion 39): when the flag is read, against what supply, and whether
it is per address. Two of item 9's
requirement sentences have readings recorded as open further down this file:

- *"Tokens must be destroyed/cancelled before deactivation **or during the
  operation**."* `deactivate_contract` checks role, paused, and
  not-already-deactivated — there is no supply check. The spec permits two
  designs and the reference enforces neither, so this is defensible; it is not
  *enforced*.
- *"the issuer can no longer create or cancel tokens."* `forced_burn` still
  cancels after deactivation, matching the reference and ERC-8343 (divergence
  D-7).

Both are open **questions for CMTA** (`open-questions.md`), not defects.
Recording this item as plainly covered would tell an assessor the opposite of
what this file says elsewhere about the same two sentences — which is how a
register loses an assessor's confidence in everything else it claims.

**Item 6's delegation is a requirement, not a variant.** *"It is up to the
issuer to decide whether token creation and deletion operations are also
affected by the pause."* Both settings of both flags are tested; the reference
setting is *permitted*, matching every reference variant.

**Item 11 is treated as mandatory** — see the recorded reading below.

## Enforcement module — mandatory (spec §3.1.2)

| # | Functionality | Equiv ID | Tests | Status |
| --- | --- | --- | --- | --- |
| 12 | Freeze (`set_address_frozen`, `batch_set_address_frozen`) | 19 | all 4 `item_12_*` | covered |
| 13 | Unfreeze (`set_address_frozen`, `batch_set_address_frozen`) | 20 | both `item_13_*` | covered |
| 14 | Know frozen status | 21 | all 4 `item_14_*`, three of them built `.without_mocked_auths()` | covered; whether an archived freeze satisfies criterion 21 is open (`open-questions.md`); `equivalency-assessment.md` answers criterion 21 `y` and states this; `cmtat-cli refresh` extends the freeze entries of every address the account index has seen in a freeze event and of every holder it lists, given an index kept current from the token's deployment (`runbook.md` §1) |

All three are exercised in **both** authorisation configurations — with a role
provider granting `ENFORCER`, and with the token's built-in roles (the
admin) where none is configured — in `src/freeze.rs`'s unit tests. The ported
`enforcement_module_common.rs` carries 17 of the reference's 21 tests; the 4
skipped are recorded in `reference-tests.md`.

Item 14's access requirement is the one that needed care rather than the
round-trip: with auths mocked, a test asserting `is_frozen` returns what was set
would pass even if the read required authorisation, proving nothing about *who
may call it*.

## Snapshot module — optional (spec §3.2.1)

**All six live on `snapshot-engine`, not on `cmtat-token`.** A reviewer reading the
token's interface will find no `schedule_snapshot`, no `snapshot_balance_of`
and no historical read of any kind; the token carries `snapshot_engine` and
`set_snapshot_engine` and nothing else of items 15-20. This is the same shape
items 24-25 are already in, and it needs saying for the same reason.

The placement is **not** a
divergence: `CMTA/SnapshotEngine` is a separate repository, spec §4.1
names it as an external engine, and the equivalency criteria map IDs 32–37 to
it. The coverage total is unaffected — an item is covered by the deployment,
and the deployment includes the engine.

| # | Functionality | Equiv ID | Tests | Status |
| --- | --- | --- | --- | --- |
| 15 | Schedule a snapshot (`schedule_snapshot`) | 32 | all 4 `item_15_*` | covered — the spec's **append-only** form. `schedule_snapshot_not_optimized` inserts mid-queue and is deliberately absent from these test names; see the reading below |
| 16 | Reschedule a snapshot (`reschedule_snapshot`) | 33 | all 6 `item_16_*` | covered — includes two guarded corners: rescheduling an already-created snapshot, and rescheduling into the past with no neighbour to bound it |
| 17 | Unschedule a snapshot (`unschedule_last_snapshot`) | 34 | all 3 `item_17_*` | covered — the spec's **last-only** form. The reference's generic variant is implemented as `unschedule_snapshot_unoptimized` but is not a spec requirement and is deliberately absent from these test names |
| 18 | Snapshot time | 35 | both `item_18_*` | covered — `get_next_snapshots`, the pending queue. `get_all_snapshots` returns past **and** future and answers equivalency ID 35's other half, not item 18; past 398 snapshots `get_snapshots` pages it |
| 19 | Snapshot total supply (`snapshot_total_supply`) | 36 | all 5 `item_19_*` | covered |
| 20 | Snapshot balance (`snapshot_balance_of`) | 37 | all 6 `item_20_*` — ⚠ one gated `standard` † | covered — records the **total** balance, frozen portion included. Recorded reading, **open with CMTA** (see the readings table below) |

The conformance tests drive the real engine against the real token, not a mock
on either side — the precedent items 21-23 set, and for the same reason: the
two halves have to be shown to agree, not merely to compile.

### The engine's full surface

`CONTRIBUTING.md`: *"Every public function maps to a numbered spec item, or is
explicitly documented as a platform-specific addition."* The engine exports
**26 callable entry points**, plus `__constructor`. Six are spec
functionalities, so the rest are accounted for here.

**The count excludes `__constructor` throughout this file**, matching
`surface-status.sh`, which excludes it by design as deploy-time construction
rather than a callable surface.

**Spec functionalities (6)** — `schedule_snapshot` (15), `reschedule_snapshot`
(16), `unschedule_last_snapshot` (17), `get_next_snapshots` (18),
`snapshot_total_supply` (19), `snapshot_balance_of` (20).

**Platform-specific additions (20 callable, plus the constructor).** None has a
spec item.

| Entry point(s) | Why it exists |
| --- | --- |
| `operate_on_transfer` | **The write hook, and the only entry point the token calls.** The reference's `operateOnTransfer(from, to, balanceFrom, balanceTo, totalSupply)` (`SnapshotEngineBase.sol`), which is already the shape this engine needs: one call per balance-changing operation carrying both pre-balances and the pre-supply, so the pending registry is walked once rather than once per account. `Option<Address>` replaces the reference's `address(0)` mint/burn sentinel. Authorised as the bound token and no other caller |
| `snapshot_count` | How many snapshots exist, created or pending. The **token** does not call it: attachment is one-way (divergence D-53). It is the cheapest way for an operator to confirm a fresh engine really is fresh — the check the runbook's §3 deployment list asks for |
| `bound_token` | The token this engine records for. Set at construction and **irrevocable**, matching `SnapshotEngineBase`'s constructor-bound ERC-20 and its `onlyBoundToken` gate. Every key here is denominated in one token's balances, so a rebind would silently reinterpret an entire history |
| `max_pending_snapshots` | Reads the cap back. **Ours, no reference counterpart** — a setter with no reader is precisely the defect `token_config` exists to fix |
| `set_max_pending_snapshots` | **Ours, no reference counterpart** — the reference's queue is unbounded. Bounds the O(n) generic-insert shift and the write path's per-transfer walk. `ADMIN`; ceiling arithmetic, not taste (divergence D-39). Lives with the queue it bounds, not in the token's `TokenConfig` |
| `get_all_snapshots` | Equivalency ID 35's other half: past **and** future, unlike `get_next_snapshots`. It reads one entry per snapshot and the registry only grows, so it fits 398 snapshots and is refused from 399, measured against the 400-entry footprint limit (`snapshot-engine/tests/wasm_fit.rs`) |
| `get_snapshots` | **Ours, no reference counterpart.** `get_all_snapshots`, paged: slots `start` to `start + len - 1`, as much as exists, never an error, with `snapshot_count` as the end. Keeps ID 35's answer readable on-chain past 398 snapshots; neither CMTA's Solidity SnapshotEngine nor IncomeVault has a ranged view |
| `schedule_snapshot_not_optimized` | Inserts into the middle of the pending queue. ID 34 lists the reference's generic *unschedule*; this is its schedule counterpart, which the criteria do not list at all. Carried for equivalency, not for item 15 — ⚠ see the open reading below |
| `unschedule_snapshot_unoptimized` | ID 34's accepted generic alternative. The name loses a word to Soroban's 32-byte ceiling (divergence D-38) |
| `snapshot_exists` | `SnapshotEngine` v0.5.0. Whether a timestamp was ever a scheduled snapshot — what makes the `…_exact` pair meaningful |
| `snapshot_balance_of_exact` | v0.5.0. `snapshot_balance_of` resolves *any* timestamp, so a caller naming a date that was never a record date silently receives the holder's **current** balance. This rejects instead. A live hazard on item 30's claim path |
| `snapshot_total_supply_exact` | v0.5.0. As above, for the item-19 denominator, where resolving too low makes every claimant over-claim |
| `snapshot_info` | v0.5.0. Balance and supply for one snapshot in a single call |
| `__constructor` | Owner, optional role provider, the bound token |
| `owner`, `pending_owner`, `role_provider`, `has_role` | The authorisation surface: owner or provider, checked by `cmtat_types::auth`, the check the token, `rule-engine` and the vault also use. The token's own roles are the next section's |
| `transfer_ownership`, `accept_ownership`, `set_role_provider` | Two-step ownership transfer with an expiry (a `live_until_ledger` of 0 withdraws an offer), and the provider swap. The engine carries the full surface because snapshot state is entitlement evidence that **cannot be recreated**, because snapshots are forward-only, so losing administrative control here is not a redeployment but a permanent loss of the ability to set the next record date |

**The reads call back into the token, and only from here.** Resolution falls
through to a holder's *current* balance when the queried time is later than
every recorded entry, which the engine does not hold. A reader entering at
the engine leaves the token off the call stack, so the callback is legal;
reached *through* the token it would be re-entrancy and the host refuses it
(`Error(Context, InvalidAction)`, verified). That is why there is no forwarding
snapshot read on the token and must never be one.

## Validation module — optional (spec §3.2.2)

| # | Functionality | Equiv ID | Tests | Status |
| --- | --- | --- | --- | --- |
| 21 | Conditional transfer request **Light ✘** | 26 | `item_21_a_holder_can_request_validation_of_a_transfer`, `item_21_the_request_identifies_the_specific_transfer`, `item_21_a_pending_request_does_not_permit_the_transfer` | covered |
| 22 | Conditional transfer approve **Light ✘** | 27 | `item_22_an_approved_request_permits_the_transfer`, `item_22_a_rejected_request_blocks_the_transfer`, `item_22_an_approval_does_not_permit_a_different_transfer` | covered |
| 23 | Assign to whitelist **Light ✘** | 28 | `item_23_a_whitelisted_address_may_transfer`, `item_23_a_non_whitelisted_address_may_not_receive`, `item_23_a_non_whitelisted_address_may_not_send`, `item_23_removal_from_the_whitelist_takes_effect` | covered |

All ten run end to end — real token, real `RuleEngineContract`, real rule — not
against a mock. Items 21-22 are `contracts/rule-conditional-transfer`, item 23
is `contracts/rule-whitelist`.

⚠ **Item 21's authorisation direction is asserted by exactly one test.** The
spec marks item 21 a *User* function — the holder asks, the issuer decides — and
the code checks `from.require_auth()`. But every conformance test runs under
`mock_all_auths()`, where a `require_auth` succeeds whichever address it names,
so the suite would pass identically had the code checked the recipient. A
blanket-empty auth set fails the same way regardless of who was asked.

`request_transfer_requires_the_holder_specifically_not_the_recipient`
(`contracts/rule-conditional-transfer/src/test.rs`) uses a targeted
`MockAuth`: authorising only the recipient must fail, only the holder must
succeed. Inverting `from`/`to` in the implementation fails exactly that one
test and nothing else — which is the measure of how invisible the property is.

**Generalise this.** Wherever *which* address must authorise is itself the
requirement, `mock_all_auths` cannot prove it and a blanket-empty auth set
cannot either. Only a targeted `MockAuth` can.

## Authorization module — optional (spec §3.2.3)

| # | Functionality | Equiv ID | Tests | Status |
| --- | --- | --- | --- | --- |
| 24 | Grant role | 29 | all 6 `item_24_*` | covered — by the token with no provider, by the deployment with one; see the note below |
| 25 | Revoke role | 30 | all 4 `item_25_*` | covered — as item 24 |
| 26 | Role attribution | 31 | all 6 `item_26_*` | covered — the token answers in both configurations |

**IDs 29–31 are mandatory in the criteria**, though the spec's Authorization
module is optional, so every variant must answer them; all three do.

**The token implements items 24-26 itself, and a role provider replaces them.**
With no provider, `grant_role` (24), `revoke_role` (25) and `has_role` (26) are
the token's own entry points, in all three variants. The admin is the
constructor's `owner`, holds every role, and grants the rest; an issuer who
declines role granularity grants nothing, and the admin then holds every
authority, which is the spec's binary issuer/user model. With a provider
attached, granting and revoking happen on `permission55`, reached through
`p55-adapter`, and the token's grant, revoke, role-admin and enumeration calls
refuse with `RolesManagedByProvider`; `has_role` still answers, from the
provider. Item 26 is the token's in both configurations.

Each of items 24-26 has tests in both configurations. The no-provider tests call
the token's own interface (`*_with_no_provider`) and two of them prove a grant
confers the actual capability (a granted `MINTER` can mint; a revoked one
cannot). The provider tests exercise the real three-contract stack —
`permission55` from `fixtures/`, the adapter, and the token — because a mock
would agree with whatever composite id the adapter computes and prove nothing
about the arithmetic connecting them.

On a real ledger, `cmtat-cli scenario roles` runs both configurations and the
switch between them for each variant: grants, refusals, enumeration, a role
admin, `permission55` grants seen by the token across both contract
boundaries, and the admin handover. The runbook's appendix says what
it exercises.

**Reading: `ADMIN` is asked by the name `admin`.** `has_role` takes `admin` and
nothing else does: it answers for the admin and, with a provider, for the
provider's `ADMIN` holders, so item 26's "a given role" is answered for every
role the token checks, `ADMIN` included. Granting, revoking, renouncing or
setting the admin role of `admin` is refused with `AdminNotGrantable`: the admin
is one address, handed over with `transfer_admin_role`. The item 26 tests ask
`has_role(.., "admin")` and also what only `ADMIN` confers, `set_name`.

### The token's access-control surface

Spec items 24-26 map to three entry points; the other ten are the platform
additions OpenZeppelin's access control brings, taken whole so that T-REX tooling
written against OpenZeppelin's RWA token calls them unchanged.
`tests/variant_wasm.rs` pins their signatures and events against each
variant's wasm.

| Entry point(s) | Item | What it is |
| --- | --- | --- |
| `grant_role` | 24 | Admin, or a holder of the role's admin role, grants a named role. A role already held succeeds with no event |
| `revoke_role` | 25 | Admin, or a holder of the role's admin role, revokes a named role. `RoleNotHeld` for a non-member, the admin included |
| `has_role` | 26 | `Some(index)` for a member, `Some(u32::MAX)` for a holder with no member entry (the admin; any holder while a provider is attached), `None` otherwise. The name `admin` asks about the admin itself |
| `renounce_role` | — | A holder gives up its own grant |
| `set_role_admin`, `get_role_admin` | — | A role's admin role, so an operator can be trusted with one role's membership without being the admin |
| `get_existing_roles`, `get_role_member_count`, `get_role_member` | — | Enumeration, as OpenZeppelin's. Refused with `RolesManagedByProvider` while a provider is attached, as are the calls above except `has_role` |
| `get_admin` | — | The admin, or `None` once it has renounced |
| `transfer_admin_role`, `accept_admin_transfer` | — | The two-step admin handover with an expiry. A `live_until_ledger` of 0 cancels an offer |
| `renounce_admin` | — | Gives up the admin for good: every admin-gated call, upgrade included, then fails. With a provider attached, it pins the provider |

Role names are permanent (`cmtat_types::roles::NAMED`) and follow the
reference's role constants, lowercased and without `_ROLE`, where the reference
has one: `erc20_enforcer` is `ERC20ENFORCER_ROLE`. `forced_transfer` (divergence
D-18) and `rule_engine_manager` (D-28) are ours, `burner_from` and
`burner_self` are the reference's `BURNER_FROM_ROLE` and `BURNER_SELF_ROLE`,
and its `CROSS_CHAIN_ROLE` and the like have no name here. A build accepts the names of the roles it
checks: Light has no `erc20_enforcer`, `document` or `rule_engine_manager`, and
only Standard+Debt has `debt`. Any other name is refused with `UnknownRole`.

## Distribution module — optional (spec §3.2.4)

| # | Functionality | Equiv ID | Tests | Status |
| --- | --- | --- | --- | --- |
| 27 | Distribution create parameters | 38 | all 3 `item_27_*` | covered — including the spec's "(past)" branch: a distribution may name a snapshot whose record date has already passed. The settlement token is not compared with a debt token's `currency_contract`, a reading open with CMTA (see the readings table and `open-questions.md`) |
| 28 | Distribution set eligibility | 39 | all 4 `item_28_*` | covered — account-level, read when a payout is made, and each share computed against the whole snapshot supply. Four readings recorded below; the timing, denominator and per-address readings are open with CMTA. An excluded holder's share stays in the vault: paid if the holder is re-admitted while the window is open, swept by `reclaim` after it. Any number of accounts can be excluded |
| 29 | Distribution set deposit | 40 | all 3 `item_29_*` | covered — the amount is fixed at creation, so a deposit cannot disagree with it; a push passes over a holder flagged ineligible, by either path |
| 30 | Distribution claim deposit | 41 | all 4 `item_30_*` | covered — pro rata against the snapshot balance and the snapshot's total supply, once each. ⚠ "once each" is per `(distribution, address)`, not per holding: the same tokens moved to a fresh address are a fresh claim. Harmless while balances are read from a current snapshot engine, which the vault checks on every paying call; without that check it is V-1 (`security-notes.md`) |
| 31 | Distribution schedule | 42 | both `item_31_*` — ⚠ one gated `debt` † | covered — as a grouped batch of item-27 distributions. "Based on the token attributes" is the issuer's obligation, not an on-chain derivation; see the readings table. `equivalency-assessment.md` answers criterion 42 `y` in every variant, under this reading, which is open with CMTA (`open-questions.md`) |
| 32 | Distribution unschedule (`unschedule_distributions`) | 43 | all 3 `item_32_*` | covered — cancels only members still `Created` with their record date ahead; funded, open and past-dated members are left alone. See the recorded reading below |

### The vault's full surface

`CONTRIBUTING.md`: *"Every public function maps to a numbered spec item, or is
explicitly documented as a platform-specific addition."* The vault exports **29
callable entry points**, plus `__constructor`. Only six are spec
functionalities, so the rest are accounted for here.

**Spec functionalities (6)**

| Entry point | Item |
| --- | --- |
| `create_distribution` | 27 |
| `set_eligibility` | 28 |
| `deposit` | 29 |
| `claim` | 30 |
| `schedule_distributions` | 31 |
| `unschedule_distributions` | 32 |

**Platform-specific additions (23 callable, plus the constructor).** None has a
spec item; each is here for a stated reason.

The table below also lists `__constructor`, which no ABI register does.

| Entry point(s) | Why it exists |
| --- | --- |
| `open_claims` | The lifecycle step items 27-32 do not name. It is the created-snapshot gate (the token will resolve a *scheduled but not yet reached* record date to a holder's **current** balance, so paying against one would be paying against a moving target), and it records the snapshot's total supply as `snapshot_supply`, the denominator of every share. One-way |
| `reclaim` | Sweeps what is left of a funded or open distribution — the unclaimed amount plus integer division's floor residue — once `claim_deadline` has passed. Also the only escape for a funded distribution whose snapshot was unscheduled token-side, which can otherwise never be opened, claimed or reclaimed, **and the recovery from an orphaned snapshot engine, which is why it is the one paying-adjacent call that check does not gate**. **Terminal**: it leaves the distribution in `Reclaimed`. `claim::add_paid` bounds `paid` by `amount` (`DistributionExhausted`, 14418); terminality is the independent guard, and does not depend on that arithmetic being right |
| `set_claim_deadline` | The exit from a state that otherwise has none (S-4). `reclaim` needs a closed claim window, and `claim_deadline: None` never closes one — so without this, a distribution opened without a deadline is unresolvable forever and its unclaimed remainder, including integer division's floor residue, is locked in the vault. Adds a deadline where there is none, **never changes one that exists** (shortening would retract a window holders were promised) and ordered after the snapshot and after now, on the same terms as `create_distribution`. `DISTRIBUTION_OPERATOR`, matching the reference — `setTimeLimitToWithdraw` is `onlyRole(INCOME_VAULT_OPERATOR_ROLE)`. There is no minimum notice: **how long a window runs is the issuer's choice**, as it is upstream, and neither authority supports a floor (D-60) |
| `distribute`, `distribute_best_effort` | The operator's push counterpart to `claim`, so a holder who never calls in is still paid. Same inputs, same guards, the same eligibility flag read at payout, same deadline — deliberately, since two paths paying the same entitlement must not give two answers. They differ only on a holder the settlement token will not pay, as `IncomeVault` v2's `distributeDividend` and `distributeDividendBestEffort` do: `distribute` fails the batch, and `distribute_best_effort` skips the holder (`PayoutSkipped`), who stays owed exactly as a refused `claim` leaves them. Both skip an excluded holder without an event, where `IncomeVault`'s strict push reverts on a frozen holder and its best-effort push emits `DividendDistributionSkipped` |
| `pause`, `unpause`, `paused` | An emergency stop on outflows. No spec item — this exists because of what the contract *holds*. Gates `claim`, both pushes and `reclaim`, and also `open_claims` and `set_claim_deadline`; deliberately not `deposit` or the other administrative calls. `PAUSER`, mirroring `cmtat-token/src/pause.rs` |
| `claimable`, `has_claimed` | Views an integrator needs to build a claim UI. `claimable` answers exactly what `claim` would pay, including `0` past the deadline — a view that disagrees with the operation it predicts is worse than no view. **One exception, and it is deliberate**: when the vault's snapshot engine is no longer the token's it raises `SnapshotEngineNotCurrent` rather than returning `0`. The holder may well be owed something; what is true is that the amount cannot be computed, and `0` would state an absence of entitlement instead |
| `is_eligible` | View of an account's flag (item 28's state), the one every payout reads. The vault keeps no list: the excluded set is known from the `EligibilitySet` events, which the issuer indexes from deployment or mirrors in its own register (runbook §4) |
| `distribution`, `distribution_count` | Views over the record item 27 creates. `distribution` is how a caller reads the state machine, `snapshot_supply`, and `paid` |
| `schedule`, `schedule_count` | Views over the grouping items 31-32 create — the distribution ids a schedule produced |
| `snapshot_engine` | The snapshot engine this vault reads. Set at construction and **irrevocable**: every stored `snapshot_supply` and unclaimed entitlement is denominated in one engine's snapshots, so a swap would silently reinterpret them |
| `__constructor` | Deploy-time construction. Owner, optional role provider, the snapshot engine |
| `owner`, `pending_owner`, `role_provider`, `has_role` | The authorisation surface: owner or provider, checked by `cmtat_types::auth`, the check the token and `rule-engine` also use. The token's own roles are the Authorization section's |
| `transfer_ownership`, `accept_ownership`, `set_role_provider` | Two-step ownership transfer with an expiry (a `live_until_ledger` of 0 withdraws an offer), and the provider swap — the powers that must survive a broken provider. One implementation, `cmtat_types::ownership`, shared by the four contracts that carry them |

Two absences worth stating, since a reader comparing against `CMTA/IncomeVault`
will look for them: there is **no delegated claim** (its ERC-7540 operator and
ERC-7741 signed authorisation), and **no way to reopen or close claims for a
single distribution** once `open_claims` has run — `pause` covers the emergency case
vault-wide instead. A holder who cannot act is paid by `distribute`, and a
contract account authorises a claim through its own `__check_auth`. Both
are recorded with their reasons in `reference-divergence.md`, "The vault and
`IncomeVault`".

## Debt module — optional (spec §3.2.5)

| # | Functionality | Equiv ID | Tests | Status |
| --- | --- | --- | --- | --- |
| 33 | Flag as default **Light ✘ Standard ✘** | 44 | `item_33_default_flag_can_be_set`, `item_33_default_flag_is_readable`, `item_33_default_flag_can_be_set_by_a_delegated_bond_agent`; ported `debt_module_common.rs` | covered |
| 34 | Remove default flag **Light ✘ Standard ✘** | 45 | `item_34_default_flag_can_be_cleared`, `item_34_clearing_the_default_flag_leaves_other_credit_events_unchanged` | covered |
| 35 | Flag as redeemed **Light ✘ Standard ✘** | 46 | `item_35_redeemed_flag_can_be_set`, `item_35_redeemed_flag_is_readable` | covered |
| 36 | Set rating **Light ✘ Standard ✘** | 47 | `item_36_rating_can_be_set`, `item_36_rating_is_readable`, `item_36_rating_can_be_updated` | covered |

IDs 44–47 all map to one reference function, `setCreditEvents(CreditEvents)`.

⚠ **One test is weaker than its name.**
`item_34_clearing_the_default_flag_leaves_other_credit_events_unchanged` writes
a full `CreditEvents` struct and reads it back, and cannot fail — because
`setCreditEvents` writes the whole struct in the reference too, so there is no
partial-update path and no preservation behaviour to test at that level. The
caller resupplies every field it wants kept. The genuine preservation
requirement exists one level up — `set_debt_instrument` must not clobber
`debt_identifier`, which the reference does by writing only
`$._debt.debtInstrument` — and *is* pinned, by a unit test and by the ported
`test_can_set_and_get_debt_instrument_correctly`. The weaker test's name
overstates what it shows.

## Enforcement module — optional (spec §3.2.6)

| # | Functionality | Equiv ID | Tests | Status |
| --- | --- | --- | --- | --- |
| 37 | Enforce a transfer (`forced_transfer`, its batch form, and `recover_balance`) **Light ✘** | 22 | all 9 `item_37_*` | covered |
| 38 | Partial freeze (`freeze_partial_tokens`, `unfreeze_partial_tokens`, `set_frozen_tokens`, and the two batch forms) **Light ✘** | 23 | all 5 `item_38_*` | covered |
| 39 | Know active balance (`get_active_balance`) **Light ✘** | 24 | all 4 `item_39_*` | covered |
| 40 | Know frozen balance (`get_frozen_tokens`) **Light ✘** | 25 | both `item_40_*`, the access one `.without_mocked_auths()` | covered |
| 41 | User-approved cancel | 12 | all 8 `item_41_*` | covered — **both `allow_self_burn` settings pass**, and the distinct-paths test asserts the consent difference. Criterion 12's arrangement holds in the reference setting: the holder approves an address with the `burner_from` role, which cancels against the allowance (D-4) |
| 42 | Approve (`approve`) | 13 | all 12 `item_42_*` | covered |

**`recover_balance` is item 37 for the whole balance**, under ERC-3643's
recovery name as OpenZeppelin's RWA token carries it: the same `FORCED_TRANSFER`
role and the same move, with a wallet-level freeze and the released frozen
amount following the investor. It adds no requirement of item 37's, so its
tests are unit tests (`src/forced.rs`), not `item_37_*` ones.

**Item 38 pins the burn path end to end.** `item_38_partial_freeze_blocks_burn_of_the_frozen_amount`
pins, through `freeze_partial_tokens`, that `validate_burn` runs
`require_sufficient_active_balance` — the reference does the same via its shared
`_checkTransferred` hook — rather than only through a unit test calling the
validator directly.

**The test count is not maintained here**, because a hand-written tally in a
register drifts. `./scripts/conformance-status.sh` measures
it from the tree, and what this file is for is the *judgement* a script cannot
make: whether every requirement sentence in an item is covered. A test tally
would not tell you that even if it were accurate, which is why the coverage
total at the top of this file is counted in items.

**Item 41's distinct-paths test asserts a difference**, which is what makes it
a test of *distinctness* rather than of two functions existing: `burn` needs
the holder's authorisation and `forced_burn` the enforcer's alone, and standard
`burn` on a **frozen** holder fails where `forced_burn` succeeds.

**Item 39's saturation case is the one that matters most here.**
`set_frozen_tokens` can leave `frozen > balance`; the reference tolerates that
and returns an active balance of zero rather than treating it as a violation.
With `overflow-checks = true` a naive subtraction panics instead
(divergence D-2).

**Item 41 is config-dependent**. Its supply-management versus court-order
distinction is satisfied by `burn` and `burn_from` versus `forced_burn`.
Its self-cancellation half depends on `allow_self_burn`, off in the reference setting — **both
settings must be tested** before this item counts as covered. Its delegated
half, `burn_from`, takes the holder's authorisation as an allowance and the
issuer's as the spender's `burner_from` role, in either setting.

## The criteria have four more fillable tables

Besides the function/attribute tables above (IDs 1–61), four sections of the
criteria carry a "Present in implementation being approved (`y/partial/n`)"
column: CMTAT Extended, Implementation Details, Restriction and Cross-Chain
Bridge Support. The first two are answered below.
Restriction (the thirteen restrictions `CMTA/Rules` ships) and Cross-Chain are
answered in `docs/equivalency-assessment.md`.

Note also that every criteria table has an **"Access Control (implementation
being approved)"** column. The *mechanism* is uniform and stated once here
rather than per row: privileged actions resolve through the role provider when
one is configured, and fall back to the contract owner when none is. Both
paths are conformance-tested.

⚠ **"Uniform" does not mean "one authority", and IDs 32–37 are where that
shows.** Each deployable carries its own owner and its own optional provider,
so an issuer may run the token with a provider and `snapshot-engine` without
one, or with a different one. The honest answer for the snapshot rows is
therefore "`SNAPSHOOTER`, as resolved by **the engine's** provider or owner" —
not the token's.

This is **not** a divergence: CMTA's external `SnapshotEngine` declares
`SNAPSHOOTER_ROLE` on the engine for the same structural reason. The same holds
for `document-registry`.

### CMTAT Extended

**This form describes the Standard+Debt variant.** ⚠ The `Light` column gives
Light's answers: four features — forced transfer, partial freeze, external
allowlisting and the rule engine — are `yes` for Standard+Debt and `no` for
Light.

| Feature | Present | Light | Notes |
| --- | --- | --- | --- |
| On-chain snapshot | yes | yes | **An external engine**, `snapshot-engine`, bound to one token. The criteria's row covers both shapes (`snapshotModule` **and** `snapshotEngine`), so either answer is admissible; only ours has to be true |
| Forced transfer | yes | **no** | Item 37. Does **not** burn — divergence D-2 |
| Forced burn | yes | yes | On Light it requires a frozen target, as the reference's Light `forcedBurn` does. On Standard+Debt it requires none and releases frozen tokens first, as the reference's Standard cancellation, `forcedTransfer(from, address(0))`, does (D-68) |
| Freeze partial token | yes | **no** | Item 38 |
| Integrated whitelisting/allowlisting | no | no | The criteria treat this and the next row as alternatives; we take the rules path |
| External whitelisting/allowlisting | yes | **no** | `RuleWhitelist` via the rule engine |
| RuleEngine / transfer hook | yes | **no** | Registry of composable rules |
| Upgradeability | yes | yes | Native WASM upgrade; admin-authorised; blocked by deactivation |
| Fee payer / gasless | no | no | Not one of the 42. Soroban's answer is fee-bump and sponsorship |

### Implementation Details

| Behaviour | Ours | Notes |
| --- | --- | --- |
| Mint while pause | **configurable**, no default; permitted in the reference setting | Spec item 6 delegates this to the issuer. The reference setting matches the reference |
| Burn while pause | **configurable** for the issuer's burns, no default; permitted in the reference setting; SEP-41's `burn` and `burn_from` refused | The criteria's row is the role-restricted burn. The reference's `burnFrom` and self-`burn` are `whenNotPaused`, and ours match (D-12) |
| Self-Burn for everyone | **configurable**, no default; **not** permitted in the reference setting | The reference setting matches CMTA's guidance; divergence D-14 records the SEP-41 consequence |
| Self-Burn for authorized addresses | yes | The `burner_self` role, granted per holder, the reference's `BURNER_SELF_ROLE`; unaffected by the flag |
| Standard burn on a frozen address | no | CMTA: "MUST NOT be burnable". Use `forced_burn` |
| Burn tokens with `forcedTransfer` | **no** | Divergence D-2: Soroban has no zero address, so `forced_burn` is the forced cancellation path. On Standard+Debt it behaves as the reference's burn through `forcedTransfer`: no freeze required, frozen tokens released (D-68) |

## Supplementary features

Beyond the standard, and documented as platform-specific per `CONTRIBUTING.md`:
`transfer_from` and `allowance` (SEP-41-required, no spec item and no
criterion), `burn_and_mint`, five of the seven batch entry points below, the
ERC-1643 document registry, and the pre-flight surface below.
`total_supply` (item 1, absent from SEP-41), `burn_from` (criteria 11 and 12),
`batch_mint` and `batch_burn` (criteria 10 and 11), `name`, `symbol` and
`version` (criteria 1, 4 and 6) are assessed in the tables above, not here.

**The batch surface.** Soroban has no multicall, so batching is an entry point
rather than a client concern. None has a spec item. Four mirror a
reference function of the same shape; the batch forced transfer and the two
batch partial freezes have no reference counterpart and exist because
OpenZeppelin's RWA token has them, with these signatures.

| Entry point | Gate | |
| --- | --- | --- |
| `batch_mint` | `MINTER` | `batchMint`; item 4 batched |
| `batch_burn` | `BURNER` | `batchBurn`; item 5 batched — batches `issuer_burn`, not SEP-41's `burn` (divergence D-17) |
| `batch_set_address_frozen` | `ENFORCER` | `batchSetAddressFrozen`; items 12-13 batched |
| `batch_forced_transfer` | `FORCED_TRANSFER` | ERC-3643's `batchForcedTransfer`; item 37 batched. **Standard and Standard+Debt** |
| `batch_freeze_partial_tokens`, `batch_unfreeze_partial_tokens` | `ERC20_ENFORCER` | ERC-3643's batch partial freeze; item 38 batched. **Standard and Standard+Debt** |
| `batch_transfer` | **`MINTER`** | `batchTransfer`. **Not a batched `transfer` for holders** — it moves the *caller's own* tokens and is role-gated, following `ERC20MintModule`'s `onlyMinter`. An integrator reading the name alone would assume otherwise |

Each rejects a length mismatch with `InvalidBatch`, treats an empty batch as a
no-op (divergence D-22), and emits its single-item events once per item, not a
batch-level event (D-19).

**None caps the batch length**, as in OpenZeppelin's RWA token and in the
reference. The per-transaction network limits bound it, and what fits depends
on what the issuer attaches; divergence D-55 carries the measured fits per
entry point and configuration.

**The document surface, entry point by entry point.** `CONTRIBUTING.md`: *"Every
public function maps to a numbered spec item, or is explicitly documented as a
platform-specific addition."* None of these has a spec item; the registry is a
separate deployable and the ERC-7551 attributes live on the token.

| Entry point | Where | Why it exists |
| --- | --- | --- |
| `get_document`, `all_documents`, `set_document`, `remove_document` | token → registry | ERC-1643, matching `DocumentEngineModule.sol`'s forwarding surface |
| `document_registry`, `set_document_registry` | token | binds the registry; `ADMIN`-gated, divergence D-42 |
| `document_count`, `document_name_at` | token → registry | archival recovery — `all_documents` cannot execute if any entry has archived (D-51) |
| `meta_data`, `set_meta_data` | token | `IERC7551Document`; distinct state from `information` in the reference too |
| `terms_hash` | token | `IERC7551Document`; a pure accessor over `terms().hash` |
| `set_terms_document` | token | the ERC-7551 two-argument `setTerms`, renamed (D-47); preserves the document name (NM-22, a Nethermind AuditAgent finding) |
| `max_documents`, `set_max_documents` | registry | bounds `all_documents` to an executable footprint (D-44) |

**The pre-flight surface, entry point by entry point.** No spec item names a
read-only "would this be permitted?" view; these exist because the reference has
them (`ValidationModuleCore`) and because an integrator needs to ask before
submitting. All four are public and unauthenticated, consistent with every other
read on this contract.

| Entry point | Reference counterpart | Notes |
| --- | --- | --- |
| `can_transfer(from, to, amount)` | `canTransfer` | the token's full guard chain plus the rule-engine gate. Diverges by also weighing the amount — divergence D-52 |
| `can_transfer_from(spender, from, to, amount)` | `canTransferFrom` | as above, plus the spender's freeze status. **Does not consult the allowance**, matching the reference: this answers whether a transfer is *permitted*, not whether it would *succeed* |
| `can_send(account)` | `canSend` | freeze check only (item 12) |
| `can_receive(account)` | `canReceive` | freeze check only (item 12) |

Not built, and deliberately: `detectTransferRestriction` /
`messageForTransferRestriction` (the ERC-1404 code space, divergence D-25), and
`can_create` / `can_destroy` token-side views — the reference asks its mint and
burn pre-flight questions through `canTransfer` with `address(0)` on one side,
and Soroban's `Address` has no zero value to pass.

## The token's remaining surface

**Eight** exported entry points with no spec item, completing the
every-function-maps rule for `cmtat_token`. The rest of its ABI is named in the
item tables above, in the access-control table, in the attributes table, or in
the document / pre-flight / batch tables.

The snapshot reads and the pending cap live on `snapshot-engine` and are
documented in its surface table above; the token's **three** snapshot rows below
are `snapshot_engine`, `set_snapshot_engine` and `snapshot_engine_bound_since`.

| Entry point | Why it exists |
| --- | --- |
| `snapshot_engine` | Reads the attached engine, or `None`. `Option<Address>`, not an `address(0)` sentinel (divergence D-26's shape). Mirrors `SnapshotEngineModule.sol`'s own accessor |
| `snapshot_engine_bound_since` | When the current engine was attached, or `None`. Rewritten on every attachment, **including a re-attachment of an engine this token used before** — which is the case it exists for. Ours, no reference counterpart, and it exists for exactly one consumer: a point-in-time binding check in the distribution vault would pass `E1 → E2 → E1` — ordinary administration, since `set_snapshot_engine` refuses only the value already held — while `E1` had heard nothing for the whole of `E2`'s tenure. Comparing this stamp against a record date turns "is this the token's engine?" into "has it been, continuously, since these balances were taken?" (`security-notes.md` SN-14) |
| `set_snapshot_engine` | Attaches or replaces the engine, **never detaches**. `SNAPSHOOTER`, matching the reference's `onlySnapshooter`, and rejects setting the value already held, as `CMTAT_SnapshotModule_SameValue` does. Ours, no reference counterpart: a detached engine fails *open* — the token keeps transferring and simply records nothing, so entitlement evidence for that window is never written rather than merely archived. A *conditional* rule (refusing to detach only an engine holding a snapshot) would be bypassable in two calls by the same role, so attachment is one-way. Replacement stays unguarded, being the only escape from an unreachable engine, and the incoming engine must be bound to this token (divergence D-53) |
| `token_config` | Reads the issuer settings back. **Ours, no reference counterpart** — the reference fixes its equivalents at compile time in deployment variants, so it has nothing to read. All three are policy an integrator must know to behave correctly: `allow_self_burn` decides whether SEP-41 `burn` reverts for a holder (divergence D-14), and the two pause flags decide whether issuance continues while paused (item 6's delegation). Settable at initialisation and readable nowhere, they would be exposed only halfway. `max_pending_snapshots` is the engine's, which carries its own reader for the same reason |
| `set_rule_engine` | Attaches or detaches the compliance stack. `RULE_ENGINE_MANAGER`, not `ADMIN`: swapping the engine swaps the whole policy (divergence D-28) |
| `rule_engine` | Reads the attached engine, or `None`. `Option<Address>`, not an `address(0)` sentinel (divergence D-26's shape) |
| `upgrade` | Native wasm upgrade, preserving contract id and storage. Admin-authorised and **blocked once deactivated** — Soroban has no proxy, so none of the reference's UUPS machinery exists |
| `storage_version` | The storage layout's version, as a label: fixed at 1, and not checked by `upgrade`. No reference counterpart: Solidity proxies carry this in the implementation slot |

## The compliance stack, contract by contract

Items 21-23 are satisfied by three separate deployables, so their entry
points are listed here rather than under the token. **None of these contracts is
a spec functionality in itself** — the spec names the *behaviours*, and the
registry topology is how they are delivered.

### `rule_engine` — the registry

| Entry point(s) | Why it exists |
| --- | --- |
| `add_rule`, `remove_rule`, `set_rules`, `clear_rules` | The reference's `IRulesManagementModule`, verbatim in intent: an issuer composes the rule set without rebuilding the token or the engine |
| `rules`, `rules_count`, `rule`, `contains_rule` | Reads over that list. A deployment can pass every wiring check and still enforce nothing if the list is empty, so these are how an operator confirms it is not (runbook §3) |
| `max_rules`, `set_max_rules` | CMTA's own cap, adopted rather than invented: `DEFAULT_MAX_RULES = 10`, settable. `set_max_rules` additionally refuses a cap below the current count (divergence D-33) |
| `bind_token`, `unbind_token`, `is_token_bound` | One engine serves many tokens, as `RuleEngineBase`'s `_boundTokens` set does. Soroban has no `msg.sender`, so the token passes its own address and proves it with `require_auth` |
| `can_transfer`, `can_create`, `can_destroy` | The gate. **Enforcement sits here**, not in notify — the relocation is divergence D-24 |
| `transferred`, `created`, `destroyed` | The notify hooks. `IERC3643Compliance`'s names; may not reject |

### `rule_whitelist` — item 23

| Entry point(s) | Why it exists |
| --- | --- |
| `add_to_whitelist`, `remove_from_whitelist`, `is_whitelisted` | `RuleWhitelistBase`'s `addAddress` / `removeAddress` / `isAddressListed`. Item 23's mechanism |
| `allow_mint`, `set_allow_mint`, `allow_burn`, `set_allow_burn` | The reference's own flags, so an issuer can close issuance while still permitting redemptions. This is why a per-hook registry would be less expressive than a flat list — the rule's answer *differs* per operation |
| `bind_executor`, `unbind_executor`, `executor` | **The binding operators forget.** A rule accepts calls from one engine; omit this and every transfer on every bound token aborts with `ExecutorNotSet`. Fails closed, but an operator meets it as a total outage (runbook §3, divergence D-29) |
| `can_transfer`, `can_create`, `can_destroy`, `transferred`, `created`, `destroyed` | The `Rule` interface the engine calls. Screens the real participants only: a mint checks the recipient, a burn the sender |

### `rule_conditional_transfer` — items 21-22 (D-37)

| Entry point(s) | Why it exists |
| --- | --- |
| `request_transfer` | Item 21. The **holder** asks — `from.require_auth()`, and which address authorises is itself the requirement (see item 21's note above) |
| `approve_request`, `reject_request` | Item 22. The issuer decides |
| `request`, `approval_count` | Reads over the pending set |
| `approve_transfer`, `cancel_transfer_approval`, `reset_approval` | The operator-side approval path with no prior request, and its two reversals. `RuleConditionalTransferLight`'s shape; the request layer above it has no reference counterpart (divergence D-37) |
| `bind_executor`, `unbind_executor`, `executor` | As `rule_whitelist` |
| `can_transfer`, `can_create`, `can_destroy`, `transferred`, `created`, `destroyed` | As `rule_whitelist` |

### `p55_adapter` — items 24-26

| Entry point | Why it exists |
| --- | --- |
| `permission_set_id` | The `permission55` set this adapter reads. Fixed at construction: the adapter translates `has_role(account, role_id)` into `balance_of(account, permission_set_id * 1000 + role_id) > 0`, and that arithmetic is the most bug-prone thing in the contract (`fixtures/README.md`) |

**None of this changes the spec coverage total.** Nothing here is a spec item and no row
above should be read as claiming one.

Platform-specific behaviour explained elsewhere: Soroban state archival and the
snapshot refresh obligation (`docs/runbook.md`), `MuxedAddress` handling
(`transfer` enforces on the underlying address and carries the muxed id in its
event; `contracts/cmtat-token/src/sep41.rs`, item 3 above), and the `clawback`
event distinction for `forced_burn` (divergence D-16).

## Required assertions discovered from the reference

Behaviours the reference makes explicit that a from-the-spec reading would miss.

| Item | Assertion | Source |
| --- | --- | --- |
| 9 | `item_09_deactivate_cannot_be_undone` must assert that **`unpause` reverts** once deactivated, not merely that the flag persists. `PauseModule.unpause()` carries `require(!$._isDeactivated, …ContractIsDeactivated())` — that is the reference's actual irreversibility mechanism | divergence D-6 |
| 39 | Set `frozen` **above** `balance` (reachable via `set_frozen_tokens`) and assert an active balance of **zero**. The reference saturates rather than treating it as an invariant violation; in Rust with `overflow-checks = true` a naive subtraction panics | divergence D-2 |
| 37 vs `forced_burn` | **Supply:** `forced_transfer` must **not** reduce total supply; `forced_burn` must | divergence D-2 |
| 37 vs `forced_burn` | **Freeze.** `forced_transfer` succeeds against a frozen holder (no frozen check at all, and it calls `_unfreezeTokens` on the way through). On Light, `forced_burn` **reverts unless the target is frozen**, as Light's `forcedBurn` does — `require(EnforcementModule.isFrozen(account), …AddressIsNotFrozen())`; assert that an *unfrozen* holder fails. On Standard, the reference cancels through `forcedTransfer(from, address(0))`, which has no frozen check, so `forced_burn` succeeds against an unfrozen holder and releases frozen tokens as `forced_transfer` does | divergence D-2, D-68 |
| 37 | **`forced_transfer` must reject `from == to`.** `require(from != to, CMTAT_ERC20EnforcementModule_SelfTransferNotAllowed())`, and the reason is not tidiness: the move is a no-op, but the `_unfreezeTokens` that precedes it would still release the frozen tokens. Tested by `item_37_forced_transfer_rejects_a_self_transfer` | divergence D-2 |
| 5 | Standard `burn` on a frozen address must fail (CMTA: "MUST NOT be burnable") | CMTA guidance |
| 4, 5 | Mint and burn while **paused** succeed in the reference setting — the reference permits both, and this is easy to assume backwards | spec item 6 |

## Recorded readings of ambiguous wording

Where the spec is ambiguous, the reading taken is recorded here rather than
guessed silently.

These are not requests for permission. Where we have decided, the row states
what was built and why, and stands to be challenged — recording it here is how
it stays visible rather than buried in a design nobody reads. Rows that are
genuinely unresolved say so in their own text.

| Item | Ambiguity | Reading taken | Where |
| --- | --- | --- | --- |
| 31-32 | Both are headed "Additional use cases for tokens representing **debt instruments**". Does that require the mechanism to be debt-only? | **No — read as framing, not a constraint.** `schedule_distributions` and `unschedule_distributions` require no `DEBT` role and no debt attributes to be set; they work identically for an equity token. The spec describes where these functionalities are *typically* wanted, and nothing in either sentence conditions the behaviour on the instrument type. Refusing an equity issuer a payment schedule would be an invention, not a reading | this file |
| 32 | "Cancel the previously set **schedule**." Does cancelling a schedule cancel every member, or only the part of it that is still scheduled? `unschedule_distributions` cancels members that are `Created` **and** future-dated, and leaves a member whose record date has already passed | **Only the part still scheduled.** A schedule is a forward-looking plan, and a member whose record date has passed is no longer scheduled — that moment happened, and its balances are fixed. What survives is an unfunded distribution pointing at a determinate past date, which the sentence does not speak to. **Nothing escapes by leaving it**: it holds no money, `deposit` is `DEPOSITOR`-gated and requires the `Created` state, so it can only ever pay if someone decides to fund it. What it buys is optionality over a record date that cannot be recreated — snapshots are forward-only, so an issuer who later decides to honour that date still can. Cancelling would not destroy that either (item 27 permits a distribution against an already-passed snapshot) but it would discard a standing plan for no gain. ⚠ The operator's only signal is the count `unschedule_distributions` returns, which excludes such members | this file |
| 31 | "Define a schedule for interest payments …, **based on the token attributes**" | **The issuer supplies the dates and amounts; nothing is derived on-chain.** The attributes that would drive a derivation — `issuance_date`, `maturity_date`, `interest_payment_date`, `coupon_payment_frequency`, `interest_schedule_format`, `day_count_convention`, `business_day_convention` — are free text, following the Solidity reference's `ICMTATDebt`, and `interest_rate` carries no defined scale for the same reason. Typed date attributes were a design option and were not taken: the reference's shape was followed instead. A schedule is therefore a grouped batch of item-27 distributions, and "based on the token attributes" is the issuer's obligation, discharged off-chain | this file; open with CMTA (`open-questions.md`) |
| 15, 17 | Both items constrain ordering — 15's time "cannot be before the time of the latest scheduled, but not yet created, snapshot", 17's "must be the last scheduled snapshot". The generic variants `schedule_snapshot_not_optimized` and `unschedule_snapshot_unoptimized` do both of the things those sentences forbid | **The constraints bind the spec's own functions, not every entry point.** Neither generic form can reach a *created* snapshot — both revert unless `time > now` — so they only ever rewrite the pending tail, which no recorded balance entry references. Items 15 and 17 are satisfied by `schedule_snapshot` and `unschedule_last_snapshot`; the generic pair is carried for equivalency, since ID 34 lists `unscheduleSnapshotNotOptimized` as an accepted alternative. **The cover is weaker for 15 than for 17**: the criteria list no generic *schedule* at all, so `schedule_snapshot_not_optimized` has no equivalency counterpart to point at. ⚠ **Open for CMTA** — the constraint sentences are unqualified, and on the strict reading `schedule_snapshot_not_optimized` is removed | this file |
| 27 | "(past or future) block time/height" | An already-created snapshot, or one still scheduled — not an arbitrary past moment. Items 15–17 are forward-only and no design can reconstruct a record date that predates its own scheduling | `open-questions.md` |
| 27, §3.1.1 | Item 27 defines the settlement token per distribution — *"Define settlement token (i.e. the token that is to be distributed)"* — while §3.1.1 lists *"Currency of payments (if applicable)"* among the debt attributes. Must a distribution on a debt token settle in that currency? | **No: the debt attribute is descriptive.** The settlement token is whatever each distribution names, as item 27 words it. The vault reads no debt attribute and does not compare the settlement token with `currency_contract`, so a coupon may settle in another token, and the issuer answers for the choice. No tool flags a mismatch either: `cmtat-cli` has no vault command, and giving it one for this check waits on CMTA's answer. This is the item-31 reading applied to one attribute: "based on the token attributes" is the issuer's obligation, discharged off-chain. `CMTA/IncomeVault` (`v2.0.0-rc0`) pays in one token fixed at deployment and reads no debt attribute either | this file; open with CMTA (`open-questions.md`) |
| 20 | "tokens recorded on the relevant ledger address" — total or active balance under partial freeze? | **Total.** Item 30's pro-rata only closes if the numerator and denominator agree | `open-questions.md` |
| 6 | "It is up to the issuer to decide whether token creation and deletion operations are also affected by the pause" — every cancellation path, or some? | **The issuer's burns, as in the reference.** `pause_affects_burn` governs `issuer_burn`, `batch_burn` and `burn_and_mint`; SEP-41's `burn` and `burn_from` stop whenever the token is paused. The sentence itself draws no line between paths, so this narrows the delegation. It follows CMTAT Solidity, which lets its `BURNER_ROLE` burn through a pause and stops `burn(uint256)` and `burnFrom` with `whenNotPaused`, with no setting for either; the criteria's "Burn while pause ✔" row describes the role-restricted burn. ⚠ **Open for CMTA** (`open-questions.md`). Pinned by `item_06_pause_stops_sep41_burn_and_burn_from_whatever_the_issuer_configured` | this file |
| 9 | "Tokens must be destroyed/cancelled before deactivation **or during the operation**" | Two designs are permitted. **Not yet chosen** — the reference enforces neither, requiring only that the contract be paused | open |
| 9 | "the issuer can no longer create or cancel tokens" once deactivated, versus the reference keeping `forcedBurn` alive after deactivation per ERC-8343 | **Unresolved** — see divergence D-7 | `open-questions.md` |
| 9 | Item 9's text names only creation and cancellation. Does deactivation also stop **transfers**? | **Yes — a reading, not a quotation.** The step from "permanently and irreversibly deactivate the smart contract" to "tokens can no longer move" is inference. It is safe in the sense that matters: the reference reaches the same **end state** by another route — `deactivateContract()` requires the contract to be paused first and `unpause()` then refuses while deactivated — so `item_09_deactivate_blocks_transfer` passes against CMTAT Solidity too. The test asserts the outcome, which both designs share, not the mechanism, which they do not | this file, D-6 |
| 28 | "flag a given users' tokens" — account-level flag, or a quantity carrying ineligibility on transfer? | **Account-level.** §3.2.4's own rationale reads the flag as attaching to a party: *"as not all token **holders** may be eligible for distributions."* The token reading would need per-account ineligible-quantity accounting, itself snapshotted, plus a rule for how a lot splits on partial transfer — none of which the spec hints at | this file |
| 28 | *When* is eligibility evaluated? Items 28-30 name no time for the flag. §3.2.4 makes distribution *"on the basis of a snapshot carried out at the moment the legal entitlement to the distribution arises as not all token holders may be eligible for distributions"*, and §3.2.1 calls the record date *"the time used to determine the eligibility of security holders for a corporate action"*. Read whole, both support fixing eligibility at the record date | **When a payout is made — open with CMTA** (`open-questions.md`). §3.2.4's sentence and §3.2.1's are read as fixing who holds what at the record date, the balance item 30 pays on, not item 28's flag, which the issuer sets on a party rather than on a holding. The flag is read at each payout because that is where the reference prototype refuses: `IncomeVault` refuses a holder frozen on the vault at claim and at push, whenever the freeze was set (`testHolderCannotClaimIfHolderAddressIsFrozen` freezes after claims open). It also fits what an exclusion usually is, a live compliance state: a sanctions match must stop a payment made after it, whatever the record date. **The consequence worth challenging:** an exclusion made after the record date, even after claims open, withholds a share that crystallised at the record date; the share waits in the vault, and once the claim window closes `reclaim` sends it, with the rest of the remainder, to whatever address the `distribution_withdraw` holder names (a legal question for the issuer). `IncomeVault`'s own amendments list the same question as open for CMTA: C-4 in `CMTA/IncomeVault` `doc/cmtat-standard/CMTAT-Distribution-Amendments.md`. Pinned by `item_28_eligibility_is_evaluated_at_payout` | this file |
| 28-30 | Against what is a holder's share computed: the whole supply at the snapshot, or the eligible holders' part of it? Item 29 sends the deposit *"to token holders flagged as eligible"*, which can be read as the deposit being for them alone; item 30 pays *"their share of a deposit … according to the token balance at the snapshot"* | **The whole supply — open with CMTA** (`open-questions.md`). Item 30 makes the share a function of the holder's own balance, and the reference prototype divides by the snapshot's total supply (`IncomeVaultInternal.sol`, `_computeDividend`). Under the other reading an excluded holder's share passes to the others when claims open, and nothing is left to pay a holder whose exclusion is lifted, as one often is (a sanctions match cleared, missing KYC supplied). Under this one an excluded share stays in the vault: paid on re-admission while the window is open, swept by `reclaim` after it. Pinned by `item_28_an_excluded_share_is_held_and_paid_if_readmitted` | this file |
| 28 | Is the flag per address, or per distribution? Items 28-30 do not say: item 28 flags *"a given users' tokens"*, item 29 deposits *"to token holders flagged as eligible"* | **Per address — open with CMTA** (`open-questions.md`; `IncomeVault`'s amendment C-4 asks the same). The vault keeps one flag per account, read at every payout of every distribution, as `IncomeVault`'s address freeze is. **The consequence:** one distribution cannot be withheld while another to the same holder is paid when their windows overlap, or when one has no deadline; re-admission releases every held share at once. Where the windows overlap, the issuer holds that payment outside the vault. `re_admission_releases_every_open_distribution_at_once` pins it at the unit layer | this file |
| 14 | "This function **must be accessible, at a minimum, to the issuer and the target token holder**. On public blockchains, the function should generally be available to everyone, since all data is publicly visible" | **Public.** Soroban contract data is publicly readable, so the spec's public-blockchain guidance applies directly and the minimum-access requirement is satisfied trivially. Recorded because item 14 is mandatory and this is a requirement sentence, not a detail. A freeze whose entry has archived has stayed readable so far, by ledger key and by simulation (the runbook's testnet archival probe, two months past its TTL); whether it can stop being readable, and so whether criterion 21 holds for every freeze, is open (`open-questions.md`) | this file |
| 12 | "Freeze: Prevent any token from being transferred **to or from** a given address" | **A mint counts as a transfer *to*.** `validate_mint` rejects a frozen recipient, so a freeze blocks issuance to that address as well as ordinary transfers. The spec does not say whether creation is in scope; the reference reads it the same way (`_canMintByModuleAndRevert` rejects a frozen recipient), so this is not a divergence — but it is a reading. Covered by `mint_is_blocked_when_the_recipient_is_frozen` at the unit layer; the conformance suite tests only the transfer paths the sentence names literally | this file |
| 26 | "Role attribution: Know whether a given account has a given role." — the item's **entire** text, and it carries the Issuer icon | **Public and unauthenticated.** The spec restricts the read to the issuer by icon, and unlike items 1/8/10/11 it carries no "any person may know" sentence. We expose it to everyone anyway, because Soroban contract data is readable by anyone over RPC: a restricted view would restrict nothing while implying a confidentiality this platform cannot provide. Public access is a superset of "the issuer can read", so the requirement is met | this file |
| 39, 40 | Neither item carries a role icon at all | **Public and unauthenticated**, same reasoning as item 26 and consistent with every other read on the contract. With no restriction stated there is none to violate; recorded so the absence of a restriction is visibly a decision rather than an oversight | this file |
| 41 | **SEP-41 and CMTA conflict outright.** SEP-41 declares `burn(from, amount)` as a required trait member, authorised by the holder. CMTA: "Token holders cannot burn their own tokens; only authorized addresses can burn" | **CMTA wins** — this is a CMTAT token first. The SEP-41 signature is present so signature compatibility holds, but with `allow_self_burn` off (the reference setting) it reverts for a holder without `burner_self`, with an error carrying CMTA's reasoning. Divergence D-14. `burn_from` needs a spender with `burner_from`, as the reference's `burnFrom` does (divergence D-4) | divergence D-14 |
| 11 | The spec files item 11 under "If decimals are permitted:" and exempts it where "the default decimals state for the token is zero **on the target ledger**" | **Treated as mandatory.** The qualifier is a property of the *ledger*, not of our configuration — a chain whose token primitive has no decimals concept. Stellar is not one: SEP-41 requires `decimals()` and classic assets carry 7. "Zero decimals, therefore optional" would confuse the two. Claiming it optional would be a reading CMTA may reject. Criterion 3 agrees: "The value MUST be readable" | this file |
| 11 (ID 3) | CMTA: "decimals SHOULD be configurable **rather than defaulting to zero**, to support use cases beyond tokenized shares in Switzerland." Read one way this advises against a zero *default*, not merely for configurability | **No default.** `decimals` is a required constructor argument, as the reference's `decimalsIrrevocable` is, which satisfies the clause in either reading. The spec's "decimal numbers must be set to zero … unless the law governing the tokenized security allows the transfer of fractions" is the issuer's obligation when it deploys; `item_11_decimals_can_be_set_to_zero` shows a token accepts zero. Also **irrevocable** after construction, matching the reference | this file |

## Readings the conformance tests do not take

Where an assertion chooses between readings, or could be taken to claim more
than the specification says, the reading it does not take is recorded here with
the reason. A conformance test changes **only** when the reading of the
specification was wrong, never to make it pass (`CONTRIBUTING.md`, "Tests"), and
a change of reading is recorded here.

| Test | Reading not taken | Why |
| --- | --- | --- |
| `item_04_mint_emits_the_sep41_mint_event`, `item_05_burn_emits_the_sep41_burn_event` | That the event's data must be a bare `i128` | SEP-41 defines the data as *"`amount: i128` or `{ amount: i128 }`"* and says *"Event consumers … are expected to support both formats."* The tests read either form (`sep41_amount`); pinning one would assert our encoding choice rather than the standard |
| `item_42_approve_emits_the_sep41_approve_event` | That the event's data must be the vec `[amount, live_until_ledger]` | SEP-41: *"`[amount: i128, live_until_ledger: u32]` or `{ amount: i128, live_until_ledger: u32 }`"*. The test reads either form (`sep41_approve`) |
| `item_41_the_refusal_names_the_reason`, `item_41_the_delegated_burn_path_needs_the_issuers_authorisation` | That an allowance alone lets a spender cancel through `burn_from` | Item 41 asks for *"authorization from the token holder"*, which an allowance gives, and does not say whether the issuer's is needed too. The tests take the reference's answer: `burnFrom` needs `BURNER_FROM_ROLE`, so a spender without `burner_from` is refused with `Unauthorised`, whatever `allow_self_burn` says (D-4). A design choice within the item's silence, not a requirement of its text |
| `item_41_an_authorised_burner_is_unaffected_by_the_setting` | That the issuer's own `burner` role is what authorises a holder to cancel | The requirement is that a holder the issuer authorised cancels whatever the flag says. The role that authorises it is `burner_self`, the reference's `BURNER_SELF_ROLE` |
| `item_41_supply_management_and_court_ordered_cancellation_are_distinct_paths` | That court-ordered cancellation requires the address to be frozen first | Item 41: *"It can be implemented if the issuer wishes to distinguish between cancellations to manage supply and those made to carry out a court order."* The sentence distinguishes by purpose, and *"requires authorization from the token holder"* makes consent the difference. Neither it nor item 5 (*"court orders requiring the cancellation of specific tokens"*) mentions freezing. The freeze requirement belongs to the reference's Light `forcedBurn`; its Standard has none, and each variant here follows its own base (D-68), pinned by unit tests in `forced.rs`. The other direction, a frozen holder refused by `burn` and reachable by `forced_burn`, is CMTA's MUST NOT, and the test asserts it |
| `item_05_burn_from_a_frozen_address_is_rejected`, `item_12_freeze_blocks_transfers_out_of_the_address`, `item_12_freeze_blocks_transfers_into_the_address`, `item_12_freeze_blocks_the_delegated_transfer_path`, `item_13_unfreeze_restores_outgoing_transfers`, `item_13_unfreeze_restores_incoming_transfers`, and item 41's test above | That the error must say which side is frozen | Items 12-13 name no error. What they require is that the frozen address is refused, and the token has one error for both sides, `AddressFrozen` (D-65). In the tests about a frozen recipient the sender is not frozen, so the one error still identifies the side |
| `item_11_decimals_can_be_set_to_zero` | That the contract must default to zero decimals | `decimals` is a required constructor argument, as the reference's `decimalsIrrevocable` is. §3.1.1's *"decimal numbers must be set to zero (which means that the tokens admit no fractional parts), unless the law governing the tokenized security allows the transfer of fractions"* is then the issuer's obligation when it deploys, which no contract can check. What the token owes is to accept zero and keep it (readings table, ID 3) |
| `item_28_eligibility_is_evaluated_at_payout` | That eligibility is fixed when claims open | Items 28-30 name no time for the flag, and `open_claims` is not a point the specification names either. The test follows the reference prototype, which refuses at payout. Open with CMTA (readings table, item 28) |
| `item_28_an_excluded_share_is_held_and_paid_if_readmitted` | That an excluded holder's balance leaves the denominator, so the eligible holders share the whole deposit | Item 29's *"to token holders flagged as eligible"* and item 30's *"their share of a deposit … according to the token balance at the snapshot"* admit both denominators. The test takes the whole supply, as the reference prototype does, so that a re-admitted holder can still be paid. Open with CMTA (readings table, items 28-30) |
| `item_04_mint_while_paused_succeeds_in_the_reference_setting`, `item_05_burn_while_paused_succeeds_in_the_reference_setting`, `item_41_a_holder_cancel_is_refused_in_the_reference_setting` | That `pause_affects_mint`, `pause_affects_burn` and `allow_self_burn` have a default | The issuer passes each at construction. The tests build the reference setting, all three `false`, and assert what it does |

Which form the token emits follows OpenZeppelin's RWA token and is pinned outside the conformance
suite, by the unit tests in `src/test.rs` and by `variant_wasm.rs`.
