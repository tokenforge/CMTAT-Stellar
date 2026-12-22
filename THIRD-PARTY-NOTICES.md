# Third-party notices

Parts of this repository are adapted from
[OpenZeppelin stellar-contracts](https://github.com/OpenZeppelin/stellar-contracts),
release v0.8.0, which is licensed under the MIT License. Each file below names
its source in a comment; some adapt code, others follow its semantics or event
shapes.

| File | Adapted from |
| --- | --- |
| `contracts/cmtat-token/src/access.rs` | `packages/access/src/access_control/mod.rs`, `access_control/storage.rs`, `role_transfer/storage.rs` |
| `contracts/cmtat-token/src/storage.rs` (role assignments) | `packages/access/src/access_control/storage.rs` |
| `contracts/document-registry/src/lib.rs` (the Soroban shape) | `packages/tokens/src/rwa/extensions/doc_manager/` |
| `contracts/document-registry/src/storage.rs` | `packages/tokens/src/rwa/extensions/doc_manager/storage.rs` |
| `crates/cmtat-types/src/lib.rs` (compliance hooks) | `packages/tokens/src/rwa/compliance/mod.rs` |
| `crates/cmtat-types/src/ownership.rs` (ownership handover) | `packages/access/src/role_transfer/storage.rs` |
| `contracts/cmtat-token/src/forced.rs` (`recover_balance`) | `packages/tokens/src/rwa/storage.rs` |
| `contracts/cmtat-token/src/events.rs` (event shapes) | `packages/tokens/src/fungible/mod.rs`, `packages/access/src/access_control/mod.rs` |

The OpenZeppelin licence:

```
MIT License

Copyright (c) 2024 OpenZeppelin

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
