# Test fixtures

Compiled contracts from outside this repository, committed as binaries so the
test suite can exercise the **real** counterpart rather than a mock.

A binary in git is opaque — nobody can diff it, and a stale one is invisible.
So every artifact here records where it came from, how it was built, and its
hash, and that record is the thing to check before trusting a passing test.

## `permission55.wasm`

The default role provider. `p55-adapter` translates the token's
`has_role(account, role_id)` into `balance_of(account, permission_set_id *
1000 + role_id) > 0`, and **that arithmetic is the most bug-prone thing in the
adapter** — a wrong stride or a collision with `permission55`'s reserved
`1..=9` band would be invisible against a mock that simply agrees with
whatever the adapter computes. Testing against the real contract is the point.

| | |
| --- | --- |
| Source | [`tokenforge/permission55-stellar`](https://github.com/tokenforge/permission55-stellar), MPL-2.0 |
| Commit | `1357eea` of that repository |
| Toolchain | `rustc` 1.97.1, target `wasm32v1-none` — identical to this repository's pin |
| SDK | `soroban-sdk` 27.0.5 |
| Build | `stellar contract build --package permission55 --locked`, with `stellar-cli` 27.1.0 — **not** this repository's CLI version |
| SHA-256 | `94d2e132de909dcd4e78d3d944126eb5ec21e0166955eebf0845370f54db8614` |
| Size | 22,460 bytes |

### How to check it

- **The bytes:** `shasum -a 256 fixtures/permission55.wasm` gives the hash above.
- **The build:** in a checkout of that repository at that commit,
  `./scripts/verify-wasm.sh` rebuilds the contract and compares it with the same
  hash. Set `STELLAR` to the path of a `stellar-cli` 27.1.0.
- **The interface:** `stellar contract info interface --wasm fixtures/permission55.wasm`
  prints every function, type and event it exports.
- **The behaviour the adapter depends on:** `cargo test -p p55-adapter` runs
  against these bytes.
- **The deployed copy:** `cmtat-cli scenario roles` deploys this file, and the
  hash in its run record is the one the ledger returned.

No shipped contract contains or requires it: the token talks to any contract that
implements `cmtat_types::RoleProvider`, and runs with none attached.

### This is a test fixture and must never become a build dependency

`contractimport!` on a compiled wasm path is not used **in contract code**:
it couples the build to another repository's
directory layout, making the contract undeployable by anyone else. That
objection is about the production dependency graph, and it stands.

Loading this artifact from `#[cfg(test)]` is a different thing: the token's ABI
and its dependency graph are untouched, and the path is inside *this*
repository rather than pointing at a sibling. The token still talks only to
`cmtat_types::RoleProvider`, a one-method interface, and knows nothing about
`permission55`.

So: reference it from test code only. If it ever appears outside a `#[cfg(test)]`
block or a `[dev-dependencies]` entry, that is a defect.

The one other reader is `cmtat-cli scenario roles`
(`tools/cli/src/scenarios/roles.ts`), which deploys this file to testnet as the
provider its token attaches, so the on-chain run exercises the same bytes the
Rust suites do. That is test use too. `scripts/run-record-status.sh` hashes
the file to anchor the `permission55` entry in those run records.

### Refreshing

The artifact does not track its source. Build it from a clean checkout of
`permission55-stellar` with that repository's `scripts/verify-wasm.sh`, never with
this repository's toolchain: the lockfile and the CLI version both change the
bytes. Refresh it whenever `permission55` changes in a way the adapter depends
on: replace the file, update the commit, hash and size above and the `sha256` of
each `contractimport!` that loads it, re-run `scenario roles` on testnet for all
three variants, and say so in the commit message.
