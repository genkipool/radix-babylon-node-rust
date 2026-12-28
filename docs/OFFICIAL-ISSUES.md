# Issues found in the official Gateway and node

[Español](OFFICIAL-ISSUES.es.md) · [Docs index](README.md)

While building `radixd` we compare it, answer by answer, with the official Babylon Gateway
(C#, v1.10.7, the one serving mainnet) and run the official node (`babylon-node` v1.4.0.0).
This page lists the faults in those official components that we found along the way, and what
`radixd` (or our node fork) does instead.

**What counts as an entry.** Only faults that we reproduced against the live official
service or with the official code, and whose cause we could trace or whose answer contradicts
the official API's own rules. Where we do not know the cause, we say so. Anything we checked
that turned out *not* to be a fault is in the last section, so nobody reports it again.

## Summary

G: a fault of the Gateway. N: a fault of the node.

| # | Fault, and what `radixd` or the node fork does |
|---|---|
| [G1](#g1--gateway-at_ledger_state-by-epoch-and-round-misses-most-rounds) | `at_ledger_state` by `epoch` + `round` refuses rounds that exist: all but the first ones of the epoch<br>**`radixd`:** Answers every round in its history window |
| [G2](#g2--gateway-account_address-null-is-a-server-error) | `account_address: null` gives 500 instead of 400<br>**`radixd`:** 400 `'Account Address' must not be empty.` |
| [G3](#g3--gateway-the-package-package-at-state_version-1-is-a-server-error) | The Package package at `state_version` 1 gives 500<br>**`radixd`:** Not imitated (see entry) |
| [G4](#g4--gateway-an-account-address-of-the-wrong-length-is-a-server-error) | An `account_` address whose data is not 30 bytes gives 500 (by the code, an `identity_` one too)<br>**`radixd`:** 404 `EntityNotFoundError`, as any address that names nothing |
| [G5](#g5--gateway-deeply-nested-json-is-a-server-error) | JSON nested 32 levels deep (or an error that deep) gives 500 unless another, shallower error comes with it<br>**`radixd`:** 400 with every error |
| [G6](#g6--gateway-key-value-store-total_count-is-wrong-after-a-transaction-writes-several-keys) | `/state/key-value-store/keys` `total_count` is wrong (higher or lower) for stores where one transaction wrote several keys<br>**`radixd`:** The number of keys the pages hold |
| [G7](#g7--gateway-a-refused-transactions-error-carries-its-message-as-the-type) | The error of a refused transaction has the message where its `type` goes<br>**`radixd`:** `InvalidTransactionError`, as the API defines |
| [G8](#g8--gateway-a-transaction-of-two-bytes-is-a-server-error) | `/transaction/submit` with fewer than 3 bytes gives 500<br>**`radixd`:** 400, as for an unknown prefix |
| [G9](#g9--gateway-a-deposit-pre-validation-of-an-unknown-resource-is-a-server-error) | `/transaction/account-deposit-pre-validation` with a resource or badge that is not on the ledger gives 500<br>**`radixd`:** 404 `EntityNotFoundError`, with the address |
| [G10](#g10--gateway-a-role-requirement-asked-twice-repeats-its-entities) | `/extensions/entities-by-role-requirement/lookup` with the same requirement twice repeats each entity, leaves others out and gives no `next_cursor`<br>**`radixd`:** Each requirement answered as if it were asked alone |
| [G11](#g11--gateway-a-negative-limit_per_page-is-a-server-error-for-role-requirements) | `/extensions/entities-by-role-requirement/page` with `limit_per_page` below -1 gives 500<br>**`radixd`:** 200 with an empty page, as the Gateway gives for -1 |
| [G12](#g12--gateway-a-resource-holders-cursor-whose-amount-is-no-number-is-a-server-error) | `/extensions/resource-holders/page` with a cursor whose amount is no number gives 500<br>**`radixd`:** 400, on `Cursor` |
| [G13](#g13--gateway-an-implicit-requirements-id-in-brackets-is-not-resolved) | `/extensions/implicit-requirements/lookup` resolves no id written in brackets, as an id of bytes is written everywhere else<br>**`radixd`:** Resolved, with or without brackets |
| [G14](#g14--gateway-a-null-id-of-the-system-execution-badge-is-a-server-error) | `/extensions/implicit-requirements/lookup` with `non_fungible_id: null` of the system execution resource gives 500<br>**`radixd`:** 200 without `resolved`, as the Gateway gives for the other four resources |
| [N1](#n1--node-memoryleakdetector-crashes-with-any-collector-but-g1) | `MemoryLeakDetector` throws `NullPointerException` on every GC with any collector other than G1<br>**Fork:** Fixed in the node fork |

---

## G1 · Gateway: `at_ledger_state` by epoch and round misses most rounds

**Seen:** 2026-12-11 and 2026-12-26, public mainnet Gateway (v1.10.7 on the first date).

`/state/entity/details` for XRD with `"at_ledger_state": {"epoch": E, "round": R}`, in the
current epoch `E` = 365981:

| Round | Answer |
|---|---|
| 1 | 200 |
| 2, 5, 566, 583 | 400 `Epoch 365981 round R is beyond the end of the known ledger or invalid` |
| the round the Gateway itself reported in `ledger_state` a moment before | 400, same message |

So the Gateway refuses a ledger state it has just reported.

In other epochs it finds some of the rounds after the first, and it is not the same ones in each
(2026-12-26). In epoch 370000 it answers rounds 1 and 2 and refuses 3, 4 and 5, which exist: asked
by `state_version` (579766111, 579766112 and 579766113), it names them itself. In epochs 40000,
100000 and 200000 it answers rounds 1 to 5 and 10; in 300000, only round 1 of those.

**Cause (in the code):** the lookup asks for the round's first transaction,
`IndexInRound == 0` (`DbQueryExtensions.cs:122`), but ingestion only resets the counter where
it sees a new epoch, not at the start of a round
(`LedgerTransactionProcessor.cs:184`: `data.NewEpochIndex.HasValue ? 0 : last.IndexInRound + 1`).
It sees a new epoch in every round whose epoch is not that of the last transaction of the
*previous batch* (line 137). So the rounds with index 0 are the first of the epoch and those
after it that were read in the same batch: how many depends on how the Gateway read the ledger.

**`radixd`:** answers the round's first transaction for any round within the history its index
keeps (the last 8,000,000 versions; an older round gets a 400). The same request answers 200 for
rounds 1, 2 and the current one, each with its own `state_version`.

## G2 · Gateway: `account_address: null` is a server error

**Seen:** 2026-12-11, public mainnet Gateway, `/state/account/page/resource-preferences`
and `/state/account/page/authorized-depositors`.

| Body | Answer |
|---|---|
| `{}` | 400 `Required property 'account_address' not found in JSON.` |
| `{"account_address": ""}` | 400 `'AccountAddress' must be a valid Bech32M-encoded RadixAddress.` |
| `{"account_address": null}` | **500** `UnknownException` |

A malformed request is a client error (400), as the first two rows show; the null case escapes
validation and becomes an internal error.

`/transaction/account-deposit-pre-validation` does the same (seen 2026-12-26), and so does a null
`resource_address` in its `badge`.

**`radixd`:** 400 `'Account Address' must not be empty.` (`'Resource Address' must not be empty.`
for the badge), which is what the public Stokenet Gateway answers to that route.

## G3 · Gateway: the Package package at `state_version` 1 is a server error

**Seen:** 2026-12-10 and again 2026-12-11 (three repetitions), public mainnet Gateway.

`/state/entity/details` and `/state/package/page/blueprints` for
`package_rdx1pkgxxxxxxxxxpackgexxxxxxxxx000726633226xxxxxxxxxpackge` with
`"at_ledger_state": {"state_version": 1}` answer **500** `UnknownException`. The same package
at versions 2, 100 and 1000 answers 200; other genesis entities at version 1 (XRD, the Account
package, the faucet) answer 200. A request for an entity that does not exist yet answers 404
elsewhere in the same Gateway, so 500 is not an intended answer.

**Cause:** not known; we did not trace it in the code.

**`radixd`:** does not imitate the 500. It answers 400, because version 1 is before the
history its index keeps ([F2 §2](phases/F2.md#2-what-was-built)). That limit is ours.

## G4 · Gateway: an account address of the wrong length is a server error

**Seen:** 2026-12-15, public mainnet Gateway (v1.10.7), every route with an address field
(198 requests, 9 kinds of address that pass the request validation but name nothing).

| Address (valid Bech32m, `_rdx` suffix) | Answer |
|---|---|
| HRP of another entity kind, of none, or an entity byte that does not match the HRP | 404 `EntityNotFoundError` |
| a real account's address in upper case | 404 `EntityNotFoundError` (the lookup is by the exact text) |
| `account_rdx…` holding 29 or 31 bytes | **500** `UnknownException` on every route but the key-value store ones |
| the same on `/state/key-value-store/keys` and `/data` | 404 `EntityNotFoundError` |

An address that names no entity is "not found" everywhere else, so the 500 is the only answer
that differs.

**Cause (in the code):** when an address is not in the database, `EntityQuerier` tries it as a
pre-allocated account or identity (`EntityQuerier.cs:217`, `address.Decode()`), and
`RadixAddressCodec.DecodeEntityAddress` throws `AddressException` when the data is not 30 bytes
(`RadixAddressCodec.cs:80-82`). Nothing catches it. The key-value store routes do not go through
that lookup, so they answer 404.

**`radixd`:** 404 `EntityNotFoundError` with the address given, as for every other address that
names nothing; in `/state/entity/details` the address is left out of `items`.

## G5 · Gateway: deeply nested JSON is a server error

**Seen:** 2026-12-16, mainnet Gateway (v1.10.7), `/state/entity/page/fungibles` with an
unknown property `x` holding nested lists or objects (about 40 requests).

| Body | Answer |
|---|---|
| `x` nested 31 levels | 200 (the unknown property is skipped) |
| `x` nested 32 levels or more | **500** `UnknownException` |
| the same, with `"limit_per_page":"q"` before or after it | 400: the `limit_per_page` error **and** `The reader's MaxDepth of 32 has been exceeded. Path 'x[0]…[0]'` |
| the same, without `address` | 400: `Required property 'address' not found` and the MaxDepth error |
| a plain syntax error (`[1 2]`) inside `x` nested 30 levels (key of 31 segments) | 400 |
| the same nested 31 levels (key of 32 segments), alone | **500** |
| `limit_per_page:"q"` plus a syntax error 33 levels deep, past the MaxDepth error | **500** |

So the Gateway can tell what is wrong (it lists the MaxDepth error when it answers 400) but
answers a server error for a client's mistake.

**Cause (deduced from ASP.NET Core's `ModelStateDictionary`, confirmed by the five
predictions in the table's last rows):** the Gateway reads bodies with ASP.NET Core's Newtonsoft
formatter, whose `MaxDepth` is 32. Each read error is stored in `ModelState` under its path,
split at `.` and `[`. A key of 32 segments is stored but left out when `ModelState` decides
whether it is valid; a key of more segments makes `ModelState` throw. With only such errors,
`ModelState` counts as valid although no request object was built, and the controller fails
(500); a throw is a 500 as well. With any shallower error, `ModelState` is invalid and the 400
lists every error.

**`radixd`:** 400 `InvalidRequestError` listing every error, the MaxDepth one included, as the
Gateway does when the request has another error too. `MaxDepth` is 32, as at the Gateway.

## G6 · Gateway: key-value store `total_count` is wrong after a transaction writes several keys

**Seen:** 2026-12-18, mainnet Gateway (v1.10.7), `/state/key-value-store/keys` for the 20 stores
of our mainnet recordings whose `total_count` differed from `radixd`'s, each asked at one fixed
`state_version`. We walked every page on both sides.

| Store (end of address) | Keys in the pages (Gateway = `radixd`) | Gateway `total_count` | `radixd` `total_count` |
|---|---:|---:|---:|
| `…v29ftm63mhs0` (all 11 keys last written in one transaction) | 11 | **1** | 11 |
| `…kh9amytl05pl` | 151 | **7** | 151 |
| `…e83secxzpc05` | 146 | **49** | 146 |
| `…rmys0ylx3myh` | 882 | **879** | 882 |
| `…4ua75790dgfl` | 4 | **5** | 4 |

In all 20 stores both sides return the same keys, in the same order and with the same versions;
only the Gateway's `total_count` is off, in either direction. Each of the 20 has transactions
that wrote more than one of its keys (up to 69 in one transaction). In the other 20 recorded
stores the counts agree.

**Cause (traced in the code, `c4ac0e5f8`):** `KeyValueStoreProcessor.ProcessChanges` adds one
`key_value_store_totals_history` row **per changed key**, so a transaction that writes N keys of a
store adds N rows with the same `from_state_version`, holding the running counts 1…N. Both
readers take the newest row with `ORDER BY from_state_version DESC LIMIT 1` and no tie-break:
the API query (`KeyValueStoreQueries.cs`) and the ingester's own `ExistingKeyValueStoreTotalsHistory`.
Postgres may return any of the N rows: the API then reports an intermediate count, and when such
a transaction ends an ingest batch, the next batch continues from that intermediate count, so the
stored totals stay wrong from then on (this is how a count can also end up too high).
`EntityMetadataProcessor` does it right: one totals row per entity and state version.

**Fix:** write one totals row per (store, state version), as the metadata processor does; add
`, id DESC` to both `ORDER BY`s; recompute the stored totals once from `key_value_store_entry_history`.

**`radixd`:** `total_count` is the number of keys the store holds at that version (checked against
a walk of every page in all 20 stores).

## G7 · Gateway: a refused transaction's error carries its message as the `type`

**Seen:** 2026-12-25, public mainnet Gateway (v1.10.7), `/transaction/submit` with 16 transactions
no network can take (epochs over or not begun, another network, a wrong signature, cut bytes…).

Every one of the 16 answers has the message twice, the second time where the kind of error goes:

```json
{"message": "Expected notarized transaction", "code": 400,
 "details": {"type": "Expected notarized transaction"}}
```

The API's definition lists the values of `details.type`, and the one for this error is
`InvalidTransactionError`; a client that reads the answer by that field finds a type that does not
exist. The public Stokenet Gateway answers the same transactions with `InvalidTransactionError`.

**Cause (in the code):** `InvalidTransactionException.cs` creates the error with
`new InvalidTransactionError(userFacingMessage)`, but the only parameter of that constructor is
`type`.

**Fix:** `new InvalidTransactionError()`.

**`radixd`:** `InvalidTransactionError`, with the Gateway's `message` word for word.

## G8 · Gateway: a transaction of two bytes is a server error

**Seen:** 2026-12-25, public mainnet Gateway (v1.10.7), `/transaction/submit`.

| `notarized_transaction_hex` | Answer |
|---|---|
| `4d2203` | 400 `Expected notarized transaction` |
| `4d22` | **500** `UnknownException` |

**Cause (in the code):** `SubmissionService.cs` reads `notarizedTransactionBytes[2]` without
looking at the length first.

**Fix:** refuse fewer than three bytes as it does an unknown prefix.

**`radixd`:** 400 `Invalid transaction: Unable to decode transaction. Unexpected payload prefix.`,
which is what the public Stokenet Gateway answers.

## G9 · Gateway: a deposit pre-validation of an unknown resource is a server error

**Seen:** 2026-12-26, public mainnet Gateway (v1.10.7),
`/transaction/account-deposit-pre-validation` for an account on the ledger.

| Request | Answer |
|---|---|
| `resource_addresses` with a well-formed address that is not on the ledger | **500** `UnknownException` |
| the same address as the resource of the `badge` | **500** `UnknownException` |

**Cause (in the code):** `DepositPreValidationQuerier.cs` resolves the addresses with
`ResolveEntityIds`, which leaves the unknown ones out, and then reads each one from the
dictionary by its address.

**Fix:** refuse the address that was not found.

**`radixd`:** 404 `EntityNotFoundError` with the address. (The public Stokenet Gateway refuses it
with a 400.)

## G10 · Gateway: a role requirement asked twice repeats its entities

**Seen:** 2026-12-26, public mainnet Gateway (v1.10.7),
`/extensions/entities-by-role-requirement/lookup`, which gives the first 20 entities of each
requirement. For XRD, which 60 entities ask for:

| `requirements` | `total_count` | Entities given | Different ones | `next_cursor` |
|---|---|---|---|---|
| XRD once | 60 | 20 | 20 | yes |
| XRD twice | 60 (in both items) | 20 | **10**, each one twice | **none** |

A client that reads the second answer sees no cursor and takes the list as complete, with 10 of
the 60 entities.

**Cause (in the code):** `EntitiesByRoleRequirementQuerier.cs` joins the rows found to the list of
requirements as it was sent, so each row comes once for each time its requirement is there, and
then groups them by requirement. The group has twice the rows: the first 20 are 10 entities, and
the check for a next page (`Count == limit + 1`) is no longer met.

**Fix:** query each different requirement once.

**`radixd`:** answers each requirement as if it were asked alone, however many times it is there.

## G11 · Gateway: a negative `limit_per_page` is a server error for role requirements

**Seen:** 2026-12-26, public mainnet Gateway (v1.10.7),
`/extensions/entities-by-role-requirement/page`.

| `limit_per_page` | Answer |
|---|---|
| 0 | 200, no entities, with the `total_count` and a `next_cursor` |
| -1 | 200, no entities, `total_count` 0 |
| -2, -5 | **500** `UnknownException` |

**Cause (in the code):** this request's validator does not check the limit, as those of other
pages do, and the query asks for `limit + 1` rows: a negative `LIMIT`, which Postgres refuses.

**Fix:** check the limit as the other pages do.

**`radixd`:** 200 with an empty page and `total_count` 0 for any negative limit, as the Gateway
gives for -1.

## G12 · Gateway: a resource holders cursor whose amount is no number is a server error

**Seen:** 2026-12-26, public mainnet Gateway (v1.10.7), `/extensions/resource-holders/page`. The
cursor is JSON in Base64, and its `b` is the amount the page starts at:

| `b` in the cursor | Answer |
|---|---|
| `"3000000000000000000"`, `"3e18"`, `"-5"`, `"NaN"` | 200 |
| `""`, `"0x10"`, `"3_000"`, `"Infinity"`, `"-Infinity"`, `true` | **500** `UnknownException` |
| a number of 1,100 digits | **500** `UnknownException` |

**Cause (in the code):** `ResourceHoldersQuerier.cs` gives `b` to the query as it came, and the
query turns it into a number: `Cast(@balanceBoundary AS numeric(1000,0))`. Postgres refuses a text
that is no number, an infinity and a number of more than 1,000 digits.

**Fix:** check that `b` is a number of at most 1,000 digits before the query, and answer 400 if not.

**`radixd`:** 400 `'Cursor' holds no number under 'b'.` for what is no number. One that is larger
than any amount starts at the first holder, as shorter ones do in the Gateway.

## G13 · Gateway: an implicit requirement's id in brackets is not resolved

**Seen:** 2026-12-26, public mainnet Gateway (v1.10.7). The same badge of the global caller
resource, whose hash is `2717d433a563f48654be0dfe3f050a7ad9473c4843c2ebca27f51b64aa079b15`, asked
for in two routes:

| `non_fungible_id` | `/extensions/implicit-requirements/lookup` | `/extensions/entities-by-role-requirement/lookup` |
|---|---|---|
| `[2717d433…9b15]` | 200 **without `resolved`** | 2 entities |
| `2717d433…9b15` | 200, resolved to its component | 0 entities |

An id of bytes is written in brackets, and so the Gateway itself gives it in an entity's access
rules. Taken from there to this route, which exists to explain those rules, it is answered as a
badge that stands for nothing known, with no error to tell of the problem.

**Cause (in the code):** `ImplicitRequirementsProcessor.cs` stores the hash as plain hexadecimal
(`ToHex()`), and `ImplicitRequirementsQuerier.cs` compares it with the text of the request as it
came (`ir.hash = variables.hash`).

**Fix:** take the brackets off the id before the query.

**`radixd`:** resolves both forms.

## G14 · Gateway: a null id of the system execution badge is a server error

**Seen:** 2026-12-26, public mainnet Gateway (v1.10.7), `/extensions/implicit-requirements/lookup`
with one requirement whose `non_fungible_id` is `null`:

| `resource_address` | Answer |
|---|---|
| the system execution resource | **500** `UnknownException` |
| the global caller resource | 200 without `resolved` |

**Cause (in the code):** the validator lets a null id through. `ImplicitRequirementsQuerier.cs`
keeps the system's badges in a dictionary by their id (`TryAdd(item.NonFungibleId, …)`), and a .NET
dictionary takes no null key. The other resources go by a key that holds the resource's kind too,
which is never null.

**Fix:** refuse a null id with 400 in the validator, or answer it without `resolved` here too.

**`radixd`:** 200 without `resolved`, for the five resources.

## N1 · Node: `MemoryLeakDetector` crashes with any collector but G1

**Seen:** on a Stokenet validator with 1 CPU, every minute.

With one CPU (or little memory) the JVM picks the serial collector, whose old-generation pool
is called `Tenured Gen`. `MemoryLeakDetector` (v1.4.0.0,
`core/src/main/java/com/radixdlt/utils/MemoryLeakDetector.java`) only looks up `"G1 Old Gen"`:
`getMemoryUsageBeforeGc().get(OLD_GEN_GC_NAME).getUsed()` gets `null` and throws a
`NullPointerException` on every garbage collection, so the detector never works and the log
fills with stack traces.

**Fork:** looks for the old-generation pool of any collector (`G1 Old Gen`, `Tenured Gen`,
`PS Old Gen`, `ZGC Old Generation`), with a unit test; commit `fcb7786e5b` on the
`radixd-f1` branch of our `babylon-node` fork. Running on both of our test nodes.

---

## Checked and not counted as faults

- **`NotSyncedUpError` while the network is quiet.** The Gateway refuses reads when its last
  round is more than `ReadRequestAcceptableDbLedgerLagSeconds` (30 s by default) older than
  the clock. On mainnet the network sometimes goes 25–45 s without committing (rounds that
  time out), and an index at the very top is then refused. This is a design choice with a
  configurable threshold, not a bug (we once saw the public Gateway answer 200 with a tip
  30 s old; its configured threshold is not public). `radixd` keeps the clock rule but answers when the index holds everything the
  node has, the node is level with the network and its last round is at most five minutes old
  (measured: 17 false refusals → 0 in 83 min).
- **Open file descriptors.** A mainnet node used 42,058 of its 65,536 allowed descriptors,
  36,448 of them for `transaction_receipts` SST files. This is a sizing risk of the default
  RocksDB file size as the ledger grows, not a bug.
- **`/core/stream/transactions` refuses without the local transaction execution index.**
  Documented behaviour, not a bug; `radixd` reads the ledger through its own stream instead.
