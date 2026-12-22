//! What deactivation cannot protect against: a token deployed from an
//! **executable reference** (CAP-85, protocol 28).
//!
//! From protocol 28 a contract instance can be created from
//! `ContractExecutable::ExternalRef { owner, tag }` instead of a wasm hash. Its
//! code is then whatever the `owner` contract's executable reference points at,
//! and the owner can repoint it at any time without calling the contract. Item
//! 9's "permanently and irreversibly", the admin-only `upgrade` and the
//! immutability of the deployables with no `upgrade` at all therefore hold only
//! for an instance deployed from a wasm hash (security-notes TA-6, runbook
//! §4). The contract cannot see the difference: `Address::executable()`
//! resolves the reference and reports a wasm hash.
//!
//! This test **pins the hazard**, it does not guard against it — nothing in a
//! contract can. It exists so that claim is reproducible from the
//! repository. If it ever fails, the platform has closed the gap, and TA-6 and
//! the runbook's deployment check can be revisited.
//!
//! Runs the compiled Light and Standard wasm, so it needs a prior wasm build,
//! like `variant_wasm.rs`.

use cmtat_token::{CmtatTokenClient, TokenAttributes, TokenConfig};
use soroban_sdk::{
    contract, contractimpl, testutils::Address as _, Address, BytesN, ContractExecutable,
    ContractExecutableRef, Env, Executable, InvokeError, String, Symbol, Val, Vec,
};

const LIGHT: &[u8] = include_bytes!("../../../target/wasm32v1-none/release/cmtat_token_light.wasm");
const STANDARD: &[u8] =
    include_bytes!("../../../target/wasm32v1-none/release/cmtat_token_standard.wasm");

/// The owner of an executable reference: anyone can deploy one.
#[contract]
pub struct ReferenceOwner;

#[contractimpl]
impl ReferenceOwner {
    pub fn point(e: Env, tag: String, wasm_hash: BytesN<32>) {
        e.executable_refs().set(&tag, &wasm_hash);
    }
}

#[test]
fn a_reference_owner_can_replace_a_deactivated_tokens_code() {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);

    let light = env.deployer().upload_contract_wasm(LIGHT);
    let standard = env.deployer().upload_contract_wasm(STANDARD);
    let reference_owner = env.register(ReferenceOwner, ());
    let owner_client = ReferenceOwnerClient::new(&env, &reference_owner);
    let tag = String::from_str(&env, "cmtat");
    owner_client.point(&tag, &light);

    let attributes = TokenAttributes {
        name: String::from_str(&env, "Test"),
        symbol: String::from_str(&env, "TST"),
        decimals: 0,
        token_id: String::from_str(&env, "id"),
    };
    let token_address =
        env.deployer().with_address(Address::generate(&env), [7u8; 32]).deploy_contract(
            ContractExecutable::ExternalRef(ContractExecutableRef {
                owner: reference_owner.clone(),
                tag: tag.clone(),
            }),
            (admin.clone(), None::<Address>, attributes, TokenConfig::reference_default()),
        );
    let token = CmtatTokenClient::new(&env, &token_address);

    // Deactivate as item 9 prescribes: pause, then deactivate. `upgrade` is
    // refused from here on, as it must be.
    token.pause(&admin);
    token.deactivate_contract(&admin);
    assert!(token.deactivated());
    assert!(token.try_upgrade(&standard, &admin).is_err());
    assert_eq!(token_address.executable(), Some(Executable::Wasm(light.clone())));

    // `information` is Standard-only: the Light code the token runs has no
    // such entry point.
    let information = |env: &Env| {
        env.try_invoke_contract::<Val, InvokeError>(
            &token_address,
            &Symbol::new(env, "information"),
            Vec::new(env),
        )
    };
    assert!(information(&env).is_err(), "Light has no `information`");

    // The reference owner repoints the tag, authorised by no one the token knows.
    env.set_auths(&[]);
    owner_client.point(&tag, &standard);

    // The deactivated token now executes the Standard code: `information`
    // answers.
    assert_eq!(token_address.executable(), Some(Executable::Wasm(standard)));
    assert!(information(&env).is_ok(), "the token runs different code, without `upgrade`");
}
