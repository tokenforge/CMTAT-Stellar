//! How long a registry `get_all_snapshots` can return, measured with the
//! engine running as Wasm.
//!
//! `get_all_snapshots` reads one persistent entry per snapshot, and the
//! registry only grows: only pending snapshots can be unscheduled. The network
//! caps a transaction's footprint at 400 entries, so past some registry length
//! the view cannot be simulated at all. This finds that length and pins it, so
//! the documentation states a measured number, and shows that `get_snapshots`
//! reads the same registry in pages of a size that fits however long it grows.
//!
//! # This requires a prior wasm build
//!
//! `include_bytes!` reads `target/`, which `scripts/check.sh` builds before it
//! runs the tests.

extern crate std;

use cmtat_token::{TokenAttributes, TokenConfig};
use snapshot_engine::SnapshotEngineContractClient;
use soroban_sdk::testutils::{Address as _, Ledger as _};
use soroban_sdk::{Address, Env, String};

const TOKEN: &[u8] =
    include_bytes!("../../../target/wasm32v1-none/release/cmtat_token_standard_debt.wasm");
const ENGINE: &[u8] = include_bytes!("../../../target/wasm32v1-none/release/snapshot_engine.wasm");

/// Network per-transaction footprint limit (mainnet), as in the vault's
/// `wasm_fit.rs`.
const TX_FOOTPRINT_LIMIT: u32 = 400;

/// The longest registry `get_all_snapshots` returns within the footprint
/// limit, measured below. Cited in `lib.rs` and `docs/conformance.md`.
const GET_ALL_SNAPSHOTS_LIMIT: u32 = 398;

/// A page length a client can always read, whatever the registry's length.
const PAGE: u32 = 100;

struct Engine {
    env: Env,
    owner: Address,
    client: SnapshotEngineContractClient<'static>,
    next_time: u64,
}

impl Engine {
    fn new() -> Self {
        let env = Env::default();
        env.mock_all_auths();
        env.cost_estimate().budget().reset_unlimited();
        let owner = Address::generate(&env);
        let attributes = TokenAttributes {
            name: String::from_str(&env, "T"),
            symbol: String::from_str(&env, "T"),
            decimals: 0,
            token_id: String::from_str(&env, "id"),
        };
        let token = env.register(
            TOKEN,
            (owner.clone(), None::<Address>, attributes, TokenConfig::reference_default()),
        );
        let engine = env.register(ENGINE, (owner.clone(), None::<Address>, token));
        env.ledger().set_timestamp(1_000);
        let client = SnapshotEngineContractClient::new(&env, &engine);
        Engine { env, owner, client, next_time: 2_000 }
    }

    /// Grow the registry to `n` snapshots, all created: scheduled in batches
    /// under the pending cap, the ledger moved past each batch.
    fn grow_to(&mut self, n: u32) {
        while self.client.snapshot_count() < n {
            let batch = (n - self.client.snapshot_count()).min(50);
            for _ in 0..batch {
                self.env.cost_estimate().budget().reset_unlimited();
                self.client.schedule_snapshot(&self.owner, &self.next_time);
                self.next_time += 10;
            }
            self.env.ledger().set_timestamp(self.next_time);
            self.next_time += 10;
        }
    }

    fn footprint(&self) -> u32 {
        let r = self.env.cost_estimate().resources();
        r.disk_read_entries + r.memory_read_entries + r.write_entries
    }

    fn get_all_footprint(&self) -> u32 {
        self.env.cost_estimate().budget().reset_unlimited();
        self.client.get_all_snapshots();
        self.footprint()
    }
}

#[test]
fn get_all_snapshots_stops_fitting_at_the_measured_registry_length() {
    let mut e = Engine::new();

    // One entry per snapshot, plus what every call reads.
    e.grow_to(10);
    let at_10 = e.get_all_footprint();
    e.grow_to(20);
    let at_20 = e.get_all_footprint();
    assert_eq!(at_20 - at_10, 10, "one footprint entry per snapshot");
    let fixed = at_10 - 10;
    let limit = TX_FOOTPRINT_LIMIT - fixed;
    std::println!("get_all_snapshots: {fixed} fixed entries, fits up to {limit} snapshots");

    // Confirmed at the limit and one past it, not only extrapolated. The test
    // host enforces the network's per-transaction limits and panics past
    // them ("total footprint ledger entries: 401 > 400"), as simulation
    // would refuse the call.
    e.grow_to(limit);
    assert_eq!(e.get_all_footprint(), TX_FOOTPRINT_LIMIT);
    e.grow_to(limit + 1);
    let past = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| e.get_all_footprint()));
    assert!(past.is_err(), "get_all_snapshots fitted one snapshot past the measured limit");

    assert_eq!(
        limit, GET_ALL_SNAPSHOTS_LIMIT,
        "the measured limit moved: update GET_ALL_SNAPSHOTS_LIMIT and the documents citing it"
    );

    // Past the limit, every page of `PAGE` still fits, and the pages together
    // are the whole registry.
    let n = e.client.snapshot_count();
    let mut paged = soroban_sdk::Vec::new(&e.env);
    let mut start = 0;
    while start < n {
        e.env.cost_estimate().budget().reset_unlimited();
        let page = e.client.get_snapshots(&start, &PAGE);
        assert!(e.footprint() <= TX_FOOTPRINT_LIMIT, "a page of {PAGE} at {start}");
        paged.append(&page);
        start += PAGE;
    }
    assert_eq!(paged.len(), n);
    assert_eq!(paged.first(), Some(2_000));
    for i in 1..n {
        assert!(paged.get(i - 1).unwrap() < paged.get(i).unwrap(), "pages in time order");
    }
}
