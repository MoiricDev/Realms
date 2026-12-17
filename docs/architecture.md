# Architecture

Realms runs as a local, single-owner service. SQLite holds the application state; the server renders HTML and serves hydrated Leptos islands for interactive controls. The service binds to a loopback address and applies host and origin checks to browser mutations. All local writes act for the same owner.

## Boundaries

- `realms-core` defines domain data and validation without I/O or workspace dependencies.
- `realms-app` defines the application-facing service contract over domain types. It does not own the database or HTTP framework.
- `realms-sqlite` implements the service contract, transactions, schema migrations, and persistence. `realms-http` maps the service to the JSON API and applies the local origin policy.
- `realms-ui-model` holds browser-independent presentation data and graph projection. `realms-web` renders pages and interactive islands. Its server side calls the application service.
- `realms-service` composes the adapters and hosts the application. `xtask` contains developer commands and is not a production dependency.

For example, adding a new persisted reader note starts with its domain types in `realms-core` and a service operation in `realms-app`. Implement storage and transaction behavior in `realms-sqlite`; expose it through `realms-http` or the server-side routes in `realms-web` as needed. Interactive presentation state belongs in `realms-ui-model` and the web island, not in SQLite. The service composes these pieces.

`cargo xtask arch` inspects workspace dependencies and the WASM hydration dependency tree, then checks the native server-rendering and WASM hydration feature sets. These checks constrain declared dependencies and target compilation; they do not prove that every operation respects a performance or security property.

The arrows below show the direction of Rust dependencies. The web adapter calls the application port only on the server.

```mermaid
flowchart LR
    service[realms-service] --> http[realms-http]
    service --> store[realms-sqlite]
    service --> web[realms-web]
    http --> app[realms-app]
    store --> app
    web --> app
    app --> core[realms-core]
    web --> ui[realms-ui-model]
```

## Publication and Recovery

Evidence revisions and assertions are retained separately from editions. Publication records the ordered assertions and advances the Monograph head in one SQLite transaction. An identical retry returns the existing edition; a stale head or a conflicting reuse of an edition ID is rejected. Atlas API pages use a strict ordinal cursor, with at most 100 links per page. The service uses up to eight database slots and reports an unavailable response when all are occupied. Request, evidence, and narrative limits are described in the [service API](../backend/README.md).

The SQLite Atlas query indexes each edition and endpoint with the ordinal so a page can seek after its cursor instead of rescanning earlier links. The page limit bounds returned links, not the size of the whole edition. The graph uses fixed coordinates and orthographic projection; depth does not change screen scale. Camera work depends on the visible graph, so a larger graph still requires measurement of rendering and interaction costs.

Opening a version 1 database runs the version 2 migration. Older editions with a flat narrative remain readable as a single narrative chapter. Back up a database before a migration. Demonstration data is an explicit operation, never an effect of opening a database; seeding rejects conflicting existing data.

The browser prototype stored data under its own origin. The [legacy export page](../migration/legacy/README.md) must run at that origin to read it. Retain both the export and the source until transfer has been checked.

## Model and Verification

`cargo xtask prove` runs the Lean publication and cursor model and the Z3 publication checks. The Lean runner rejects dependencies on `sorryAx`; the Z3 runner checks the expected sequence of satisfiable and unsatisfiable results. The model assumes serialized publication, immutable dependencies, and ordered unique ordinals. It describes those properties, not the full Rust service, SQLite, browser, or deployment environment.

`cargo xtask test` runs workspace tests. `cargo xtask e2e` runs browser checks with a disposable database and ChromeDriver. `cargo xtask bench` measures a SQLite Atlas query; its output describes the fixture and execution conditions. Measurements from the old browser prototype do not establish performance of the current implementation.

## Data exchange

SQLite stores ordered selections, citations, and graph edges under explicit keys. The HTTP adapter accepts and returns typed JSON. A future JSON-LD adapter can map Realms identifiers and relations to external vocabularies without changing stored editions.

A FabricO11y producer can submit a captured observation with a source ID and URI, then cite its immutable evidence ID in an assertion. The service hashes the exact submitted UTF-8 content. The example in the [API guide](../backend/README.md) exercises this path with a fixture. An automated FabricO11y connector remains future work.

## Split-Custody Visibility Lattice and Physical Air-Gap

Realms enforces confidentiality non-interference across `Visibility::{Private, Public}` (`Private` is the default; `Public` is explicitly promoted):

- **Lattice Law.** `Private` assertions and editions may cite `Private ∪ Public` records. Any `Public` assertion or edition referencing a `Private` entity, assertion, or evidence is inadmissible (`.invalid`), proved mechanically in [verification/Realms.lean](../verification/Realms.lean) and [verification/publication.smt2](../verification/publication.smt2) and enforced transactionally by SQLite triggers in `migrations/004.sql`.
- **Sovereign Exposure (`--exposure sovereign`).** Binds strictly to loopback (`127.0.0.1` / `::1`) or a bearer-authenticated private mesh (`100.64.0.0/10` / `fc00::/7` with a `0400`/`0600` bearer token file). Opens both `private.sqlite3` (`0600`) and `public.sqlite3` inside a `0700` vault directory (default `~/.local/share/moiric/realms/`), returning unified `Private ∪ Public` queries tagged with `"visibility": "private" | "public"` and UI badges (`PRIVATE · VAULT` vs `PUBLIC`).
- **Public Internet Exposure (`--exposure public-internet`).** Never opens `private.sqlite3` (verified by inspecting `/proc/self/fd` on Linux for `0` FDs pointing to `private.sqlite3`). Opens `public.sqlite3` strictly with `SQLITE_OPEN_READONLY`, disables all `POST`/`PUT`/`DELETE`/`/transfer`/`/actions/*` mutation endpoints (`404`/`405` fail-closed), and serves only `Public` Monographs and Atlas graphs.
- **Promotion Scrubber (`realms promote`).** Verifies transitive closure and scrubs secrets, local filesystem paths, and private repository references before promoting an edition into `public.sqlite3` in either `full` mode (clean subgraph) or `commitment-only` mode (public claim + `SHA-256` receipt commitment without private weights or kernels).

## The Moiric Loom Ontology and Vault Replication (`Hephaestus`)

Within **The Moiric Loom**, Realms serves as the versioned epistemic ledger alongside Signet (binary contracts), Anvil (pure-Rust kernels), Imprint (distillation), Acumen (inference runtime), HexCore (operator surfaces), FabricO11y (metering), Nomos (host governance), and **Hephaestus** (*The Vault & Foundry*, `MoiricDev/Hephaestus`).

- **Live WAL Replication.** Replicate `~/.local/share/moiric/realms/private.sqlite3` continuously via `MoiricDev/Hephaestus` Litestream `"LTX1"` SQLite WAL replication and FastCDC+BLAKE3 CAS (`GRNB0002`) with BLAKE3 MMR decision logs.
- **Deterministic Git Vault Snapshots.** Export scrubbed deterministic JSONL + SHA-256 replay manifests to the private `MoiricDev/moiric-canon-vault` repository (`isPrivate == true`, zero raw API keys or bearer tokens). Public `MoiricDev/Realms` commits must carry zero private experiment bytes.
