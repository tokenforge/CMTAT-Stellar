# T-REX compatibility: where the token matches OpenZeppelin's RWA token

An issuer's ERC-3643 (T-REX) systems call a token's functions and read its
events by signature. On Stellar, the shape those systems are written against is
OpenZeppelin's RWA token (`stellar-contracts`, `examples/rwa/token`, MIT).
This token takes that token's signature wherever the two share a function or
event, unless SEP-41 governs it. This file is the register of how far the match goes and what is
still open.

It covers four things, measured two ways:

| | how | |
| --- | --- | --- |
| signatures: functions, events, error numbers | `scripts/oz-rwa-compat.sh`, from the compiled wasm | [Signatures](#signatures) |
| roles | read from both sources | [Roles](#roles) |
| behaviour behind a matching signature | read from both sources | [Behaviour](#behaviour-behind-matching-signatures) |
| which error a given situation raises | read from both sources | [Errors](#errors) |

**A signature match is not a behaviour match.** The script proves that a call
reaches a function of the same shape. Whether the function then does the same
thing, and who may call it, is the subject of the last three sections. Those
are read from source rather than generated, and no test runs OpenZeppelin's RWA
suite against this token.

Outside the RWA token, `upgrade(new_wasm_hash, operator)` has the signature of
OpenZeppelin's `Upgradeable` trait. The script does not compare it;
`contracts/cmtat-token/tests/variant_wasm.rs` holds it. `set_document` and
`remove_document` have a counterpart in OpenZeppelin's document-manager
extension and do not match it: they keep `caller` first, and their argument
names, struct and events follow CMTA's ERC-1643 shapes.

**Measured** against the `stellar-contracts` **v0.8.0 release**
(`ddc327e`, crates.io 2026-10-20, soroban-sdk 28), with this repository on
soroban-sdk 28. Its RWA token, access control, pausable and fungible
code, and its example token, are identical to `ce5c568`, the commit
`contracts/cmtat-token/tests/variant_wasm.rs` takes its expectations from
(`git diff ce5c568 v0.8.0` over those paths is empty). If the signature tables
and the script disagree, the script is right:

```sh
./scripts/build-wasm.sh
./scripts/oz-rwa-compat.sh <path to stellar-contracts> --markdown
```

## Signatures

### Three levels of "matches"

| level | what it covers | who depends on it |
| --- | --- | --- |
| **wire** | positional argument types, the success value, event topics by type, event data keys | a raw invocation, an indexer, Stellar RPC topic filters |
| **names** | the wire, plus argument names | a client passing arguments by name: `stellar contract invoke -- f --arg`, generated bindings |
| **spec** | the declared contract spec, exactly | a generated client's types |

Two differences never reach the wire, and most functions differ only in these.
Ours return `Result<T, Error>` where OpenZeppelin's return `T` and panic.
Either way a success carries `T` and a failure is `Error(Contract, n)`. `mint`
takes a `MuxedAddress` recipient, which accepts a plain address. Event data is
a map whose keys are sorted on the wire, so key order never shows.

**Extra data keys are not free for every consumer.** Five events carry data
keys OpenZeppelin's do not (`pauser`, `enforcer`, `total`, below). A consumer
that reads the map generically, such as the JS SDK's `scValToNative`, ignores
them. A consumer that decodes OpenZeppelin's layout into a fixed struct depends
on its decoder: a soroban-sdk `#[contracttype]` built on soroban-sdk 27 or
earlier rejects a map with more keys than fields, and one built on 28 or later
ignores the extra keys (CAP-86) — the line OpenZeppelin v0.8.0 is on.
SEP-41 obliges consumers to accept unknown keys, but only on SEP-41's own
events, and none of these five is one. Topics, by contrast, match exactly
everywhere. Stellar RPC matches a topic filter only against events with the
same number of topics, unless the filter ends in `**` (`TopicFilter.Matches`,
`go-stellar-sdk` `protocols/rpc/get_events.go`), so an extra topic would hide
an event from a filter written for OpenZeppelin's token.

### Where we stand

| | Light | Standard | Standard+Debt |
| --- | --- | --- | --- |
| functions that match on the wire | 33 / 48 | 41 / 48 | 41 / 48 |
| … and by argument name | 30 / 48 | 38 / 48 | 38 / 48 |
| … and in the declared spec | 11 / 48 | 12 / 48 | 12 / 48 |
| functions that differ on the wire | 2 / 48 | 2 / 48 | 2 / 48 |
| functions absent | 13 / 48 | 5 / 48 | 5 / 48 |
| events identical | 11 / 19 | 12 / 19 | 12 / 19 |
| events that add data keys | 3 / 19 | 5 / 19 | 5 / 19 |
| events that differ | 0 / 19 | 0 / 19 | 0 / 19 |
| events absent | 5 / 19 | 2 / 19 | 2 / 19 |
| OpenZeppelin error numbers ours also declares, same meaning | 19 | 19 | 19 |
| our functions beyond OpenZeppelin's | 24 | 42 | 47 |

What differs, and what each costs an issuer's tooling:

- **`burn` (differs on the wire).** Ours is SEP-41's holder burn,
  `burn(from, amount)`. A T-REX call `burn(user_address, amount, operator)`
  fails on arity, before any contract error. The nearest function is
  `issuer_burn(caller, account, amount)`: another name, the caller first, and
  different freeze rules (below).
- **`__constructor` (differs on the wire).** Ours takes `(owner, role_provider,
  attributes, config)`; OpenZeppelin's takes `(name, symbol, admin, manager,
  compliance, identity_verifier)`. Deployment tooling written for
  OpenZeppelin's token cannot deploy this one; it needs stellar-cli's
  `contract deploy` with this constructor's arguments, or its own.
- **Identity and compliance (5 functions, 2 events absent).** Declined, as
  CMTAT declines them. Tooling that configures or reads an identity
  verifier, a compliance contract or an on-chain identity gets "function not
  found". Eligibility here is the rule engine's, through an interface T-REX
  tooling does not drive.
- **`balance`, `approve`, `allowance` (wire, not names).** SEP-41's argument
  names, `id` and `from`, where OpenZeppelin's are `account` and `owner`. A
  positional call works; a call by name does not.
- **Light** has no forced transfer, partial freeze or recovery: 8 more
  functions and 3 more events absent.

### Functions

| function | Standard, Standard+Debt | Light | note |
| --- | --- | --- | --- |
| `transfer`, `transfer_from`, `total_supply`, `decimals`, `name`, `symbol`, `version`, `paused`, `is_frozen`, `has_role`, `get_admin` | spec | spec | behaviour differs for `transfer_from` and `has_role`, below |
| `get_frozen_tokens` | spec | — | |
| `mint`, `batch_mint`, `batch_burn` | names | names | `mint`'s recipient is a `MuxedAddress`; behaviour differs, below |
| `pause`, `unpause` | names | names | |
| `set_address_frozen`, `batch_set_address_frozen` | names | names | |
| `forced_transfer`, `batch_forced_transfer` | names | — | behaviour differs, below |
| `freeze_partial_tokens`, `unfreeze_partial_tokens` and their batches | names | — | |
| `recover_balance` | names | — | behaviour differs, below |
| `batch_transfer` | names | names | behaviour differs, below |
| `grant_role`, `revoke_role`, `renounce_role`, `set_role_admin`, `get_role_admin`, `get_role_member`, `get_role_member_count`, `get_existing_roles` | names | names | the role vocabulary differs; see [Roles](#roles) |
| `transfer_admin_role`, `accept_admin_transfer`, `renounce_admin` | names | names | |
| `balance(id)`, `approve(from, …)`, `allowance(from, spender)` | wire | wire | SEP-41's argument names |
| `burn` | **no** | **no** | above |
| `__constructor` | **no** | **no** | above |
| `compliance`, `set_compliance`, `identity_verifier`, `set_identity_verifier`, `onchain_id` | — | — | declined |

### Events

| event | Standard, Standard+Debt | Light | note |
| --- | --- | --- | --- |
| `transfer` (plain and muxed), `mint`, `burn`, `approve` | identical | identical | SEP-41's map data form. Minting to a muxed address emits a `mint` that also carries `to_muxed_id`, which OpenZeppelin has no counterpart for |
| `role_granted`, `role_revoked`, `role_admin_changed`, `admin_transfer_initiated`, `admin_transfer_completed`, `admin_renounced` | identical | identical | |
| `recovery_success` | identical | — | |
| `paused`, `unpaused` | adds `pauser` | adds `pauser` | OpenZeppelin's data is an empty map |
| `address_frozen` | adds `enforcer` | adds `enforcer` | the frozen flag is a topic, as OpenZeppelin's; OpenZeppelin's data is an empty map |
| `tokens_frozen`, `tokens_unfrozen` | adds `total` | — | |
| `compliance_set`, `identity_verifier_set` | — | — | declined with their functions |

## Roles

The role functions share OpenZeppelin's signatures. The roles behind them do
not.

- **Vocabulary.** OpenZeppelin's example gates every operator function on one
  role, `manager`, and `pause` and `unpause` on the admin, and any symbol can be
  a role. Ours has a closed set of thirteen (`minter`, `burner`,
  `burner_from`, `burner_self`, `pauser`, `enforcer`, `erc20_enforcer`,
  `forced_transfer`, `snapshooter`, `debt`, `document`, `extra_information`,
  `rule_engine_manager`), fewer on the thinner
  variants. `grant_role` and `set_role_admin` refuse any other name, `manager`
  included, with `UnknownRole` (203). A provisioning script that grants
  `manager` fails here, and each operator power needs its own role.
- **The admin holds every role.** In every check, ours treats the admin as
  holding every role, and `has_role` answers `Some(u32::MAX)` for it.
  OpenZeppelin's `only_role` has no such bypass, and its `has_role` answers
  `None` for an admin who was not granted the role.
- **A role provider** takes the grants off the token: `grant_role`,
  `revoke_role`, `renounce_role`, `set_role_admin`, `get_role_admin`,
  `get_role_member`, `get_role_member_count` and `get_existing_roles` refuse
  with 204, and roles are managed on the provider.

## Behaviour behind matching signatures

Each row is a difference read in both sources. The CMTAT behaviour comes from
the specification or the reference; none of these was chosen for T-REX.

| function | OpenZeppelin | ours |
| --- | --- | --- |
| `batch_transfer` | any holder sends their own tokens | requires `MINTER`, as the reference's `batchTransfer` does |
| `mint`, `batch_mint` | refused while paused (1000) | allowed while paused unless the issuer sets `pause_affects_mint` (`false` in the reference setting) |
| `batch_burn`, and `issuer_burn` against OpenZeppelin's `burn` | no frozen-address check; unfreezes partially frozen tokens as needed | a frozen address is refused (302), only the active balance can be burnt (303), and nothing once deactivated |
| `transfer_from` | a frozen wallet may act as the spender | a frozen spender is refused (302) |
| `approve` | no pause or freeze check; an expiry beyond the network's maximum ledger refused (102) | a non-zero approval is refused while paused (1000), and for a frozen owner or spender (302); setting an allowance to zero always succeeds; no upper bound on the expiry, `u32::MAX` meaning "does not expire" |
| `forced_transfer` | `from == to` allowed | refused (506) |
| `forced_transfer`, `batch_forced_transfer` | allowance untouched | spends `min(allowance, amount)` of the from→to allowance, as the reference does; a zero or unlimited (`i128::MAX`) allowance is left as it is |
| `recover_balance` | the identity verifier must name `new_account` as the recovery target (313) | no target check, since identity is declined; requires `FORCED_TRANSFER`, and `ENFORCER` as well when a freeze moves |
| every operator function | the `manager` role | the function's own role, with the admin holding all (above) |

Both unfreeze the shortfall in a forced transfer, and both return `bool` from
`recover_balance`. This table is what reading found. It is not proven
complete, which is why running OpenZeppelin's suite is open.

## Errors

**Same number, same meaning.** The token takes OpenZeppelin's number
wherever the meaning is the same: fungible 101–104, RWA 300, 302, 303 and
314, pausable 1000–1001, access control 2000–2002, 2007 and 2009, and role
transfer 2200–2203. No code of ours reuses a number that
OpenZeppelin's RWA token, its access control or its pausable uses for another
meaning. OpenZeppelin's other token modules do overlap: its non-fungible errors
203–205 and 212, and its vault errors 402 and 403, are numbers ours uses
differently. That matters only to tooling that also speaks those modules.

**Same situation, different number.** A shared meaning does not mean the same
situation raises it. Where the two tokens check in a different order, or at a
different layer, tooling that decodes failures by OpenZeppelin's numbers sees
another code. Each row is kept deliberately, and in each the code ours raises
is true:

| situation | OpenZeppelin | ours | why ours |
| --- | --- | --- | --- |
| a transfer above the balance, nothing frozen | 303 `InsufficientFreeTokens` (it checks free tokens first) | 300 `InsufficientBalance` | the reference's error, which its tests expect; Light has no partial freeze |
| a negative amount to `freeze_partial_tokens` or `unfreeze_partial_tokens` | 301, the RWA `LessThanZero` | 103, the fungible `LessThanZero`, as on every function | OpenZeppelin uses both numbers for one meaning; ours has one error, under the number OpenZeppelin raises everywhere else |
| `freeze_partial_tokens` beyond the balance | 300 | 504 `ExceedsAvailableBalance` | the reference names it separately; 300 would merge it into another meaning |
| `unfreeze_partial_tokens` beyond the frozen amount | 303 | 503 `ExceedsFrozenBalance` | as above |
| a balance overflow | 104 | 194 `BalanceOverflow` | unreachable while no balance can exceed the supply |

Of OpenZeppelin's 45 codes, 26 are not raised by this token:
- the fungible base's 100, and the RWA 301 (above);
- unset metadata, caps, the Stellar Asset Contract wrapper, and allow and block
  lists;
- identity and compliance;
- six access-control errors (2003–2006, 2008, 2010). These come from removal
  helpers the RWA token does not export, from construction, from an internal
  invariant, or from a role limit a fixed role set cannot reach.

## Open

| item | what would settle it |
| --- | --- |
| Which functions, events and roles T-REX tooling on Stellar actually uses; whether it passes arguments by name; whether it decodes events into fixed structs | the T-REX team, or an issuer's tooling. This ranks everything below |
| Behaviour beyond signatures | run OpenZeppelin's RWA token tests (`packages/tokens/src/rwa/test.rs`) against this token, as the reference's suite is ported. The tables above compare source, not behaviour |
| The role vocabulary: `manager` is refused, operator powers are split, the admin holds every role | decide whether to accept OpenZeppelin-style custom roles, and whether a `manager`-style role maps onto ours; a change to the role model |
| Extra event data keys break a strict struct decoder | drop `pauser`, `enforcer` and `total`, or keep them, once the tooling question above is answered. A decoder built on soroban-sdk 28 or later ignores extra keys (CAP-86), so the risk is confined to older or non-Rust strict decoders |
| Why OpenZeppelin's RWA token drops SEP-41's `burn` and `burn_from` | OpenZeppelin's answer; it decides whether ours follows |
| Deployment tooling | the T-REX team: whether its tooling deploys tokens; if it does, it has to supply this constructor's arguments, which carry CMTAT's attributes and configuration |
| OpenZeppelin's release after v0.8.0 | v0.8.0 is measured above. Re-measure, and update `variant_wasm.rs`'s expectations, when the next one publishes. If it moves to a newer soroban-sdk major, this workspace follows |
