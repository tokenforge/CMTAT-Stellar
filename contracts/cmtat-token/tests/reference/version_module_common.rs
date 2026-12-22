//! Ported from CMTA/CMTAT `test/common/VersionModuleCommon.js`
//! at v3.3.0-rc3 (`658672f1`). MPL-2.0.
//! https://github.com/CMTA/CMTAT
//!
//! One test in the reference file. `version()` (`src/lib.rs`) has no numbered
//! spec item; §4.1 names it.
//!
//! # Where this port deliberately differs
//!
//! The reference asserts `cmtat.version()` equals `VERSION`, which
//! `test/utils.js` defines as `'3.3.0'` — **CMTAT Solidity's own package
//! version**, not a property of the token instance under test. Porting that
//! literal string would silently commit this contract to reporting the
//! reference's release number, which is not what `version()` means here:
//! `storage::CONTRACT_VERSION` is *this* contract's own semver. What the
//! reference test actually settles — "the version getter returns the fixed
//! value the build declares" — is preserved by checking against our own
//! constant instead of theirs.

#![allow(unused_imports)]

use soroban_sdk::String;

use cmtat_token::CONTRACT_VERSION;

use crate::common::TestEnv;

#[test]
fn test_has_the_defined_version() {
    let env = TestEnv::default();
    assert_eq!(env.token.version(), String::from_str(&env.env, CONTRACT_VERSION));
}
