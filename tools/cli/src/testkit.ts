// Fixtures shared by more than one test file. Not a test file itself, so the
// test glob (`*.test.ts`) does not run it, and importing it registers no tests.

import { SorobanDataBuilder, xdr } from '@stellar/stellar-sdk';

/**
 * A simulation's transaction data that marks every entry in `keys` for
 * automatic restore, as the network does from Protocol 23 for a call touching
 * archived entries: `keys` are the read-write footprint, and the marks index
 * into it (`rpc.ts` `archivedKeys`).
 */
export function markedData(keys: xdr.LedgerKey[]): SorobanDataBuilder {
  return new SorobanDataBuilder(
    new xdr.SorobanTransactionData({
      ext: new xdr.SorobanTransactionDataExt(1, new xdr.SorobanResourcesExtV0({ archivedSorobanEntries: keys.map((_, i) => i) })),
      resources: new xdr.SorobanResources({
        footprint: new xdr.LedgerFootprint({ readOnly: [], readWrite: keys }),
        instructions: 0,
        diskReadBytes: 0,
        writeBytes: 0,
      }),
      resourceFee: new xdr.Int64(0),
    }).toXDR('base64'),
  );
}
