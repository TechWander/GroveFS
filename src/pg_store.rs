//! PostgreSQL metadata backend — a second authoritative store beside the
//! embedded SQLite [`crate::meta::MetaEngine`].
//!
//! It implements the *same* [`crate::meta::MetaProvider`] surface the FUSE layer
//! and the central `meta-server` consume, so switching a `meta-server` to PG (or
//! a local `mount` to PG) is invisible to clients. The view tree, hard links,
//! refcount GC and POSIX advisory locks behave exactly as on SQLite; only the
//! storage engine differs — and, on this backend, the **write concurrency
//! model**.
//!
//! Mapping from the SQLite schema:
//! - one `<home>/meta/<view>/<view>.db` file  ->  one schema `grovefs_v_<hex(view)>`
//!   (a deterministic, injection-safe identifier; the per-view sequence keeps
//!   `id`/`ino` small exactly like the file-per-view model, and the root row is
//!   pinned at id 1 so [`crate::meta::ROOT_INO`] stays valid);
//! - `INTEGER PRIMARY KEY` (rowid) -> `BIGSERIAL PRIMARY KEY`;
//! - `INSERT OR IGNORE` -> `ON CONFLICT DO NOTHING`;
//! - `TransactionBehavior::Immediate` + single-writer mutex -> per-op
//!   `SERIALIZABLE` transaction on a pooled writer connection, with automatic
//!   retry on `SQLSTATE 40001 serialization_failure` / `40P01
//!   deadlock_detected`. This is the HopsFS route (Sharma et al., FAST'18)
//!   implemented on top of PostgreSQL's own SSI (Ports & O'Neil, OSDI'12),
//!   adapted to a single-cluster deployment: no namespace partitioning, no
//!   cross-server 2PC.
//! - `busy_timeout` cross-process wait -> SSI retry with bounded exponential
//!   backoff (200us..25ms, up to 12 attempts).
//!
//! Why SERIALIZABLE and not READ COMMITTED: GroveFS's governance invariants
//! I1–I4 (see §5 of the TOS manuscript) are safety properties about the final
//! name-space shape — one object per identity, no orphan data_ref, atomically
//! applied renames, and post-commit visibility. Under a serialisable schedule
//! every such invariant follows from its truth in *some* serial order — the
//! standard proof pattern that lets HopsFS/Spanner drop the single-writer
//! assumption without giving up correctness. Concurrent `create_node` calls on
//! different parents touch disjoint `(parent_id, name)` rows and never abort;
//! `rename` walks the source/target rows plus the ancestor chain in one tx and
//! loses one side of a cycle against a concurrent `rename`, which then retries.
//!
//! Honest boundary: the GroveFS-native HA (`--role/--peer/--witness` snapshot
//! shipping, built on SQLite `VACUUM INTO`) is NOT offered on the PG path —
//! Postgres replicates itself (streaming replication / PITR), which is strictly
//! better than the file-snapshot mechanism. So [`PgEngine::backup_to_bytes`]
//! reports unsupported and a `meta-server --meta-store postgres://...` refuses the HA
//! flags. Everything else is a drop-in.

use crate::meta::{LockConflict, LockType, MetaError, MetaProvider, NodeInfo, NodeKind};
use crate::stats;
use postgres::types::ToSql;
use postgres::{Client, IsolationLevel, NoTls, Row, Statement};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::str::FromStr;

/// Default lease for a lock row (seconds), matching [`crate::meta::LockLease`].
fn lease_secs() -> i64 {
    crate::meta::LockLease::secs()
}

fn now() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Deterministic, injection-safe PG schema name for a view: `grovefs_v_` +
/// lowercase hex of the raw view bytes. Hex guarantees only `[0-9a-f]` appear,
/// so the identifier never needs quoting and can't be forged with quotes/dots.
/// A view name longer than 25 bytes (-> schema name > 63) is Postgres's
/// identifier-length limit; such names are rejected at open with a clear error.
fn schema_for(view: &str) -> Option<String> {
    if view.is_empty() || view.len() > 25 {
        return None;
    }
    let mut hex = String::with_capacity(view.len() * 2);
    for b in view.as_bytes() {
        hex.push_str(&format!("{b:02x}"));
    }
    Some(format!("grovefs_v_{hex}"))
}

// ---- store spec: instance book, routing, placement -------------------------
//
// A store spec names the PostgreSQL DATABASE(S) that carry view trees:
//
//   postgres://user:pw@host:port/db[,postgres://…,...]   inline list
//   file:/abs/path/instances.conf                        registry file
//
// A registry file keeps credentials out of argv and gives every instance a
// STABLE NAME the placement table can reference:
//
//   # name = postgres://user:pw@host:port/db   (the FIRST entry = control plane)
//   main  = postgres://grove:pw@10.0.0.1:5433/grovefs
//   team1 = postgres://grove:pw@10.0.0.2:5433/grovefs
//
// or, one instance per line with the connection split into fields (no URI to
// spell, no password to percent-encode — same first-entry rule):
//
//   # name | host[:port] | user | password | database
//   main  | 10.0.0.1:5433 | grove | pw | grovefs
//   team1 | 10.0.0.2      | grove | pw | grovefs
//
// The two spellings can be mixed in one file; a line holding a `|` is read as
// the field form.
//
// Why placement on top of the hash: [`route_store`] maps a view by a pure
// function of its name, which is collision-free but FIXED — adding an instance
// re-maps every view, a data move rather than a flag flip. With placement,
// `view create` records the chosen home in `grovefs_control.view_placement`
// (on the control instance), and every later open resolves view → instance
// through that row: growing the instance set only affects NEW views, and an
// operator can pin a home with `view create --pg-instance <name>`. Views that
// predate the table keep hash routing, so their mapping never moves behind
// their back.
//
// What this does NOT do: replicate one view across databases. A view's tree
// lives on exactly ONE instance, writable there; spreads come from placing
// DIFFERENT views on different instances (the per-view engine holds a fixed
// pool, so live-view capacity scales linearly with instances). The control
// plane (`grovefs_control`: keys, definitions, audit, placement) stays on the
// FIRST instance — one authoritative record, exactly as in a single-DB setup.
// The per-instance `grovefs_refs.holders` ledger stays too: a shared-bytes op
// (fork/graft) is refused across instances by [`route_multi`], so an
// instance's ledger is complete for every share it can ever see, transactional
// with its own tree writes; `gc` union-scans ALL instances before calling any
// byte an orphan.
//
// The one share that DOES cross instances is a fork whose tree was placed on
// another instance than its base (`view fork --pg-instance NAME`): its tree
// lives on the shard, its holds are booked in the BASE's instance ledger — the
// one the base's deletes consult — and the placement row records that with
// `ledger_instance` (see [`ledger_home`]). The shard keeps no ledger of its own
// for that fork.

/// One named PostgreSQL database a store spec can route view trees to.
#[derive(Clone, Debug, PartialEq)]
pub struct PgInstance {
    /// Placement-table name (registry `name =`; positional `pgN` for a bare
    /// comma list). Identifiers only — the placement table references it.
    pub name: String,
    /// Connection URI, verbatim to [`postgres::Client`]. Never echoed to logs
    /// (it embeds the password); placement rows store the NAME only.
    pub uri: String,
}

/// The parsed form of a store spec: every database it names, in order.
#[derive(Clone, Debug)]
pub struct PgBook {
    pub instances: Vec<PgInstance>,
    /// The spec the book was parsed from — error messages quote it.
    pub origin: String,
}

impl PgBook {
    /// The instance that owns the control plane (`grovefs_control`): always
    /// the FIRST entry, exactly as [`control_store`] pins it.
    pub fn control(&self) -> &PgInstance {
        &self.instances[0]
    }

    /// Look an instance up by placement name.
    pub fn by_name(&self, name: &str) -> Option<&PgInstance> {
        self.instances.iter().find(|i| i.name == name)
    }

    /// The names, in registry order (error messages / the startup banner).
    pub fn names(&self) -> String {
        self.instances
            .iter()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// The instance-name shape the registry file and the placement table share:
/// a plain identifier, no quoting, so a row can never forge a different
/// instance by smuggled punctuation.
fn valid_instance_name(name: &str) -> bool {
    (1..=24).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A registry line in field form: `name | host[:port] | user | password |
/// database`. The password is percent-encoded into the URI, so any character
/// except `|` (the field separator) and the surrounding whitespace is allowed.
fn registry_fields(line: &str) -> Result<PgInstance, String> {
    let f: Vec<&str> = line.split('|').map(str::trim).collect();
    if f.len() != 5 {
        return Err(format!(
            "expected 5 `|`-separated fields `name | host[:port] | user | password | database`, found {} — a value that contains `|` cannot be written in field form; use `name = postgres://…` for that instance",
            f.len()
        ));
    }
    let [name, address, user, password, database] = [f[0], f[1], f[2], f[3], f[4]];
    if !valid_instance_name(name) {
        return Err(format!(
            "instance name '{name}' must be 1-24 chars of [A-Za-z0-9_-]"
        ));
    }
    if address.is_empty() {
        return Err(format!(
            "instance '{name}': the connection address is empty (expected host[:port])"
        ));
    }
    if address.contains("://")
        || address.contains(['/', '@', '?', '#'])
        || address.chars().any(char::is_whitespace)
    {
        return Err(format!(
            "instance '{name}': address '{address}' is not a bare host[:port]"
        ));
    }
    // The port is what follows the LAST colon, unless that colon belongs to a
    // bare IPv6 literal (`::1`, `[::1]`) — only `[h]:port` carries one there.
    let (host, port) = match address.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') || h.ends_with(']') => (h, Some(p)),
        _ => (address, None),
    };
    // A bare IPv6 literal needs its brackets back in the URI's authority.
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let port = match port {
        // Written out rather than left to the driver's default, so the URI
        // `store.info` shows is the complete address.
        None => ":5432".to_string(),
        Some(p) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => {
            match p.parse::<u16>() {
                Ok(n) if n > 0 => format!(":{n}"),
                _ => {
                    return Err(format!(
                        "instance '{name}': port '{p}' is not a TCP port number"
                    ))
                }
            }
        }
        Some(p) => {
            return Err(format!(
                "instance '{name}': port '{p}' is not a TCP port number"
            ))
        }
    };
    if user.is_empty() || user.contains(['@', '/', ':']) {
        return Err(format!(
            "instance '{name}': user '{user}' must be a role name (no '@', '/', ':')"
        ));
    }
    if database.is_empty() || database.contains(['/', '?', '#']) {
        return Err(format!(
            "instance '{name}': database '{database}' must be a database name"
        ));
    }
    // RFC 3986 unreserved characters travel as-is; everything else in the
    // password is percent-encoded so `@`, `/`, `:` or `%` cannot reshape the
    // URI's authority or path.
    let mut pw = String::with_capacity(password.len());
    for b in password.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            pw.push(b as char);
        } else {
            pw.push_str(&format!("%{b:02X}"));
        }
    }
    Ok(PgInstance {
        name: name.to_string(),
        uri: format!("postgres://{user}:{pw}@{host}{port}/{database}"),
    })
}

/// Parse a store spec into its instance book.
///
/// `file:` specs read the registry (one `name = postgres://…` or
/// `name | host | user | password | db` per line, `#` comments, blank lines
/// skipped; the FIRST entry carries the control plane).
/// A bare or comma list auto-names the databases `pg1..pgN` positionally —
/// those names are stable only while the list order is, which is why an
/// operator who intends to GROW the set should switch to a registry file:
/// placement rows there survive reordering.
///
/// A file the process cannot read is an ERROR here, never a silent downgrade
/// to SQLite (or to the first inline URI): `--meta-store` must never store
/// metadata somewhere other than where the operator said.
pub fn expand_store_spec(spec: &str) -> Result<PgBook, String> {
    let spec = spec.trim();
    if let Some(path) = spec.strip_prefix("file:") {
        let path = path.trim();
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read --meta-store registry {path}: {e}"))?;
        let mut instances: Vec<PgInstance> = Vec::new();
        for (ln, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            // A staged control handover is directive, not instance: routing
            // stays on the FIRST entry until the next start applies the
            // migration and rotates the file, so the parser simply skips it.
            // (A stale reader therefore never half-honours a handover.)
            if line.starts_with(CONTROL_PENDING_DIRECTIVE) {
                continue;
            }
            let bad = |msg: String| format!("{path}:{}: {msg}", ln + 1);
            // A line with a `|` is the field form; anything else is `name = uri`.
            let parsed = if line.contains('|') {
                registry_fields(line)
            } else {
                line.split_once('=').ok_or_else(|| {
                    "expected `name = postgres://…` or `name | host[:port] | user | password | database` — instance lines are named, the placement table references the name".to_string()
                }).and_then(|(name, uri)| {
                    let (name, uri) = (name.trim(), uri.trim());
                    if !valid_instance_name(name) {
                        return Err(format!(
                            "instance name '{name}' must be 1-24 chars of [A-Za-z0-9_-]"
                        ));
                    }
                    if !uri.starts_with("postgres://") && !uri.starts_with("postgresql://") {
                        return Err(format!(
                            "instance '{name}': `{uri}` is not a postgres:// URI"
                        ));
                    }
                    Ok(PgInstance {
                        name: name.to_string(),
                        uri: uri.to_string(),
                    })
                })
            };
            let inst = parsed.map_err(bad)?;
            if instances.iter().any(|i| i.name == inst.name) {
                return Err(format!("{path}:{}: duplicate instance name '{}'", ln + 1, inst.name));
            }
            instances.push(inst);
        }
        if instances.is_empty() {
            return Err(format!(
                "{path}: no instance lines — one `name = postgres://…` or `name | host[:port] | user | password | database` per line, the FIRST entry carries the control plane"
            ));
        }
        return Ok(PgBook {
            instances,
            origin: spec.to_string(),
        });
    }
    let instances: Vec<PgInstance> = store_instances(spec)
        .into_iter()
        .enumerate()
        .map(|(i, uri)| PgInstance {
            name: format!("pg{}", i + 1),
            uri: uri.to_string(),
        })
        .collect();
    if instances.is_empty() {
        return Err("empty --meta-store spec".into());
    }
    Ok(PgBook {
        instances,
        origin: spec.to_string(),
    })
}

/// Does this spec select the PostgreSQL backend (as opposed to the local
/// SQLite store)? `file:` is PG by contract — the registry lists postgres://
/// URIs — and deciding by READING the file here would turn a missing file
/// into a silent backend downgrade; the real open fails loud instead.
pub fn is_pg_store(spec: &str) -> bool {
    let s = spec.trim();
    s.starts_with("postgres://") || s.starts_with("postgresql://") || s.starts_with("file:")
}

/// The URIs a spec names, in order (instance one = control plane). The
/// expansion is fallible for `file:` specs, so callers that iterate instances
/// (`view list` under PG, [`reference_picture`]) propagate the error.
pub fn store_uris(spec: &str) -> Result<Vec<String>, String> {
    Ok(expand_store_spec(spec)?
        .instances
        .into_iter()
        .map(|i| i.uri)
        .collect())
}

/// A URI safe to PUT IN A LOG OR AN API REPLY: the password between `:` and `@`
/// in the authority is replaced, host/port/database/params stay so an operator
/// can still tell which instance a message means. A `file:` registry path and a
/// credential-less URI come back unchanged.
///
/// Why this exists as a function rather than as care at each call site: the
/// control-plane replies (`describe`, a teardown report, a refusal text) are now
/// consumed by the web console as well as a terminal, so one forgotten `{uri}`
/// interpolation would ship a database password in JSON to a browser.
pub fn redact_uri(uri: &str) -> String {
    let Some(scheme_end) = uri.find("://") else {
        return uri.to_string();
    };
    let rest = &uri[scheme_end + 3..];
    // The authority ends at the first `/`, `?` or (for `?opts` without a path)
    // nothing; a `@` after that boundary is part of a parameter value, not a
    // credential separator.
    let auth_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(auth_end);
    let Some(at) = authority.rfind('@') else {
        return uri.to_string();
    };
    let userinfo = &authority[..at];
    let masked = match userinfo.find(':') {
        Some(c) => format!("{}:***", &userinfo[..c]),
        None => userinfo.to_string(),
    };
    // Everything from the last `@` to the end of the authority is the HOST, and
    // the host is exactly what the caller is printing the line for — naming the
    // instance a message came from. Redacting it would leave `postgres://u:***@/db`.
    format!(
        "{}://{}@{}{}",
        &uri[..scheme_end],
        masked,
        &authority[at + 1..],
        tail
    )
}

/// Where a view's tree lives, as (instance name, URI). Resolution order:
///
/// 0. a single-instance spec routes to itself without any lookup, so the
///    overwhelmingly common deployment pays zero extra queries;
/// 1. a placement row in `grovefs_control.view_placement` (written by
///    `view create` / fork seeding / import);
///    1b. MIGRATION BOOTSTRAP: no row, but the schema exists on the control
///    instance — a view created before the store grew a second instance is
///    pinned to the control instance once (that was its only home), so a
///    single-instance → registry upgrade never re-routes old views;
/// 2. the pure name hash (the same FNV-1a as [`route_store`], over the
///    expanded book) — views of a legacy multi-instance hash deployment keep
///    their historical mapping.
///
/// The lookup talks ONLY to the control instance (placement is control-plane
/// state). An unreachable control plane FAILS the open: a guessed route could
/// open a view's tree against the wrong database and seed a schema nobody
/// would ever find again — the one outcome worse than a refused mount.
pub fn resolve_view_home(spec: &str, view: &str) -> Result<(String, String), String> {
    let book = expand_store_spec(spec)?;
    if book.instances.len() == 1 {
        let i = &book.instances[0];
        return Ok((i.name.clone(), i.uri.clone()));
    }
    let (placed, on_control) = lookup_placement(&book, view)?;
    match placed {
        Some(name) => {
            let i = book.by_name(&name).ok_or_else(|| {
                format!(
                    "view '{view}' is placed on instance '{name}', which the store spec {} does not define (instances: {}) — fix the registry file or re-create the view with --pg-instance",
                    book.origin,
                    book.names()
                )
            })?;
            Ok((i.name.clone(), i.uri.clone()))
        }
        None if on_control => {
            // Bootstrap a single-instance → registry migration: the view was
            // created before the store grew a second instance, and its schema
            // still sits on the control instance (= its old, only home). Pin
            // that once, so every later open skips the probe; a NEW view never
            // lands here (it is placed at create time). A legacy multi-instance
            // HASH deployment is untouched: its schemas sit on whichever
            // instance the hash picked, so unless that is the control instance
            // the probe finds nothing and the hash below keeps deciding.
            let ctl = book.control();
            write_placement(&book, view, &ctl.name, None, false)?;
            Ok((ctl.name.clone(), ctl.uri.clone()))
        }
        None => {
            // Same FNV-1a mapping as [`route_store`], but over the EXPANDED
            // book: a `file:` registry is one opaque token to `route_store`'s
            // comma splitter, which would hand back the spec itself as the
            // connection URI. For an inline comma list the two agree exactly
            // (same order, same URIs), so legacy mapping never moves.
            let i = &book.instances[(view_hash(view) % book.instances.len() as u64) as usize];
            Ok((i.name.clone(), i.uri.clone()))
        }
    }
}

/// The URI alone — the shape every engine-open path consumes.
pub fn resolve_view_uri(spec: &str, view: &str) -> Result<String, String> {
    Ok(resolve_view_home(spec, view)?.1)
}

/// The placement table: one row per placed view, on the control instance.
/// Names reference the registry, never URIs — credentials never enter the
/// database.
const PG_PLACEMENT_TABLE: &str = "grovefs_control.view_placement";

/// Idempotent DDL for the placement table. Serialized by the SAME advisory
/// lock class the control schema's own DDL uses: concurrent creators from
/// several processes line up instead of racing the catalog.
const PLACEMENT_DDL: &str = "CREATE TABLE IF NOT EXISTS grovefs_control.view_placement (
    view       TEXT PRIMARY KEY,
    instance   TEXT NOT NULL,
    updated_at TEXT NOT NULL
)";

/// The ledger home of a fork placed on ANOTHER instance than its base (see
/// [`PgEngine::fork_tree`]): the instance whose `grovefs_refs.holders` books the
/// fork's holds, which is where the base's deletes look before freeing a
/// byte. NULL for every tree whose holds are booked where it lives.
const PLACEMENT_LEDGER_DDL: &str =
    "ALTER TABLE grovefs_control.view_placement ADD COLUMN IF NOT EXISTS ledger_instance TEXT";

/// One unit of work on the placement table: connect to the control instance,
/// take the control DDL advisory lock, make sure the table — with its
/// `ledger_instance` column, added after the table first shipped — exists, run
/// `body`, and COMMIT. A body that returns `Err` (or panics) drops the
/// transaction, i.e. rolls back whatever it wrote.
fn placement_table<T>(
    book: &PgBook,
    body: impl FnOnce(&mut postgres::Transaction<'_>) -> Result<T, String>,
) -> Result<T, String> {
    let ctl = book.control();
    let mut c = Client::connect(&ctl.uri, NoTls).map_err(|e| {
        format!("cannot reach the control instance {} ({e})", ctl.name)
    })?;
    let mut tx = c
        .transaction()
        .map_err(|e| format!("postgres begin: {e}"))?;
    tx.execute(
        "SELECT pg_advisory_xact_lock($1)",
        &[&crate::control::DDL_LOCK_CLASS],
    )
    .map_err(|e| format!("postgres advisory lock: {e}"))?;
    // A fresh database has neither the schema nor the table: `init` creates
    // them, but a direct first write (a placement from `view create`/`fork`,
    // or this crate's own integration tests) may arrive before any init. The
    // contract here is "the table is there when the body runs", so the schema
    // is part of it — IF NOT EXISTS keeps it a no-op on every later call.
    tx.execute("CREATE SCHEMA IF NOT EXISTS grovefs_control", &[])
        .map_err(|e| format!("postgres ensure grovefs_control: {e}"))?;
    tx.execute(PLACEMENT_DDL, &[])
        .map_err(|e| format!("postgres ensure {PG_PLACEMENT_TABLE}: {e}"))?;
    tx.execute(PLACEMENT_LEDGER_DDL, &[])
        .map_err(|e| format!("postgres extend {PG_PLACEMENT_TABLE} (ledger_instance): {e}"))?;
    let out = body(&mut tx)?;
    tx.commit()
        .map_err(|e| format!("postgres commit ({PG_PLACEMENT_TABLE}): {e}"))?;
    Ok(out)
}

/// Where `view`'s ledger holds are booked when that is NOT the instance holding
/// its tree: `(ledger instance name, connection URI)`. `None` for a
/// single-instance store, for a tree that books where it lives, and for a view
/// with no placement row. An unreachable control plane FAILS the lookup: a
/// fork that guessed its ledger could free bytes another tree still names.
pub fn ledger_home(spec: &str, view: &str) -> Result<Option<(String, String)>, String> {
    let book = expand_store_spec(spec)?;
    if book.instances.len() <= 1 {
        return Ok(None);
    }
    let ledger: Option<String> = placement_table(&book, |tx| {
        Ok(tx
            .query(
                &format!("SELECT ledger_instance FROM {PG_PLACEMENT_TABLE} WHERE view = $1"),
                &[&view],
            )
            .map_err(|e| format!("postgres read {PG_PLACEMENT_TABLE}: {e}"))?
            .into_iter()
            .next()
            .and_then(|r| r.get(0)))
    })?;
    let Some(name) = ledger else {
        return Ok(None);
    };
    let inst = book.by_name(&name).ok_or_else(|| {
        format!(
            "view '{view}' books its ledger holds on instance '{name}', which the store spec {} does not define (instances: {}) — fix the registry file",
            book.origin,
            book.names()
        )
    })?;
    Ok(Some((inst.name.clone(), inst.uri.clone())))
}

/// The forks of physical view `base` whose trees live on ANOTHER instance:
/// their holds are booked in `base`'s own instance ledger, so anything that
/// moves `base` off that instance would leave them unbooked where its deletes
/// look. Empty for a single-instance store and for a base with no such fork.
pub fn off_instance_forks(spec: &str, base: &str) -> Result<Vec<String>, String> {
    let book = expand_store_spec(spec)?;
    if book.instances.len() <= 1 {
        return Ok(Vec::new());
    }
    let (home, _) = resolve_view_home(spec, base)?;
    placement_table(&book, |tx| {
        let rows = tx
            .query(
                &format!("SELECT view FROM {PG_PLACEMENT_TABLE} WHERE ledger_instance = $1"),
                &[&home],
            )
            .map_err(|e| format!("postgres read {PG_PLACEMENT_TABLE}: {e}"))?;
        let mut out = Vec::new();
        for r in &rows {
            let fork: String = r.get(0);
            // The definition names the base; a row alone cannot (several bases
            // may share one instance).
            let defs = tx.query(
                "SELECT definition FROM grovefs_control.view_defs WHERE name = $1",
                &[&fork],
            );
            let text = match defs {
                Ok(d) => d.first().map(|d| d.get::<_, String>(0)),
                Err(e) if is_undefined_table(&e) => None,
                Err(e) => return Err(format!("postgres read grovefs_control.view_defs: {e}")),
            };
            match text {
                Some(t) if t.trim() == format!("fork {base}") => out.push(fork),
                // A row that names this instance as the ledger home was written
                // for a fork of SOME base on it; without its definition the base
                // is unknown, so refuse rather than risk the base it belongs to.
                None => out.push(fork),
                Some(_) => {}
            }
        }
        Ok(out)
    })
}

/// Read the placement row for `view` and whether its schema exists on the
/// control instance (the bootstrap probe behind the single-instance → registry
/// migration, see [`resolve_view_home`]). Ensures the table first — engine
/// opens must not depend on which store initialized the control schema first.
fn lookup_placement(book: &PgBook, view: &str) -> Result<(Option<String>, bool), String> {
    placement_table(book, |tx| {
        let rows = tx
            .query(
                &format!("SELECT instance FROM {PG_PLACEMENT_TABLE} WHERE view = $1"),
                &[&view],
            )
            .map_err(|e| format!("postgres read {PG_PLACEMENT_TABLE}: {e}"))?;
        // Same transaction, same lock: the schema probe rides along for free.
        let on_control = !tx
            .query(
                "SELECT 1 FROM information_schema.schemata WHERE schema_name = $1",
                &[&schema_for(view).unwrap_or_default()],
            )
            .map_err(|e| format!("postgres probe schema: {e}"))?
            .is_empty();
        Ok((
            rows.into_iter().next().map(|r| r.get::<_, String>(0)),
            on_control,
        ))
    })
    .map_err(|e| {
        if e.starts_with("cannot reach the control instance") {
            format!("{e} for view placement (view '{view}' routing is undecided, refusing to guess)")
        } else {
            e
        }
    })
}

/// Record (or update) `view`'s home instance, and — for a fork placed off its
/// base's instance — the instance whose ledger books its holds (`ledger`, see
/// [`ledger_home`]). `upsert` moves an existing placement; the default
/// `DO NOTHING` keeps an old row so re-creating a view never silently moves
/// its home away from a schema that already lives there (an explicit
/// `--pg-instance` is the documented way to move one).
fn write_placement(
    book: &PgBook,
    view: &str,
    instance: &str,
    ledger: Option<&str>,
    upsert: bool,
) -> Result<(), String> {
    placement_table(book, |tx| {
        let now = chrono::Local::now().to_rfc3339();
        let conflict = if upsert {
            "DO UPDATE SET instance = EXCLUDED.instance, ledger_instance = EXCLUDED.ledger_instance, updated_at = EXCLUDED.updated_at"
        } else {
            "DO NOTHING"
        };
        let params: [&(dyn ToSql + Sync); 4] = [&view, &instance, &ledger, &now];
        tx.execute(
            &format!(
                "INSERT INTO {PG_PLACEMENT_TABLE} (view, instance, ledger_instance, updated_at) VALUES ($1, $2, $3, $4)
                 ON CONFLICT (view) {conflict}"
            ),
            &params,
        )
        .map_err(|e| format!("postgres write {PG_PLACEMENT_TABLE}: {e}"))?;
        Ok(())
    })
}

/// Choose and RECORD the home instance for a view being created. `request`
/// (`view create --pg-instance NAME`) pins an operator-chosen instance;
/// otherwise the instance with the fewest placed views wins (ties → registry
/// order), which greedily balances new views across the set. Returns
/// (instance name, connection URI).
///
/// Single-instance specs skip the table entirely: nothing to balance, no
/// extra writes, and a legacy store never grows placement rows it does not
/// need.
pub fn place_new_view(
    spec: &str,
    view: &str,
    request: Option<&str>,
) -> Result<(String, String), String> {
    let book = expand_store_spec(spec)?;
    if book.instances.len() == 1 {
        let i = &book.instances[0];
        return Ok((i.name.clone(), i.uri.clone()));
    }
    if let Some(req) = request {
        let i = book.by_name(req).ok_or_else(|| {
            format!(
                "--pg-instance '{req}' is not an instance of {} (instances: {})",
                book.origin,
                book.names()
            )
        })?;
        // The operator NAMED the instance, so this wins over any stale row:
        // re-creating a view with an explicit home is the documented move.
        write_placement(&book, view, &i.name, None, true)?;
        return Ok((i.name.clone(), i.uri.clone()));
    }
    let counts = placement_counts(&book)?;
    let pick = book
        .instances
        .iter()
        .enumerate()
        .min_by_key(|(idx, i)| (counts.get(&i.name).copied().unwrap_or(0), *idx))
        .expect("book is non-empty")
        .1;
    write_placement(&book, view, &pick.name, None, false)?;
    Ok((pick.name.clone(), pick.uri.clone()))
}

/// One instance as the console reports it. `uri` is the FULL connection
/// string, credentials included: `store.info` is Super-only and an operator
/// checking a registry needs the real value, not a mask. Logs and error
/// messages keep going through [`redact_uri`].
#[derive(Clone, Debug, PartialEq)]
pub struct InstanceSummary {
    pub name: String,
    pub uri: String,
    pub control: bool,
    /// `None` for a single-instance spec (nothing is placed) or when the
    /// control plane could not be read.
    pub placed_views: Option<i64>,
}

/// Read-only snapshot of the instance book plus the placement table.
#[derive(Clone, Debug)]
pub struct InstanceReport {
    pub instances: Vec<InstanceSummary>,
    /// view -> instance, exactly the rows `view create` wrote.
    pub placement: HashMap<String, String>,
    /// Whether this spec points at the server's OWN managed registry
    /// ([`managed_registry_path`]) — the console's instance CRUD is offered
    /// only then, never against an operator-owned `file:` registry.
    pub managed: bool,
    /// Why placement is empty, when reading it failed. Never swallowed: the
    /// console shows this sentence instead of pretending nothing is placed.
    pub error: Option<String>,
}

/// Report the store's instances and their placement map for `store.info`.
///
/// Single-instance specs pay ZERO queries: routing is the identity and there
/// is no placement to read. Multi-instance specs open one connection to the
/// control instance; a missing table means "nothing placed yet", while an
/// unreachable control plane is returned as `error` with the instance list
/// intact, so the console can still render the page and say what is wrong.
///
/// This never writes, never creates the placement table and never mutates a
/// placement row — unlike [`resolve_view_home`], which may bootstrap one.
pub fn instance_report(spec: &str) -> Result<InstanceReport, String> {
    let book = expand_store_spec(spec)?;
    let mut instances: Vec<InstanceSummary> = book
        .instances
        .iter()
        .enumerate()
        .map(|(i, inst)| InstanceSummary {
            name: inst.name.clone(),
            uri: inst.uri.clone(),
            control: i == 0,
            placed_views: None,
        })
        .collect();
    if book.instances.len() == 1 {
        return Ok(InstanceReport {
            instances,
            placement: HashMap::new(),
            managed: false,
            error: None,
        });
    }
    let ctl = book.control();
    let read = (|| -> Result<Vec<(String, String)>, String> {
        let mut c = Client::connect(&ctl.uri, NoTls)
            .map_err(|e| format!("cannot reach the control instance {} ({e})", ctl.name))?;
        match c.query(
            &format!("SELECT view, instance FROM {PG_PLACEMENT_TABLE}"),
            &[],
        ) {
            Ok(rows) => Ok(rows
                .iter()
                .map(|r| (r.get::<_, String>(0), r.get::<_, String>(1)))
                .collect()),
            // No table yet = nothing placed anywhere.
            Err(e) if is_undefined_table(&e) => Ok(Vec::new()),
            Err(e) => Err(format!("postgres read {PG_PLACEMENT_TABLE}: {e}")),
        }
    })();
    match read {
        Ok(rows) => {
            let mut placement = HashMap::with_capacity(rows.len());
            let mut counts: HashMap<String, i64> = HashMap::new();
            for (view, instance) in rows {
                *counts.entry(instance.clone()).or_insert(0) += 1;
                placement.insert(view, instance);
            }
            for inst in &mut instances {
                inst.placed_views = Some(counts.get(&inst.name).copied().unwrap_or(0));
            }
            Ok(InstanceReport {
                instances,
                placement,
                managed: false,
                error: None,
            })
        }
        Err(e) => Ok(InstanceReport {
            instances,
            placement: HashMap::new(),
            managed: false,
            error: Some(e),
        }),
    }
}

/// Placed-view count per instance name, for least-loaded placement.
fn placement_counts(book: &PgBook) -> Result<HashMap<String, i64>, String> {
    let ctl = book.control();
    let mut c = Client::connect(&ctl.uri, NoTls)
        .map_err(|e| format!("postgres connect {}: {e}", ctl.name))?;
    match c.query(
        &format!("SELECT instance, COUNT(*) FROM {PG_PLACEMENT_TABLE} GROUP BY instance"),
        &[],
    ) {
        Ok(rows) => Ok(rows
            .iter()
            .map(|r| (r.get::<_, String>(0), r.get::<_, i64>(1)))
            .collect()),
        // No table yet = nothing placed anywhere.
        Err(e) if is_undefined_table(&e) => Ok(Default::default()),
        Err(e) => Err(format!("postgres read {PG_PLACEMENT_TABLE}: {e}")),
    }
}

/// Drop the placement row of a removed view (best effort, called by
/// [`PgEngine::remove_view`]): the name should stop counting against its old
/// instance's balance. The tree is already gone at this point, so an
/// unreachable control plane only skews future balancing — never an error.
fn forget_view_placement(spec: &str, view: &str) {
    let Ok(book) = expand_store_spec(spec) else {
        return;
    };
    if book.instances.len() <= 1 {
        return;
    }
    if let Ok(mut c) = Client::connect(&book.control().uri, NoTls) {
        let _ = c.execute(
            &format!("DELETE FROM {PG_PLACEMENT_TABLE} WHERE view = $1"),
            &[&view],
        );
    }
}

/// Record a home for a tree a fork is ABOUT to create, without the
/// least-loaded choice — the home is dictated by the tree it copies from, or
/// by the operator (`view fork --pg-instance`, which wins over a stale row
/// exactly like an explicit `view create --pg-instance`). Without `upsert`
/// `DO NOTHING` keeps a stale row: re-creating a name onto a different home
/// would orphan a schema that already lives on the old one.
fn place_with_home(spec: &str, view: &str, home: &str, upsert: bool) -> Result<(), String> {
    let book = expand_store_spec(spec)?;
    if book.instances.len() <= 1 {
        return Ok(());
    }
    if book.by_name(home).is_none() {
        return Err(format!(
            "home instance '{home}' is not an instance of {} (instances: {})",
            book.origin,
            book.names()
        ));
    }
    write_placement(&book, view, home, None, upsert)
}

/// One registry instance as the overview page shows it: its name, how many
/// views the placement table currently sends to it, and whether it is the
/// control plane (registry order decides that — first entry).
pub struct PgLedgerRow {
    pub name: String,
    pub views: usize,
    pub control: bool,
}

/// Per-instance view counts straight from the placement table — the same
/// ledger `place_new_view` balances against, so the console shows the rule's
/// own inputs rather than a second accounting that could drift. Two residual
/// buckets are reported apart, because they are different operator facts:
///
/// - `unplaced`: trees with NO placement row. These are the hash-routed set
///   (they predate the table, or live on a single-instance spec that
///   deliberately writes no rows). Computed as `all_views` minus the views that
///   have a row; forced to `0` for a single-instance book, where "no row" is
///   the normal state, not a legacy-hashing signal worth surfacing.
/// - `dangling`: rows that name an instance the registry no longer defines.
///   [`resolve_view_home`] REFUSES such a view (a routing error that fails the
///   mount), so it must never be shown as a benign hash-routed remainder — the
///   operator has to fix the registry or re-place the view.
///
/// A plain read — no DDL, no advisory lock: an unreadable table is no placement
/// yet, which is a wrong answer only in the sense that zero rows already is.
pub fn placement_ledger(
    spec: &str,
    all_views: &[String],
) -> Result<(Vec<PgLedgerRow>, usize, usize), String> {
    let book = expand_store_spec(spec)?;
    let mut counts: Vec<usize> = vec![0; book.instances.len()];
    let mut dangling = 0usize;
    let mut placed: std::collections::HashSet<String> = Default::default();
    let mut c = Client::connect(&book.control().uri, NoTls)
        .map_err(|e| format!("postgres connect {}: {e}", book.control().name))?;
    let rows = c
        .query(
            &format!("SELECT view, instance FROM {PG_PLACEMENT_TABLE}"),
            &[],
        )
        .map_err(|e| format!("postgres read {PG_PLACEMENT_TABLE}: {e}"))?;
    let control_name = book.control().name.to_string();
    for r in rows {
        let view: String = r.get(0);
        let instance: String = r.get(1);
        placed.insert(view);
        match book.instances.iter().position(|i| i.name == instance) {
            Some(k) => counts[k] += 1,
            // A row naming a retired registry entry: nothing in TODAY'S book
            // routes there, and resolve refuses the view — a dangling error,
            // not an unplaced hash-routed tree.
            None => dangling += 1,
        }
    }
    let unplaced = if book.instances.len() > 1 {
        all_views.iter().filter(|v| !placed.contains(*v)).count()
    } else {
        0
    };
    Ok((
        book.instances
            .iter()
            .enumerate()
            .map(|(k, i)| PgLedgerRow {
                name: i.name.clone(),
                views: counts[k],
                control: i.name == control_name,
            })
            .collect(),
        unplaced,
        dangling,
    ))
}

/// Route a store specification that may name several PostgreSQL instances
/// (an inline `uri,uri,...` list or a `file:` registry) to the one that owns
/// `view`.
///
/// This is the pure-FALLBACK half of view routing: each view's
/// `grovefs_v_<hex>` schema lives on exactly one instance, chosen by a stable
/// hash of the view name, so unplaced views keep agreeing across `view create`,
/// every `meta-server` and cross-view work (graft/export/rm by name) without a
/// registry. A single URI is returned verbatim, so nothing changes for a
/// one-instance deployment. Production opens go through [`resolve_view_uri`],
/// which consults a placement row first and falls back to THIS mapping for
/// views that predate the table.
///
/// Boundaries (deliberate, see USAGE): the control plane (`grovefs_control`:
/// keys, view definitions, audit) stays on the FIRST instance —
/// [`control_store`]; changing the instance list re-maps unplaced views (the
/// mapping is a pure function of the names), so re-sharding them is a data
/// move, not a flag flip.
pub fn route_store(store: &str, view: &str) -> String {
    let uris = store_instances(store);
    if uris.len() <= 1 {
        return uris.first().copied().unwrap_or(store.trim()).to_string();
    }
    uris[(view_hash(view) % uris.len() as u64) as usize].to_string()
}

/// FNV-1a over the raw view name: stable across processes and rebuilds, and
/// independent of how many views exist. Shared by [`route_store`] and the
/// hash-fallback arm of [`resolve_view_home`] so both arms of view routing
/// stay one pure function.
fn view_hash(view: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in view.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// The distinct PostgreSQL instances a store spec names, in the order given.
/// A single URI yields a one-element list, so callers need no special case.
pub fn store_instances(store: &str) -> Vec<&str> {
    store
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

/// Resolve a store spec for an operation that reads/writes SEVERAL trees inside
/// one transaction (fork: base+target, graft: source+destination). Such a pair
/// must live on ONE instance — a `postgres://` connection cannot span two
/// databases — so this returns the routed instance when every name agrees and
/// refuses with a readable error when they do not.
pub fn route_multi(store: &str, views: &[&str]) -> Result<String, String> {
    let mut picked: Option<String> = None;
    let mut split: Vec<String> = Vec::new();
    for v in views {
        let uri = resolve_view_uri(store, v)?;
        match &picked {
            None => picked = Some(uri),
            Some(p) if p == &uri => {}
            Some(p) => split.push(format!("'{}' -> {}, '{}' -> {}", views[0], p, v, uri)),
        }
    }
    match (picked, split.is_empty()) {
        (Some(uri), true) => Ok(uri),
        _ => Err(format!(
            "these trees route to different PostgreSQL instances ({}); a fork/graft copies between schemas of ONE database, so both views must live on the same instance — place them there (view create --pg-instance), or use a single-instance store for this pair",
            split.join("; ")
        )),
    }
}

/// The instance that holds the shared control schema of a (possibly sharded)
/// store spec. Pinned to the first URI: the control plane is ONE authoritative
/// record shared by every instance (exactly as in a single-instance setup).
/// `file:` specs expand to their registry first, so a pool opened with the
/// spec binds to the registry's FIRST entry.
pub fn control_store(store: &str) -> Result<String, String> {
    Ok(expand_store_spec(store)?.control().uri.clone())
}

/// One row of the `node` table before nlink/size are computed (the `finalize`
/// step). Mirrors the SQLite engine's private RawNode.
struct RawNode {
    id: i64,
    parent_id: Option<i64>,
    name: String,
    is_dir: i64,
    data_ref: Option<String>,
    link_target: Option<String>,
    mode: i64,
    uid: i64,
    gid: i64,
    mtime: i64,
    atime: i64,
    ctime: i64,
    ino: i64,
}

const COLS: &str =
    "id, parent_id, name, is_dir, data_ref, link_target, mode, uid, gid, mtime, atime, ctime, ino";

/// Shared cross-view holder ledger, living in its own schema so all views book
/// one set of counts (see `ensure_schema`). Mirrors SQLite's `<meta>/refs.db`.
const PG_REFS_SCHEMA: &str = "grovefs_refs";
const PG_REFS_TABLE: &str = "grovefs_refs.holders";

/// One node row of a PG tree being read for a graft. Same shape as the file
/// arm's private `GraftRow` (see `meta::engine`), because a graft copies NAMES
/// between trees and must give the destination the same metadata a SQLite graft
/// would.
struct GraftPgRow {
    id: i64,
    parent_id: Option<i64>,
    name: String,
    is_dir: i64,
    data_ref: Option<String>,
    link_target: Option<String>,
    mode: i64,
    uid: i64,
    gid: i64,
    mtime: i64,
    atime: i64,
    ctime: i64,
    ino: i64,
}

/// Mutable state of one graft transaction: the id/ino allocator, the merge
/// rule, the running totals, the blobs to book and the source-ino ->
/// destination-ino map that keeps hard links hard links.
struct GraftCtx {
    next: i64,
    skip_existing: bool,
    stats: crate::meta::GraftStats,
    blobs: std::collections::HashSet<String>,
    inos: HashMap<i64, i64>,
}

fn parse_node(r: &postgres::Row) -> RawNode {
    RawNode {
        id: r.get(0),
        parent_id: r.get(1),
        name: r.get(2),
        is_dir: r.get(3),
        data_ref: r.get(4),
        link_target: r.get(5),
        mode: r.get(6),
        uid: r.get(7),
        gid: r.get(8),
        mtime: r.get(9),
        atime: r.get(10),
        ctime: r.get(11),
        ino: r.get::<_, Option<i64>>(12).unwrap_or(0),
    }
}

/// Upper bound on the statements one read connection keeps prepared. A view's
/// read surface is a handful of texts (`lookup` by `(parent,name)`, `getattr` by
/// `ino`, the two READDIR pages, the lock probe, the epoch read); the spare room
/// absorbs the `LIMIT/OFFSET` variant a seekdir miss builds. Bounded on purpose:
/// a pathological caller must not turn server-side statement memory into a leak.
const STMT_CACHE_CAP: usize = 16;

/// Upper bound on the statements one writer connection keeps prepared. A view's
/// write surface is larger than its read surface (insert/lookup-by-name/delete/
/// set-ino/the four setattr variants/rename/lock ops/three ledger texts), so the
/// cap is double; overflowing it only means the extra text keeps being parsed
/// per op, never an error.
const WRITE_STMT_CACHE_CAP: usize = 32;

/// How many IDLE sessions a view keeps to its ledger instance when that ledger
/// is another database (`PgEngine::ledger_uri`). Bookings run on the write
/// path — one per blob a fork names — and a fresh `Client::connect` per key
/// paid a TCP+auth round trip inside every such write. The cap bounds only the
/// idle set: a burst above it opens and closes what it needs, the same
/// trade-off the read/write pools make. Not a process knob: the pool is an
/// implementation detail of the cross-instance fork, not a tuning surface.
const LEDGER_POOL_MAX: usize = 4;

/// A pooled read connection plus the statements it has already parsed.
///
/// [`Client::query`] sends an *unnamed* statement on every call, so PG re-parses
/// and re-plans the same SQL text on every `lookup`/`getattr`/`readdir`. Those
/// texts are stable for the life of a view (only the schema-qualified table name
/// varies), and a prepared statement is session-scoped, which is why the cache
/// lives on the connection rather than on the engine: each pooled connection
/// pays the parse once for its own session and then reuses it.
struct ReadConn {
    client: Client,
    stmts: HashMap<String, Statement>,
    /// When this connection went back into the pool (ms since epoch). The idle
    /// reaper sheds above-floor connections by least-recently-used order, and a
    /// reaped connection loses its prepared statements with it — which is why
    /// the floor is never reaped.
    idle_at: u64,
}

impl ReadConn {
    fn new(client: Client) -> Self {
        Self {
            client,
            stmts: HashMap::new(),
            idle_at: now_ms(),
        }
    }

    /// Same contract as [`Client::query`], but served from a cached prepared
    /// statement. A failed `prepare` propagates whatever the parse error was —
    /// callers already treat a query error as "empty result, degrade quietly".
    fn query(
        &mut self,
        sql: &str,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<Row>, postgres::Error> {
        if let Some(st) = self.stmts.get(sql) {
            let st = st.clone();
            return self.client.query(&st, params);
        }
        let st = self.client.prepare(sql)?;
        if self.stmts.len() < STMT_CACHE_CAP {
            self.stmts.insert(sql.to_string(), st.clone());
        }
        self.client.query(&st, params)
    }
}

/// A pooled writer connection plus the statements it has already parsed.
///
/// [`postgres::Transaction`]'s `query(&str)`/`execute(&str)` send an *unnamed*
/// statement, so the server re-parses and re-plans the same write text on every
/// op. Those parses are not free under SERIALIZABLE: a single-writer insert
/// loop measured 577us/op unnamed vs 316us/op prepared on this box (-45%), and
/// 8 concurrent writers went 8.3k -> 9.6k ops/s (+15%). The texts are stable for
/// the life of a view and a prepared statement is session-scoped, so each
/// pooled connection carries its own cache, exactly like [`ReadConn`] does for
/// the read surface.
struct WriteConn {
    client: Client,
    stmts: HashMap<String, Statement>,
    /// See [`ReadConn::idle_at`] — same least-recently-used reaping, and the
    /// same reason the writer floor must not be reaped casually.
    idle_at: u64,
}

impl WriteConn {
    fn new(client: Client) -> Self {
        Self {
            client,
            stmts: HashMap::new(),
            idle_at: now_ms(),
        }
    }
}

impl Deref for WriteConn {
    type Target = Client;
    fn deref(&self) -> &Client {
        &self.client
    }
}

impl DerefMut for WriteConn {
    fn deref_mut(&mut self) -> &mut Client {
        &mut self.client
    }
}

/// A write transaction plus the connection's statement cache.
///
/// The inherent `query`/`execute` shadow the ones a `Transaction` provides via
/// [`Deref`], so a body written as `tx.execute("...", &[..])` transparently
/// goes through the cached statement — no call site has to opt in. A cache miss
/// prepares on first use (a prepared statement survives both COMMIT and
/// ROLLBACK, verified against the server) and keeps it for the session.
struct WriteTx<'a, 'c> {
    tx: &'a mut postgres::Transaction<'c>,
    stmts: &'a mut HashMap<String, Statement>,
}

impl WriteTx<'_, '_> {
    fn query(
        &mut self,
        sql: &str,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<Row>, postgres::Error> {
        let st = self.stmt(sql)?;
        match self.tx.query(&st, params) {
            // DDL between prepare and execute (a view tree rebuilt by
            // import/graft) or a server-side DEALLOCATE invalidates the cached
            // plan; evict and let the server parse the text once more rather
            // than turning a legitimate op into a hard error.
            Err(e) if Self::stale_statement(&e) => {
                self.stmts.remove(sql);
                self.tx.query(sql, params)
            }
            other => other,
        }
    }

    fn execute(
        &mut self,
        sql: &str,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<u64, postgres::Error> {
        let st = self.stmt(sql)?;
        match self.tx.execute(&st, params) {
            Err(e) if Self::stale_statement(&e) => {
                self.stmts.remove(sql);
                self.tx.execute(sql, params)
            }
            other => other,
        }
    }

    fn stmt(&mut self, sql: &str) -> Result<Statement, postgres::Error> {
        if let Some(st) = self.stmts.get(sql) {
            return Ok(st.clone());
        }
        let st = self.tx.prepare(sql)?;
        if self.stmts.len() < WRITE_STMT_CACHE_CAP {
            self.stmts.insert(sql.to_string(), st.clone());
        }
        Ok(st)
    }

    /// `0A000` = cached plan must not change result type, `26000` = prepared
    /// statement no longer exists. Both mean "the cached copy is stale", never
    /// "the op failed", so they are the only errors worth a re-parse.
    fn stale_statement(e: &postgres::Error) -> bool {
        matches!(
            e.code(),
            Some(&postgres::error::SqlState::FEATURE_NOT_SUPPORTED)
                | Some(&postgres::error::SqlState::INVALID_SQL_STATEMENT_NAME)
        )
    }
}

// Inherent `query`/`execute` shadow the `Transaction` ones, but the ledger and
// count helpers further down take a transaction-like argument; deref lets them
// keep accepting a bare `Transaction` (the cold graft/import path) while the
// hot path hands them a [`WriteTx`] and keeps the cache.
impl<'a, 'c> Deref for WriteTx<'a, 'c> {
    type Target = postgres::Transaction<'c>;
    fn deref(&self) -> &Self::Target {
        self.tx
    }
}

impl DerefMut for WriteTx<'_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.tx
    }
}

/// The statement-execution surface the ledger/count helpers are written
/// against: [`WriteTx`] serves it from the connection's statement cache, a bare
/// transaction lets the server parse each time (cold paths only).
trait TxSql {
    fn tq(
        &mut self,
        sql: &str,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<Row>, postgres::Error>;
    fn te(&mut self, sql: &str, params: &[&(dyn ToSql + Sync)]) -> Result<u64, postgres::Error>;
}

impl TxSql for WriteTx<'_, '_> {
    fn tq(
        &mut self,
        sql: &str,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<Row>, postgres::Error> {
        self.query(sql, params)
    }
    fn te(&mut self, sql: &str, params: &[&(dyn ToSql + Sync)]) -> Result<u64, postgres::Error> {
        self.execute(sql, params)
    }
}

impl TxSql for postgres::Transaction<'_> {
    fn tq(
        &mut self,
        sql: &str,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<Row>, postgres::Error> {
        self.query(sql, params)
    }
    fn te(&mut self, sql: &str, params: &[&(dyn ToSql + Sync)]) -> Result<u64, postgres::Error> {
        self.execute(sql, params)
    }
}

// The write-side helpers ([`PgEngine::finalize`] / [`PgEngine::finalize_batch`])
// take `&mut Client` and run on both paths; these impls let a read closure hand
// its `ReadConn` straight to them instead of duplicating the SQL.
impl Deref for ReadConn {
    type Target = Client;
    fn deref(&self) -> &Client {
        &self.client
    }
}

impl DerefMut for ReadConn {
    fn deref_mut(&mut self) -> &mut Client {
        &mut self.client
    }
}

/// A [`MetaProvider`] backed by PostgreSQL, with **per-op SERIALIZABLE
/// transactions** checked out from a bounded writer pool. Two writers on
/// disjoint `(parent_id, name)` rows never block each other; two writers whose
/// reads/writes overlap get an SSI abort on one side and transparently retry
/// (see [`PgEngine::with_serial_retry`]). This is the professional scalable-
/// metadata route pioneered by HopsFS (Sharma et al., FAST'18) and made
/// practical here by delegating the transactional substrate to PostgreSQL's
/// own SSI (Ports & O'Neil, OSDI'12).
///
/// The SQLite [`crate::meta::MetaEngine`] keeps its single-writer mutex
/// unchanged: a `meta-server` running without `--meta-store` still serialises all
/// writes for its one view's `.db`, so this change is strictly opt-in and
/// never regress the embedded path.
pub struct PgEngine {
    view: String,
    schema: String,
    /// Kept so we can transparently re-establish a connection after a
    /// server-side close / network blip; without this the view becomes
    /// permanently unusable until the meta-server process restarts.
    conn_uri: String,
    /// The instance whose ledger books this view's holds when it is NOT the
    /// one holding the tree: a fork placed on a shard books with its BASE
    /// (see [`ledger_home`]), so the base's deletes see the fork's names before
    /// freeing a byte. `None` — the default — books in this connection's own
    /// database, inside the same transaction as the tree write.
    ledger_uri: Option<String>,
    /// Idle sessions to `ledger_uri`'s database, handed out by
    /// [`Self::ledger_conn`]. Empty for a view that books in its own
    /// transaction, which is every view but a fork placed off its base's
    /// instance.
    ledger_pool: parking_lot::Mutex<Vec<Client>>,
    /// Pool of writer connections, each carrying
    /// `default_transaction_isolation = 'serializable'` at the session level and
    /// its own prepared-statement cache. A [`Self::checkout_writer`] hands one
    /// to the calling thread; every mutation runs its per-op `Transaction` on
    /// that borrowed connection, so concurrent mutators on disjoint rows
    /// genuinely run in parallel PG backends. Bounded so a busy meta-server does
    /// not exhaust `max_connections`.
    write_pool: parking_lot::Mutex<Vec<WriteConn>>,
    /// Pooled read connections so concurrent metadata reads (lookup/getattr/
    /// readdir) fan out at READ COMMITTED (cheaper — no SSI predicate locks)
    /// instead of queueing behind an SSI writer. A fresh PostgreSQL backend
    /// started by `Client::connect` sees committed writes in its own read
    /// transaction, so read-your-writes holds.
    read_pool: parking_lot::Mutex<Vec<ReadConn>>,
    /// Keyset cursors for sequential READDIR paging, mirroring the SQLite
    /// engine: `(parent, checkpoint offset)` -> the name of the row before it.
    /// Cleared by any name mutation; a miss falls back to `LIMIT/OFFSET`.
    cursors: parking_lot::Mutex<HashMap<(i64, usize), String>>,
    /// Writer/reader lane bounds in force for THIS view: seeded from the
    /// process-wide profile at open, then possibly replaced by the view's own
    /// `ctrl` rows in [`Self::apply_pool_overrides`] (see
    /// [`PgEngine::ensure_schema`]). Atomics because the pool checkout paths
    /// read them and the override/sweeper paths write them.
    ///
    /// The warm value is what `open()` pre-fills and what the idle reaper
    /// never goes below; the max is what `requeue_*` will retain. Equal values
    /// reproduce the pre-split behavior exactly.
    w_warm: std::sync::atomic::AtomicUsize,
    w_max: std::sync::atomic::AtomicUsize,
    r_warm: std::sync::atomic::AtomicUsize,
    r_max: std::sync::atomic::AtomicUsize,
    /// Idle window for THIS view's reaper (ms); `0` never reaps.
    pool_idle_ms: std::sync::atomic::AtomicU64,
}

/// What a whole-base-view teardown found and did (see [`PgEngine::remove_view`]).
#[derive(Debug)]
pub struct PgPurgeReport {
    /// Node rows the tree held, the root included.
    pub entries: u64,
    /// Data refs whose holder count reached zero: no surviving view names those
    /// bytes, so the caller may free them through its data root.
    pub unbooked: usize,
    /// The same refs by name, so a caller that owns a data root can act on
    /// them instead of only reporting a number.
    pub unbooked_refs: Vec<String>,
    /// Data refs another view still names — decremented by one, kept.
    pub still_held: usize,
}

/// What a ledger recount found and corrected (see [`rebuild_ledger`]).
#[derive(Debug)]
pub struct PgLedgerReport {
    /// How many `grovefs_v_*` trees were actually read.
    pub trees: usize,
    /// Distinct content keys those trees name.
    pub refs: usize,
    /// Holder units the recount booked (one per tree per key).
    pub holders: i64,
    /// Ledger rows whose count was wrong and has been rewritten.
    pub rows_fixed: usize,
    /// Ledger rows no surviving tree names (booked for bytes nobody owns).
    pub rows_deleted: usize,
}

/// Ceiling on those cursors (one checkpoint per [`READDIR_CURSOR_STRIDE`] rows
/// per open directory).
const READDIR_CURSOR_CAP: usize = 65_536;
/// Checkpoint granularity: the kernel resumes wherever its reply buffer filled,
/// which rarely lands on our own page boundary (see the SQLite engine).
const READDIR_CURSOR_STRIDE: usize = 32;

/// Default WARM floor of the writer lane: connections pre-filled at engine open
/// and never reaped. Bounded by `max_connections` on the server (default 100);
/// a small per-view pool keeps total backend pressure predictable when the
/// meta-server hosts many views.
const PG_WRITE_POOL_SIZE: usize = 8;

/// Default WARM floor of the reader lane, matching the SQLite engine's
/// [`crate::meta::READ_POOL_SIZE`].
const PG_READ_POOL_SIZE: usize = 4;

/// Default idle window before a burst connection ABOVE the warm floor is
/// reaped. Inert until an operator raises a retain ceiling above its floor
/// (`GROVEFS_PG_*_POOL_MAX`), because a lane with `max == warm` can never hold
/// an above-floor connection to reap. 60s sits in the 30–60s band picked to
/// keep a reaped writer from immediately paying dial + `tune_writer` PRAGMA +
/// prepared re-parse again — measured 577us vs 316us per write tx.
const PG_POOL_IDLE_SECS: u64 = 60;

/// Upper bound on any lane size, floor or ceiling (as the single knobs had).
const POOL_LANE_CAP: usize = 64;

/// One pool lane's bounds: a WARM floor pre-filled at engine open and always
/// kept, plus a retain MAX that burst-dialed connections may occupy.
///
/// `warm == max` is the historical single-knob shape: `open()` pre-filled
/// `warm` connections, `checkout_*` dialled beyond that on demand, and
/// `requeue_*` DROPPED anything above `warm` on return. Steady-state cost was
/// therefore `warm` no matter what real concurrency looked like — an idle view
/// still held 8 writers — while a create burst paid connect + PRAGMA + re-parse
/// per extra op. With `max > warm` the burst is RETAINED (up to `max`) and the
/// idle reaper ([`PgEngine::shrink_pools`], driven by the server's engine
/// sweeper) sheds it back to `warm`. That is what makes the connection floor
/// track actual metadata concurrency while a create-heavy spell keeps its
/// writers warm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaneBounds {
    pub warm: usize,
    pub max: usize,
}

impl LaneBounds {
    /// Normalise an operator-supplied pair: clamp both to [`POOL_LANE_CAP`],
    /// enforce `max >= warm` (a ceiling under the floor is meaningless — the
    /// floor is always retained), and read `max == 0` as "no ceiling
    /// configured", i.e. ceiling = floor.
    fn resolve(warm: usize, max: usize) -> Self {
        let warm = warm.min(POOL_LANE_CAP);
        let max = max.min(POOL_LANE_CAP);
        Self {
            warm,
            max: if max == 0 || max < warm { warm } else { max },
        }
    }
}

/// Process-wide pool bounds: CLI flag, else env, else default. Each lane sits
/// in its own atomic so a pool checkout never takes a lock; `usize::MAX` means
/// "unresolved", resolved from env on first read exactly as the single knobs
/// did before this split.
struct PoolProfile {
    write: LaneBounds,
    read: LaneBounds,
    idle_ms: u64,
}

static P_WARM_W: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);
static P_MAX_W: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);
static P_WARM_R: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);
static P_MAX_R: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);
static P_IDLE_SECS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);

/// Read one resolved atomic, resolving it from `env` (capped) on first use.
fn slot_val(slot: &std::sync::atomic::AtomicUsize, env: &str, def: usize) -> usize {
    let cur = slot.load(std::sync::atomic::Ordering::Relaxed);
    if cur != usize::MAX {
        return cur;
    }
    let v = std::env::var(env)
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .map(|n| n.min(POOL_LANE_CAP))
        .unwrap_or(def);
    slot.store(v, std::sync::atomic::Ordering::Relaxed);
    v
}

/// Read one resolved SECONDS atomic, resolving it from `env` on first use. The
/// unit is deliberately part of the name: every knob spelled `*_SECS` (CLI flag
/// and env var alike) is stored here as seconds and converted at the use site,
/// so a value can never be scaled twice on its way to a duration.
fn slot_secs(slot: &std::sync::atomic::AtomicU64, env: &str, def: u64) -> u64 {
    let cur = slot.load(std::sync::atomic::Ordering::Relaxed);
    if cur != u64::MAX {
        return cur;
    }
    let v = std::env::var(env)
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(def);
    slot.store(v, std::sync::atomic::Ordering::Relaxed);
    v
}

/// The process-wide bounds every engine inherits at open; a view may then
/// override them in its own `ctrl` table (see [`PgEngine::apply_pool_overrides`]).
fn pool_profile() -> PoolProfile {
    let write = LaneBounds::resolve(
        slot_val(&P_WARM_W, "GROVEFS_PG_WRITE_POOL", PG_WRITE_POOL_SIZE),
        slot_val(&P_MAX_W, "GROVEFS_PG_WRITE_POOL_MAX", 0),
    );
    let read = LaneBounds::resolve(
        slot_val(&P_WARM_R, "GROVEFS_PG_READ_POOL", PG_READ_POOL_SIZE),
        slot_val(&P_MAX_R, "GROVEFS_PG_READ_POOL_MAX", 0),
    );
    let idle_secs = slot_secs(&P_IDLE_SECS, "GROVEFS_PG_POOL_IDLE_SECS", PG_POOL_IDLE_SECS);
    PoolProfile {
        write,
        read,
        idle_ms: idle_secs.saturating_mul(1000),
    }
}

/// Install process-wide pool bounds from the CLI (`meta-server --pg-write-pool`
/// and friends) so operators need no env vars: a flag wins over env, `None`
/// leaves that lane to env/default. `--pg-*-pool-max 0` means "same as the
/// floor", which is the historical shape.
///
/// Engines already open keep the bounds they were created with — their pooled
/// connections hold session-scoped prepared statements and mounted sessions pin
/// the engine — so this must run at startup, before the first view is served.
/// That is the same contract the env knobs already had, where the value was
/// cached on first read.
pub fn set_pool_profile(
    write_warm: Option<usize>,
    write_max: Option<usize>,
    read_warm: Option<usize>,
    read_max: Option<usize>,
    idle_secs: Option<u64>,
) {
    use std::sync::atomic::Ordering::Relaxed;
    let apply = |slot: &std::sync::atomic::AtomicUsize, v: Option<usize>, env: &str, def: usize| {
        match v {
            Some(v) => slot.store(v.min(POOL_LANE_CAP), Relaxed),
            // Force env resolution now so no later engine open can observe the
            // unresolved sentinel while an operator inspects the settings.
            None => {
                slot_val(slot, env, def);
            }
        }
    };
    apply(
        &P_WARM_W,
        write_warm,
        "GROVEFS_PG_WRITE_POOL",
        PG_WRITE_POOL_SIZE,
    );
    apply(&P_MAX_W, write_max, "GROVEFS_PG_WRITE_POOL_MAX", 0);
    apply(
        &P_WARM_R,
        read_warm,
        "GROVEFS_PG_READ_POOL",
        PG_READ_POOL_SIZE,
    );
    apply(&P_MAX_R, read_max, "GROVEFS_PG_READ_POOL_MAX", 0);
    match idle_secs {
        Some(s) => P_IDLE_SECS.store(s, Relaxed),
        None => {
            slot_secs(&P_IDLE_SECS, "GROVEFS_PG_POOL_IDLE_SECS", PG_POOL_IDLE_SECS);
        }
    }
}

/// The idle window after which an above-floor connection is reaped, in ms (the
/// knob is seconds, every consumer is a duration). Each engine keeps its own
/// copy; this module-level read is what tells the server's sweeper whether it
/// has any reaping to do at all, and how often to wake.
pub fn pool_idle_ms() -> u64 {
    slot_secs(&P_IDLE_SECS, "GROVEFS_PG_POOL_IDLE_SECS", PG_POOL_IDLE_SECS).saturating_mul(1000)
}

/// Current process-wide bounds, for the startup banner and `view pool`.
pub fn pool_profile_now() -> (LaneBounds, LaneBounds, u64) {
    let p = pool_profile();
    (p.write, p.read, p.idle_ms)
}

/// Milliseconds since the epoch. `now()` is seconds and the reap window is
/// deliberately finer than a second, so pools get their own clock.
fn now_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// The per-view override keys, held in the view's OWN `ctrl` table: the setting
/// then travels with the tree (a `view move` snapshot exports the schema, this
/// included) and costs the single-instance zero-query resolve path nothing.
pub const POOL_CTRL_KEYS: [&str; 5] = [
    "pg_write_warm",
    "pg_write_max",
    "pg_read_warm",
    "pg_read_max",
    "pg_pool_idle_secs",
];

/// A view's declared pool settings: `None` on a lane means it inherits the
/// process-wide bounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PgPoolSettings {
    pub write_warm: Option<usize>,
    pub write_max: Option<usize>,
    pub read_warm: Option<usize>,
    pub read_max: Option<usize>,
    pub idle_secs: Option<u64>,
}

/// Shed the least-recently-used tail of a pool lane down to `warm` once a
/// connection has sat idle for `ttl` ms, and report how many dropped.
///
/// Checkout is LIFO (`Vec::pop` takes the freshest return), so the entries that
/// have been idle longest sit at the FRONT — walking from the front is both the
/// cheapest least-recently-used order and the hysteresis that keeps a bursty
/// view from being shed mid-burst: the walk stops at the first connection still
/// inside the window rather than skipping ahead to an older one behind it.
/// Lane size is capped at [`POOL_LANE_CAP`], so the `remove(0)` shift is free
/// in any practical sense.
fn reap_lane<T>(
    p: &mut Vec<T>,
    warm: usize,
    ttl: u64,
    now: u64,
    stamp: impl Fn(&T) -> u64,
) -> usize {
    let mut gone = 0;
    while p.len() > warm {
        match p.first() {
            Some(c) if now.saturating_sub(stamp(c)) >= ttl => {
                p.remove(0);
                gone += 1;
            }
            _ => break,
        }
    }
    gone
}

/// Parse one `FLOOR[:MAX]` lane spec (`2:8`, or bare `2` for the historical
/// floor==ceiling shape). Shared by the CLI and the governance handler so both
/// speak one syntax.
pub fn parse_lane_spec(text: &str) -> Result<(usize, Option<usize>), String> {
    let (a, b) = match text.split_once(':') {
        Some((a, b)) => (a, Some(b)),
        None => (text, None),
    };
    let warm = a
        .parse::<usize>()
        .map_err(|_| format!("bad pool floor '{a}' (want a non-negative integer)"))?;
    let max = match b {
        Some(b) => Some(
            b.parse::<usize>()
                .map_err(|_| format!("bad pool ceiling '{b}' (want a non-negative integer)"))?,
        ),
        None => None,
    };
    if warm > POOL_LANE_CAP || max.is_some_and(|m| m > POOL_LANE_CAP) {
        return Err(format!("pool sizes are capped at {POOL_LANE_CAP}"));
    }
    if let Some(m) = max {
        if m < warm {
            return Err(format!(
                "ceiling {m} is below floor {warm} — the floor is always retained, raise the ceiling or drop it"
            ));
        }
    }
    Ok((warm, max))
}

/// Read a view's declared pool bounds straight from its own `ctrl` table — the
/// same rows an engine adopts at open ([`PgEngine::apply_pool_overrides`]).
/// All-`None` means the view inherits the process-wide bounds.
pub fn view_pool_get(spec: &str, view: &str) -> Result<PgPoolSettings, String> {
    let (_home, uri) = resolve_view_home(spec, view)?;
    let schema = schema_for(view)
        .ok_or_else(|| format!("view name '{view}' incompatible with PG schema naming"))?;
    let mut c = Client::connect(&uri, NoTls).map_err(|e| format!("postgres connect: {e}"))?;
    read_pool_rows(&mut c, &schema)
}

/// Declare a view's pool bounds (`grovefs view pool`), or remove them all with
/// `inherit` so the view follows the process-wide settings again. Validation
/// runs against the RESULTING pair — a lone `--read 4:16` onto a view that
/// already declares `read_warm=32` is refused rather than silently
/// re-normalised, because a ceiling below the floor is an operator asking for
/// something the pool cannot do.
///
/// Takes effect on the view's NEXT engine open (mounted sessions pin the
/// engine, and its connections hold session-scoped prepared statements); a
/// raised floor is topped up at that open, a lowered one drains through the
/// idle reaper.
pub fn view_pool_set(
    spec: &str,
    view: &str,
    want: PgPoolSettings,
    inherit: bool,
) -> Result<PgPoolSettings, String> {
    let (_home, uri) = resolve_view_home(spec, view)?;
    let schema = schema_for(view)
        .ok_or_else(|| format!("view name '{view}' incompatible with PG schema naming"))?;
    let mut c = Client::connect(&uri, NoTls).map_err(|e| format!("postgres connect: {e}"))?;
    let mut cur = read_pool_rows(&mut c, &schema)?;
    if inherit {
        c.execute(
            &format!(
                "DELETE FROM {}.ctrl WHERE k = ANY($1)",
                quoted_schema(&schema)
            ),
            &[&POOL_CTRL_KEYS
                .iter()
                .map(|k| k.to_string())
                .collect::<Vec<_>>()],
        )
        .map_err(|e| format!("postgres pool inherit: {e}"))?;
        return Ok(PgPoolSettings::default());
    }
    // Merge, then validate the resulting lanes.
    cur.write_warm = want.write_warm.or(cur.write_warm);
    cur.write_max = want.write_max.or(cur.write_max);
    cur.read_warm = want.read_warm.or(cur.read_warm);
    cur.read_max = want.read_max.or(cur.read_max);
    cur.idle_secs = want.idle_secs.or(cur.idle_secs);
    for (lane, warm, max) in [
        ("write", cur.write_warm, cur.write_max),
        ("read", cur.read_warm, cur.read_max),
    ] {
        if let (Some(w), Some(m)) = (warm, max) {
            if m < w {
                return Err(format!(
                    "{lane} ceiling {m} is below {lane} floor {w} — the floor is always retained; raise the ceiling, lower the floor, or set the lane with FLOOR:MAX in one go"
                ));
            }
        }
    }
    let ctrl = format!("{}.ctrl", quoted_schema(&schema));
    let mut written = 0usize;
    for (k, v) in [
        ("pg_write_warm", cur.write_warm.map(|v| v as i64)),
        ("pg_write_max", cur.write_max.map(|v| v as i64)),
        ("pg_read_warm", cur.read_warm.map(|v| v as i64)),
        ("pg_read_max", cur.read_max.map(|v| v as i64)),
        ("pg_pool_idle_secs", cur.idle_secs.map(|v| v as i64)),
    ] {
        let Some(v) = v else { continue };
        c.execute(
            &format!(
                "INSERT INTO {ctrl} (k,v) VALUES ($1,$2) ON CONFLICT(k) DO UPDATE SET v=EXCLUDED.v"
            ),
            &[&k.to_string(), &v],
        )
        .map_err(|e| format!("postgres pool set {k}: {e}"))?;
        written += 1;
    }
    if written == 0 {
        return Err(format!(
            "nothing to record for view '{view}' — pass --write FLOOR[:MAX], --read FLOOR[:MAX], --idle-secs N, or --inherit"
        ));
    }
    // The placement the view already has is untouched; only the bounds moved.
    read_pool_rows(&mut c, &schema)
}

/// The declared rows of one view's `ctrl` table, as settings. Refuses plainly
/// when the view has no tree here — a tuning command must never CREATE one as
/// a side effect (that would let a typo'd view name mint a schema).
fn read_pool_rows(c: &mut Client, schema: &str) -> Result<PgPoolSettings, String> {
    let tables: bool = c
        .query(
            "SELECT 1 FROM information_schema.tables WHERE table_schema = $1 AND table_name = 'ctrl'",
            &[&schema],
        )
        .map_err(|e| format!("postgres {e}"))?
        .into_iter()
        .next()
        .is_some();
    if !tables {
        return Err(format!(
            "schema '{schema}' has no `ctrl` table — no metadata tree for this view in this store (`view list` shows what exists); `view pool` configures an existing view and never creates one"
        ));
    }
    let keys: Vec<String> = POOL_CTRL_KEYS.iter().map(|k| k.to_string()).collect();
    let rows = c
        .query(
            &format!(
                "SELECT k, v FROM {}.ctrl WHERE k = ANY($1)",
                quoted_schema(schema)
            ),
            &[&keys],
        )
        .map_err(|e| format!("postgres pool get: {e}"))?;
    let mut s = PgPoolSettings::default();
    for r in &rows {
        let k: String = r.get(0);
        let v = r.get::<_, i64>(1).max(0) as usize;
        match k.as_str() {
            "pg_write_warm" => s.write_warm = Some(v),
            "pg_write_max" => s.write_max = Some(v),
            "pg_read_warm" => s.read_warm = Some(v),
            "pg_read_max" => s.read_max = Some(v),
            "pg_pool_idle_secs" => s.idle_secs = Some(v as u64),
            _ => {}
        }
    }
    Ok(s)
}

/// Quote a schema name for use in SQL. Schema names from [`schema_for`] are
/// `[0-9a-f]`-only and need no quoting, but the `ctrl` lookups above are read
/// by operators from a REPL-like CLI path, and quoting keeps the text
/// uniformly safe rather than relying on the caller's input shape.
fn quoted_schema(schema: &str) -> String {
    format!("\"{schema}\"")
}

/// Upper bound on SSI retries per write op. Chosen so that a hot rename
/// contention across 8 writers still terminates within ~1 second while
/// allowing genuinely-conflicting schedules (usually 2–3 rounds suffice).
const SERIALIZATION_MAX_ATTEMPTS: u32 = 12;

/// Initial SSI-retry backoff, doubling up to [`SERIALIZATION_BACKOFF_MAX`].
/// Starting at 200us keeps uncontended retries sub-millisecond; the cap at
/// 25ms prevents the tail latency from blowing up under sustained contention.
const SERIALIZATION_BACKOFF_MIN: std::time::Duration = std::time::Duration::from_micros(200);
const SERIALIZATION_BACKOFF_MAX: std::time::Duration = std::time::Duration::from_millis(25);

/// Session-level pragma applied to every writer connection so PG's default
/// `BEGIN` (implicit or via `Client::transaction()`) opens under SSI.
const WRITER_ISOLATION_SQL: &str = "SET default_transaction_isolation = 'serializable'";

/// Opt-in per-session durability for writer connections:
/// `GROVEFS_PG_SYNC_COMMIT=off` makes each COMMIT return once the WAL record is
/// written, without waiting for the local flush. The visible effect is that the
/// per-op commit latency stops carrying a disk flush, which is the knob an
/// operator reaches for when metadata commits are the wall and a crash losing
/// the last few milliseconds of namespace operations is acceptable.
///
/// Default `on` — PostgreSQL's own default. This is a *durability* choice, not a
/// consistency one: SSI still serialises conflicting writers and no GroveFS
/// invariant changes. It does reach further than the local disk, though: with
/// `synchronous_standby_names` configured, `off` also stops waiting for a
/// standby's acknowledgement, so an RPO=0 deployment must leave it on. GroveFS's
/// own `--sync-repl` snapshot forwarding is unaffected (it predates the commit
/// and is mutually exclusive with the PG backend anyway).
fn pg_sync_commit_off() -> bool {
    static SLOT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(u8::MAX);
    let cur = SLOT.load(std::sync::atomic::Ordering::Relaxed);
    if cur != u8::MAX {
        return cur != 0;
    }
    let off = std::env::var("GROVEFS_PG_SYNC_COMMIT")
        .map(|v| {
            let v = v.trim().to_ascii_lowercase();
            v == "off" || v == "false" || v == "0" || v == "async"
        })
        .unwrap_or(false);
    SLOT.store(off as u8, std::sync::atomic::Ordering::Relaxed);
    off
}

/// Arm a freshly-connected writer session: SSI isolation, plus the optional
/// async-commit durability downgrade. `false` means the session could not be
/// configured, so the pool drops it rather than handing out a connection that
/// silently runs under the wrong isolation.
fn tune_writer(c: &mut Client) -> bool {
    if c.batch_execute(WRITER_ISOLATION_SQL).is_err() {
        return false;
    }
    if pg_sync_commit_off() && c.batch_execute("SET synchronous_commit = off").is_err() {
        return false;
    }
    true
}

impl PgEngine {
    /// Connect to a PostgreSQL server (from a `postgres://user:pw@host/db`
    /// URI, a `uri,uri,...` sharding spec, or a `file:` instance registry),
    /// ensure this view's schema exists (idempotent), and seed the root row
    /// (id=1). The RESOLVED instance URI is passed through verbatim to
    /// [`postgres::Client`].
    ///
    /// `readonly` is accepted for API parity with the SQLite engine but has no
    /// effect on the PG path (GroveFS-native HA is disabled on PG, so a
    /// "standby reads only" mode is meaningless here).
    pub fn open(conn_uri: &str, view: &str, _readonly: bool) -> std::io::Result<Self> {
        let store_spec = conn_uri;
        // A sharded spec routes this view's tree to ONE instance — by its
        // recorded placement, or by the name hash for views that predate the
        // table (see [`resolve_view_uri`]).
        let conn_uri = resolve_view_uri(conn_uri, view).map_err(std::io::Error::other)?;
        // Asked of the ORIGINAL spec (a resolved URI names one instance and
        // so books its own ledger): is this a fork whose holds belong to the
        // base's instance instead?
        let ledger_uri = ledger_home(store_spec, view).map_err(std::io::Error::other)?
            .map(|(_, uri)| uri);
        let schema = schema_for(view).ok_or_else(|| {
            std::io::Error::other(format!(
                "view name '{view}' incompatible with PG schema naming (empty, or longer than 25 bytes)"
            ))
        })?;
        let prof = pool_profile();
        // One tuned writer before anything else. The schema DDL needs a session
        // anyway, and reading the view's own bounds from it BEFORE the prefill
        // is what lets a view sit at a floor BELOW the process default without
        // first dialing the process default and then reaping it — with a
        // 10k-view server that difference is the whole feature. A failure here
        // is not fatal: `ensure_schema` below reconnects through the normal
        // checkout path, so a real outage still surfaces as the mapped
        // io_error the caller expects.
        let boot = match Client::connect(&conn_uri, NoTls) {
            Ok(mut c) => {
                // A writer session that cannot be armed with the SERIALIZABLE
                // pragma must not enter the pool, so it is dropped here.
                if tune_writer(&mut c) {
                    Some(WriteConn::new(c))
                } else {
                    None
                }
            }
            Err(_) => None,
        };
        let this = Self {
            view: view.to_string(),
            schema,
            conn_uri,
            ledger_uri,
            ledger_pool: parking_lot::Mutex::new(Vec::new()),
            write_pool: parking_lot::Mutex::new(boot.into_iter().collect()),
            read_pool: parking_lot::Mutex::new(Vec::new()),
            cursors: parking_lot::Mutex::new(HashMap::new()),
            w_warm: std::sync::atomic::AtomicUsize::new(prof.write.warm),
            w_max: std::sync::atomic::AtomicUsize::new(prof.write.max),
            r_warm: std::sync::atomic::AtomicUsize::new(prof.read.warm),
            r_max: std::sync::atomic::AtomicUsize::new(prof.read.max),
            pool_idle_ms: std::sync::atomic::AtomicU64::new(prof.idle_ms),
        };
        // Ensure the schema exists through the normal writer checkout: if the
        // boot connect above failed, `checkout_writer` opens a fresh one.
        this.ensure_schema()?;
        // The view may declare its own bounds (see `grovefs view pool`); these
        // are read field by field over the profile, and only THEN are the pools
        // filled — to the WARM floor, never to the ceiling, which demand reaches
        // one checkout at a time. A stored floor above what the pool holds is
        // topped up here; connections that must go instead drain through the
        // idle reaper, because yanking one out from under live traffic to honor
        // a tuning hint is never worth it.
        this.apply_pool_overrides();
        this.top_up_pools();
        Ok(this)
    }

    /// Convenience for tests/CLI: build the URI from pieces (host:port, user,
    /// password, database). Same effect as [`Self::open`] with a URI string.
    pub fn open_parts(
        host: &str,
        port: u16,
        user: &str,
        password: &str,
        database: &str,
        view: &str,
    ) -> std::io::Result<Self> {
        let uri = format!("postgres://{user}:{password}@{host}:{port}/{database}");
        Self::open(&uri, view, false)
    }

    /// The view this engine serves (used by the central server's per-view log
    /// lines / error reporting).
    pub fn view(&self) -> &str {
        &self.view
    }

    /// The path this engine would use if it were SQLite — used by the server
    /// for cache-eviction bookkeeping when a fresh HA snapshot lands. Not
    /// meaningful on PG (no per-view file), but present so callers can log it.
    pub fn pseudo_path(&self, base: &Path) -> std::path::PathBuf {
        base.join("meta").join(format!("{}.pg", self.view))
    }

    fn t(&self, table: &str) -> String {
        format!("{}.{}", self.schema, table)
    }

    /// Check out a writer connection: prefer one from the pool (transparently
    /// reconnecting if the pooled client got closed by an idle timeout / PG
    /// restart), else open a fresh session with the SERIALIZABLE pragma. On
    /// total outage returns a mapped MetaError so the caller surfaces it.
    ///
    /// The returned `Client` is *owned* by the caller and must be handed back
    /// via [`Self::requeue_writer`] to keep the pool bounded. Not doing so
    /// leaks one backend per dropped checkout until PG's `max_connections`
    /// trips — bounded usage makes that pattern visible at review time.
    fn checkout_writer(&self) -> Result<WriteConn, MetaError> {
        // Pool-wait window: covers popping a warm writer AND the cold path
        // where the pool is drained and we pay a full `Client::connect` — that
        // fresh-connect latency shows up as the PgPoolWait tail, telling an
        // operator the writer pool is too small for the current concurrency.
        let _pw = stats::start(stats::Stage::PgPoolWait);
        let pooled = {
            let mut p = self.write_pool.lock();
            loop {
                match p.pop() {
                    Some(c) if c.is_closed() => continue, // discard stale, try next
                    Some(c) => break Some(c),
                    None => break None,
                }
            }
        };
        match pooled {
            Some(c) => Ok(c),
            None => {
                let mut c = Client::connect(&self.conn_uri, NoTls).map_err(|e| map_db_err(&e))?;
                // Fresh connect may bypass the pooled PRAGMA path; re-arm so
                // every writer session is guaranteed SERIALIZABLE (and the same
                // commit durability) regardless of how it entered the pool.
                let _ = tune_writer(&mut c);
                Ok(WriteConn::new(c))
            }
        }
    }

    /// Return a writer connection to the pool, retaining it up to the lane's
    /// ceiling (above that it is dropped, as before); drop it if the server
    /// closed the socket so a stale handle never gets handed out again. Stamps
    /// the idle clock the reaper reads.
    fn requeue_writer(&self, mut c: WriteConn) {
        if c.is_closed() {
            return;
        }
        c.idle_at = now_ms();
        let cap = self.w_max.load(std::sync::atomic::Ordering::Relaxed);
        let mut p = self.write_pool.lock();
        if p.len() < cap {
            p.push(c);
        }
    }

    /// Borrow a pooled read connection if one is free (skipping any closed ones
    /// left by a server restart), else open a fresh one. Returns `None` only
    /// when connecting also fails — the caller then falls back to a checked-out
    /// writer (see [`Self::with_read`]).
    fn try_read_conn(&self) -> Option<ReadConn> {
        let _pw = stats::start(stats::Stage::PgPoolWait);
        let pooled = {
            let mut p = self.read_pool.lock();
            loop {
                match p.pop() {
                    Some(c) if c.client.is_closed() => continue, // discard stale, try next
                    Some(c) => break Some(c),
                    None => break None,
                }
            }
        };
        match pooled {
            Some(c) => Some(c),
            None => Client::connect(&self.conn_uri, NoTls)
                .ok()
                .map(ReadConn::new),
        }
    }

    /// Return a used read connection to the pool, retaining it up to the lane's
    /// ceiling (above that it is dropped, as before); drop it if the server
    /// closed it so a stale socket never gets handed out again.
    fn requeue_read(&self, mut c: ReadConn) {
        if c.client.is_closed() {
            return;
        }
        c.idle_at = now_ms();
        let cap = self.r_max.load(std::sync::atomic::Ordering::Relaxed);
        let mut p = self.read_pool.lock();
        if p.len() < cap {
            p.push(c);
        }
    }

    /// Run one SELECT-only op on a read-pool connection, fanning concurrent
    /// reads out across the pool. Falls back to a checked-out writer when no
    /// read connection can be obtained (server down on the read path), so
    /// behaviour degrades to the pre-pool path rather than failing reads that
    /// would otherwise work. `T: Default` lets the total-outage branch return
    /// an empty/None result rather than propagating an error type that would
    /// need threading through every read helper.
    fn with_read<T: Default>(&self, f: impl FnOnce(&mut ReadConn) -> T) -> T {
        if let Some(mut c) = self.try_read_conn() {
            let _q = stats::start(stats::Stage::PgQuery);
            let r = f(&mut c);
            self.requeue_read(c);
            return r;
        }
        match self.checkout_writer() {
            Ok(c) => {
                let _q = stats::start(stats::Stage::PgQuery);
                let mut c = ReadConn::new(c.client);
                let r = f(&mut c);
                self.requeue_writer(WriteConn::new(c.client));
                r
            }
            Err(_) => T::default(),
        }
    }

    fn ensure_schema(&self) -> std::io::Result<()> {
        let mut c = self
            .checkout_writer()
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        // CREATE SCHEMA takes the raw identifier (no dots).
        c.batch_execute(&format!("CREATE SCHEMA IF NOT EXISTS {}", self.schema))
            .map_err(io_e)?;
        let node = self.t("node");
        let locks = self.t("locks");
        let ctrl = self.t("ctrl");
        c.batch_execute(&format!(
            "CREATE TABLE IF NOT EXISTS {node} (
                 id           BIGSERIAL   PRIMARY KEY,
                 parent_id    BIGINT,
                 name         TEXT        NOT NULL,
                 is_dir       BIGINT      NOT NULL,
                 data_ref     TEXT,
                 link_target  TEXT,
                 mode         BIGINT      NOT NULL,
                 uid          BIGINT      NOT NULL,
                 gid          BIGINT      NOT NULL,
                 mtime        BIGINT      NOT NULL,
                 atime        BIGINT      NOT NULL,
                 ctime        BIGINT      NOT NULL,
                 ino          BIGINT,
                 UNIQUE(parent_id, name)
             );
             CREATE INDEX IF NOT EXISTS node_parent  ON {node}(parent_id);
             -- Directory nlink (2 + subdirs) counts the parent's rows filtered
             -- by is_dir; carrying is_dir in the key lets that COUNT stay inside
             -- the index instead of re-checking every child heap row.
             CREATE INDEX IF NOT EXISTS node_parent_kind ON {node}(parent_id, is_dir);
             CREATE INDEX IF NOT EXISTS node_dataref ON {node}(data_ref);
             CREATE INDEX IF NOT EXISTS node_ino     ON {node}(ino);
             CREATE TABLE IF NOT EXISTS {ctrl} (k TEXT PRIMARY KEY, v BIGINT NOT NULL);
             CREATE TABLE IF NOT EXISTS {locks} (
                 id          BIGSERIAL PRIMARY KEY,
                 ino         BIGINT NOT NULL,
                 owner       BIGINT NOT NULL,
                 sid         BIGINT NOT NULL DEFAULT 0,
                 l_start     BIGINT NOT NULL,
                 l_end       BIGINT NOT NULL,
                 pid         BIGINT NOT NULL,
                 ltype       BIGINT NOT NULL,
                 expires_at  BIGINT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS locks_ino    ON {locks}(ino, l_start, l_end);
             CREATE INDEX IF NOT EXISTS locks_owner  ON {locks}(owner);
             CREATE INDEX IF NOT EXISTS locks_sid    ON {locks}(sid);
             CREATE INDEX IF NOT EXISTS locks_expire ON {locks}(expires_at);
             -- Shared cross-view blob holder ledger: one row per data_ref that
             -- SOME view holds with its last name. Lives in its own schema, not
             -- the per-view schema, so every view books/unbooks the same counts
             -- (mirrors SQLite's <meta>/refs.db). GC is only safe when a view's
             -- last name for a key leaves AND this count reaches zero.
             CREATE SCHEMA IF NOT EXISTS {PG_REFS_SCHEMA};
             CREATE TABLE IF NOT EXISTS {PG_REFS_TABLE} (
                 data_ref TEXT PRIMARY KEY,
                 holders  BIGINT NOT NULL
             );"
        ))
        .map_err(io_e)?;
        // Seed the root (id 1) if absent, then align the BIGSERIAL sequence so
        // the next INSERT starts at max(id)+1 (the explicit id=1 didn't advance
        // the sequence and would otherwise collide with the next default).
        let t = now();
        c.execute(
            &format!(
                "INSERT INTO {node} (id, parent_id, name, is_dir, data_ref, link_target, mode, uid, gid, mtime, atime, ctime, ino)
                 VALUES (1, NULL, '/', 1, NULL, NULL, 511, 0, 0, $1, $1, $1, 1)
                 ON CONFLICT (id) DO NOTHING",
            ),
            &[&t],
        )
        .map_err(io_e)?;
        c.execute(
            &format!(
                "SELECT setval(pg_get_serial_sequence('{node}','id'), (SELECT COALESCE(MAX(id),1) FROM {node}))"
            ),
            &[],
        )
        .map_err(io_e)?;
        self.requeue_writer(c);
        Ok(())
    }

    /// Adopt the pool bounds this view declared in its own `ctrl` table (see
    /// `grovefs view pool`), field by field over the process-wide profile: a
    /// view that only sets `pg_write_max` keeps the process floor and only
    /// widens its ceiling.
    ///
    /// Fail-safe by construction — an unreadable `ctrl` (a view whose schema
    /// predates the table, a blip, a permission gap) simply leaves the
    /// inherited bounds in place, because refusing to open a mounted view over
    /// a tuning row would be a worse trade than one unapplied hint. This only
    /// moves the numbers; [`Self::top_up_pools`] (which `open()` always runs
    /// afterwards, so a lowered floor costs nothing) is what dials connections,
    /// and connections already in hand are never taken back here — live traffic
    /// owns them until the idle reaper sheds them.
    fn apply_pool_overrides(&self) {
        let ctrl = self.t("ctrl");
        let keys: Vec<String> = POOL_CTRL_KEYS.iter().map(|k| k.to_string()).collect();
        let rows = match self.checkout_writer() {
            Ok(mut c) => {
                let r = c.query(
                    &format!("SELECT k, v FROM {ctrl} WHERE k = ANY($1)"),
                    &[&keys],
                );
                self.requeue_writer(c);
                r
            }
            Err(_) => return,
        };
        let rows = match rows {
            Ok(r) => r,
            Err(_) => return,
        };
        let mut got: HashMap<String, i64> = HashMap::new();
        for r in &rows {
            got.insert(r.get::<_, String>(0), r.get::<_, i64>(1));
        }
        if got.is_empty() {
            return;
        }
        use std::sync::atomic::Ordering::Relaxed;
        let pick = |k: &str, cur: usize| -> usize {
            got.get(k)
                .map(|v| (*v).clamp(0, POOL_LANE_CAP as i64) as usize)
                .unwrap_or(cur)
        };
        let w = LaneBounds::resolve(
            pick("pg_write_warm", self.w_warm.load(Relaxed)),
            pick("pg_write_max", self.w_max.load(Relaxed)),
        );
        let r = LaneBounds::resolve(
            pick("pg_read_warm", self.r_warm.load(Relaxed)),
            pick("pg_read_max", self.r_max.load(Relaxed)),
        );
        let idle = got
            .get("pg_pool_idle_secs")
            .map(|v| (*v).max(0) as u64 * 1000)
            .unwrap_or_else(|| self.pool_idle_ms.load(Relaxed));
        self.w_warm.store(w.warm, Relaxed);
        self.w_max.store(w.max, Relaxed);
        self.r_warm.store(r.warm, Relaxed);
        self.r_max.store(r.max, Relaxed);
        self.pool_idle_ms.store(idle, Relaxed);
    }

    /// Dial both lanes up to their WARM floor. Runs once at engine open, after
    /// [`Self::apply_pool_overrides`] so the view's own floor is what gets
    /// dialed. Deliberately does NOT pre-dial the ceiling — the whole point of
    /// the split is that a ceiling is reached by demand, one `checkout_*` at a
    /// time. Readers stay at READ COMMITTED (the PG default), cheaper and with
    /// no SSI predicate-lock overhead, so they need no arming step. Never blocks
    /// on a failure: a short pool is the pre-existing degraded shape,
    /// `checkout_writer` fills the gap per op.
    fn top_up_pools(&self) {
        use std::sync::atomic::Ordering::Relaxed;
        let want_w = self.w_warm.load(Relaxed);
        {
            let mut p = self.write_pool.lock();
            while p.len() < want_w {
                match Client::connect(&self.conn_uri, NoTls) {
                    Ok(mut c) => {
                        if !tune_writer(&mut c) {
                            break;
                        }
                        p.push(WriteConn::new(c));
                    }
                    Err(_) => break,
                }
            }
        }
        let want_r = self.r_warm.load(Relaxed);
        let mut p = self.read_pool.lock();
        while p.len() < want_r {
            match Client::connect(&self.conn_uri, NoTls) {
                Ok(c) => p.push(ReadConn::new(c)),
                _ => break,
            }
        }
    }

    /// Shed pool connections held above the WARM floor that have been idle for
    /// at least this view's window, and report how many closed. The server's
    /// engine sweeper calls this on EVERY cached engine — engine eviction alone
    /// would never reach a mounted view's pool, which is exactly the case that
    /// matters, since a burst that has passed leaves an idle writer behind for
    /// the whole mount.
    ///
    /// The floor is untouched: those connections carry the session-scoped
    /// prepared statements that make a write tx 316us instead of 577us, so
    /// reaping them would trade a backend slot for latency on every later op.
    pub fn shrink_pools(&self) -> usize {
        let ttl = self.pool_idle_ms.load(std::sync::atomic::Ordering::Relaxed);
        if ttl == 0 {
            return 0;
        }
        let now = now_ms();
        let mut gone = 0;
        {
            let mut p = self.write_pool.lock();
            gone += reap_lane(&mut p, self.warm_of(&self.w_warm), ttl, now, |c| c.idle_at);
        }
        let mut p = self.read_pool.lock();
        gone += reap_lane(&mut p, self.warm_of(&self.r_warm), ttl, now, |c| c.idle_at);
        gone
    }

    fn warm_of(&self, slot: &std::sync::atomic::AtomicUsize) -> usize {
        slot.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The pool bounds currently in force for this view, resolved (live
    /// occupancy first, then floor/ceiling) — used by diagnostics.
    pub fn pool_bounds_now(&self) -> (LaneBounds, LaneBounds, u64, usize, usize) {
        use std::sync::atomic::Ordering::Relaxed;
        (
            LaneBounds {
                warm: self.w_warm.load(Relaxed),
                max: self.w_max.load(Relaxed),
            },
            LaneBounds {
                warm: self.r_warm.load(Relaxed),
                max: self.r_max.load(Relaxed),
            },
            self.pool_idle_ms.load(Relaxed),
            self.write_pool.lock().len(),
            self.read_pool.lock().len(),
        )
    }

    /// Classify a `postgres::Error` as an SSI retry trigger. Only the two
    /// server signalled codes are retried transparently: 40001
    /// `serialization_failure` (SSI abort) and 40P01 `deadlock_detected`
    /// (traditional deadlock, PG picks one side). Everything else (unique
    /// violation, foreign key, syntax, connection loss) propagates so callers
    /// see POSIX-visible errors like `EEXIST` unchanged.
    fn is_serialization_failure(e: &postgres::Error) -> bool {
        matches!(
            e.code(),
            Some(&postgres::error::SqlState::T_R_SERIALIZATION_FAILURE)
                | Some(&postgres::error::SqlState::T_R_DEADLOCK_DETECTED)
        )
    }

    /// Run one write op as a per-attempt `SERIALIZABLE` transaction on a
    /// pooled writer, with bounded exponential-backoff retry on SSI abort.
    ///
    /// `body` receives a `&mut Transaction` (already opened under the
    /// session-level SERIALIZABLE pragma applied at pool-entry creation time)
    /// and returns either:
    /// - `Ok(v)`             — the helper `commit()`s and returns `Ok(v)`;
    ///   if commit itself hits 40001 the whole op is retried;
    /// - `Err(WriteErr::Serialization)` — the tx is dropped (auto-rollback) and
    ///   the whole body is retried;
    /// - `Err(WriteErr::Hard(me))`      — the tx is dropped and `me` is
    ///   propagated unchanged (POSIX-visible failures like `EEXIST`/`ENOTEMPTY`).
    ///
    /// Retry budget is [`SERIALIZATION_MAX_ATTEMPTS`] with 200us..25ms
    /// doubling backoff; on exhaustion a `MetaError::Db` describes the last
    /// serialization state so operators see a real outage rather than a
    /// silent stall.
    fn with_serial_retry<T, F>(&self, mut body: F) -> Result<T, MetaError>
    where
        F: FnMut(&mut WriteTx<'_, '_>) -> Result<T, WriteErr>,
    {
        let mut delay = SERIALIZATION_BACKOFF_MIN;
        // Total write-transaction latency, retries included: the number that
        // actually lands on the caller's tail. SSI aborts inflate this well
        // above PgQuery/PgPoolWait, so comparing the two pinpoints contention.
        let _txn = stats::start(stats::Stage::PgWriteTxn);
        for attempt in 0..SERIALIZATION_MAX_ATTEMPTS {
            let mut wc = self.checkout_writer()?;
            let out: Result<T, WriteErr> = (|| {
                // Split the pooled connection so the transaction holds `client`
                // while the body keeps the statement cache: they are disjoint
                // fields and `WriteTx` re-joins them for the duration of one op.
                // The idle clock stays with the connection struct (`idle_at: _`).
                let WriteConn {
                    client,
                    stmts,
                    idle_at: _,
                } = &mut wc;
                let mut tx = client.transaction().map_err(|e| {
                    if Self::is_serialization_failure(&e) {
                        WriteErr::Serialization
                    } else {
                        WriteErr::Hard(map_db_err(&e))
                    }
                })?;
                let v = {
                    let mut wtx = WriteTx { tx: &mut tx, stmts };
                    body(&mut wtx)?
                };
                tx.commit().map_err(|e| {
                    if Self::is_serialization_failure(&e) {
                        WriteErr::Serialization
                    } else {
                        WriteErr::Hard(map_db_err(&e))
                    }
                })?;
                Ok(v)
            })();
            self.requeue_writer(wc);
            match out {
                Ok(v) => return Ok(v),
                Err(WriteErr::Hard(me)) => return Err(me),
                Err(WriteErr::Serialization) => {
                    // Each SSI/deadlock abort is both a count (how often
                    // optimistic concurrency is contending) and a timed backoff
                    // window (how much retry stall that contention costs).
                    stats::count(stats::Counter::PgSsiRetry, 1);
                    let _rt = stats::start(stats::Stage::PgSsiRetry);
                    std::thread::sleep(delay);
                    delay = (delay * 2).min(SERIALIZATION_BACKOFF_MAX);
                    let _ = attempt; // attempts exhausted -> terminal MetaError below
                }
            }
        }
        Err(MetaError::Db(format!(
            "serialization retry exhausted after {SERIALIZATION_MAX_ATTEMPTS} attempts (view '{}')",
            self.view
        )))
    }

    // ---- read paths -------------------------------------------------------

    /// Classify a raw row into a node kind. Shared by the scalar and batched
    /// finalize paths so the two can never diverge.
    fn node_kind(raw: &RawNode) -> NodeKind {
        if raw.is_dir == 1 {
            NodeKind::Dir
        } else if raw.link_target.is_some() {
            NodeKind::Symlink
        } else {
            NodeKind::Regular
        }
    }

    /// Assemble a `NodeInfo` from a raw row plus the already-computed nlink and
    /// size. Pure (no store access); the single source of truth for the field
    /// mapping, used by both finalize paths.
    fn build_info(raw: &RawNode, kind: NodeKind, nlink: u64, size: u64) -> NodeInfo {
        NodeInfo {
            id: raw.ino,
            parent_id: raw.parent_id.unwrap_or(0),
            name: raw.name.clone(),
            kind,
            data_ref: raw.data_ref.clone(),
            link_target: raw.link_target.clone(),
            mode: raw.mode as u32,
            uid: raw.uid as u32,
            gid: raw.gid as u32,
            mtime: raw.mtime,
            atime: raw.atime,
            ctime: raw.ctime,
            nlink,
            size,
        }
    }

    /// Compute nlink/size for ONE raw row from counts the caller already
    /// fetched, and produce the NodeInfo. This is the single source of truth for
    /// the kind -> nlink/size mapping: `getattr`/`lookup` reach it by folding the
    /// two `COUNT`s into the row `SELECT` as correlated scalar subqueries (one
    /// server round-trip per stat instead of two), and `finalize_batch` by
    /// looking each row's count up in a grouped `COUNT ... GROUP BY` it fetched
    /// for the whole page. Only the count the row's kind needs is applied: a
    /// directory's nlink is `2 +` its child-directory count, a regular file's is
    /// its hard-link (holder) count, a symlink needs neither.
    fn finalize_counts(raw: &RawNode, subdir_count: i64, holder_count: i64) -> NodeInfo {
        let kind = Self::node_kind(raw);
        let (nlink, size) = match kind {
            NodeKind::Dir => (2 + subdir_count as u64, 4096u64),
            NodeKind::Symlink => (
                1,
                raw.link_target
                    .as_ref()
                    .map(|s| s.len() as u64)
                    .unwrap_or(0),
            ),
            NodeKind::Regular => (holder_count.max(1) as u64, 0u64),
        };
        Self::build_info(raw, kind, nlink, size)
    }

    /// Finalize a whole directory listing with at most two grouped `COUNT`
    /// queries — one for every regular file's hard-link count, one for every
    /// directory's sub-directory count — instead of one `COUNT` per entry. Runs
    /// on the caller's already-held connection. The key sets are passed as
    /// arrays via `= ANY($1)`, so a large directory needs no client-side chunking
    /// (unlike the SQLite engine's `IN (...)`). Symlinks need no query. Output
    /// is identical to mapping the scalar [`Self::finalize`] over the same rows:
    /// an inode's hard-link count is global, a directory's nlink is `2 +` its
    /// count of directory children.
    fn finalize_batch(&self, c: &mut Client, raws: &[RawNode]) -> Vec<NodeInfo> {
        let node = self.t("node");
        let mut dir_ids: Vec<i64> = Vec::new();
        let mut reg_inos: Vec<i64> = Vec::new();
        for r in raws {
            match Self::node_kind(r) {
                NodeKind::Dir => dir_ids.push(r.id),
                NodeKind::Regular => reg_inos.push(r.ino),
                NodeKind::Symlink => {}
            }
        }
        let mut nlink_map: HashMap<i64, i64> = HashMap::new();
        let mut subdir_map: HashMap<i64, i64> = HashMap::new();
        if !reg_inos.is_empty() {
            if let Ok(rows) = c.query(
                &format!("SELECT ino, COUNT(*) FROM {node} WHERE ino = ANY($1) GROUP BY ino"),
                &[&reg_inos],
            ) {
                for r in &rows {
                    nlink_map.insert(r.get::<_, i64>(0), r.get::<_, i64>(1));
                }
            }
        }
        if !dir_ids.is_empty() {
            if let Ok(rows) = c.query(
                &format!(
                    "SELECT parent_id, COUNT(*) FROM {node} WHERE parent_id = ANY($1) AND is_dir=1 GROUP BY parent_id"
                ),
                &[&dir_ids],
            ) {
                for r in &rows {
                    subdir_map.insert(r.get::<_, i64>(0), r.get::<_, i64>(1));
                }
            }
        }
        raws.iter()
            .map(|r| {
                // Look up the row's page-batched counts and hand them to the one
                // scalar mapping — identical output to the old per-kind inline
                // match, with the formula kept in a single place.
                let subdir_count = *subdir_map.get(&r.id).unwrap_or(&0);
                let holder_count = *nlink_map.get(&r.ino).unwrap_or(&1);
                Self::finalize_counts(r, subdir_count, holder_count)
            })
            .collect()
    }

    pub fn lookup(&self, parent: i64, name: &str) -> Option<NodeInfo> {
        let _t = stats::start(stats::Stage::MetaLookup);
        let node = self.t("node");
        // Row + both candidate counts in ONE round-trip; `finalize_counts` applies
        // only the one the kind needs. Folding the counts here is what keeps a
        // `lookup` a single server trip instead of a `SELECT` plus a follow-up
        // `COUNT`.
        let sql = format!(
            "SELECT {COLS},
               (SELECT COUNT(*) FROM {node} d WHERE d.parent_id = nd.id AND d.is_dir = 1),
               (SELECT COUNT(*) FROM {node} h WHERE h.ino = nd.ino)
             FROM {node} nd WHERE nd.parent_id = $1 AND nd.name = $2"
        );
        self.with_read(|c| {
            let row = c.query(&sql, &[&parent, &name]).ok()?.into_iter().next()?;
            let raw = parse_node(&row);
            let subdir_count: i64 = row.get(13);
            let holder_count: i64 = row.get(14);
            Some(Self::finalize_counts(&raw, subdir_count, holder_count))
        })
    }

    pub fn getattr(&self, ino: i64) -> Option<NodeInfo> {
        let _t = stats::start(stats::Stage::MetaGetattr);
        let node = self.t("node");
        // One round-trip, as in `lookup`. `ino` is shared by a hard link's names,
        // so `LIMIT 1` picks one row while the holder `COUNT` still sees all N —
        // matching the pre-fold `finalize` that counted on the row's own `ino`.
        let sql = format!(
            "SELECT {COLS},
               (SELECT COUNT(*) FROM {node} d WHERE d.parent_id = nd.id AND d.is_dir = 1),
               (SELECT COUNT(*) FROM {node} h WHERE h.ino = nd.ino)
             FROM {node} nd WHERE nd.ino = $1 LIMIT 1"
        );
        self.with_read(|c| {
            let row = c.query(&sql, &[&ino]).ok()?.into_iter().next()?;
            let raw = parse_node(&row);
            let subdir_count: i64 = row.get(13);
            let holder_count: i64 = row.get(14);
            Some(Self::finalize_counts(&raw, subdir_count, holder_count))
        })
    }

    pub fn readdir(&self, parent: i64) -> Vec<NodeInfo> {
        let _t = stats::start(stats::Stage::MetaReaddir);
        let node = self.t("node");
        let sql = format!("SELECT {COLS} FROM {node} WHERE parent_id=$1 AND name>'' ORDER BY name");
        self.with_read(|c| {
            let rows = match c.query(&sql, &[&parent]) {
                Ok(r) => r,
                Err(_) => return Vec::new(),
            };
            let raws: Vec<RawNode> = rows.iter().map(parse_node).collect();
            self.finalize_batch(c, &raws)
        })
    }

    /// Page `offset..offset+limit` of the `ORDER BY name` listing, pushed into
    /// SQL with `LIMIT/OFFSET`. Same O(buffer) win as the SQLite engine: one
    /// small query per kernel READDIR buffer (not a full re-scan of the whole
    /// directory), with the page's entries finalized together by
    /// [`Self::finalize_batch`] — a couple of grouped `COUNT`s, not one per
    /// entry.
    pub fn readdir_page(&self, parent: i64, offset: usize, limit: usize) -> Vec<NodeInfo> {
        let _t = stats::start(stats::Stage::MetaReaddirPage);
        // Same strided-checkpoint trick as the SQLite engine: resume from the
        // nearest checkpoint at or before `offset` so the walk costs
        // O((limit+stride)*log n) per buffer instead of O(offset); a missing
        // checkpoint keeps the OFFSET form (seekdir).
        let base = offset - offset % READDIR_CURSOR_STRIDE;
        let after = if offset == 0 {
            None
        } else {
            self.cursors.lock().get(&(parent, base)).cloned()
        };
        let start = if after.is_some() { base } else { offset };
        let skip = offset - start;
        let fetch = limit.saturating_add(skip);
        let node = self.t("node");
        let fetch_i = fetch as i64;
        let start_i = start as i64;
        let (sql, args): (String, Vec<&(dyn ToSql + Sync)>) = match &after {
            Some(last) => (
                format!(
                    "SELECT {COLS} FROM {node} WHERE parent_id=$1 AND name>$2 ORDER BY name LIMIT $3"
                ),
                vec![&parent, last, &fetch_i],
            ),
            None => (
                // Same plan-pinning no-op as the SQLite engine: a name is never
                // empty, and the range keeps the walk on the
                // UNIQUE(parent_id,name) index in `name` order.
                format!(
                    "SELECT {COLS} FROM {node} WHERE parent_id=$1 AND name>'' ORDER BY name LIMIT $2 OFFSET $3"
                ),
                vec![&parent, &fetch_i, &start_i],
            ),
        };
        let mut out = self.with_read(|c| {
            let rows = match c.query(&sql, &args[..]) {
                Ok(r) => r,
                Err(_) => return Vec::new(),
            };
            let raws: Vec<RawNode> = rows.iter().map(parse_node).collect();
            self.finalize_batch(c, &raws)
        });
        if skip > 0 {
            out.drain(..skip.min(out.len()));
        }
        // Checkpoint `(parent, n)` -> the name of row n-1 every STRIDE rows.
        {
            let mut c = self.cursors.lock();
            for (i, row) in out.iter().enumerate() {
                let next = offset + i + 1;
                if next.is_multiple_of(READDIR_CURSOR_STRIDE) {
                    if c.len() >= READDIR_CURSOR_CAP {
                        c.clear();
                    }
                    c.insert((parent, next), row.name.clone());
                }
            }
        }
        out
    }

    /// Drop the paging cursors: any name change can invalidate the "resume
    /// after this name" position a reader is holding.
    fn drop_cursors(&self) {
        let mut c = self.cursors.lock();
        if !c.is_empty() {
            c.clear();
        }
    }

    // ---- write paths ------------------------------------------------------
    //
    // Every mutation below runs through [`Self::with_serial_retry`]: one
    // `SERIALIZABLE` transaction per op, checked out from the writer pool,
    // retried transparently on `SQLSTATE 40001/40P01`. Two concurrent
    // `create_node` calls on DIFFERENT parents commit in parallel because
    // they touch disjoint `(parent_id, name)` rows and PG's SSI does not
    // consider non-overlapping write sets in conflict; two `rename` calls
    // whose source/target sets intersect abort one side and re-run it.

    #[allow(clippy::too_many_arguments)]
    fn insert(
        &self,
        parent: i64,
        name: &str,
        is_dir: bool,
        data_ref: Option<&str>,
        link_target: Option<&str>,
        mode: u32,
        uid: u32,
        gid: u32,
    ) -> Result<RawNode, MetaError> {
        self.drop_cursors();
        let t = now();
        let node = self.t("node");
        // Insert + set `ino = id` must be atomic: otherwise a mid-op PG
        // disconnect or SSI abort would leave the row with `ino IS NULL`,
        // which `parse_node` reads as 0 and breaks every FUSE lookup on
        // that name. Two simultaneous INSERTs on the same (parent, name) get
        // either the UNIQUE-violation path (hard `EEXIST`, propagated) or an
        // SSI abort on the loser (retried — it will then see the row and
        // hit `EEXIST` on the second attempt).
        self.with_serial_retry(|tx| {
            // Is this the view's FIRST name for the key (count before INSERT)?
            // Only then does the shared cross-view ledger take a new hold.
            let first_name = match data_ref {
                Some(dr) => view_name_count(tx, &node, dr)? == 0,
                None => false,
            };
            let id: i64 = tx
                .query(
                    &format!(
                        "INSERT INTO {node} (parent_id,name,is_dir,data_ref,link_target,mode,uid,gid,mtime,atime,ctime)
                         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$9,$9) RETURNING id"
                    ),
                    &[
                        &parent,
                        &name,
                        &(is_dir as i64),
                        &data_ref,
                        &link_target,
                        &(mode as i64),
                        &(uid as i64),
                        &(gid as i64),
                        &t,
                    ],
                )?
                .into_iter()
                .next()
                .map(|r| r.get(0))
                .ok_or_else(|| WriteErr::Hard(MetaError::Db("no RETURNING row".to_string())))?;
            // Brand-new name owns a fresh inode: ino == id.
            tx.execute(
                &format!("UPDATE {node} SET ino=$1 WHERE id=$1"),
                &[&id],
            )?;
            if first_name {
                if let Some(dr) = data_ref {
                    self.book_hold(tx, dr)?;
                }
            }
            // Return the row as just written. Every scalar column is known from
            // the INSERT arguments and the generated id (a brand-new name owns a
            // brand-new inode, ino == id), and mtime/atime/ctime are the single
            // `t` written above — so a caller that needs the full `NodeInfo` can
            // finalize it in memory instead of paying a second `getattr` round
            // trip to the server. `nlink`/`size` for a fresh node are derived by
            // [`Self::fresh_info`].
            Ok(RawNode {
                id,
                parent_id: Some(parent),
                name: name.to_string(),
                is_dir: is_dir as i64,
                data_ref: data_ref.map(|s| s.to_string()),
                link_target: link_target.map(|s| s.to_string()),
                mode: mode as i64,
                uid: uid as i64,
                gid: gid as i64,
                mtime: t,
                atime: t,
                ctime: t,
                ino: id,
            })
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_node(
        &self,
        parent: i64,
        name: &str,
        is_dir: bool,
        data_ref: Option<&str>,
        mode: u32,
        uid: u32,
        gid: u32,
    ) -> Result<i64, MetaError> {
        let _t = stats::start(stats::Stage::MetaCreate);
        self.insert(parent, name, is_dir, data_ref, None, mode, uid, gid)
            .map(|r| r.id)
    }

    pub fn create_symlink(
        &self,
        parent: i64,
        name: &str,
        target: &str,
        uid: u32,
        gid: u32,
    ) -> Result<i64, MetaError> {
        let _t = stats::start(stats::Stage::MetaCreate);
        self.insert(parent, name, false, None, Some(target), 0o0777, uid, gid)
            .map(|r| r.id)
    }

    /// Create and return the full `NodeInfo` in ONE write round-trip.
    ///
    /// The trait default would follow the INSERT with a `getattr`, i.e. check
    /// out a read connection and re-SELECT + `COUNT` the row back — a second
    /// network round-trip to the database server on every `CREATE`. Since a
    /// fresh node's every field is known from the write (see [`PgEngine::insert`]`
    /// ’s returned `RawNode`) and its `nlink`/`size` are deterministic (see
    /// [`Self::fresh_info`]), we assemble the reply in memory and skip the
    /// read trip entirely — the same contract the `RemoteMeta` client override
    /// ships. Reporting the created node (rather than re-reading) also matches
    /// that override: the create committed, so it succeeded.
    #[allow(clippy::too_many_arguments)]
    pub fn create_node_with_attr(
        &self,
        parent: i64,
        name: &str,
        is_dir: bool,
        data_ref: Option<&str>,
        mode: u32,
        uid: u32,
        gid: u32,
    ) -> Result<NodeInfo, MetaError> {
        let _t = stats::start(stats::Stage::MetaCreate);
        let raw = self.insert(parent, name, is_dir, data_ref, None, mode, uid, gid)?;
        Ok(Self::fresh_info(&raw))
    }

    pub fn create_symlink_with_attr(
        &self,
        parent: i64,
        name: &str,
        target: &str,
        uid: u32,
        gid: u32,
    ) -> Result<NodeInfo, MetaError> {
        let _t = stats::start(stats::Stage::MetaCreate);
        let raw = self.insert(parent, name, false, None, Some(target), 0o0777, uid, gid)?;
        Ok(Self::fresh_info(&raw))
    }

    /// `NodeInfo` for a just-created node, computed WITHOUT a store read. Its
    /// `nlink`/`size` are exactly what [`Self::finalize`] derives for a node
    /// that has no other names and no children yet — which is guaranteed for
    /// a brand-new inode (`create` always mints a fresh inode; hard links go
    /// through `link_node`): a fresh directory is `2 + 0` subdirs / size 4096,
    /// a fresh regular file is 1 name / size 0 (bytes land later, via write),
    /// a fresh symlink is 1 name / size = target length.
    fn fresh_info(raw: &RawNode) -> NodeInfo {
        let kind = Self::node_kind(raw);
        let (nlink, size) = match kind {
            NodeKind::Dir => (2u64, 4096u64),
            NodeKind::Symlink => (
                1,
                raw.link_target
                    .as_ref()
                    .map(|s| s.len() as u64)
                    .unwrap_or(0),
            ),
            NodeKind::Regular => (1, 0),
        };
        Self::build_info(raw, kind, nlink, size)
    }

    pub fn link_node(
        &self,
        src_ino: i64,
        new_parent: i64,
        new_name: &str,
    ) -> Result<i64, MetaError> {
        let _t = stats::start(stats::Stage::MetaCreate);
        self.drop_cursors();
        let node = self.t("node");
        let t = now();
        // Read-of-source + INSERT of new name now share one SERIALIZABLE tx
        // (the pre-SSI impl ran them as two autocommit statements on the
        // mutex-guarded writer, which was safe only because of the mutex).
        // Under SSI a concurrent `unlink` of the last other name for the same
        // `src_ino` that commits between our SELECT and our INSERT would be
        // seen as a rw-dependency and abort one side — the retry then observes
        // the (now-different) state and correctly reports `ENOENT` or succeeds.
        self.with_serial_retry(|tx| {
            let row = tx
                .query(
                    &format!("SELECT is_dir, data_ref, mode, uid, gid FROM {node} WHERE ino=$1 LIMIT 1"),
                    &[&src_ino],
                )?
                .into_iter()
                .next()
                .ok_or(WriteErr::Hard(MetaError::NotFound))?;
            let is_dir: i64 = row.get::<_, i64>(0);
            let data_ref: Option<String> = row.get(1);
            let mode: i64 = row.get(2);
            let uid: i64 = row.get(3);
            let gid: i64 = row.get(4);
            if is_dir == 1 || data_ref.is_none() {
                return Err(WriteErr::Hard(MetaError::OpNotPermitted));
            }
            // First name for the key in this view (count before the INSERT)?
            let first_name = view_name_count(tx, &node, data_ref.as_deref().unwrap())? == 0;
            tx.execute(
                &format!(
                    "INSERT INTO {node} (parent_id,name,is_dir,data_ref,link_target,mode,uid,gid,mtime,atime,ctime,ino)
                     VALUES ($1,$2,0,$3,NULL,$4,$5,$6,$7,$7,$7,$8)"
                ),
                &[
                    &new_parent,
                    &new_name,
                    &data_ref,
                    &mode,
                    &uid,
                    &gid,
                    &t,
                    &src_ino,
                ],
            )?;
            if first_name {
                self.book_hold(tx, data_ref.as_deref().unwrap())?;
            }
            Ok(src_ino)
        })
    }

    pub fn rename(
        &self,
        parent: i64,
        name: &str,
        new_parent: i64,
        new_name: &str,
        noreplace: bool,
    ) -> Result<Option<String>, MetaError> {
        let _t = stats::start(stats::Stage::MetaRename);
        self.drop_cursors();
        let node = self.t("node");
        let t = now();
        // Full rename stays one transaction end-to-end: SELECT src -> cycle
        // check -> SELECT tgt -> same-inode no-op -> optional overwrite
        // DELETE -> UPDATE parent/name. A concurrent rename whose source or
        // target rows intersect ours will get an SSI abort on one side and
        // retry, at which point the second attempt sees the committed shape
        // and returns the correct POSIX outcome (ENOENT / ENOTEMPTY /
        // EEXIST / success). I1 (single identity) and I2 (visible atomicity)
        // follow from the schedule being serialisable — no per-op global
        // writer needed.
        self.with_serial_retry(|tx| {
            let (src_id, src_ino): (i64, Option<i64>) = tx
                .query(
                    &format!("SELECT id, ino FROM {node} WHERE parent_id=$1 AND name=$2"),
                    &[&parent, &name],
                )?
                .into_iter()
                .next()
                .map(|r| (r.get(0), r.get(1)))
                .ok_or(WriteErr::Hard(MetaError::NotFound))?;
            if is_descendant_tx(tx, &node, new_parent, src_id)? {
                return Err(WriteErr::Hard(MetaError::BadParentCycle));
            }
            let tgt: Option<(i64, i64, Option<String>, Option<i64>)> = tx
                .query(
                    &format!("SELECT id, is_dir, data_ref, ino FROM {node} WHERE parent_id=$1 AND name=$2"),
                    &[&new_parent, &new_name],
                )?
                .into_iter()
                .next()
                .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3)));
            // Same-inode renames (rename(a,a) AND a rename between two hard
            // link names of one file) are POSIX no-ops: without the ino
            // comparison the DELETE below would drop the target link and
            // shrink nlink. Mirrors the SQLite engine's guard in
            // [`crate::meta::MetaEngine::rename`].
            if let Some((tid, _, _, tino)) = &tgt {
                if *tid == src_id || (tino.is_some() && *tino == src_ino) {
                    return Ok(Released::Held);
                }
            }
            if tgt.is_some() && noreplace {
                return Err(WriteErr::Hard(MetaError::Exists));
            }
            let mut gc = Released::Held;
            if let Some((tid, is_dir, tgt_ref, _)) = tgt {
                let src_is_dir: i64 = tx
                    .query(
                        &format!("SELECT is_dir FROM {node} WHERE id=$1"),
                        &[&src_id],
                    )?
                    .into_iter()
                    .next()
                    .map(|r| r.get(0))
                    .unwrap_or(0);
                if src_is_dir != is_dir {
                    return Err(WriteErr::Hard(MetaError::TypeMismatch));
                }
                if is_dir == 1 {
                    let kids: i64 = tx
                        .query(
                            &format!("SELECT COUNT(*) FROM {node} WHERE parent_id=$1"),
                            &[&tid],
                        )?
                        .first()
                        .map(|r| r.get::<_, i64>(0))
                        .unwrap_or(0);
                    if kids > 0 {
                        return Err(WriteErr::Hard(MetaError::NotEmpty));
                    }
                }
                tx.execute(
                    &format!("DELETE FROM {node} WHERE id=$1"),
                    &[&tid],
                )?;
                if let Some(dr) = tgt_ref {
                    // Blob is freeable only once this view holds no other name
                    // AND the cross-view ledger confirms no other view does.
                    if view_name_count(tx, &node, &dr)? == 0 {
                        gc = self.release_hold(tx, &dr)?;
                    }
                }
            }
            tx.execute(
                &format!("UPDATE {node} SET parent_id=$1, name=$2, ctime=$3 WHERE id=$4"),
                &[&new_parent, &new_name, &t, &src_id],
            )?;
            Ok(gc)
        })
        .map(|r| self.settle_release(r))
    }

    pub fn unlink(&self, parent: i64, name: &str) -> Result<Option<String>, MetaError> {
        let _t = stats::start(stats::Stage::MetaUnlink);
        self.drop_cursors();
        let node = self.t("node");
        // Find -> emptiness check (dirs) -> DELETE -> refcount read is one
        // tx, so two hardlink names being removed concurrently can never
        // interleave and either GC a still-referenced object or miss GC of
        // the last name. The final `refs == 0` read is inside the same
        // snapshot as the DELETE, so SSI sees the full write set as one
        // atomic transition.
        self.with_serial_retry(|tx| {
            let row = tx
                .query(
                    &format!(
                        "SELECT id, is_dir, data_ref FROM {node} WHERE parent_id=$1 AND name=$2"
                    ),
                    &[&parent, &name],
                )?
                .into_iter()
                .next()
                .ok_or(WriteErr::Hard(MetaError::NotFound))?;
            let id: i64 = row.get(0);
            let is_dir: i64 = row.get(1);
            let data_ref: Option<String> = row.get(2);
            if is_dir == 1 {
                let kids: i64 = tx
                    .query(
                        &format!("SELECT COUNT(*) FROM {node} WHERE parent_id=$1"),
                        &[&id],
                    )?
                    .first()
                    .map(|r| r.get::<_, i64>(0))
                    .unwrap_or(0);
                if kids > 0 {
                    return Err(WriteErr::Hard(MetaError::NotEmpty));
                }
            }
            tx.execute(&format!("DELETE FROM {node} WHERE id=$1"), &[&id])?;
            let gc = match &data_ref {
                Some(dr) => {
                    // Last name in this view AND no other view (ledger) still
                    // references it -> freeable; otherwise kept.
                    if view_name_count(tx, &node, dr)? == 0 {
                        self.release_hold(tx, dr)?
                    } else {
                        Released::Held
                    }
                }
                None => Released::Held,
            };
            Ok(gc)
        })
        .map(|r| self.settle_release(r))
    }

    /// Borrow a session to the LEDGER instance (see [`Self::ledger_uri`]):
    /// an idle pooled one the server has not closed, else a fresh connect.
    /// Only the cross-instance fork path calls this; a view that books inside
    /// its own transaction never opens one.
    fn ledger_conn(&self, uri: &str, what: &str) -> Result<Client, String> {
        loop {
            let pooled = self.ledger_pool.lock().pop();
            match pooled {
                Some(c) if c.is_closed() => continue, // discard stale, try next
                Some(c) => return Ok(c),
                None => break,
            }
        }
        ledger_session(uri).map_err(|e| {
            format!(
                "cannot reach the ledger instance {} {what} ({e})",
                redact_uri(uri)
            )
        })
    }

    /// Give a ledger session back: dropped when the server closed it, kept
    /// while the idle set is under its cap.
    fn requeue_ledger(&self, c: Client) {
        if c.is_closed() {
            return;
        }
        let mut p = self.ledger_pool.lock();
        if p.len() < LEDGER_POOL_MAX {
            p.push(c);
        }
    }

    /// Book this view's 0->1 hold on `dr` inside the caller's transaction.
    ///
    /// With the ledger on another instance the hold is taken THERE, on a
    /// pooled session, before this transaction goes on: a failure aborts the
    /// write (nothing named, nothing booked). An SSI retry of the body can then
    /// only repeat a booking that already landed — an over-count, which
    /// `refs rebuild` trims and which never frees a byte early.
    fn book_hold<T: TxSql>(&self, tx: &mut T, dr: &str) -> Result<(), WriteErr> {
        match &self.ledger_uri {
            None => ledger_add_tx(tx, dr),
            Some(uri) => {
                let mut c = self
                    .ledger_conn(uri, "to book a hold")
                    .map_err(|e| WriteErr::Hard(MetaError::Db(e)))?;
                let booked = remote_ledger_add_on(&mut c, dr);
                // A pooled session the server closed between checkout and
                // COMMIT is the one failure pooling itself adds; retry once
                // on a fresh session. If the first attempt had in fact
                // committed, the retry books the hold twice — an over-count
                // `refs rebuild` trims, never a byte freed early.
                let retry = booked.is_err() && c.is_closed();
                self.requeue_ledger(c);
                if !retry {
                    return booked.map_err(|e| WriteErr::Hard(MetaError::Db(e)));
                }
                let mut c = self
                    .ledger_conn(uri, "to book a hold")
                    .map_err(|e| WriteErr::Hard(MetaError::Db(e)))?;
                let r = remote_ledger_add_on(&mut c, dr);
                self.requeue_ledger(c);
                r.map_err(|e| WriteErr::Hard(MetaError::Db(e)))
            }
        }
    }

    /// Drop this view's hold on `dr` once its last name in the view is gone
    /// (inside the caller's transaction). Same database: the ledger row is
    /// updated right here and the verdict is final. Another database: the
    /// transaction only RECORDS the release, and [`Self::settle_release`]
    /// performs it once the tree write has committed.
    fn release_hold<T: TxSql>(&self, tx: &mut T, dr: &str) -> Result<Released, WriteErr> {
        match &self.ledger_uri {
            None => Ok(ledger_remove_tx(tx, dr)?.map_or(Released::Held, Released::Free)),
            Some(_) => Ok(Released::Remote(dr.to_string())),
        }
    }

    /// Turn a committed transaction's release verdict into the caller's
    /// "may free" key. A ledger instance that cannot be reached leaves the
    /// hold booked: the bytes stay alive for nobody until `refs rebuild`,
    /// which is the safe side of a failed release. NO retry on a lost reply:
    /// if the release committed but its answer did not arrive, a second
    /// attempt could decrement another holder's count and free a byte that
    /// tree still names — the one direction that must never happen.
    fn settle_release(&self, released: Released) -> Option<String> {
        match (released, &self.ledger_uri) {
            (Released::Free(dr), _) => Some(dr),
            (Released::Remote(dr), Some(uri)) => {
                let mut c = match self.ledger_conn(uri, "to release a hold") {
                    Ok(c) => c,
                    Err(e) => {
                        eprintln!(
                            "pg view '{}': its last name for one object is gone but the hold could not be released ({e}) — the object stays booked until `refs rebuild`",
                            self.view
                        );
                        return None;
                    }
                };
                let r = remote_ledger_release_on(&mut c, std::slice::from_ref(&dr));
                self.requeue_ledger(c);
                match r {
                    Ok(freed) if freed > 0 => Some(dr),
                    Ok(_) => None,
                    Err(e) => {
                        eprintln!(
                            "pg view '{}': its last name for one object is gone but the hold could not be released ({e}) — the object stays booked until `refs rebuild`",
                            self.view
                        );
                        None
                    }
                }
            }
            (Released::Held, _) | (Released::Remote(_), None) => None,
        }
    }

    pub fn touch_mtime(&self, ino: i64) {
        let t = now();
        let node = self.t("node");
        // Single-statement UPDATE. SSI can still abort one side of a
        // concurrent touch on the same row while a reader holds a
        // conflicting predicate window, so run it through the retry helper
        // and drop the mapped error (mirrors the pre-SSI `let _ = ...`
        // tolerance: a stale mtime is a soft failure, not a POSIX error).
        let _ = self.with_serial_retry(|tx| {
            tx.execute(
                &format!("UPDATE {node} SET mtime=$1, ctime=$1 WHERE ino=$2"),
                &[&t, &ino],
            )?;
            Ok(())
        });
    }

    pub fn set_times(&self, ino: i64, atime: Option<i64>, mtime: Option<i64>) {
        let t = now();
        let node = self.t("node");
        let _ = self.with_serial_retry(|tx| {
            if let Some(a) = atime {
                tx.execute(
                    &format!("UPDATE {node} SET atime=$1, ctime=$2 WHERE ino=$3"),
                    &[&a, &t, &ino],
                )?;
            }
            if let Some(m) = mtime {
                tx.execute(
                    &format!("UPDATE {node} SET mtime=$1, ctime=$2 WHERE ino=$3"),
                    &[&m, &t, &ino],
                )?;
            }
            Ok(())
        });
    }

    pub fn set_mode(&self, ino: i64, mode: u32) {
        let t = now();
        let node = self.t("node");
        let _ = self.with_serial_retry(|tx| {
            tx.execute(
                &format!("UPDATE {node} SET mode=$1, ctime=$2 WHERE ino=$3"),
                &[&(mode as i64), &t, &ino],
            )?;
            Ok(())
        });
    }

    pub fn set_uid_gid(&self, ino: i64, uid: u32, gid: u32) {
        let t = now();
        let node = self.t("node");
        let _ = self.with_serial_retry(|tx| {
            tx.execute(
                &format!("UPDATE {node} SET uid=$1, gid=$2, ctime=$3 WHERE ino=$4"),
                &[&(uid as i64), &(gid as i64), &t, &ino],
            )?;
            Ok(())
        });
    }

    // ---- HA epoch (present for API parity; GroveFS HA runs SQLite-only) ----

    pub fn get_epoch(&self) -> i64 {
        let ctrl = self.t("ctrl");
        // Read path: fan out on the read pool (READ COMMITTED is fine here —
        // the value is only consulted by the SQLite-only HA code and never
        // gates a governance decision on the PG path).
        self.with_read(|c| {
            c.query(&format!("SELECT v FROM {ctrl} WHERE k='epoch'"), &[])
                .ok()
                .and_then(|rows| rows.first().map(|r| r.get::<_, i64>(0)))
                .unwrap_or(0)
        })
    }

    pub fn set_epoch(&self, e: i64) -> std::io::Result<()> {
        let ctrl = self.t("ctrl");
        // Admin path (only reachable from SQLite-HA code that PG rejects at
        // startup, so it is effectively dead here): checkout/requeue directly,
        // no need to build an SSI tx for a one-shot UPSERT.
        let mut c = self
            .checkout_writer()
            .map_err(|me| std::io::Error::other(me.to_string()))?;
        let r = c.execute(
            &format!(
                "INSERT INTO {ctrl} (k,v) VALUES ('epoch',$1) ON CONFLICT(k) DO UPDATE SET v=excluded.v"
            ),
            &[&e],
        );
        self.requeue_writer(c);
        r.map(|_| ()).map_err(io_e)
    }

    /// GroveFS-native HA snapshot is not offered on PG — Postgres replicates
    /// via its own mechanisms (streaming replication / PITR), and a `VACUUM
    /// INTO`-equivalent (a whole-database dump per view) is not worth
    /// duplicating here. `meta-server --meta-store postgres://...` therefore rejects
    /// `--role/--peer/--witness` at CLI parse time and never reaches this
    /// method; the impl is only present to satisfy the MetaStore enum's
    /// uniform interface.
    pub fn backup_to_bytes(&self) -> std::io::Result<Vec<u8>> {
        Err(std::io::Error::other(
            "GroveFS-native HA snapshot is SQLite-only; use PostgreSQL's own replication for a PG-backed meta-server",
        ))
    }

    // ---- base-view teardown and ledger repair (governance plane) -----------
    //
    // The SQLite arm removes the tree's own directory and then rebuilds a file
    // ledger.
    // On PG the
    // tree is a `grovefs_v_<hex>` schema and the ledger is
    // `grovefs_refs.holders`, so a teardown is "unbook what the tree held, then
    // drop the schema" — and because PostgreSQL's DDL is TRANSACTIONAL both
    // halves fit in ONE transaction. That is strictly stronger than the file
    // arm, which needs a rebuild pass afterwards: there is no instant where the
    // tree is gone but its holds are still booked.

    /// Remove a whole BASE tree: unbook every content key `view` held, then
    /// drop its schema, atomically. Reclaiming the bytes of the refs that
    /// reached zero is the CALLER's job (it owns a data root); this reports
    /// which refs those are.
    ///
    /// A missing schema is an error, never a cheerful zero: a typo must not
    /// read as a successful removal (the same rule the file arm applies to a
    /// missing tree directory).
    pub fn remove_view(conn_uri: &str, view: &str) -> Result<PgPurgeReport, String> {
        // A sharded spec names several instances; this tree lives on the one
        // its placement (or its name hash) says, and so does the ledger it
        // has to unbook (see [`resolve_view_uri`]). The ORIGINAL spec stays
        // reachable: the placement row lives on the control instance, not on
        // the resolved one.
        let spec = conn_uri;
        let (home, uri) = resolve_view_home(conn_uri, view)?;
        let conn_uri = &uri;
        let schema = schema_for(view).ok_or_else(|| {
            format!(
                "view name '{view}' incompatible with PG schema naming (empty, or longer than 25 bytes)"
            )
        })?;
        let mut c = Client::connect(conn_uri, NoTls).map_err(|e| {
            format!("cannot reach instance '{home}', which holds view '{view}' ({e})")
        })?;
        let mut tx = c.transaction().map_err(|e| format!("postgres begin {e}"))?;
        let there = tx
            .query(
                "SELECT 1 FROM information_schema.schemata WHERE schema_name = $1",
                &[&schema],
            )
            .map_err(|e| format!("postgres {e}"))?;
        if there.is_empty() {
            return Err(format!(
                "no schema {schema} in the database — '{view}' has no base tree here (a governed name is removed with `view rm` WITHOUT --base; a name this store never had cannot be removed twice)"
            ));
        }
        // Read the refs BEFORE the drop: once the schema is gone the database
        // has no record of what it held (the same reason the file arm reads the
        // tree while the db still exists).
        let entries: i64 = tx
            .query(&format!("SELECT COUNT(*) FROM {schema}.node"), &[])
            .map_err(|e| format!("postgres {e}"))?
            .first()
            .map(|r| r.get::<_, i64>(0))
            .unwrap_or(0);
        let refs: Vec<String> = tx
            .query(
                &format!("SELECT DISTINCT data_ref FROM {schema}.node WHERE data_ref IS NOT NULL"),
                &[],
            )
            .map_err(|e| format!("postgres {e}"))?
            .iter()
            .map(|r| r.get::<_, String>(0))
            .collect();
        let (mut unbooked_refs, mut still_held) = (Vec::new(), 0usize);
        for dr in &refs {
            // One ledger row per content key per VIEW, so a whole-tree teardown
            // decrements once — not once per name. A missing row reads as "no
            // other holder" (it was never booked), matching `ledger_remove_tx`.
            let left: Option<i64> = tx
                .query(
                    &format!(
                        "UPDATE {PG_REFS_TABLE} SET holders = holders - 1 WHERE data_ref=$1 RETURNING holders"
                    ),
                    &[dr],
                )
                .map_err(|e| format!("postgres {e}"))?
                .into_iter()
                .next()
                .map(|r| r.get::<_, i64>(0));
            match left {
                Some(h) if h > 0 => still_held += 1,
                _ => {
                    tx.execute(
                        &format!("DELETE FROM {PG_REFS_TABLE} WHERE data_ref=$1"),
                        &[dr],
                    )
                    .map_err(|e| format!("postgres {e}"))?;
                    unbooked_refs.push(dr.clone());
                }
            }
        }
        // CASCADE is required, not incidental: the schema's three tables ARE
        // the tree, so dropping the schema without them is not a teardown.
        tx.batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
            .map_err(|e| format!("postgres drop schema {schema}: {e}"))?;
        tx.commit()
            .map_err(|e| format!("postgres commit (schema and ledger rolled back): {e}"))?;
        // A fork placed off its base's instance books its holds THERE (see
        // [`ledger_home`]); its tree is gone, so release them. The tree was
        // dropped FIRST on purpose — a failed release now only keeps bytes
        // alive, never frees one this tree named a moment ago.
        if let Some((ledger, ledger_uri)) = ledger_home(spec, view)? {
            if let Err(e) = remote_ledger_release(&ledger_uri, &refs) {
                return Err(format!(
                    "the tree of '{view}' is removed but its {} ledger hold(s) on instance '{ledger}' could not be released ({e}) — those bytes stay booked and are never freed early; run `refs rebuild` once that instance is reachable",
                    crate::cli_style::plural(refs.len(), "hold", "holds")
                ));
            }
        }
        // The name is gone: release its placement so it stops counting
        // against the old instance's balance (best effort, see
        // [`forget_view_placement`]).
        forget_view_placement(spec, view);
        Ok(PgPurgeReport {
            entries: entries.max(0) as u64,
            unbooked: unbooked_refs.len(),
            unbooked_refs,
            still_held,
        })
    }

    // ---- tree copies (fork / graft) ---------------------------------------
    //
    // The file arm's copies (`meta::fork_view_with` / `meta::graft_view`) read
    // and write SEPARATE SQLite databases. Under PG the two trees are two
    // schemas of one database, so the same semantics land as SQL: `fork` is one
    // `INSERT ... SELECT` plus one ledger statement, and `graft` walks the
    // source rows in Rust and inserts fresh rows exactly like the file arm.
    // Because PostgreSQL's DDL is transactional, the fork's copy+booking and
    // the graft's rows+booking each live in ONE transaction: a crash leaves
    // either no tree or a fully copied one, never a half tree with unbooked
    // blobs.
    //
    // Shared on purpose with the SQLite arm: a fork preserves ids AND inode
    // numbers (hard links in the base stay hard links), `seed == false` creates
    // the fork's own empty tree (root only) for a later graft, and both book
    // ONE ledger holder per DISTINCT blob the destination now names.

    /// Does `schema` exist? Asked of `information_schema`, never of a cached
    /// engine: a fork/graft must answer about the store as it is NOW.
    pub fn tree_exists(conn_uri: &str, view: &str) -> Result<bool, String> {
        let conn_uri = &resolve_view_uri(conn_uri, view)?;
        let schema = schema_for(view).ok_or_else(|| {
            format!(
                "view name '{view}' incompatible with PG schema naming (empty, or longer than 25 bytes)"
            )
        })?;
        let mut c =
            Client::connect(conn_uri, NoTls).map_err(|e| format!("postgres connect {e}"))?;
        schema_exists(&mut c, &schema)
    }

    /// Seed an independent tree `name` as a point-in-time copy of the physical
    /// view `base`'s tree. Content bytes are SHARED, not copied: every distinct
    /// `data_ref` in the copy is booked once against the new view in the
    /// cross-view ledger, so a delete in either tree frees a blob only when its
    /// last name in the last holding view disappears.
    ///
    /// Not copied on purpose: `ctrl` (the HA fencing epoch — a fork is a new
    /// view, not a standby replica) and `locks` (transient leases of the source
    /// mount). Inode numbers ARE copied, so hard links inside the base stay hard
    /// links in the fork; new nodes in the fork allocate `ino == row id` off the
    /// sequence this function re-points above the copied ids.
    ///
    /// `seed == false` creates the fork's OWN tree (schema + root) and copies
    /// nothing, so the caller can place a curated subset with [`graft_tree`].
    ///
    /// `instance` (`view fork --pg-instance NAME`) places the fork's tree on
    /// another instance of a multi-instance store than its base's. Unset, or
    /// naming the base's own instance, keeps the fork next to its base — the
    /// one-transaction copy below. Named otherwise, the tree is built on that
    /// instance and every hold it takes is booked in the BASE's instance
    /// ledger (see [`fork_tree_off_instance`]); the placement row records both
    /// homes, which is what every later mount resolves through.
    pub fn fork_tree(
        conn_uri: &str,
        base: &str,
        name: &str,
        seed: bool,
        instance: Option<&str>,
    ) -> Result<crate::meta::ForkStats, String> {
        let (base_home, base_uri) = resolve_view_home(conn_uri, base)?;
        let book = expand_store_spec(conn_uri)?;
        let (target, target_uri) = match instance {
            None => (base_home.clone(), base_uri.clone()),
            Some(req) => match book.by_name(req) {
                Some(i) => (i.name.clone(), i.uri.clone()),
                None => {
                    return Err(format!(
                        "--pg-instance '{req}' is not an instance of {} (instances: {})",
                        book.origin,
                        book.names()
                    ))
                }
            },
        };
        if target != base_home && !seed {
            return Err(format!(
                "an EMPTY fork is filled by `view graft`, which copies names inside ONE database — create it on its base's instance '{base_home}' (omit --pg-instance) to graft into it"
            ));
        }
        if target != base_home {
            return Self::fork_tree_off_instance(
                &book,
                base,
                name,
                &base_home,
                &base_uri,
                &target,
                &target_uri,
            );
        }
        // The fork is a NEW tree: it must land on its base's instance, so
        // record that home BEFORE routing (an unplaced name would hash
        // anywhere, and [`route_multi`] would then refuse the pair). An
        // operator-named instance wins over a stale row, like `view create`.
        place_with_home(conn_uri, name, &target, instance.is_some())?;
        // Both trees must sit on ONE instance: the copy is a single
        // `INSERT ... SELECT` between two schemas (see [`route_multi`]).
        let conn_uri = &route_multi(conn_uri, &[base, name])?;
        let src = schema_for(base).ok_or_else(|| {
            format!(
                "view name '{base}' incompatible with PG schema naming (empty, or longer than 25 bytes)"
            )
        })?;
        let dst = schema_for(name).ok_or_else(|| {
            format!(
                "view name '{name}' incompatible with PG schema naming (empty, or longer than 25 bytes)"
            )
        })?;
        let mut c =
            Client::connect(conn_uri, NoTls).map_err(|e| format!("postgres connect {e}"))?;
        if !schema_exists(&mut c, &src)? {
            return Err(format!(
                "no physical base tree '{base}' in {conn_uri} — a fork copies a physical view tree"
            ));
        }
        if schema_exists(&mut c, &dst)? {
            return Err(format!("fork target '{name}' already exists in {conn_uri}"));
        }
        // Parity with the file arm: an empty source (no root row) is a store
        // shape a fork must refuse, not copy as a tree with no root.
        let has_root: bool = !c
            .query(
                &format!("SELECT 1 FROM {src}.node WHERE parent_id IS NULL LIMIT 1"),
                &[],
            )
            .map_err(|e| format!("postgres {e}"))?
            .is_empty();
        if !has_root {
            return Err(format!(
                "base tree '{base}' has no root row — refusing to fork an empty store"
            ));
        }
        // Create the destination (schema + root + ledger attached), exactly the
        // shape `view create` makes; `seed == false` stops here.
        {
            let eng = PgEngine::open(conn_uri, name, false)
                .map_err(|e| format!("cannot create fork tree '{name}': {e}"))?;
            drop(eng);
        }
        if !seed {
            return Ok(crate::meta::ForkStats { nodes: 1, blobs: 0 });
        }
        let mut tx = c.transaction().map_err(|e| format!("postgres begin {e}"))?;
        // REPLACE the seeded root with the copied rows: ids and inos travel, so
        // the copy is the same tree, not a re-numbered imitation.
        tx.execute(&format!("DELETE FROM {dst}.node"), &[])
            .map_err(|e| format!("postgres {e}"))?;
        tx.execute(
            &format!("INSERT INTO {dst}.node ({COLS}) SELECT {COLS} FROM {src}.node ORDER BY id"),
            &[],
        )
        .map_err(|e| format!("postgres copy into {name}: {e}"))?;
        // Explicit ids do not advance BIGSERIAL; re-point it above the copied
        // maximum or the first new node in the fork collides with a copy.
        let _ = tx
            .query(
                &format!(
                    "SELECT setval(pg_get_serial_sequence('{dst}.node','id'), \
                     COALESCE((SELECT MAX(id) FROM {dst}.node), 1))"
                ),
                &[],
            )
            .map_err(|e| format!("postgres sequence {name}: {e}"))?;
        let nodes: i64 = tx
            .query(&format!("SELECT COUNT(*) FROM {dst}.node"), &[])
            .map_err(|e| format!("postgres {e}"))?[0]
            .get(0);
        let blobs: i64 = tx
            .query(
                &format!(
                    "SELECT COUNT(DISTINCT data_ref) FROM {dst}.node WHERE data_ref IS NOT NULL"
                ),
                &[],
            )
            .map_err(|e| format!("postgres {e}"))?[0]
            .get(0);
        // Book the fork's own hold on every distinct blob. One row per content
        // key per VIEW (the base already holds its own), exactly like
        // `ledger_add_tx` on a 0->1 name count.
        tx.execute(
            &format!(
                "INSERT INTO {PG_REFS_TABLE} (data_ref, holders) \
                 SELECT data_ref, 1 FROM (SELECT DISTINCT data_ref FROM {dst}.node \
                 WHERE data_ref IS NOT NULL) s \
                 ON CONFLICT (data_ref) DO UPDATE SET holders = {PG_REFS_TABLE}.holders + 1"
            ),
            &[],
        )
        .map_err(|e| format!("cannot book the fork's blobs in the ledger: {e}"))?;
        tx.commit()
            .map_err(|e| format!("postgres commit (fork and ledger rolled back): {e}"))?;
        Ok(crate::meta::ForkStats { nodes, blobs })
    }

    /// The off-instance half of [`Self::fork_tree`]: the base's rows are read
    /// from ONE snapshot on its instance and rebuilt as a fresh tree on
    /// `target_home` — a `postgres://` connection cannot `INSERT ... SELECT`
    /// across two databases the way the same-instance copy does.
    ///
    /// Order, and what each failure leaves behind:
    ///
    /// 1. build the tree on the target (a failure drops it: nothing changed);
    /// 2. book one hold per distinct blob in the BASE's instance ledger — the
    ///    ledger the base's deletes consult, so a delete there frees a byte only
    ///    once this fork has let go of it too (a failure drops the tree);
    /// 3. write the routing row (a failure drops the tree; holds already booked
    ///    stay, which only keeps bytes alive until `refs rebuild`).
    ///
    /// The target keeps NO ledger of its own for this fork: every later release
    /// goes back to the base's instance as well (`PgEngine::settle_release`).
    fn fork_tree_off_instance(
        book: &PgBook,
        base: &str,
        name: &str,
        base_home: &str,
        base_uri: &str,
        target_home: &str,
        target_uri: &str,
    ) -> Result<crate::meta::ForkStats, String> {
        let src = schema_for(base).ok_or_else(|| {
            format!(
                "view name '{base}' incompatible with PG schema naming (empty, or longer than 25 bytes)"
            )
        })?;
        let dst = schema_for(name).ok_or_else(|| {
            format!(
                "view name '{name}' incompatible with PG schema naming (empty, or longer than 25 bytes)"
            )
        })?;
        // Both instances are dialled before anything is written: a shard that
        // cannot be reached is reported as exactly that, with nothing changed
        // on either side.
        let mut sc = Client::connect(base_uri, NoTls).map_err(|e| {
            format!("cannot reach instance '{base_home}' holding the base tree: {e}")
        })?;
        let mut tc = Client::connect(target_uri, NoTls).map_err(|e| {
            format!(
                "cannot reach instance '{target_home}' for the fork's tree: {e}"
            )
        })?;
        if !schema_exists(&mut sc, &src)? {
            return Err(format!(
                "no physical base tree '{base}' on instance '{base_home}' — a fork copies a physical view tree"
            ));
        }
        if schema_exists(&mut sc, &dst)? || schema_exists(&mut tc, &dst)? {
            return Err(format!(
                "fork target '{name}' already exists — pick another name"
            ));
        }
        // One SELECT, so one snapshot: the copy is the base as of one instant,
        // whatever a mounted client writes to it meanwhile.
        let rows = read_graft_rows(&mut sc, &src)?;
        drop(sc);
        if !rows.iter().any(|r| r.parent_id.is_none()) {
            return Err(format!(
                "base tree '{base}' has no root row — refusing to fork an empty store"
            ));
        }
        let mut blobs: Vec<String> = rows.iter().filter_map(|r| r.data_ref.clone()).collect();
        blobs.sort();
        blobs.dedup();
        // 1) The tree. Provisioned through the engine (schema, tables, root,
        // ledger table — the shape `view create` makes), then the rows land in
        // ONE transaction on the target.
        let built = (|| -> Result<(), String> {
            drop(
                PgEngine::open(target_uri, name, false)
                    .map_err(|e| format!("cannot create fork tree '{name}': {e}"))?,
            );
            let mut tx = tc
                .transaction()
                .map_err(|e| format!("postgres begin {e}"))?;
            tx.execute(&format!("DELETE FROM {dst}.node"), &[])
                .map_err(|e| format!("postgres {e}"))?;
            {
                let st = tx
                    .prepare(&format!(
                        "INSERT INTO {dst}.node ({COLS}) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)"
                    ))
                    .map_err(|e| format!("postgres prepare insert into {name}: {e}"))?;
                // Explicit ids, including the root's NULL parent: the array is
                // typed by hand because the first element alone (`&i64`) would
                // pin it to non-optional values.
                for r in &rows {
                    let params: [&(dyn ToSql + Sync); 13] = [
                        &r.id,
                        &r.parent_id,
                        &r.name,
                        &r.is_dir,
                        &r.data_ref,
                        &r.link_target,
                        &r.mode,
                        &r.uid,
                        &r.gid,
                        &r.mtime,
                        &r.atime,
                        &r.ctime,
                        &r.ino,
                    ];
                    tx.execute(&st, &params)
                        .map_err(|e| format!("postgres copy into {name}: {e}"))?;
                }
            }
            // Explicit ids do not advance BIGSERIAL; re-point it above the copied
            // maximum or the first new node in the fork collides with a copy.
            tx.query(
                &format!(
                    "SELECT setval(pg_get_serial_sequence('{dst}.node','id'), \
                     COALESCE((SELECT MAX(id) FROM {dst}.node), 1))"
                ),
                &[],
            )
            .map_err(|e| format!("postgres sequence {name}: {e}"))?;
            tx.commit()
                .map_err(|e| format!("postgres commit (fork tree rolled back): {e}"))
        })();
        // Anything left on the target after a failed step is removed, so a
        // retry of the same name starts from nothing.
        let mut undo = |what: &str| {
            let _ = tc.batch_execute(&format!("DROP SCHEMA IF EXISTS {dst} CASCADE"));
            format!(
                "{what}; the fork tree built on '{target_home}' was dropped and nothing changed — safe to retry"
            )
        };
        if let Err(e) = built {
            return Err(undo(&e));
        }
        // 2) The holds, in the ledger the base's deletes consult.
        if let Err(e) = remote_ledger_add_many(base_uri, &blobs) {
            return Err(undo(&e));
        }
        // 3) The routing row: home = the shard, ledger = the base's instance.
        if let Err(e) = write_placement(book, name, target_home, Some(base_home), true) {
            let _ = tc.batch_execute(&format!("DROP SCHEMA IF EXISTS {dst} CASCADE"));
            // Without the placement row nothing names the ledger home, so the
            // holds just booked would keep bytes alive for nobody. Give them
            // back (best effort); a failed release is the safe side and
            // `refs rebuild` trims whatever is left.
            let released = remote_ledger_release(base_uri, &blobs).is_ok();
            return Err(format!(
                "{e}; the fork tree built on '{target_home}' was dropped and the {} ledger hold(s) booked on '{base_home}' were {}",
                blobs.len(),
                if released {
                    "released again".to_string()
                } else {
                    "not released — they only keep those bytes alive, and `refs rebuild` trims them".to_string()
                }
            ));
        }
        Ok(crate::meta::ForkStats {
            nodes: rows.len() as i64,
            blobs: blobs.len() as i64,
        })
    }

    /// One node row of a PG tree being read for a graft (same shape as the file
    /// arm's private `GraftRow`): see the module-level [`GraftPgRow`].
    ///
    /// Mutable state of one graft transaction: see the module-level
    /// [`GraftCtx`].
    ///
    /// Graft a curated subset of `src`'s tree into the tree of `dst`: for every
    /// [`crate::meta::GraftItem`], copy that entry (a directory brings its
    /// subtree) to `dest/<dst>`, renaming it to the destination basename.
    /// Bytes are shared — every distinct `data_ref` is booked exactly like a
    /// fork's, so the destination never owns a delete the source does not know
    /// about and the object is freed only when no view names it.
    ///
    /// All-or-nothing: the source is read first (one statement, so one
    /// snapshot) and the whole plan lands in ONE transaction; a bad line writes
    /// nothing. Missing parent directories under `dest` are created (0755).
    /// `skip_existing` turns a conflict into "leave what is there and keep
    /// going", merging into an existing directory and skipping colliding files.
    pub fn graft_tree(
        conn_uri: &str,
        dst: &str,
        src: &str,
        items: &[crate::meta::GraftItem],
        dest: &str,
        skip_existing: bool,
    ) -> Result<crate::meta::GraftStats, String> {
        if items.is_empty() {
            return Err("empty graft plan — nothing to copy".to_string());
        }
        // A graft books every blob it copies next to the tree it copies FROM.
        // A fork placed off its base's instance keeps its ledger with the base
        // instead (see [`ledger_home`]), so a booking here would land in a
        // ledger nobody consults and the fork's later delete would free a byte
        // the source still names. Refuse before anything is read.
        if ledger_home(conn_uri, dst)?.is_some() {
            return Err(format!(
                "fork '{dst}' is placed on another instance than its base and books its shared objects there — a graft cannot add names to it. Re-create the fork on the instance of the tree you graft from (omit --pg-instance, or name that instance) to graft into it"
            ));
        }
        // Same one-instance rule as a fork: the plan is read from one schema and
        // written into another schema of the SAME database (see [`route_multi`]).
        let conn_uri = &route_multi(conn_uri, &[src, dst])?;
        let src_s = schema_for(src).ok_or_else(|| {
            format!(
                "view name '{src}' incompatible with PG schema naming (empty, or longer than 25 bytes)"
            )
        })?;
        let dst_s = schema_for(dst).ok_or_else(|| {
            format!(
                "view name '{dst}' incompatible with PG schema naming (empty, or longer than 25 bytes)"
            )
        })?;
        let mut c =
            Client::connect(conn_uri, NoTls).map_err(|e| format!("postgres connect {e}"))?;
        if !schema_exists(&mut c, &src_s)? {
            return Err(format!(
                "no source tree '{src}' in {conn_uri} — a graft copies names out of a physical view tree"
            ));
        }
        if !schema_exists(&mut c, &dst_s)? {
            return Err(format!(
                "no destination tree '{dst}' in {conn_uri} — a graft lands in a base view or a fork (a lens/alias has no tree of its own)"
            ));
        }
        let dest_prefix = if dest.trim().is_empty() {
            String::new()
        } else {
            crate::meta::normalize_plan_path(dest)?
        };
        let rows = read_graft_rows(&mut c, &src_s)?;
        let root = rows
            .iter()
            .find(|r| r.parent_id.is_none())
            .map(|r| r.id)
            .ok_or_else(|| {
                format!(
                    "source tree '{src}' has no root row — refusing to graft from an empty store"
                )
            })?;
        let children = graft_children(&rows);
        // Resolve every source path BEFORE writing anything, so a typo on line
        // 900 of a 100k-line plan cannot leave a half-grafted tree behind.
        let mut plan: Vec<(usize, String)> = Vec::with_capacity(items.len());
        for it in items {
            let idx = graft_resolve(&rows, &children, root, &it.src)
                .ok_or_else(|| format!("'{}' does not exist in view '{src}'", it.src))?;
            let full = if dest_prefix.is_empty() {
                it.dst.clone()
            } else {
                format!("{dest_prefix}/{}", it.dst)
            };
            plan.push((idx, full));
        }
        let mut tx = c.transaction().map_err(|e| format!("postgres begin {e}"))?;
        let dst_root: i64 = tx
            .query(
                &format!("SELECT id FROM {dst_s}.node WHERE parent_id IS NULL ORDER BY id LIMIT 1"),
                &[],
            )
            .map_err(|e| format!("postgres {e}"))?
            .first()
            .map(|r| r.get::<_, i64>(0))
            .ok_or_else(|| {
                format!("destination tree '{dst}' has no root row — refusing to graft into it")
            })?;
        // Fresh ids/ino numbers start ABOVE both existing id space and existing
        // inode numbers, so a graft never collides with rows copied by an
        // earlier fork (whose inos came from another tree).
        let max_id: i64 = tx
            .query(
                &format!("SELECT COALESCE(MAX(id),0) FROM {dst_s}.node"),
                &[],
            )
            .map_err(|e| format!("postgres {e}"))?[0]
            .get(0);
        let max_ino: i64 = tx
            .query(
                &format!("SELECT COALESCE(MAX(ino),0) FROM {dst_s}.node"),
                &[],
            )
            .map_err(|e| format!("postgres {e}"))?[0]
            .get(0);
        let mut ctx = GraftCtx {
            next: max_id.max(max_ino) + 1,
            skip_existing,
            stats: crate::meta::GraftStats::default(),
            blobs: std::collections::HashSet::new(),
            inos: HashMap::new(),
        };
        // What the destination ALREADY names, read before a single grafted row
        // lands: the ledger counts holders per view, so these blobs must not be
        // booked again by this graft (see the booking loop below).
        let held_before: std::collections::HashSet<String> = tx
            .query(
                &format!("SELECT DISTINCT data_ref FROM {dst_s}.node WHERE data_ref IS NOT NULL"),
                &[],
            )
            .map_err(|e| format!("cannot size the destination tree: {e}"))?
            .iter()
            .map(|r| r.get::<_, String>(0))
            .collect();
        for (idx, full) in &plan {
            let (parent_path, name) = match full.rfind('/') {
                Some(k) => (&full[..k], &full[k + 1..]),
                None => ("", full.as_str()),
            };
            let parent = Self::graft_ensure_dir(&mut tx, &dst_s, parent_path, dst_root, &mut ctx)?;
            Self::graft_copy(
                &mut tx, &dst_s, &rows, &children, *idx, parent, name, &mut ctx,
            )?;
        }
        // Book the destination's hold on every blob it now names. The ledger
        // counts HOLDERS PER VIEW, not names, so a blob the destination already
        // named before this graft (a second graft into the same fork, or a
        // curated copy beside an earlier one) must NOT be booked again — that
        // would leave a holder nobody ever unbooks and the object would never be
        // freed. If the SOURCE view was never booked (a store predating the
        // ledger and never rebuilt), book it first — otherwise its last-name
        // delete would free a blob this graft still names.
        for dr in &ctx.blobs {
            let booked: bool = !tx
                .query(
                    &format!("SELECT 1 FROM {PG_REFS_TABLE} WHERE data_ref=$1 LIMIT 1"),
                    &[dr],
                )
                .map_err(|e| format!("postgres {e}"))?
                .is_empty();
            if !booked {
                ledger_add_tx(&mut tx, dr).map_err(write_err_str)?;
                ledger_add_tx(&mut tx, dr).map_err(write_err_str)?;
            } else if !held_before.contains(dr) {
                ledger_add_tx(&mut tx, dr).map_err(write_err_str)?;
            }
        }
        // The rows carried explicit ids: re-point the sequence so the next
        // create_node in the destination cannot collide with a grafted row.
        let _ = tx
            .query(
                &format!(
                    "SELECT setval(pg_get_serial_sequence('{dst_s}.node','id'), \
                     COALESCE((SELECT MAX(id) FROM {dst_s}.node), 1))"
                ),
                &[],
            )
            .map_err(|e| format!("postgres sequence {dst}: {e}"))?;
        tx.commit()
            .map_err(|e| format!("postgres commit (graft and ledger rolled back): {e}"))?;
        ctx.stats.blobs = ctx.blobs.len() as i64;
        Ok(ctx.stats)
    }

    /// `mkdir -p` inside the destination tree: walk `path` from `root`, creating
    /// any missing directory. Returns the directory's row id.
    fn graft_ensure_dir(
        tx: &mut postgres::Transaction<'_>,
        schema: &str,
        path: &str,
        root: i64,
        ctx: &mut GraftCtx,
    ) -> Result<i64, String> {
        let mut cur = root;
        if path.is_empty() {
            return Ok(cur);
        }
        for comp in path.split('/') {
            let found: Option<(i64, i64)> = tx
                .query(
                    &format!("SELECT id,is_dir FROM {schema}.node WHERE parent_id=$1 AND name=$2"),
                    &[&cur, &comp],
                )
                .map_err(|e| format!("cannot read the destination tree: {e}"))?
                .first()
                .map(|r| (r.get(0), r.get(1)));
            match found {
                Some((id, is_dir)) if is_dir != 0 => cur = id,
                Some(_) => {
                    return Err(format!(
                        "'{comp}' in the destination path is a file, not a directory"
                    ))
                }
                None => {
                    let id = ctx.next;
                    ctx.next += 1;
                    let t = now();
                    let uid = crate::platform::getuid() as i64;
                    let gid = crate::platform::getgid() as i64;
                    let no_ref: Option<String> = None;
                    let no_link: Option<String> = None;
                    tx.execute(
                        &format!(
                            "INSERT INTO {schema}.node ({COLS}) \
                             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)"
                        ),
                        &[
                            &id, &cur, &comp, &1i64, &no_ref, &no_link, &0o0755i64, &uid, &gid, &t,
                            &t, &t, &id,
                        ],
                    )
                    .map_err(|e| {
                        format!("cannot create directory '{comp}' in the destination: {e}")
                    })?;
                    ctx.stats.nodes += 1;
                    ctx.stats.dirs += 1;
                    cur = id;
                }
            }
        }
        Ok(cur)
    }

    /// Copy one source entry (and, for a directory, its whole subtree) under
    /// `parent` as `name`. Rows get fresh ids/ino numbers in the destination;
    /// the source's bytes are referenced, never copied.
    #[allow(clippy::too_many_arguments)]
    fn graft_copy(
        tx: &mut postgres::Transaction<'_>,
        schema: &str,
        rows: &[GraftPgRow],
        children: &HashMap<i64, Vec<usize>>,
        idx: usize,
        parent: i64,
        name: &str,
        ctx: &mut GraftCtx,
    ) -> Result<(), String> {
        let r = &rows[idx];
        let existing: Option<(i64, i64)> = tx
            .query(
                &format!("SELECT id,is_dir FROM {schema}.node WHERE parent_id=$1 AND name=$2"),
                &[&parent, &name],
            )
            .map_err(|e| format!("cannot read the destination tree: {e}"))?
            .first()
            .map(|x| (x.get(0), x.get(1)));
        let dir_id = match existing {
            None => {
                let id = ctx.next;
                ctx.next += 1;
                let ino = *ctx.inos.entry(r.ino).or_insert(id);
                tx.execute(
                    &format!(
                        "INSERT INTO {schema}.node ({COLS}) \
                         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)"
                    ),
                    &[
                        &id,
                        &parent,
                        &name,
                        &r.is_dir,
                        &r.data_ref,
                        &r.link_target,
                        &r.mode,
                        &r.uid,
                        &r.gid,
                        &r.mtime,
                        &r.atime,
                        &r.ctime,
                        &ino,
                    ],
                )
                .map_err(|e| format!("cannot graft '{name}': {e}"))?;
                ctx.stats.nodes += 1;
                if r.is_dir != 0 {
                    ctx.stats.dirs += 1;
                }
                if let Some(dr) = &r.data_ref {
                    ctx.blobs.insert(dr.clone());
                }
                if r.is_dir == 0 {
                    return Ok(());
                }
                id
            }
            Some((id, is_dir)) => {
                if !ctx.skip_existing {
                    return Err(format!(
                        "'{name}' already exists in the destination — rename it in the plan or pass --skip-existing"
                    ));
                }
                if is_dir == 0 || r.is_dir == 0 {
                    ctx.stats.skipped += 1;
                    return Ok(());
                }
                // Both are directories: keep the one already there and merge the
                // missing children into it (re-running a curation script must not
                // fail on the skeleton it made last time).
                id
            }
        };
        if let Some(kids) = children.get(&r.id) {
            for k in kids {
                let child_name = rows[*k].name.clone();
                Self::graft_copy(tx, schema, rows, children, *k, dir_id, &child_name, ctx)?;
            }
        }
        Ok(())
    }

    // ---- POSIX advisory locks ---------------------------------------------

    /// Carve `[s, e]` out of `(ino, owner)`'s lock rows, keeping the parts of
    /// each overlapped row outside the cut.
    ///
    /// Same contract as `MetaEngine::cut_owner_range`: a `DELETE` on the overlap
    /// predicate drops the WHOLE row, so unlocking the middle of a range used to
    /// give up the owner's locks on both flanks. The two remainders are inserted
    /// first and provably survive the follow-up `DELETE`: the head ends at `s-1`
    /// (fails `l_end>=$4`) and the tail starts at `e+1` (fails `l_start<=$3`).
    ///
    /// Neither remainder is emitted when it cannot exist — `s == 0` leaves no
    /// head, `e == i64::MAX` (the clamped "to EOF" form) leaves no tail — and
    /// that short-circuit is load-bearing beyond saving a round trip: `e + 1`
    /// must never be computed. PostgreSQL folds an expression built only from
    /// parameters at executor start, before any row is scanned, so `SELECT $3+1`
    /// would raise `22003 bigint out of range` even with the `l_end>$3` guard
    /// filtering every row away.
    ///
    /// The remainders are spelled `$4::bigint - 1` instead of `$4 - 1`: inside a
    /// SELECT list the column type does not constrain the expression, so a bare
    /// parameter only meets the unknown literal `1` and PostgreSQL settles on
    /// `integer` — which then rejects the i64 the driver binds. The cast pins the
    /// parameter itself to the column type.
    fn cut_owner_range(
        &self,
        tx: &mut WriteTx<'_, '_>,
        ino: i64,
        owner: i64,
        s: i64,
        e: i64,
    ) -> Result<(), WriteErr> {
        let locks = self.t("locks");
        if s > 0 {
            tx.execute(
                &format!(
                    "INSERT INTO {locks} (ino,owner,sid,l_start,l_end,pid,ltype,expires_at)
                     SELECT ino,owner,sid,l_start,$4::bigint-1,pid,ltype,expires_at FROM {locks}
                     WHERE ino=$1 AND owner=$2 AND l_start<=$3 AND l_end>=$4 AND l_start<$4"
                ),
                &[&ino, &owner, &e, &s],
            )?;
        }
        if e < i64::MAX {
            tx.execute(
                &format!(
                    "INSERT INTO {locks} (ino,owner,sid,l_start,l_end,pid,ltype,expires_at)
                     SELECT ino,owner,sid,$3::bigint+1,l_end,pid,ltype,expires_at FROM {locks}
                     WHERE ino=$1 AND owner=$2 AND l_start<=$3 AND l_end>=$4 AND l_end>$3"
                ),
                &[&ino, &owner, &e, &s],
            )?;
        }
        tx.execute(
            &format!("DELETE FROM {locks} WHERE ino=$1 AND owner=$2 AND l_start<=$3 AND l_end>=$4"),
            &[&ino, &owner, &e, &s],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn lock_op(
        &self,
        ino: i64,
        owner: u64,
        start: u64,
        end: u64,
        ty: LockType,
        pid: u32,
        sid: u64,
    ) -> Result<Option<LockConflict>, MetaError> {
        let locks = self.t("locks");
        let now = now();
        // Lease sweep + conflict SELECT + own-range DELETE + INSERT run in
        // one SSI tx. Two clients racing for the same (ino, range) get one
        // side aborted and re-run: the retry then sees the winner's INSERT
        // and correctly returns the LockConflict (or succeeds if the winner
        // was for a disjoint range). Locks across DIFFERENT inodes never
        // conflict because their rows are disjoint.
        self.with_serial_retry(|tx| {
            tx.execute(
                &format!("DELETE FROM {locks} WHERE expires_at < $1"),
                &[&now],
            )?;
            let s = start.min(i64::MAX as u64) as i64;
            let e = end.min(i64::MAX as u64) as i64;
            let owner_i = owner as i64;
            match ty {
                LockType::Unlock => {
                    // Byte-range semantics, not row-level: only `[s, e]` leaves.
                    self.cut_owner_range(tx, ino, owner_i, s, e)?;
                }
                LockType::Read | LockType::Write => {
                    let want_write = ty.to_u8() as i64 == 1;
                    let conflict_sql = format!(
                        "SELECT l_start, l_end, ltype, pid FROM {locks}
                         WHERE ino=$1 AND owner<>$2 AND l_start<=$3 AND l_end>=$4
                           AND ($5::bigint = 1 OR ltype = 1) LIMIT 1"
                    );
                    let conflict: Option<(i64, i64, i64, i64)> = tx
                        .query(
                            &conflict_sql,
                            &[&ino, &owner_i, &e, &s, &(want_write as i64)],
                        )?
                        .into_iter()
                        .next()
                        .map(|r| (r.get(0), r.get(1), r.get::<_, i64>(2), r.get::<_, i64>(3)));
                    if let Some((cs, ce, ct, cp)) = conflict {
                        return Ok(Some(LockConflict {
                            start: cs.max(0) as u64,
                            end: ce.max(0) as u64,
                            ty: LockType::from_u8(ct as u8).unwrap_or(LockType::Read),
                            pid: cp as u32,
                        }));
                    }
                    // Convert: cut the requested interval out of this owner's
                    // rows (its flanks stay locked), then insert the new type.
                    self.cut_owner_range(tx, ino, owner_i, s, e)?;
                    tx.execute(
                        &format!(
                            "INSERT INTO {locks} (ino,owner,sid,l_start,l_end,pid,ltype,expires_at)
                             VALUES ($1,$2,$3,$4,$5,$6,$7,$8)"
                        ),
                        &[
                            &ino,
                            &owner_i,
                            &(sid as i64),
                            &s,
                            &e,
                            &(pid as i64),
                            &(ty.to_u8() as i64),
                            &(now + lease_secs()),
                        ],
                    )?;
                }
            }
            Ok(None)
        })
    }

    pub fn get_lock(
        &self,
        ino: i64,
        owner: u64,
        start: u64,
        end: u64,
        ty: LockType,
    ) -> Option<LockConflict> {
        let locks = self.t("locks");
        let now = now();
        let s = start.min(i64::MAX as u64) as i64;
        let e = end.min(i64::MAX as u64) as i64;
        let want_write = ty.to_u8() as i64 == 1;
        // Pure read: fan out on the read pool at READ COMMITTED.
        //
        // `$6` is declared `::bigint`, so it must be BOUND as an integer:
        // `bool::to_sql` only knows the `bool` type, and passing the flag straight
        // through made the whole query fail — which the `.ok()` below turned into
        // the answer "no conflict". Every `F_GETLK` on a PG-backed mount
        // therefore reported a free range, and the caller's `struct flock` came
        // back `F_UNLCK` no matter who held the lock.
        let rows = self.with_read(|c| {
            Some(c.query(
                &format!(
                    "SELECT l_start, l_end, ltype, pid FROM {locks}
                     WHERE ino=$1 AND owner<>$2 AND expires_at>=$3 AND l_start<=$4 AND l_end>=$5
                       AND ($6::bigint = 1 OR ltype = 1) LIMIT 1"
                ),
                &[&ino, &(owner as i64), &now, &e, &s, &(want_write as i64)],
            ))
        });
        match rows {
            Some(Ok(rows)) => rows.into_iter().next().map(|r| {
                let cs: i64 = r.get(0);
                let ce: i64 = r.get(1);
                let ct: i64 = r.get(2);
                let cp: i64 = r.get(3);
                LockConflict {
                    start: cs.max(0) as u64,
                    end: ce.max(0) as u64,
                    ty: LockType::from_u8(ct as u8).unwrap_or(LockType::Read),
                    pid: cp as u32,
                }
            }),
            // The trait's answer type has no room for "I could not ask", so the
            // distinction can only go to the log. Silence here is what made this
            // bug last for months: a broken query looked like an empty table.
            Some(Err(err)) => {
                eprintln!("pg get_lock({ino}, [{s},{e}]) failed: {err}");
                None
            }
            // Not even a connection: the read lane is gone and the writer pool is
            // full. Same answer to the caller, different line in the log, because
            // the two need different fixes.
            None => {
                eprintln!(
                    "pg get_lock({ino}, [{s},{e}]): no read connection available, answering 'no conflict'"
                );
                None
            }
        }
    }

    pub fn release_locks_of_owner(&self, owner: u64) {
        let locks = self.t("locks");
        let _ = self.with_serial_retry(|tx| {
            tx.execute(
                &format!("DELETE FROM {locks} WHERE owner=$1"),
                &[&(owner as i64)],
            )?;
            Ok(())
        });
    }

    pub fn renew_locks(&self, sid: u64) {
        let locks = self.t("locks");
        let now = now();
        let _ = self.with_serial_retry(|tx| {
            tx.execute(
                &format!("UPDATE {locks} SET expires_at=$1 WHERE sid=$2"),
                &[&(now + lease_secs()), &(sid as i64)],
            )?;
            Ok(())
        });
    }

    pub fn release_locks_of_session(&self, sid: u64) {
        let locks = self.t("locks");
        let _ = self.with_serial_retry(|tx| {
            tx.execute(
                &format!("DELETE FROM {locks} WHERE sid=$1"),
                &[&(sid as i64)],
            )?;
            Ok(())
        });
    }

    pub fn sweep_expired_locks(&self, now_secs: i64) {
        let locks = self.t("locks");
        let _ = self.with_serial_retry(|tx| {
            tx.execute(
                &format!("DELETE FROM {locks} WHERE expires_at < $1"),
                &[&now_secs],
            )?;
            Ok(())
        });
    }
}

/// Walk ancestors of `new_parent` looking for `src_id`; if we reach it, moving
/// would create a cycle. Runs inside the rename transaction.
///
/// Errors are typed as [`WriteErr`] so the caller's `with_serial_retry` body
/// can distinguish an SSI abort on the ancestor walk (retry the whole rename)
/// from a genuine `BadParentCycle` / db failure (propagate to the client).
fn is_descendant_tx(
    tx: &mut postgres::Transaction<'_>,
    node: &str,
    new_parent: i64,
    src_id: i64,
) -> Result<bool, WriteErr> {
    let mut cur = new_parent;
    for _ in 0..4096 {
        if cur == src_id {
            return Ok(true);
        }
        let parent: Option<i64> = tx
            .query(
                &format!("SELECT parent_id FROM {node} WHERE id=$1"),
                &[&cur],
            )?
            .into_iter()
            .next()
            .and_then(|r| r.get(0));
        match parent {
            Some(p) => cur = p,
            None => return Ok(false),
        }
    }
    Ok(false)
}

/// How many names THIS view still holds for `dr` (inside the caller's tx,
/// before/after the node write it brackets). Used to detect the 0->1 and 1->0
/// transitions that decide when the shared ledger is booked/released.
fn view_name_count<T: TxSql>(tx: &mut T, node: &str, dr: &str) -> Result<i64, WriteErr> {
    Ok(tx
        .tq(
            &format!("SELECT COUNT(*) FROM {node} WHERE data_ref=$1"),
            &[&dr],
        )?
        .first()
        .map(|r| r.get::<_, i64>(0))
        .unwrap_or(0))
}

/// Book this view as a holder of `dr` (call when its name count goes 0->1, in
/// the same tx as the node INSERT). `ON CONFLICT DO UPDATE` keeps the row
/// atomic under concurrent holders from other views; an SSI clash retries the
/// whole body.
fn ledger_add_tx<T: TxSql>(tx: &mut T, dr: &str) -> Result<(), WriteErr> {
    tx.te(
        &format!(
            "INSERT INTO {PG_REFS_TABLE} (data_ref, holders) VALUES ($1, 1)
             ON CONFLICT (data_ref) DO UPDATE SET holders = {PG_REFS_TABLE}.holders + 1"
        ),
        &[&dr],
    )?;
    Ok(())
}

/// Drop this view's hold on `dr` (call when its LAST name in the view is
/// removed, same tx as the node DELETE). Returns `Some(dr)` when no view holds
/// it anymore (caller GCs) and `None` when another still does. A missing row is
/// "no other holder", matching the pre-ledger single-view behaviour.
fn ledger_remove_tx<T: TxSql>(tx: &mut T, dr: &str) -> Result<Option<String>, WriteErr> {
    let left: Option<i64> = tx
        .tq(
            &format!("UPDATE {PG_REFS_TABLE} SET holders = holders - 1 WHERE data_ref=$1 RETURNING holders"),
            &[&dr],
        )?
        .into_iter()
        .next()
        .map(|r| r.get::<_, i64>(0));
    match left {
        Some(h) if h <= 0 => {
            tx.te(
                &format!("DELETE FROM {PG_REFS_TABLE} WHERE data_ref=$1"),
                &[&dr],
            )?;
            Ok(Some(dr.to_string()))
        }
        Some(_) => Ok(None),
        // No ledger row: never booked against a shared key -> free it as the
        // pre-ledger engine did for every private object.
        None => Ok(Some(dr.to_string())),
    }
}

/// What a write transaction decided about a content key whose LAST name in
/// this view it removed.
enum Released {
    /// Another view still holds the key: nothing to free.
    Held,
    /// No view holds it any more: the caller may free the bytes.
    Free(String),
    /// The hold is booked on ANOTHER instance (a fork placed off its base's
    /// instance, see [`ledger_home`]). The tree write commits FIRST — the
    /// reverse order could leave a committed name with its hold already gone,
    /// the direction that frees live bytes — so the release runs after it.
    Remote(String),
}

/// Open a session to a ledger database, tagged so `pg_stat_activity` tells
/// these bookings (and the fork's idle ledger pool) apart from tree traffic.
fn ledger_session(uri: &str) -> Result<Client, postgres::Error> {
    let mut cfg = postgres::Config::from_str(uri)?;
    cfg.application_name("grovefs-ledger");
    cfg.connect(NoTls)
}

/// Take one hold on `dr` in the ledger of ANOTHER instance: a fork placed off
/// its base's instance books with its base. Own transaction on a session the
/// caller supplies ([`PgEngine::ledger_conn`] pools them; one-shot callers
/// open their own) — a PostgreSQL transaction cannot span two databases, which
/// is why the caller orders this against its own tree write (see [`Released`]).
fn remote_ledger_add_on(c: &mut Client, dr: &str) -> Result<(), String> {
    let mut tx = c
        .transaction()
        .map_err(|e| format!("postgres begin: {e}"))?;
    ledger_add_tx(&mut tx, dr).map_err(write_err_str)?;
    tx.commit()
        .map_err(|e| format!("postgres commit (ledger hold): {e}"))
}

/// Take one hold per key in `drs` in the ledger of ANOTHER instance, in one
/// statement (a fork just built on a shard books every blob it names with its
/// base at once). Atomic per row under concurrent holders.
fn remote_ledger_add_many(uri: &str, drs: &[String]) -> Result<(), String> {
    if drs.is_empty() {
        return Ok(());
    }
    let mut c = ledger_session(uri).map_err(|e| {
        format!(
            "cannot reach the ledger instance {} to book the fork's holds ({e})",
            redact_uri(uri)
        )
    })?;
    c.execute(
        &format!(
            "INSERT INTO {PG_REFS_TABLE} (data_ref, holders) \
             SELECT k, 1 FROM unnest($1::text[]) AS k \
             ON CONFLICT (data_ref) DO UPDATE SET holders = {PG_REFS_TABLE}.holders + 1"
        ),
        &[&drs.to_vec()],
    )
    .map_err(|e| format!("cannot book the fork's holds in the ledger: {e}"))?;
    Ok(())
}

/// Drop one hold per key in `drs` in the ledger of ANOTHER instance, and
/// report how many keys reached zero holders there (each one a byte the
/// caller may free). Two statements, one transaction: the `DELETE` re-checks
/// `holders <= 0` after any concurrent booker's row lock, so of two racing
/// releasers exactly the one that sees the empty row frees it.
fn remote_ledger_release(uri: &str, drs: &[String]) -> Result<usize, String> {
    if drs.is_empty() {
        return Ok(0);
    }
    let mut c = ledger_session(uri).map_err(|e| {
        format!(
            "cannot reach the ledger instance {} to release a hold ({e})",
            redact_uri(uri)
        )
    })?;
    remote_ledger_release_on(&mut c, drs)
}

/// [`remote_ledger_release`] over a session the caller already holds (the
/// fork's pooled one — see [`PgEngine::ledger_conn`]).
fn remote_ledger_release_on(c: &mut Client, drs: &[String]) -> Result<usize, String> {
    let keys: Vec<String> = drs.to_vec();
    let mut tx = c
        .transaction()
        .map_err(|e| format!("postgres begin: {e}"))?;
    tx.execute(
        &format!("UPDATE {PG_REFS_TABLE} SET holders = holders - 1 WHERE data_ref = ANY($1)"),
        &[&keys],
    )
    .map_err(|e| format!("cannot release ledger holds: {e}"))?;
    let freed = tx
        .execute(
            &format!("DELETE FROM {PG_REFS_TABLE} WHERE data_ref = ANY($1) AND holders <= 0"),
            &[&keys],
        )
        .map_err(|e| format!("cannot release ledger holds: {e}"))?;
    tx.commit()
        .map_err(|e| format!("postgres commit (ledger release): {e}"))?;
    Ok(freed as usize)
}

/// What the surviving PG trees name and what the shared ledger books, for an
/// audit that runs OUTSIDE this process's view cache (`gc` served over the
/// control plane).
///
/// A pure READ: no transaction, nothing written. Only our own deterministic
/// `grovefs_v_<hex>` schemas are read as trees (a foreign schema that merely
/// starts with the prefix is not one), and an unreadable tree ABORTS the
/// picture: a skipped tree would make every blob it names look unreferenced,
/// which is exactly the direction that deletes live bytes.
#[derive(Clone, Debug, Default)]
pub struct PgPicture {
    /// View names decoded from the schemas that were actually read.
    pub trees: Vec<String>,
    /// Content key → number of trees naming it.
    pub refs: std::collections::BTreeMap<String, i64>,
    /// Content key → holder count currently booked (a missing ledger = none).
    pub booked: std::collections::BTreeMap<String, i64>,
}

pub fn reference_picture(spec: &str) -> Result<PgPicture, String> {
    // The audit judges bytes of the WHOLE deployment: identical content
    // written by independent views can name one key from instances that never
    // shared a ledger row, so the union of EVERY instance's trees decides
    // what is referenced, and every instance's booked rows count as held.
    // One unreadable instance aborts the picture — the same
    // partial-visibility refusal as a skipped tree (a missed instance would
    // make every blob its trees name look unreferenced).
    let book = expand_store_spec(spec)?;
    let mut trees = Vec::new();
    let mut refs: std::collections::BTreeMap<String, i64> = Default::default();
    let mut booked: std::collections::BTreeMap<String, i64> = Default::default();
    for inst in &book.instances {
        let mut c = Client::connect(&inst.uri, NoTls)
            .map_err(|e| format!("postgres connect {}: {e}", inst.name))?;
        let schemas: Vec<String> = c
            .query(
                "SELECT schema_name FROM information_schema.schemata \
                 WHERE schema_name LIKE 'grovefs_v_%' ORDER BY schema_name",
                &[],
            )
            .map_err(|e| format!("postgres {e}"))?
            .iter()
            .map(|r| r.get::<_, String>(0))
            .collect();
        for s in &schemas {
            let Some(view) = crate::control::view_from_schema_name(s) else {
                continue;
            };
            let rows = c
                .query(
                    &format!("SELECT DISTINCT data_ref FROM {s}.node WHERE data_ref IS NOT NULL"),
                    &[],
                )
                .map_err(|e| {
                    format!(
                        "cannot read tree {s}: {e} — refusing to audit from a partial view of the store (a skipped tree would make every blob it names look unreferenced)"
                    )
                })?;
            trees.push(view);
            for r in rows {
                *refs.entry(r.get::<_, String>(0)).or_insert(0) += 1;
            }
        }
        // A database that never opened a view has no ledger table yet: that
        // is "nothing booked", not an error (the same rule the local scanner
        // applies to a missing `refs.db`).
        match c.query(
            &format!("SELECT data_ref, holders FROM {PG_REFS_TABLE}"),
            &[],
        ) {
            Ok(rows) => {
                for r in rows {
                    *booked.entry(r.get::<_, String>(0)).or_insert(0) += r.get::<_, i64>(1);
                }
            }
            Err(e) if is_undefined_table(&e) => {}
            Err(e) => return Err(format!("postgres read {PG_REFS_TABLE}: {e}")),
        }
    }
    trees.sort();
    trees.dedup();
    Ok(PgPicture {
        trees,
        refs,
        booked,
    })
}

/// Recompute `grovefs_refs.holders` from the `grovefs_v_*` TREES.
///
/// This is the PG counterpart of `grovefs::meta::rebuild_ledger` (file store).
/// The ledger is DERIVED
/// state: the only authoritative record of what a tree holds is the tree. A
/// schema removed out of band (a manual `DROP SCHEMA`, a restore, a database
/// cloned from an older backup) never unbooked its holds, so the counts drift
/// upward and bytes stay alive for nobody.
///
/// The recount reads every tree and then rewrites the ledger in one
/// transaction, so a tree that cannot be read ABORTS the whole run: a skipped
/// tree would make content it still names look unreferenced (the unsafe
/// direction, the same rule the offline `gc` scan applies). Run it QUIESCED —
/// a booking committed between the read pass and the write pass would be
/// overwritten with the pre-booking count. Nothing here frees object bytes;
/// that belongs to the data servers.
pub fn rebuild_ledger(spec: &str) -> Result<PgLedgerReport, String> {
    // Every instance holds its OWN `grovefs_refs.holders`. That ledger is
    // complete for every share the instance can see — fork/graft refuse
    // cross-instance pairs — with ONE exception: a fork placed on another
    // instance books with its base (see [`ledger_home`]). A recount therefore
    // counts such a fork's tree into its LEDGER's instance, and must NOT count
    // it into the instance the tree sits on: a row there would be booked in a
    // ledger nobody consults, and would keep the byte alive forever once every
    // real holder had let go.
    let book = expand_store_spec(spec)?;
    let mut foreign: HashMap<String, HashMap<String, i64>> = HashMap::new();
    let mut book_elsewhere: HashMap<String, Vec<String>> = HashMap::new();
    for fork in off_instance_fork_keys(&book)? {
        for key in &fork.keys {
            *foreign
                .entry(fork.ledger.clone())
                .or_default()
                .entry(key.clone())
                .or_insert(0) += 1;
        }
        book_elsewhere.entry(fork.home).or_default().push(fork.schema);
    }
    let mut total = PgLedgerReport {
        trees: 0,
        refs: 0,
        holders: 0,
        rows_fixed: 0,
        rows_deleted: 0,
    };
    for inst in &book.instances {
        let rep = rebuild_ledger_one(
            &inst.uri,
            foreign.get(&inst.name),
            book_elsewhere.get(&inst.name).map_or(&[], Vec::as_slice),
        )?;
        total.trees += rep.trees;
        total.refs += rep.refs;
        total.holders += rep.holders;
        total.rows_fixed += rep.rows_fixed;
        total.rows_deleted += rep.rows_deleted;
    }
    Ok(total)
}

/// Recount ONE instance's ledger against that instance's own schemas, plus
/// `foreign`: content keys → holder counts booked in this instance's ledger on
/// behalf of trees that live elsewhere (forks placed off their base's
/// instance). Those trees are the base's to protect, so they count as held
/// here exactly like a local one. `booked_elsewhere` names the schemas on THIS
/// instance that are such forks: their holds belong to another instance's
/// ledger, so they are neither counted here nor allowed to keep a row alive
/// in this one.
fn rebuild_ledger_one(
    conn_uri: &str,
    foreign: Option<&HashMap<String, i64>>,
    booked_elsewhere: &[String],
) -> Result<PgLedgerReport, String> {
    let mut c = Client::connect(conn_uri, NoTls).map_err(|e| format!("postgres connect {e}"))?;
    let schemas: Vec<String> = c
        .query(
            "SELECT schema_name FROM information_schema.schemata \
             WHERE schema_name LIKE 'grovefs_v_%' ORDER BY schema_name",
            &[],
        )
        .map_err(|e| format!("postgres {e}"))?
        .iter()
        .map(|r| r.get::<_, String>(0))
        .collect();
    let mut truth: std::collections::BTreeMap<String, i64> = Default::default();
    let mut trees = 0usize;
    for s in &schemas {
        // Only our own deterministic encoding: a foreign schema that merely
        // begins with the prefix is never read as a tree.
        if crate::control::view_from_schema_name(s).is_none() {
            continue;
        }
        if booked_elsewhere.iter().any(|f| f == s) {
            continue;
        }
        let rows = c
            .query(
                &format!("SELECT DISTINCT data_ref FROM {s}.node WHERE data_ref IS NOT NULL"),
                &[],
            )
            .map_err(|e| {
                format!(
                    "cannot read tree {s}: {e} — refusing to recount from a partial view of the store (a skipped tree would make every blob it names look unreferenced)"
                )
            })?;
        trees += 1;
        for r in rows {
            *truth.entry(r.get::<_, String>(0)).or_insert(0) += 1;
        }
    }
    for (dr, held) in foreign.into_iter().flatten() {
        *truth.entry(dr.clone()).or_insert(0) += held;
    }
    // A database that never opened a view has no ledger table yet; create it
    // (idempotent) instead of failing a recount that has nothing to correct.
    let mut current: Vec<(String, i64)> = match c.query(
        &format!("SELECT data_ref, holders FROM {PG_REFS_TABLE}"),
        &[],
    ) {
        Ok(rows) => rows
            .iter()
            .map(|r| (r.get::<_, String>(0), r.get::<_, i64>(1)))
            .collect(),
        Err(e) if is_undefined_table(&e) => {
            c.batch_execute(&format!(
                "CREATE SCHEMA IF NOT EXISTS {PG_REFS_SCHEMA};
                 CREATE TABLE IF NOT EXISTS {PG_REFS_TABLE} (
                     data_ref TEXT PRIMARY KEY,
                     holders  BIGINT NOT NULL
                 );"
            ))
            .map_err(|e| format!("postgres create {PG_REFS_TABLE}: {e}"))?;
            Vec::new()
        }
        Err(e) => return Err(format!("postgres read {PG_REFS_TABLE}: {e}")),
    };
    current.sort();
    let booked: std::collections::HashSet<String> =
        current.iter().map(|(d, _)| d.clone()).collect();
    let (mut rows_fixed, mut rows_deleted) = (0usize, 0usize);
    let mut tx = c.transaction().map_err(|e| format!("postgres begin {e}"))?;
    for (dr, held) in &current {
        match truth.get(dr) {
            Some(&t) if t == *held => {}
            Some(&t) => {
                tx.execute(
                    &format!("UPDATE {PG_REFS_TABLE} SET holders = $2 WHERE data_ref = $1"),
                    &[dr as &(dyn ToSql + Sync), &t],
                )
                .map_err(|e| format!("postgres {e}"))?;
                rows_fixed += 1;
            }
            None => {
                tx.execute(
                    &format!("DELETE FROM {PG_REFS_TABLE} WHERE data_ref = $1"),
                    &[dr as &(dyn ToSql + Sync)],
                )
                .map_err(|e| format!("postgres {e}"))?;
                rows_deleted += 1;
            }
        }
    }
    for (dr, &t) in &truth {
        if booked.contains(dr) {
            continue;
        }
        // The unsafe direction the recount exists to repair: a surviving tree
        // still names this key but nothing is booked against it.
        tx.execute(
            &format!(
                "INSERT INTO {PG_REFS_TABLE} (data_ref, holders) VALUES ($1, $2)
                 ON CONFLICT (data_ref) DO UPDATE SET holders = EXCLUDED.holders"
            ),
            &[dr as &(dyn ToSql + Sync), &t],
        )
        .map_err(|e| format!("postgres {e}"))?;
        rows_fixed += 1;
    }
    tx.commit()
        .map_err(|e| format!("postgres commit (ledger unchanged): {e}"))?;
    Ok(PgLedgerReport {
        trees,
        refs: truth.len(),
        holders: truth.values().sum(),
        rows_fixed,
        rows_deleted,
    })
}

/// One fork whose tree lives on another instance than the ledger its holds
/// are booked in (see [`PgEngine::fork_tree_off_instance`]).
struct OffInstanceFork {
    /// The instance the tree sits on.
    home: String,
    /// The instance whose ledger books its holds.
    ledger: String,
    schema: String,
    /// The distinct content keys its tree names, read where the tree lives.
    keys: Vec<String>,
}

/// Every fork the placement table books on another instance than its tree's,
/// read from the rows that carry a `ledger_instance`. A fork whose schema is
/// gone was already dropped, so nothing is reported for it. One unreadable
/// instance ABORTS: a partial list would under-count the base's ledger.
fn off_instance_fork_keys(book: &PgBook) -> Result<Vec<OffInstanceFork>, String> {
    let mut out = Vec::new();
    if book.instances.len() <= 1 {
        return Ok(out);
    }
    let rows = placement_table(book, |tx| {
        tx.query(
            &format!(
                "SELECT view, instance, ledger_instance FROM {PG_PLACEMENT_TABLE} WHERE ledger_instance IS NOT NULL"
            ),
            &[],
        )
        .map_err(|e| format!("postgres read {PG_PLACEMENT_TABLE}: {e}"))
    })?;
    // One session per home instance for the whole walk: a deployment with
    // many forks on one shard would otherwise pay a connect per fork — the
    // same amplification [`PgEngine::ledger_conn`] removes from the write
    // path.
    let mut sessions: HashMap<String, Client> = HashMap::new();
    for r in rows {
        let (view, home, ledger): (String, String, String) = (r.get(0), r.get(1), r.get(2));
        let Some(schema) = schema_for(&view) else {
            continue;
        };
        // A tree nobody can read is not skipped: its holds belong in a ledger
        // this recount is about to rewrite from scratch, so guessing "nothing"
        // would under-count that ledger.
        let home_inst = book.by_name(&home).ok_or_else(|| {
            format!(
                "fork '{view}' is placed on instance '{home}', which the store spec {} does not define (instances: {}) — fix the registry file before recounting",
                book.origin,
                book.names()
            )
        })?;
        if book.by_name(&ledger).is_none() {
            return Err(format!(
                "fork '{view}' books its ledger holds on instance '{ledger}', which the store spec {} does not define (instances: {}) — fix the registry file before recounting",
                book.origin,
                book.names()
            ));
        }
        if !sessions.contains_key(&home) {
            let c = Client::connect(&home_inst.uri, NoTls)
                .map_err(|e| format!("postgres connect {}: {e}", home_inst.name))?;
            sessions.insert(home.clone(), c);
        }
        let c = sessions.get_mut(&home).expect("session cached above");
        if !schema_exists(c, &schema)? {
            continue;
        }
        let keys = c
            .query(
                &format!("SELECT DISTINCT data_ref FROM {schema}.node WHERE data_ref IS NOT NULL"),
                &[],
            )
            .map_err(|e| format!("cannot read tree {schema}: {e}"))?
            .iter()
            .map(|r| r.get::<_, String>(0))
            .collect();
        out.push(OffInstanceFork {
            home,
            ledger,
            schema,
            keys,
        });
    }
    Ok(out)
}

// ---- portable dumps (export / import) ------------------------------------
//
// The SAME `grovefs-view-metadata` v1 line format the SQLite arm
// (`meta::export_view`/`import_view`) speaks: a header line, then one JSON
// object per node. What travels is the NAME SPACE (ids, inode numbers, modes,
// times, `data_ref` keys) — never bytes. Content is located by `data_ref` alone,
// whose bucket path is a pure function of the key, so the same dump loads into
// either backend and the bytes are found (or missing) the same way.

/// One row of `node`, in the export's column order (`COLS`).
fn pg_node_row_json(r: &postgres::Row) -> serde_json::Value {
    serde_json::json!({
        "id": r.get::<_, i64>(0),
        "parent_id": r.get::<_, Option<i64>>(1),
        "name": r.get::<_, String>(2),
        "is_dir": r.get::<_, i64>(3),
        "data_ref": r.get::<_, Option<String>>(4),
        "link_target": r.get::<_, Option<String>>(5),
        "mode": r.get::<_, i64>(6),
        "uid": r.get::<_, i64>(7),
        "gid": r.get::<_, i64>(8),
        "mtime": r.get::<_, i64>(9),
        "atime": r.get::<_, i64>(10),
        "ctime": r.get::<_, i64>(11),
        "ino": r.get::<_, Option<i64>>(12).unwrap_or(0),
    })
}

/// Dump one view's tree to `out` in the portable format. The read is one
/// `REPEATABLE READ` transaction, i.e. a real point-in-time snapshot: a mount
/// writing to this view meanwhile cannot make the dump tear (SQLite gets the
/// same from a read-only connection inside one snapshot).
///
/// A name with no schema is REFUSED rather than exported as an empty tree — the
/// exact rule the SQLite arm applies, because a dump claiming `nodes:0` would
/// later import as a provisioned-but-empty tree that reads as success.
pub fn export_view(
    conn_uri: &str,
    view: &str,
    out: &Path,
    force: bool,
    definition: Option<String>,
) -> Result<crate::meta::ViewExportStats, String> {
    let schema = schema_for(view).ok_or_else(|| {
        format!(
            "view name '{view}' incompatible with PG schema naming (empty, or longer than 25 bytes)"
        )
    })?;
    // An export reads ONE tree: resolve its home first (a sharded spec names
    // several databases, and a `postgres://` connection cannot span them).
    let conn_uri = &resolve_view_uri(conn_uri, view)?;
    let mut c = Client::connect(conn_uri, NoTls).map_err(|e| format!("postgres connect {e}"))?;
    if !schema_exists(&mut c, &schema)? {
        return Err(format!(
            "no base tree '{view}' in {conn_uri} (schema {schema}) — a PostgreSQL-backed view is \
             created with `view create`; a name the database never had is not exported, it is refused"
        ));
    }
    if out.exists() && !force {
        return Err(format!(
            "output {} already exists — pass --force to overwrite it",
            out.display()
        ));
    }
    let kind = match definition.as_deref() {
        Some(t) if t.lines().any(|l| l.trim_start().starts_with("fork ")) => "fork",
        _ => "physical",
    };
    let mut tx = c
        .build_transaction()
        .isolation_level(IsolationLevel::RepeatableRead)
        .read_only(true)
        .start()
        .map_err(|e| format!("cannot start export snapshot: {e}"))?;
    let rows = tx
        .query(
            &format!("SELECT {COLS} FROM {schema}.node ORDER BY id"),
            &[],
        )
        .map_err(|e| format!("cannot read tree '{view}': {e}"))?;
    let blobs = {
        let mut set: std::collections::HashSet<String> = Default::default();
        for r in &rows {
            if let Some(dr) = r.get::<_, Option<String>>(4) {
                set.insert(dr);
            }
        }
        set.len() as i64
    };
    // Write beside the destination and rename, exactly like the two other arms:
    // an interrupted export never leaves a half file at the requested path.
    let mut tmp = out.to_path_buf();
    let name = out.file_name().and_then(|n| n.to_str()).unwrap_or("export");
    tmp.set_file_name(format!(".{name}.tmp-{}", std::process::id()));
    let write = (|| -> Result<(), String> {
        let f = std::fs::File::create(&tmp)
            .map_err(|e| format!("cannot create {}: {e}", tmp.display()))?;
        let mut w = BufWriter::new(f);
        let header = serde_json::json!({
            "format": crate::meta::VIEW_EXPORT_FORMAT,
            "version": crate::meta::VIEW_EXPORT_VERSION,
            "view": view,
            "kind": kind,
            "definition": definition,
            "exported_at": now(),
            "nodes": rows.len() as i64,
            "blobs": blobs,
        });
        writeln!(w, "{header}").map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        for r in &rows {
            let row = pg_node_row_json(r);
            writeln!(w, "{row}").map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        }
        w.flush()
            .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        w.get_ref()
            .sync_all()
            .map_err(|e| format!("cannot flush {}: {e}", tmp.display()))
    })();
    let _ = tx.commit();
    if let Err(e) = write {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, out).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot move export into {}: {e}", out.display())
    })?;
    Ok(crate::meta::ViewExportStats {
        nodes: rows.len() as i64,
        blobs,
        kind: kind.to_string(),
    })
}

/// Install a portable dump as this view's tree.
///
/// Unlike the file arm (build a scratch db, rename it) PostgreSQL has
/// transactional DDL, so the whole install is ONE transaction: the tree is at
/// every instant either the old one or the new one. The dump's ids and inode
/// numbers are kept (hard links stay hard links, no cached handle is
/// invalidated by renumbering), the ``id`` sequence is re-pointed above the
/// imported maximum, and the cross-view ledger is adjusted from the OLD refs to
/// the NEW ones in the same transaction.
///
/// A schema that did not exist before is provisioned first (that is the only
/// tree-building entry besides `view create`); if the dump then turns out to be
/// invalid the schema is DROPPED again, so a refused import never leaves a
/// provisioned-but-empty tree behind — the shape both other arms avoid.
pub fn import_view(
    spec: &str,
    view: &str,
    input: &Path,
    replace: bool,
) -> Result<crate::meta::ViewImportStats, String> {
    // An import BUILDS a tree, so it places first: least-loaded across the
    // spec's instances, or the home a previous create/import already
    // recorded for the name (`DO NOTHING`). A refused import may leave the
    // placement row behind — a name reservation, not a tree; the next
    // successful build of this name lands on the same home, which is the
    // point.
    let (_, conn_uri) = place_new_view(spec, view, None)?;
    import_into(&conn_uri, view, input, replace)
}

/// Install a portable dump into ONE database (a resolved URI, not a spec —
/// placement already happened, or the caller picked the instance itself, as
/// [`move_view`] does). All of the build, validation and ledger booking
/// described on [`import_view`] happens here.
fn import_into(
    conn_uri: &str,
    view: &str,
    input: &Path,
    replace: bool,
) -> Result<crate::meta::ViewImportStats, String> {
    let schema = schema_for(view).ok_or_else(|| {
        format!(
            "view name '{view}' incompatible with PG schema naming (empty, or longer than 25 bytes)"
        )
    })?;
    let f =
        std::fs::File::open(input).map_err(|e| format!("cannot open {}: {e}", input.display()))?;
    let mut rdr = BufReader::new(f);
    let mut header_line = String::new();
    if rdr
        .read_line(&mut header_line)
        .map_err(|e| format!("cannot read {}: {e}", input.display()))?
        == 0
    {
        return Err(format!(
            "{} is empty — not a grovefs view export",
            input.display()
        ));
    }
    if header_line.len() > (1 << 20) {
        return Err(format!("{}:1: header line too long", input.display()));
    }
    let header: serde_json::Value = serde_json::from_str(header_line.trim_end()).map_err(|e| {
        format!(
            "{}:1: not a grovefs view export header ({e})",
            input.display()
        )
    })?;
    if header["format"] != crate::meta::VIEW_EXPORT_FORMAT {
        return Err(format!(
            "{}:1: unknown format '{}' (expected '{}')",
            input.display(),
            header["format"].as_str().unwrap_or("<missing>"),
            crate::meta::VIEW_EXPORT_FORMAT
        ));
    }
    let version = header["version"].as_u64().unwrap_or(0);
    if version != crate::meta::VIEW_EXPORT_VERSION {
        return Err(format!(
            "{}:1: unsupported export version {version} (this build reads {})",
            input.display(),
            crate::meta::VIEW_EXPORT_VERSION
        ));
    }
    let claimed_nodes = header["nodes"].as_i64();
    let claimed_blobs = header["blobs"].as_i64();
    let kind = header["kind"].as_str().unwrap_or("physical").to_string();

    let mut c = Client::connect(conn_uri, NoTls).map_err(|e| format!("postgres connect {e}"))?;
    let existed = schema_exists(&mut c, &schema)?;
    if existed && !replace {
        return Err(format!(
            "target tree '{view}' already exists in {conn_uri} (schema {schema}) — pass --replace to \
             overwrite it (stop every mount/meta-server using this store first)"
        ));
    }
    let created = !existed;
    if created {
        // Provisions the schema, its tables, the root row and the ledger table.
        drop(
            PgEngine::open(conn_uri, view, false)
                .map_err(|e| format!("cannot create target tree '{view}': {e}"))?,
        );
    }
    let built = (|| -> Result<(i64, i64), String> {
        let mut tx = c
            .transaction()
            .map_err(|e| format!("cannot start import transaction: {e}"))?;
        // Read what the tree held BEFORE clearing it: those holds are about to
        // become false, and the ledger is adjusted (not rebuilt) so a
        // concurrent `fork`/`graft` elsewhere is not overwritten.
        let old_refs: Vec<String> = tx
            .query(
                &format!("SELECT DISTINCT data_ref FROM {schema}.node WHERE data_ref IS NOT NULL"),
                &[],
            )
            .map_err(|e| format!("cannot read the target tree: {e}"))?
            .iter()
            .map(|r| r.get::<_, String>(0))
            .collect();
        tx.execute(&format!("DELETE FROM {schema}.node"), &[])
            .map_err(|e| format!("cannot clear the target tree: {e}"))?;
        let mut nodes = 0i64;
        let mut blobs: std::collections::HashSet<String> = Default::default();
        {
            let sql = format!(
                "INSERT INTO {schema}.node ({COLS}) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)"
            );
            let mut line = String::new();
            let mut lineno = 1usize;
            loop {
                line.clear();
                let n = rdr
                    .read_line(&mut line)
                    .map_err(|e| format!("cannot read {}: {e}", input.display()))?;
                if n == 0 {
                    break;
                }
                lineno += 1;
                if line.len() > (4 << 20) {
                    return Err(format!("{}:{lineno}: line too long", input.display()));
                }
                if line.trim().is_empty() {
                    continue;
                }
                let v: serde_json::Value = serde_json::from_str(line.trim_end())
                    .map_err(|e| format!("{}:{lineno}: invalid JSON: {e}", input.display()))?;
                let id = v["id"].as_i64().ok_or_else(|| {
                    format!("{}:{lineno}: missing integer \"id\"", input.display())
                })?;
                let parent_id = match v.get("parent_id") {
                    None | Some(serde_json::Value::Null) => None,
                    Some(x) => Some(x.as_i64().ok_or_else(|| {
                        format!(
                            "{}:{lineno}: \"parent_id\" must be an integer or null",
                            input.display()
                        )
                    })?),
                };
                let name = v["name"].as_str().ok_or_else(|| {
                    format!("{}:{lineno}: missing string \"name\"", input.display())
                })?;
                if name.is_empty() {
                    return Err(format!("{}:{lineno}: empty name", input.display()));
                }
                let is_dir = v["is_dir"].as_i64().ok_or_else(|| {
                    format!("{}:{lineno}: missing integer \"is_dir\"", input.display())
                })?;
                if is_dir != 0 && is_dir != 1 {
                    return Err(format!(
                        "{}:{lineno}: \"is_dir\" must be 0 or 1, got {is_dir}",
                        input.display()
                    ));
                }
                let data_ref = v["data_ref"].as_str().map(str::to_string);
                let link_target = v["link_target"].as_str().map(str::to_string);
                let mode = v["mode"]
                    .as_i64()
                    .unwrap_or(if is_dir == 1 { 0o755 } else { 0o644 });
                let uid = v["uid"].as_i64().unwrap_or(0);
                let gid = v["gid"].as_i64().unwrap_or(0);
                let t = now();
                let mtime = v["mtime"].as_i64().unwrap_or(t);
                let atime = v["atime"].as_i64().unwrap_or(mtime);
                let ctime = v["ctime"].as_i64().unwrap_or(mtime);
                let ino = v["ino"].as_i64().ok_or_else(|| {
                    format!("{}:{lineno}: missing integer \"ino\"", input.display())
                })?;
                tx.execute(
                    &sql,
                    &[
                        &id,
                        &parent_id,
                        &name,
                        &is_dir,
                        &data_ref,
                        &link_target,
                        &mode,
                        &uid,
                        &gid,
                        &mtime,
                        &atime,
                        &ctime,
                        &ino,
                    ],
                )
                .map_err(|e| {
                    format!("{}:{lineno}: cannot insert node {id}: {e}", input.display())
                })?;
                if let Some(dr) = &data_ref {
                    blobs.insert(dr.clone());
                }
                nodes += 1;
            }
        }
        // The same three structural checks the file arm runs before it lets the
        // imported tree become the view: one root, it IS the root, no dangling
        // parent, and the header's counts must match what the file carried.
        let root: Vec<(i64, i64)> = tx
            .query(
                &format!("SELECT id, is_dir FROM {schema}.node WHERE parent_id IS NULL"),
                &[],
            )
            .map_err(|e| format!("cannot validate the imported tree: {e}"))?
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect();
        if root.len() != 1 {
            return Err(format!(
                "import rejected: expected exactly one root row (parent_id NULL), found {}",
                root.len()
            ));
        }
        if root[0].0 != crate::meta::ROOT_INO || root[0].1 != 1 {
            return Err(format!(
                "import rejected: root row must be id {} and a directory (got id {}, is_dir {})",
                crate::meta::ROOT_INO,
                root[0].0,
                root[0].1
            ));
        }
        let dangling: i64 = tx
            .query(
                &format!(
                    "SELECT COUNT(*) FROM {schema}.node c LEFT JOIN {schema}.node p ON c.parent_id=p.id \
                     WHERE c.parent_id IS NOT NULL AND (p.id IS NULL OR p.is_dir=0)"
                ),
                &[],
            )
            .map_err(|e| format!("cannot validate the imported tree: {e}"))?[0]
            .get(0);
        if dangling != 0 {
            return Err(format!(
                "import rejected: {} point at a missing or non-directory parent",
                crate::cli_style::plural(dangling as usize, "node", "nodes")
            ));
        }
        if let Some(cn) = claimed_nodes {
            if cn != nodes {
                return Err(format!(
                    "import rejected: header declares {}, file carries {nodes}",
                    crate::cli_style::plural(cn as usize, "node", "nodes")
                ));
            }
        }
        if let Some(cb) = claimed_blobs {
            if cb != blobs.len() as i64 {
                return Err(format!(
                    "import rejected: header declares {}, file carries {}",
                    crate::cli_style::plural(cb as usize, "blob reference", "blob references"),
                    blobs.len()
                ));
            }
        }
        // Explicit ids do not advance BIGSERIAL: re-point it above the imported
        // maximum or the next create collides with a row the dump brought.
        let _ = tx
            .query(
                &format!(
                    "SELECT setval(pg_get_serial_sequence('{schema}.node','id'), \
                     COALESCE((SELECT MAX(id) FROM {schema}.node), 1))"
                ),
                &[],
            )
            .map_err(|e| format!("postgres sequence {view}: {e}"))?;
        // Ledger: the holds the OLD tree had leave, the NEW tree's distinct refs
        // book one holder each — the same "per view, per content key" rule a
        // fork books with, so a blob shared with another view never drops to 0.
        for dr in &old_refs {
            let left: Option<i64> = tx
                .query(
                    &format!(
                        "UPDATE {PG_REFS_TABLE} SET holders = holders - 1 WHERE data_ref=$1 RETURNING holders"
                    ),
                    &[dr],
                )
                .map_err(|e| format!("postgres {e}"))?
                .into_iter()
                .next()
                .map(|r| r.get::<_, i64>(0));
            if !matches!(left, Some(h) if h > 0) {
                tx.execute(
                    &format!("DELETE FROM {PG_REFS_TABLE} WHERE data_ref=$1"),
                    &[dr],
                )
                .map_err(|e| format!("postgres {e}"))?;
            }
        }
        for dr in &blobs {
            tx.execute(
                &format!(
                    "INSERT INTO {PG_REFS_TABLE} (data_ref, holders) VALUES ($1, 1) \
                     ON CONFLICT (data_ref) DO UPDATE SET holders = {PG_REFS_TABLE}.holders + 1"
                ),
                &[dr],
            )
            .map_err(|e| format!("cannot book the imported tree's blobs: {e}"))?;
        }
        tx.commit()
            .map_err(|e| format!("cannot commit the imported tree: {e}"))?;
        Ok((nodes, blobs.len() as i64))
    })();
    let (nodes, blobs) = match built {
        Ok(v) => v,
        Err(e) => {
            if created {
                // A refused import must not leave the schema it provisioned: the
                // next mount would read it as a real (empty) view.
                let _ = c.batch_execute(&format!("DROP SCHEMA IF EXISTS {schema} CASCADE"));
            }
            return Err(e);
        }
    };
    Ok(crate::meta::ViewImportStats {
        nodes,
        blobs,
        kind,
        replaced: existed,
    })
}

// ---- moving a tree between instances --------------------------------------

/// One move's outcome: the counts that were verified against the dump's own
/// header, the instance NAMES involved (registry names, never URIs), and
/// whether the source schema went away.
pub struct PgMoveReport {
    pub nodes: i64,
    pub blobs: i64,
    pub from: String,
    pub to: String,
    pub source_dropped: bool,
}

/// Move a view's tree from its current home instance to another instance of a
/// multi-instance store (load rebalancing, instance decommissioning, hardware
/// replacement). METADATA ONLY: what travels is the name space (ids, inodes,
/// modes, times, `data_ref` keys) — the content bytes stay in the data domain
/// they already live in, which is safe precisely because the server-side gc
/// unions ALL instances' ledgers before calling any byte an orphan (the moved
/// view's holds are booked on the target, so nothing is reclaimed out from
/// under it). Mounts just keep pointing at the same `--data-servers`.
///
/// Steps: snapshot the source (RepeatableRead dump) → build the copy on the
/// target WITHOUT touching placement (a failure here changes nothing
/// observable) → verify against the dump's own header (import does this) →
/// flip the placement row (the atomic cutover point) → retire the source
/// (unbook its ledger holds in one transaction, `DROP SCHEMA CASCADE`). A
/// target schema that already exists is accepted only when its node count
/// matches the dump — that makes a `--keep-source` move's rollback (re-run
/// with the original home) and a retry after a failed cutover both idempotent.
/// The CLI must refuse locally-mounted views first; mounts on other machines
/// are the operator's job to quiesce (a stale copy is the failure mode).
pub fn move_view(
    spec: &str,
    view: &str,
    target: &str,
    keep_source: bool,
) -> Result<PgMoveReport, String> {
    let book = expand_store_spec(spec)?;
    if book.instances.len() <= 1 {
        return Err("view move needs a multi-instance store (a `file:` registry, or a comma list naming at least two databases) — a single-instance view already lives on its only home".into());
    }
    let tgt = book.by_name(target).ok_or_else(|| {
        format!(
            "--pg-instance '{target}' is not an instance of {} (instances: {})",
            book.origin,
            book.names()
        )
    })?;
    let schema = schema_for(view).ok_or_else(|| {
        format!(
            "view name '{view}' incompatible with PG schema naming (empty, or longer than 25 bytes)"
        )
    })?;
    let (from, from_uri) = resolve_view_home(spec, view)?;
    if from == target {
        return Err(format!(
            "view '{view}' already lives on instance '{target}' — nothing to move"
        ));
    }
    // Two trees cannot move. A fork placed off its base's instance books its
    // holds with the base and the copy below would book them again on the
    // target; a BASE with such forks would leave their holds behind on the
    // instance its deletes stop consulting.
    if let Some((ledger, _)) = ledger_home(spec, view)? {
        return Err(format!(
            "fork '{view}' keeps its ledger holds with its base on instance '{ledger}' while its tree lives on '{from}' — it cannot be moved; remove it and fork again with `view fork --pg-instance {target}`"
        ));
    }
    let off = off_instance_forks(spec, view)?;
    if !off.is_empty() {
        return Err(format!(
            "view '{view}' has {} whose trees live on another instance and whose ledger holds are booked here ({}): moving the base would leave those holds on an instance its deletes no longer consult. Remove those forks, or leave the base on '{from}'",
            crate::cli_style::plural(off.len(), "fork", "forks"),
            off.join(", ")
        ));
    }
    // 1) Snapshot the source. A RepeatableRead dump cannot tear, but a live
    //    mount makes the copy stale the moment it commits — the CLI's mount
    //    guard runs before this; nothing here re-checks it.
    let dump = std::env::temp_dir().join(format!(
        ".grovefs-move-{}-{}.jsonl",
        schema,
        std::process::id()
    ));
    let stats = export_view(spec, view, &dump, true, None)?;
    // 2) The copy on the target. An existing schema there is a rollback point
    //    or a retry's leftover: only a row-count match may be switched to.
    let built = (|| -> Result<(), String> {
        let mut tc = Client::connect(&tgt.uri, NoTls)
            .map_err(|e| format!("postgres connect {}: {e}", tgt.name))?;
        if schema_exists(&mut tc, &schema)? {
            let n: i64 = tc
                .query(&format!("SELECT COUNT(*) FROM {schema}.node"), &[])
                .map_err(|e| format!("postgres count {schema}: {e}"))?[0]
                .get(0);
            if n != stats.nodes {
                return Err(format!(
                    "instance '{target}' already holds schema {schema} with {} while the source has {} — refusing to switch to a mismatched copy (drop one side first)",
                    crate::cli_style::plural(n as usize, "node", "nodes"),
                    stats.nodes
                ));
            }
            return Ok(()); // the copy is already there; just switch below
        }
        drop(tc);
        import_into(&tgt.uri, view, &dump, false).map(|_| ())
    })();
    if let Err(e) = built {
        let _ = std::fs::remove_file(&dump);
        return Err(e);
    }
    // 3) Cutover: the placement row flips, so every later resolve (mounts,
    //    cross-view ops, rm) lands on the target from now on. A failure here
    //    rolls the target side back — a provisioned-but-unreferenced schema
    //    would refuse the retry (a row-count mismatch) and confuse the
    //    operator more than a clean "nothing changed".
    if let Err(e) = write_placement(&book, view, target, None, true) {
        if let Ok(mut c) = Client::connect(&tgt.uri, NoTls) {
            let _ = c.batch_execute(&format!("DROP SCHEMA IF EXISTS {schema} CASCADE"));
        }
        let _ = std::fs::remove_file(&dump);
        return Err(format!(
            "{e}; the provisioned target tree was dropped and nothing changed — safe to retry"
        ));
    }
    // 4) Retire the source: the schema AND its ledger holds go in one
    //    transaction. `remove_view` resolves a BARE URI to itself (the
    //    single-instance early return), so this drops exactly the copy that
    //    still lives on `from` — the placement row is not consulted, and not
    //    forgotten (it now names the target). A failed retirement is NOT a
    //    failed move: the switch is done, the leftover is a stale copy the
    //    operator cleans by hand.
    let mut source_dropped = false;
    let mut source_note = String::new();
    if keep_source {
        source_note = format!(
            "source schema {schema} KEPT on '{from}' (--keep-source): its ledger holds stay booked there, so the source data domain's gc will not reclaim the view's bytes; roll back by re-running this command with --pg-instance {from}, clean up by dropping the schema there and running `refs rebuild`"
        );
    } else {
        match PgEngine::remove_view(&from_uri, view) {
            Ok(_) => source_dropped = true,
            Err(e) => {
                source_note = format!(
                    "the source schema on '{from}' could NOT be removed ({e}) — the move is COMPLETE (resolves land on '{target}'), but '{from}' now holds a stale copy: drop schema {schema} there by hand, then `refs rebuild`"
                );
            }
        }
    }
    let _ = std::fs::remove_file(&dump);
    Ok(PgMoveReport {
        nodes: stats.nodes,
        blobs: stats.blobs,
        from,
        to: target.to_string(),
        source_dropped,
    })
    .inspect(|_| {
        if !source_note.is_empty() {
            eprintln!("note: {source_note}");
        }
    })
}

/// SQLSTATE 42P01 (`undefined_table`) — the one "no ledger yet" case a recount
/// may create its way out of.
fn is_undefined_table(e: &postgres::Error) -> bool {
    e.as_db_error()
        .map(|d| d.code().code() == "42P01")
        .unwrap_or(false)
}

/// Internal marker returned by [`PgEngine::with_serial_retry`] bodies so the
/// driver can decide between "retry the whole body with backoff" (SSI abort)
/// and "propagate to the caller" (POSIX-visible failures such as `EEXIST`,
/// `ENOTEMPTY`, `EXDEV`, db outage). Not exposed outside this module.
enum WriteErr {
    /// SQLSTATE 40001 `serialization_failure` or 40P01 `deadlock_detected`.
    Serialization,
    /// Any other error, already mapped to the caller-facing [`MetaError`].
    Hard(MetaError),
}

impl From<postgres::Error> for WriteErr {
    fn from(e: postgres::Error) -> Self {
        if PgEngine::is_serialization_failure(&e) {
            WriteErr::Serialization
        } else {
            WriteErr::Hard(map_db_err(&e))
        }
    }
}

impl From<MetaError> for WriteErr {
    fn from(me: MetaError) -> Self {
        WriteErr::Hard(me)
    }
}

fn io_e(e: postgres::Error) -> std::io::Error {
    // `postgres::Error` Display shows only the ErrorKind (e.g. "db error"),
    // which is useless on its own. Surface the server's SQLSTATE / message /
    // detail / cause chain so a failed open or query is diagnosable from the
    // `meta-server` log line alone.
    let mut s = format!("{}", e);
    if let Some(db) = e.as_db_error() {
        s = format!("{s}: [{}] {}", db.code().code(), db.message());
        if let Some(d) = db.detail() {
            s = format!("{s}  detail={d}");
        }
        if let Some(h) = db.hint() {
            s = format!("{s}  hint={h}");
        }
    }
    if let Some(src) = std::error::Error::source(&e) {
        s = format!("{s}  cause={src}");
    }
    std::io::Error::other(s)
}

/// Map a `postgres::Error` to a MetaError. Unique-violation (23505) -> Exists,
/// everything else -> Db.
fn map_db_err(e: &postgres::Error) -> MetaError {
    if e.code() == Some(&postgres::error::SqlState::UNIQUE_VIOLATION) {
        MetaError::Exists
    } else {
        let mut s = format!("{}", e);
        if let Some(db) = e.as_db_error() {
            s = format!("{s}: [{}] {}", db.code().code(), db.message());
        }
        MetaError::Db(s)
    }
}

// The MetaStore enum in meta.rs drives PgEngine through its *inherent* methods
// (`readdir_page`/`readdir`/...), not this trait impl. This impl exists so a
// caller holding an `Arc<PgEngine>` directly (unit tests) can also use it as a
// MetaProvider, and so `supports_paged_readdir` reports PG's store-level paging
// capability to anything that asks through the trait.
impl MetaProvider for PgEngine {
    fn lookup(&self, parent: i64, name: &str) -> Option<NodeInfo> {
        PgEngine::lookup(self, parent, name)
    }
    fn getattr(&self, ino: i64) -> Option<NodeInfo> {
        PgEngine::getattr(self, ino)
    }
    fn readdir(&self, parent: i64) -> Vec<NodeInfo> {
        PgEngine::readdir(self, parent)
    }
    fn readdir_page(&self, parent: i64, offset: usize, limit: usize) -> Vec<NodeInfo> {
        PgEngine::readdir_page(self, parent, offset, limit)
    }
    fn supports_paged_readdir(&self) -> bool {
        true
    }
    #[allow(clippy::too_many_arguments)]
    fn create_node(
        &self,
        parent: i64,
        name: &str,
        is_dir: bool,
        data_ref: Option<&str>,
        mode: u32,
        uid: u32,
        gid: u32,
    ) -> Result<i64, MetaError> {
        PgEngine::create_node(self, parent, name, is_dir, data_ref, mode, uid, gid)
    }
    fn create_symlink(
        &self,
        parent: i64,
        name: &str,
        target: &str,
        uid: u32,
        gid: u32,
    ) -> Result<i64, MetaError> {
        PgEngine::create_symlink(self, parent, name, target, uid, gid)
    }
    #[allow(clippy::too_many_arguments)]
    fn create_node_with_attr(
        &self,
        parent: i64,
        name: &str,
        is_dir: bool,
        data_ref: Option<&str>,
        mode: u32,
        uid: u32,
        gid: u32,
    ) -> Result<NodeInfo, MetaError> {
        PgEngine::create_node_with_attr(self, parent, name, is_dir, data_ref, mode, uid, gid)
    }
    fn create_symlink_with_attr(
        &self,
        parent: i64,
        name: &str,
        target: &str,
        uid: u32,
        gid: u32,
    ) -> Result<NodeInfo, MetaError> {
        PgEngine::create_symlink_with_attr(self, parent, name, target, uid, gid)
    }
    fn link_node(&self, src_ino: i64, new_parent: i64, new_name: &str) -> Result<i64, MetaError> {
        PgEngine::link_node(self, src_ino, new_parent, new_name)
    }
    fn unlink(&self, parent: i64, name: &str) -> Result<Option<String>, MetaError> {
        PgEngine::unlink(self, parent, name)
    }
    fn rename(
        &self,
        parent: i64,
        name: &str,
        new_parent: i64,
        new_name: &str,
        noreplace: bool,
    ) -> Result<Option<String>, MetaError> {
        PgEngine::rename(self, parent, name, new_parent, new_name, noreplace)
    }
    fn set_mode(&self, ino: i64, mode: u32) {
        PgEngine::set_mode(self, ino, mode)
    }
    fn set_uid_gid(&self, ino: i64, uid: u32, gid: u32) {
        PgEngine::set_uid_gid(self, ino, uid, gid)
    }
    fn set_times(&self, ino: i64, atime: Option<i64>, mtime: Option<i64>) {
        PgEngine::set_times(self, ino, atime, mtime)
    }
    fn touch_mtime(&self, ino: i64) {
        PgEngine::touch_mtime(self, ino)
    }
    #[allow(clippy::too_many_arguments)]
    fn lock_op(
        &self,
        ino: i64,
        owner: u64,
        start: u64,
        end: u64,
        ty: LockType,
        pid: u32,
        sid: u64,
    ) -> Result<Option<LockConflict>, MetaError> {
        PgEngine::lock_op(self, ino, owner, start, end, ty, pid, sid)
    }
    fn get_lock(
        &self,
        ino: i64,
        owner: u64,
        start: u64,
        end: u64,
        ty: LockType,
    ) -> Option<LockConflict> {
        PgEngine::get_lock(self, ino, owner, start, end, ty)
    }
    fn release_locks_of_owner(&self, owner: u64) {
        PgEngine::release_locks_of_owner(self, owner)
    }
    fn renew_locks(&self, sid: u64) {
        PgEngine::renew_locks(self, sid)
    }
    fn dump_tree(&self) -> Vec<(i64, i64, String, bool, Option<String>)> {
        let node = self.t("node");
        let sql = format!("SELECT id, parent_id, name, is_dir, data_ref FROM {node} ORDER BY id");
        self.with_read(|c| {
            c.query(&sql, &[])
                .map(|rows| {
                    rows.iter()
                        .map(|r| {
                            (
                                r.get::<_, i64>(0),
                                r.get::<_, Option<i64>>(1).unwrap_or(0),
                                r.get::<_, String>(2),
                                r.get::<_, i64>(3) != 0,
                                r.get::<_, Option<String>>(4),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
    }
}

// ---- helpers shared by the tree-copy verbs --------------------------------

/// Does `schema` exist in `c`? The single existence question both copy verbs
/// ask, always of `information_schema` (never of a cached engine handle).
fn schema_exists(c: &mut Client, schema: &str) -> Result<bool, String> {
    Ok(!c
        .query(
            "SELECT 1 FROM information_schema.schemata WHERE schema_name = $1",
            &[&schema],
        )
        .map_err(|e| format!("postgres {e}"))?
        .is_empty())
}

/// Snapshot one tree's rows for a graft. One statement, so one consistent
/// point-in-time read even while the source view is mounted elsewhere.
fn read_graft_rows(c: &mut Client, schema: &str) -> Result<Vec<GraftPgRow>, String> {
    let rows = c
        .query(
            &format!("SELECT {COLS} FROM {schema}.node ORDER BY id"),
            &[],
        )
        .map_err(|e| format!("cannot read source tree '{schema}': {e}"))?
        .iter()
        .map(|r| GraftPgRow {
            id: r.get(0),
            parent_id: r.get(1),
            name: r.get(2),
            is_dir: r.get(3),
            data_ref: r.get(4),
            link_target: r.get(5),
            mode: r.get(6),
            uid: r.get(7),
            gid: r.get(8),
            mtime: r.get(9),
            atime: r.get(10),
            ctime: r.get(11),
            ino: r.get::<_, Option<i64>>(12).unwrap_or(0),
        })
        .collect();
    Ok(rows)
}

/// `parent id -> row indices`, exactly like the file arm's `graft_children`, so
/// a directory can be walked into its subtree without re-querying the source.
fn graft_children(rows: &[GraftPgRow]) -> HashMap<i64, Vec<usize>> {
    let mut m: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        if let Some(p) = r.parent_id {
            m.entry(p).or_default().push(i);
        }
    }
    m
}

/// Resolve a plan path (`a/b/c`) against the source rows. `None` means the
/// path does not exist in that tree — the caller names the view in the error.
fn graft_resolve(
    rows: &[GraftPgRow],
    children: &HashMap<i64, Vec<usize>>,
    root: i64,
    path: &str,
) -> Option<usize> {
    let mut parent = root;
    let mut cur: Option<usize> = None;
    for comp in path.split('/') {
        let idx = *children
            .get(&parent)?
            .iter()
            .find(|&&k| rows[k].name == comp)?;
        parent = rows[idx].id;
        cur = Some(idx);
    }
    cur
}

/// Render the internal write marker as the operator-facing text the file arm's
/// `rusqlite` errors already produce ("serialization failure" / the mapped
/// POSIX-visible message).
fn write_err_str(e: WriteErr) -> String {
    match e {
        WriteErr::Serialization => "postgres serialization failure (retry)".to_string(),
        WriteErr::Hard(me) => me.to_string(),
    }
}

// ---- managed instance registry (the console's storage plane) ---------------
//
// `--meta-store postgres://…` used to be the only way to declare instances:
// the text lives in a unit file, and every change is an edit-plus-restart on
// the operator's box. The web console instead needs a system of record it can
// read AND write while the server runs. A `file:` registry already is one —
// [`expand_store_spec`] re-reads it per resolution, so an appended line takes
// effect on the next open with no restart. This section makes the server the
// author of that file:
//
// - `serve()` ADOPTS an inline spec once: `<base>/instances.conf` is written
//   from the comma list and the server runs on `file:<that path>` from then
//   on. The first instance is named `control` (it carries the control plane),
//   later ones keep their positional `pgN` names so existing placement rows
//   still resolve.
// - `storage.add/update/remove/relocate/preview/set_control` (Super-only, see
//   `server_ext`) edit the registry and enforce the placement guards — an
//   instance with views on it cannot be deleted, the control plane cannot be
//   deleted, and a handover is staged as a `@control-pending` directive that
//   only the NEXT startup applies, at a moment no request can be in flight.
// - A `file:` spec the operator wrote themselves stays READ-ONLY to the
//   console: editing a file someone else owns, that other machines' servers
//   also read, is not this page's promise.

/// File name of the server-managed registry under `--meta-dir`.
pub const MANAGED_REGISTRY_FILE: &str = "instances.conf";

/// Directive line marking a staged control-plane handover. The line records
/// the TARGET instance name; startup runs the `grovefs_control` migration
/// first, then rewrites the registry with the target first and the directive
/// gone. A server that is not restarted never silently half-migrates.
pub const CONTROL_PENDING_DIRECTIVE: &str = "@control-pending=";

/// Where the managed registry lives for this base.
pub fn managed_registry_path(base: &Path) -> std::path::PathBuf {
    base.join(MANAGED_REGISTRY_FILE)
}

/// Is this spec the server's own managed registry? Adoption (which rewrites
/// an inline spec to `file:<base>/instances.conf`) and the write guards of
/// the `storage.*` ops both answer from this single comparison.
pub fn is_managed_spec(spec: &str, base: &Path) -> bool {
    let Some(path) = spec
        .strip_prefix("file:")
        .map(str::trim)
        .map(std::path::PathBuf::from)
    else {
        return false;
    };
    path == managed_registry_path(base)
}

/// Adopt an inline (comma-list) PG spec into the managed registry, returning
/// the spec to RUN on: `file:<base>/instances.conf`. Idempotent — a file that
/// already exists is kept as the source of truth (console edits must survive
/// a restart that still names the old inline flag), and a `file:` spec is
/// returned untouched. Names: the FIRST instance is `control`; later ones are
/// named as the inline auto-naming named them (`pgN`), so placement rows
/// written before adoption still resolve.
pub fn adopt_inline_spec(base: &Path, spec: &str) -> Result<String, String> {
    if spec.trim().starts_with("file:") {
        return Ok(spec.trim().to_string());
    }
    let path = managed_registry_path(base);
    if path.exists() {
        return Ok(format!("file:{}", path.display()));
    }
    let book = expand_store_spec(spec)?;
    let mut text =
        "# GroveFS-managed PG instance registry (adopted from --meta-store at startup).\n\
         # The FIRST entry carries the control plane; the console edits this file\n\
         # through the storage page (`storage.*` governance ops, admin only).\n\
         # A `@control-pending=` line is a staged control handover — see USAGE.\n"
            .to_string();
    for (i, inst) in book.instances.iter().enumerate() {
        let name = if i == 0 { "control" } else { &inst.name };
        text.push_str(&format!("{name} = {}\n", inst.uri));
    }
    std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(format!("file:{}", path.display()))
}

/// What `registry()` hands back: instance lines in book order plus the
/// staged-handover directives, as (name, URI) pairs and target names.
type RegistryLines = (Vec<(String, String)>, Vec<String>);

/// Read the managed registry into (instance lines, directive lines). Only
/// ever called on a path `is_managed_spec` matched, so a missing or
/// unparsable file is a real error the op must surface, never a silent
/// empty book. Instance parsing goes through `expand_store_spec`, so the
/// console can never accept a line the router itself would refuse.
fn registry(path: &Path) -> Result<RegistryLines, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read the managed registry {}: {e}", path.display()))?;
    let book = expand_store_spec(&format!("file:{}", path.display()))?;
    let directives = text
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with(CONTROL_PENDING_DIRECTIVE))
        .map(|l| l[CONTROL_PENDING_DIRECTIVE.len()..].trim().to_string())
        .collect();
    let insts = book
        .instances
        .iter()
        .map(|i| (i.name.clone(), i.uri.clone()))
        .collect();
    Ok((insts, directives))
}

/// Write the managed registry atomically: directives first, instances in
/// book order (the FIRST entry is the control plane by contract).
fn write_registry(
    path: &Path,
    directives: &[String],
    insts: &[(String, String)],
) -> Result<(), String> {
    let mut text = "# GroveFS-managed PG instance registry — edited by the web console's\n\
        # storage page (`storage.*` governance ops, admin only). The FIRST entry\n\
        # carries the control plane; @control-pending lines stage a handover.\n"
        .to_string();
    for d in directives {
        text.push_str(&format!("{CONTROL_PENDING_DIRECTIVE}{d}\n"));
    }
    for (name, uri) in insts {
        text.push_str(&format!("{name} = {uri}\n"));
    }
    let tmp = path.with_extension("conf.tmp");
    std::fs::write(&tmp, &text).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("cannot replace {}: {e}", path.display()))
}

/// A URI the registry may hold: a postgres:// (or postgresql://) connection
/// string that actually CONNECTS. Naming an instance is free; taking it live
/// means the credentials work, or the next mount discovers a book that
/// routes to a database nobody can open.
fn check_instance_uri(uri: &str) -> Result<(), String> {
    if !uri.starts_with("postgres://") && !uri.starts_with("postgresql://") {
        return Err(format!(
            "`{}` is not a postgres:// URI — the registry routes view trees to PostgreSQL databases only",
            redact_uri(uri)
        ));
    }
    Client::connect(uri, NoTls)
        .map_err(|e| format!("cannot connect to {}: {e}", redact_uri(uri)))?;
    Ok(())
}

/// `storage.add`: validate, trial-connect, append. Hot for routing the moment
/// it lands — `expand_store_spec` re-reads the file per resolution, so the
/// new instance joins the balancer and the `--pg-instance` pin set without a
/// restart.
pub fn registry_add(base: &Path, name: &str, uri: &str) -> Result<String, String> {
    let path = managed_registry_path(base);
    let (mut insts, directives) = registry(&path)?;
    let name = name.trim();
    if !valid_instance_name(name) {
        return Err(format!(
            "instance name '{name}' must be 1-24 chars of [A-Za-z0-9_-]"
        ));
    }
    if insts.iter().any(|(n, _)| n == name) {
        return Err(format!(
            "instance '{name}' already exists — edit it instead (storage.update)"
        ));
    }
    check_instance_uri(uri.trim())?;
    insts.push((name.to_string(), uri.trim().to_string()));
    write_registry(&path, &directives, &insts)?;
    Ok(format!(
        "instance '{name}' added and is routable now (trial connection verified)"
    ))
}

/// `storage.update`: point a name at a (new) URI. The NAME is the placement
/// identity, so views placed on this instance keep resolving — they just land
/// on the new database, which must hold their schemas (a relocated or
/// restored deployment). Renaming is add + relocate + remove, never here.
/// The control plane's URI is not editable in place: changing it under the
/// running control schema would split the system of record — that move is a
/// handover (`storage.set_control`), which migrates the tables.
pub fn registry_update(base: &Path, name: &str, uri: &str) -> Result<String, String> {
    let path = managed_registry_path(base);
    let (mut insts, directives) = registry(&path)?;
    // The FIRST entry carries the control plane; its URI is not editable here
    // (the doc above promises it) — moving `grovefs_control` under a running
    // server is a handover, not a re-point. Enforce that, don't just document
    // it: an operator who edits the control line silently orphans the system of
    // record, since placement/keys/audit still live on the OLD database.
    if insts.first().map(|(n, _)| n.as_str()) == Some(name.trim()) {
        return Err(format!(
            "instance '{name}' is the control plane — its URI cannot be edited in place (that would strand grovefs_control on the old database); promote another instance with storage.set_control instead"
        ));
    }
    let Some((_, slot)) = insts.iter_mut().find(|(n, _)| n == name.trim()) else {
        return Err(format!("instance '{name}' is not in the registry"));
    };
    if slot == uri.trim() {
        return Err(format!(
            "instance '{name}' already uses this URI — nothing to change"
        ));
    }
    check_instance_uri(uri.trim())?;
    *slot = uri.trim().to_string();
    write_registry(&path, &directives, &insts)?;
    Ok(format!(
        "instance '{name}' now points at {}",
        redact_uri(uri.trim())
    ))
}

/// The guards behind deleting an instance, evaluated server-side from the
/// placement table. `None` placed counts mean the control plane could not be
/// read — MISSING evidence refuses, it does not pass ("cannot check" is never
/// "checked clean").
pub struct RegistryRemovalBlock {
    /// views with a placement row naming this instance
    pub placed_views: Vec<String>,
    /// placement rows that still dangle toward this (retired) name
    pub dangling_rows: usize,
    /// this instance IS the control plane
    pub control: bool,
}

impl RegistryRemovalBlock {
    fn refusal(&self, name: &str) -> String {
        if self.control {
            return format!(
                "instance '{name}' carries the control plane (grovefs_control: keys, definitions, audit, placement) — deleting it would delete the system of record. Promote another instance first (storage.set_control), verify the handover at the next start, then delete this one."
            );
        }
        if !self.placed_views.is_empty() {
            return format!(
                "instance '{name}' still hosts {} ({}) — relocate every one of them to another instance (storage.relocate) before removing it; the removal guard REFUSES rather than orphaning a view's tree",
                crate::cli_style::plural(self.placed_views.len(), "placed view", "placed views"),
                self.placed_views.join(", ")
            );
        }
        format!(
            "{} placement row(s) still reference '{}' although no live view does — clean them (`refs rebuild` on the control plane, or delete the stale rows) before removing the instance",
            self.dangling_rows, name
        )
    }
}

/// `storage.remove`: run the guards, then drop the line. Refuses the control
/// plane, any instance with placed views, and any instance dangling placement
/// rows still point at. Content bytes never live in a PG instance's schemas,
/// so no data-root scan is required to delete one safely.
pub fn registry_remove(spec: &str, base: &Path, name: &str) -> Result<String, String> {
    let path = managed_registry_path(base);
    let (insts, directives) = registry(&path)?;
    let name = name.trim();
    let book = expand_store_spec(spec)?;
    if !insts.iter().any(|(n, _)| n == name) {
        return Err(format!("instance '{name}' is not in the registry"));
    }
    let control_name = book.control().name.clone();
    // `instance_report` degrades SOFTLY (Ok + error field) so the console can
    // still render; for a deletion guard that shape is exactly the trap — an
    // unreachable control plane reads as "nothing placed". MISSING evidence
    // refuses here, it never passes.
    let ledger = instance_report(spec)
        .map_err(|e| format!("cannot read the placement ledger to guard the removal: {e}"))?;
    if let Some(e) = &ledger.error {
        return Err(format!(
            "cannot verify the placement ledger to guard the removal: {e} — an instance may only be removed once its placed views are known to be zero"
        ));
    }
    let placement = ledger.placement;
    let placed_views: Vec<String> = placement
        .iter()
        .filter(|(_, inst)| **inst == *name)
        .map(|(view, _)| view.clone())
        .collect();
    let dangling_rows = placement.values().filter(|inst| **inst == *name).count();
    let block = RegistryRemovalBlock {
        placed_views,
        dangling_rows,
        control: name == control_name,
    };
    if block.control || !block.placed_views.is_empty() || block.dangling_rows > 0 {
        return Err(block.refusal(name));
    }
    let insts: Vec<(String, String)> = insts.into_iter().filter(|(n, _)| n != name).collect();
    write_registry(&path, &directives, &insts)?;
    // The book re-reads the file: confirm the removal is real, so the reply
    // never claims a line is gone while a stale reader still routes to it.
    if expand_store_spec(spec).is_ok_and(|b| b.by_name(name).is_some()) {
        return Err(format!(
            "'{name}' is still routable after the rewrite — registry {} did not persist",
            path.display()
        ));
    }
    Ok(format!(
        "instance '{name}' removed (it hosted no placed views)"
    ))
}

/// `storage.preview`: the deletion preview the console must show BEFORE an
/// operator confirms — the affected view list, node counts and distinct
/// `data_ref` counts per view, the control flag, and the shared-ledger
/// consistency numbers (see [`refs_consistency`]).
pub fn remove_preview(spec: &str, name: &str) -> Result<serde_json::Value, String> {
    let book = expand_store_spec(spec)?;
    let inst = book
        .by_name(name)
        .ok_or_else(|| {
            format!(
                "instance '{name}' is not in the registry (instances: {})",
                book.names()
            )
        })?
        .clone();
    let ledger = instance_report(spec)?;
    // Same rule as the removal guard: an unreadable placement ledger is
    // missing evidence, and missing evidence refuses. Report the block (with
    // the reason) rather than an empty (clean-looking) preview.
    if let Some(e) = &ledger.error {
        return Ok(serde_json::json!({
            "instance": name,
            "uri": inst.uri,
            "control": name == book.control().name,
            "views": [],
            "placedViews": [],
            "placedCount": null,
            "canDelete": false,
            "blockReason": format!("the placement ledger is unreadable right now: {e}"),
            "refs": refs_consistency(spec, &std::collections::HashMap::new()),
        }));
    }
    let mut views: Vec<serde_json::Value> = Vec::new();
    let placed_views: Vec<String> = ledger
        .placement
        .iter()
        .filter(|(_, i)| **i == *name)
        .map(|(v, _)| v.clone())
        .collect();
    for view in &placed_views {
        let probe = (|| -> Result<(i64, i64, i64), String> {
            let mut c = Client::connect(&inst.uri, NoTls)
                .map_err(|e| format!("cannot reach instance '{name}' ({e})"))?;
            let schema =
                schema_for(view).ok_or_else(|| format!("view '{view}' has no PG schema shape"))?;
            if !schema_exists(&mut c, &schema)? {
                return Ok((-1, 0, 0));
            }
            let nodes: i64 = c
                .query(&format!("SELECT COUNT(*) FROM {schema}.node"), &[])
                .map_err(|e| format!("postgres count {schema}.node: {e}"))?
                .first()
                .map(|r| r.get(0))
                .unwrap_or(0);
            let refs_n: i64 = c
                .query(
                    &format!("SELECT COUNT(DISTINCT data_ref) FROM {schema}.node WHERE data_ref IS NOT NULL"),
                    &[],
                )
                .map_err(|e| format!("postgres count refs: {e}"))?
                .first()
                .map(|r| r.get(0))
                .unwrap_or(0);
            Ok((1, nodes, refs_n))
        })();
        match probe {
            Ok((has, nodes, refs_n)) => views.push(serde_json::json!({
                "view": view, "hasSchema": has >= 0, "nodes": nodes, "distinctRefs": refs_n,
            })),
            // An instance the guards cannot read is reported, not skipped:
            // the console must refuse to delete what it cannot verify.
            Err(e) => return Err(format!("preview of instance '{name}' failed: {e}")),
        }
    }
    let refs = refs_consistency(spec, &ledger.placement);
    let control = name == book.control().name;
    Ok(serde_json::json!({
        "instance": name,
        "uri": inst.uri,
        "control": control,
        "views": views,
        "placedViews": placed_views,
        "placedCount": views.len(),
        "canDelete": !control && views.is_empty(),
        "blockReason": if control {
            Some("this instance carries the control plane — set_control elsewhere first".to_string())
        } else if !views.is_empty() {
            Some(format!("{} placed view(s) — relocate them first", views.len()))
        } else {
            None
        },
        "refs": refs,
    }))
}

/// `grovefs_refs` consistency across the book — the check behind the
/// console's delete dialog ("no dangling references"). Per instance it
/// answers the two questions an operator can act on:
/// - `missingViews`: placement rows name this instance for a view whose
///   schema is NOT here — opening that view refuses (a dangling route), so
///   the ledger and the physical layout disagree.
/// - `holderRows` / `zeroRows`: the shared `grovefs_refs.holders` ledger's
///   size and how many booked refs sit at zero holders (GC candidates, not
///   corruption, but worth showing before an instance goes away).
///
/// Read-only. An unreachable instance is a NOTE in the report — missing
/// evidence refuses a delete; it never passes it.
fn refs_consistency(spec: &str, placement: &HashMap<String, String>) -> serde_json::Value {
    let book = match expand_store_spec(spec) {
        Ok(b) => b,
        Err(e) => return serde_json::json!({ "error": e }),
    };
    let per_instance: Vec<serde_json::Value> = book
        .instances
        .iter()
        .map(|inst| {
            let placed_here: Vec<&String> = placement
                .iter()
                .filter(|(_, i)| **i == *inst.name)
                .map(|(v, _)| v)
                .collect();
            let read = (|| -> Result<(Vec<String>, i64, i64), String> {
                let mut c =
                    Client::connect(&inst.uri, NoTls).map_err(|e| format!("unreachable ({e})"))?;
                let mut missing: Vec<String> = Vec::new();
                for v in &placed_here {
                    let Some(schema) = schema_for(v) else {
                        missing.push(v.to_string());
                        continue;
                    };
                    if !schema_exists(&mut c, &schema)? {
                        missing.push(v.to_string());
                    }
                }
                let (rows, zero) = match c.query(
                    &format!(
                        "SELECT COUNT(*), COUNT(*) FILTER (WHERE holders <= 0) FROM {PG_REFS_TABLE}"
                    ),
                    &[],
                ) {
                    Ok(q) => q
                        .first()
                        .map(|r| (r.get::<_, i64>(0), r.get::<_, i64>(1)))
                        .unwrap_or((0, 0)),
                    // No ledger yet = nothing booked, which is consistent.
                    Err(e) if is_undefined_table(&e) => (0, 0),
                    Err(e) => return Err(format!("cannot read {PG_REFS_TABLE}: {e}")),
                };
                Ok((missing, rows, zero))
            })();
            match read {
                Ok((missing, rows, zero)) => serde_json::json!({
                    "instance": inst.name,
                    "holderRows": rows,
                    "zeroRows": zero,
                    "missingViews": missing,
                }),
                Err(e) => serde_json::json!({
                    "instance": inst.name, "error": e,
                }),
            }
        })
        .collect();
    let unreachable: Vec<String> = book
        .instances
        .iter()
        .filter(|i| {
            // Names, not URIs: this reply crosses the governance wire.
            per_instance.iter().any(|p| {
                p.get("instance").and_then(|v| v.as_str()) == Some(i.name.as_str())
                    && p.get("error").is_some()
            })
        })
        .map(|i| i.name.clone())
        .collect();
    serde_json::json!({
        "instances": per_instance,
        // The console must SHOW this: an instance the check could not read
        // is unverified, and a delete dialog must not treat unverified as
        // clean (the remove guard refuses on the same evidence).
        "unverified": unreachable,
    })
}

/// `storage.relocate` — the server-side form of `grovefs view move`, used by
/// the console to empty an instance before deleting it and to rebalance.
/// One view at a time: a whole-batch move across a network has more failure
/// modes than an operator watching each step deserves.
pub fn relocate(
    spec: &str,
    view: &str,
    to: &str,
    keep_source: bool,
) -> Result<serde_json::Value, String> {
    let rep = move_view(spec, view, to, keep_source)?;
    Ok(serde_json::json!({
        "view": view,
        "from": rep.from,
        "to": rep.to,
        "nodes": rep.nodes,
        "blobs": rep.blobs,
        "sourceDropped": rep.source_dropped,
    }))
}

/// What a completed control-plane handover moved, for the reply/banner.
pub struct ControlHandover {
    pub target: String,
    pub tables: usize,
    pub rows: i64,
}

/// `storage.set_control`: stage a control-plane handover to another
/// registry instance. The heavy lifting runs at the NEXT start
/// ([`apply_pending_control`]) — copying `grovefs_control` while requests
/// could still write to the old plane is how two systems of record are
/// born, and a restart is the one moment that cannot happen. The current
/// control plane stays fully authoritative until then.
pub fn set_control(base: &Path, name: &str) -> Result<String, String> {
    let path = managed_registry_path(base);
    let (insts, directives) = registry(&path)?;
    let name = name.trim();
    if !directives.is_empty() {
        return Err(format!(
            "a handover to '{}' is already staged — restart the server to apply it, or clear the line to abort",
            directives[0]
        ));
    }
    if insts.is_empty() {
        return Err("registry has no instances".into());
    }
    if insts[0].0 == name {
        return Err(format!(
            "instance '{name}' already carries the control plane"
        ));
    }
    if !insts.iter().any(|(n, _)| n == name) {
        return Err(format!(
            "instance '{name}' is not in the registry ({})",
            insts
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    // Stage only what startup can honour: copying a schema whose tables
    // cross-reference each other needs an ordering this migration does not
    // claim to know, so a book that grew FK constraints by hand fails here
    // rather than half-way through at boot.
    let mut c = Client::connect(&insts[0].1, NoTls)
        .map_err(|e| format!("cannot reach the current control plane: {e}"))?;
    let fks = c
        .query(
            "SELECT COUNT(*) FROM pg_constraint con\
             JOIN pg_namespace n ON n.oid = con.connamespace\
             WHERE n.nspname = 'grovefs_control' AND con.contype = 'f'",
            &[],
        )
        .map_err(|e| format!("cannot inspect the control schema: {e}"))?
        .first()
        .map(|r| r.get::<_, i64>(0))
        .unwrap_or(0);
    if fks > 0 {
        return Err(format!(
            "the control schema holds {fks} foreign-key constraint(s) — the built-in handover migrates GroveFS's own tables only; move the plane by hand (pg_dump) and edit the registry"
        ));
    }
    write_registry(&path, &[name.to_string()], &insts)?;
    Ok(format!(
        "handover to '{name}' staged — restart the meta-server to apply it (the copy runs before any request can reach either plane)"
    ))
}

/// The staged handover, for `store.info`: the console shows WHY the control
/// badge is about to move and what it must do to finish the job.
pub fn pending_control_note(base: &Path) -> Option<String> {
    let (_, directives) = registry(&managed_registry_path(base)).ok()?;
    directives.first().cloned()
}

/// Startup step for a staged handover: if the managed registry carries a
/// `@control-pending=` line, migrate `grovefs_control` to that instance,
/// verify row counts, rotate the target to FIRST and clear the directive.
/// Returns `Ok(Some(..))` when a handover was applied, `Ok(None)` when
/// nothing was pending. `serve()` runs this BEFORE any listener exists and
/// before `control_store_for` opens the plane — the only moment no request
/// can write to the old control database while the copy runs.
pub fn apply_pending_control(base: &Path) -> Result<Option<ControlHandover>, String> {
    let path = managed_registry_path(base);
    if !path.exists() {
        return Ok(None);
    }
    let (insts, directives) = registry(&path)?;
    let Some(pending) = directives.first().cloned() else {
        return Ok(None);
    };
    if directives.len() > 1 {
        return Err(format!(
            "registry {} holds {} `{}` lines — one staged handover at a time",
            path.display(),
            directives.len(),
            CONTROL_PENDING_DIRECTIVE
        ));
    }
    let source_uri = insts
        .first()
        .map(|(_, u)| u.clone())
        .ok_or_else(|| "registry has no instances to migrate from".to_string())?;
    let target_uri = insts
        .iter()
        .find(|(n, _)| *n == pending)
        .map(|(_, u)| u.clone())
        .ok_or_else(|| {
            format!("@control-pending names '{pending}', which the registry does not define")
        })?;
    let report = migrate_control_plane(&source_uri, &target_uri, &pending)?;
    // The tables landed: rotate the target first, drop the directive, and
    // only then write — the file is the commit point of the handover.
    let mut rotated: Vec<(String, String)> = Vec::with_capacity(insts.len());
    rotated.push(
        insts
            .iter()
            .find(|(n, _)| *n == pending)
            .cloned()
            .expect("checked above"),
    );
    rotated.extend(insts.iter().filter(|(n, _)| *n != pending).cloned());
    write_registry(&path, &[], &rotated)?;
    Ok(Some(ControlHandover {
        target: pending,
        tables: report.0,
        rows: report.1,
    }))
}

/// Copy every `grovefs_control` table — DDL (constraints included, via
/// `pg_get_tabledef`), secondary indexes, rows — from the current control
/// database to the target, fix identities, verify row-for-row. The caller
/// rotates the registry only when every count agreed; a crash before that
/// rename leaves the directive in place, so the next start re-runs the
/// migration against a clean target (the vacancy guard above refuses a
/// target whose control tables already hold rows).
fn migrate_control_plane(
    source_uri: &str,
    target_uri: &str,
    target_name: &str,
) -> Result<(usize, i64), String> {
    let mut src = Client::connect(source_uri, NoTls)
        .map_err(|e| format!("cannot connect to the current control plane: {e}"))?;
    let mut dst = Client::connect(target_uri, NoTls).map_err(|e| {
        format!("cannot connect to the control-handover target '{target_name}': {e}")
    })?;
    dst.execute("CREATE SCHEMA IF NOT EXISTS grovefs_control", &[])
        .map_err(|e| format!("cannot create grovefs_control on the target: {e}"))?;
    let tables = control_tables(&mut src)?;
    if tables.is_empty() {
        return Err("the current control database has no grovefs_control tables to migrate".into());
    }
    // Same fail-closed rule `storage.set_control` stages on; defensive
    // because the directive line is editable on disk between staging and
    // the restart that applies it.
    let fks: i64 = src
        .query(
            "SELECT COUNT(*) FROM pg_constraint con\
             JOIN pg_namespace n ON n.oid = con.connamespace\
             WHERE n.nspname = 'grovefs_control' AND con.contype = 'f'",
            &[],
        )
        .map_err(|e| format!("cannot inspect the control schema: {e}"))?
        .first()
        .map(|r| r.get::<_, i64>(0))
        .unwrap_or(0);
    if fks > 0 {
        return Err(format!(
            "the control schema holds {fks} foreign-key constraint(s), which the built-in handover cannot order safely — aborting, the registry was NOT rotated"
        ));
    }
    guard_target_vacant(&mut dst, &tables)?;
    // Serialize against every control-plane writer on the SAME advisory lock
    // class their DDL takes — while this copy runs, no concurrent `view
    // create` / apikey write can land a row the copy would miss. (At serve()
    // time this process holds no requests anyway; this also fences a second
    // node sharing the database.)
    src.execute(
        "SELECT pg_advisory_xact_lock($1)",
        &[&crate::control::DDL_LOCK_CLASS],
    )
    .map_err(|e| format!("cannot take the control DDL lock on the source: {e}"))?;
    let mut rows_total = 0i64;
    for t in &tables {
        // Count BEFORE the copy, compare after: an in-flight writer on the
        // source (the advisory lock above fences THIS process's plane, not a
        // second node sharing the database) shows up as a count mismatch and
        // aborts the rotation — the directive survives, so the next start
        // retries cleanly.
        let before = table_rows(&mut src, t)?;
        copy_control_table(&mut src, &mut dst, t)?;
        let after = table_rows(&mut dst, t)?;
        if after != before {
            return Err(format!(
                "handover aborted: table {t} landed with {after} rows, source has {before} — the registry was NOT rotated, nothing changed for clients"
            ));
        }
        rows_total += before;
    }
    fix_identities(&mut dst, &tables)?;
    Ok((tables.len(), rows_total))
}

fn control_tables(c: &mut Client) -> Result<Vec<String>, String> {
    let rows = c
        .query(
            "SELECT table_name FROM information_schema.tables
             WHERE table_schema = 'grovefs_control' AND table_type = 'BASE TABLE'
             ORDER BY table_name",
            &[],
        )
        .map_err(|e| format!("cannot enumerate the control tables: {e}"))?;
    Ok(rows.into_iter().map(|r| r.get::<_, String>(0)).collect())
}

/// The target's control tables must be absent or EMPTY: rows already there
/// mean the database is in use by something this handover does not know
/// about, and merging two control planes silently is exactly the split-brain
/// the directive flow exists to prevent.
fn guard_target_vacant(dst: &mut Client, tables: &[String]) -> Result<(), String> {
    let have = control_tables(dst)?;
    for t in tables {
        if have.contains(t) {
            let n = table_rows(dst, t)?;
            if n > 0 {
                return Err(format!(
                    "the handover target already holds {} row(s) in grovefs_control.{t} — pick an empty database (or clear that table) before handing the control plane over",
                    n
                ));
            }
        }
    }
    Ok(())
}

fn table_rows(c: &mut Client, table: &str) -> Result<i64, String> {
    c.query(
        &format!("SELECT COUNT(*) FROM grovefs_control.\"{table}\""),
        &[],
    )
    .map_err(|e| format!("cannot count grovefs_control.{table}: {e}"))?
    .first()
    .map(|r| r.get::<_, i64>(0))
    .ok_or_else(|| format!("no count row for grovefs_control.{table}"))
}

/// DDL + rows for one table. `pg_get_tabledef` carries the constraints the
/// runtime writes depend on (PRIMARY KEY / UNIQUE); secondary indexes follow
/// with `CREATE INDEX IF NOT EXISTS` so a re-run after a crash is idempotent.
fn copy_control_table(src: &mut Client, dst: &mut Client, table: &str) -> Result<(), String> {
    let fqn = format!("grovefs_control.\"{table}\"");
    let ddl_rows = src
        .query(&format!("SELECT pg_get_tabledef({fqn}::regclass)"), &[])
        .map_err(|e| format!("cannot read the tabledef of {table}: {e}"))?;
    let ddl: String = ddl_rows
        .first()
        .map(|r| r.get::<_, Option<String>>(0).unwrap_or_default())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{table} produced no tabledef — refusing to migrate blind"))?;
    // Oids inside the def are the SOURCE's; quote-normalize and re-target.
    let create = ddl.replace("CREATE TABLE ", "CREATE TABLE IF NOT EXISTS ");
    dst.simple_query(&create)
        .map_err(|e| format!("cannot create grovefs_control.{table} on the target: {e}"))?;
    let idx_rows = src
        .query(
            "SELECT indexdef FROM pg_indexes
             WHERE schemaname = 'grovefs_control' AND tablename = $1
               AND indexdef NOT LIKE '%_pkey%'",
            &[&table],
        )
        .map_err(|e| format!("cannot read the indexes of {table}: {e}"))?;
    for r in idx_rows {
        let def: String = r.get(0);
        let def = def.replace("CREATE UNIQUE INDEX ", "CREATE UNIQUE INDEX IF NOT EXISTS ");
        let def = def.replace("CREATE INDEX ", "CREATE INDEX IF NOT EXISTS ");
        dst.simple_query(&def)
            .map_err(|e| format!("cannot create an index of {table} on the target: {e}"))?;
    }
    // Rows: one COPY stream each way. OVERRIDING SYSTEM VALUE because
    // `api_keys.seq`/`mcp_calls.seq` are GENERATED ALWAYS identities whose
    // existing values must travel verbatim (audit order is part of the row).
    use std::io::Read as _;
    let mut buf = Vec::new();
    let mut reader = src
        .copy_out(&format!("COPY {fqn} TO STDOUT (FORMAT binary)"))
        .map_err(|e| format!("cannot copy out {table}: {e}"))?;
    reader
        .read_to_end(&mut buf)
        .map_err(|e| format!("cannot buffer {table}: {e}"))?;
    let mut writer = dst
        .copy_in(&format!(
            "COPY {fqn} FROM STDIN (FORMAT binary) OVERRIDING SYSTEM VALUE"
        ))
        .map_err(|e| format!("cannot copy in {table}: {e}"))?;
    writer
        .write_all(&buf)
        .map_err(|e| format!("cannot feed the copy of {table}: {e}"))?;
    writer
        .finish()
        .map_err(|e| format!("cannot finish the copy of {table}: {e}"))?;
    Ok(())
}

/// After explicit identity values landed, every identity/serial sequence in
/// the schema must resume ABOVE them, or the first INSERT on the new control
/// plane collides with a copied row.
fn fix_identities(dst: &mut Client, tables: &[String]) -> Result<(), String> {
    for t in tables {
        let rows = dst
            .query(
                "SELECT a.attname, pg_get_serial_sequence('grovefs_control.\"' || $1 || '\"', a.attname)\n                 FROM pg_attribute a\n                 WHERE a.attrelid = 'grovefs_control.\"' || $1 || '\"'::regclass\n                   AND a.attidentity IN ('a', 'd')",
                &[t],
            )
            .map_err(|e| format!("cannot find the identities of {t}: {e}"))?;
        for r in rows {
            let col: String = r.get(0);
            let seq: Option<String> = r.get(1);
            let Some(seq) = seq else { continue };
            // Resume ABOVE the copied values; `false` means the next
            // nextval() IS that boundary value (still unused by any row).
            dst.execute(
                &format!(
                    "SELECT setval('{seq}', COALESCE((SELECT MAX(\"{col}\") FROM grovefs_control.\"{t}\"), 0) + 1, false)"
                ),
                &[],
            )
            .map_err(|e| format!("cannot fix the sequence {seq}: {e}"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod shard_tests {
    use super::{
        control_store, expand_store_spec, is_pg_store, route_multi, route_store, store_instances,
    };

    /// Same spec + same view must always pick the same instance (that equality
    /// is what lets `view create`, every meta-server and cross-view ops agree
    /// without a registry), and a realistic view set must actually spread.
    #[test]
    fn route_store_is_stable_and_spreads_views() {
        let spec = "postgres://a@h/db1, postgres://a@h/db2,postgres://a@h/db3";
        for v in ["alice", "bob", "carol", "dave", "erin"] {
            assert_eq!(route_store(spec, v), route_store(spec, v));
            assert!(route_store(spec, v).starts_with("postgres://a@h/db"));
        }
        let mut happy = 0;
        for i in 0..64 {
            let v = format!("team{i}");
            if route_store(spec, &v) == "postgres://a@h/db1" {
                happy += 1;
            }
        }
        assert!(
            happy > 8 && happy < 40,
            "lopsided spread: {happy}/64 on db1"
        );
    }

    /// A single URI must come back verbatim — the unimplemented (one-instance)
    /// deployment keeps byte-identical behaviour, whitespace included is
    /// trimmed so `--meta-store " uri "` still connects.
    #[test]
    fn route_store_passes_a_single_uri_through() {
        assert_eq!(
            route_store("postgres://a@h/db", "alice"),
            "postgres://a@h/db"
        );
        assert_eq!(
            route_store(" postgres://a@h/db ", "alice"),
            "postgres://a@h/db"
        );
        assert_eq!(route_store("", "alice"), "");
    }

    /// The control plane is pinned to the first instance of a sharded spec
    /// (both spellings), and a `file:` registry pins its first entry.
    #[test]
    fn control_store_pins_the_first_instance() {
        assert_eq!(
            control_store("postgres://a@h/db1,postgres://a@h/db2").unwrap(),
            "postgres://a@h/db1"
        );
        assert_eq!(
            control_store("postgres://a@h/db1").unwrap(),
            "postgres://a@h/db1"
        );
    }

    /// A fork/graft pair on a SINGLE-instance store never refuses and yields
    /// that instance verbatim — the overwhelmingly common deployment pays no
    /// resolution at all.
    #[test]
    fn route_multi_passes_a_single_instance_pair_through() {
        assert_eq!(
            route_multi("postgres://a@h/db", &["x", "y"]).unwrap(),
            "postgres://a@h/db"
        );
    }

    /// A multi-instance pair resolves through placement, which talks to the
    /// control instance; with no server there the route is UNDECIDED and the
    /// pair is refused instead of guessed (the hash-split refusal wording is
    /// exercised by the live-registry integration run).
    #[test]
    fn route_multi_refuses_an_undecided_route() {
        // Port 1 on loopback: no server listens there, so connect fails fast.
        let spec = "postgres://grove:pw@127.0.0.1:1/db1,postgres://grove:pw@127.0.0.1:1/db2";
        let err = route_multi(spec, &["x", "x"]).unwrap_err();
        assert!(err.contains("cannot reach the control instance"), "{err}");
    }

    /// A `file:` registry expands to its named instances in order, the first
    /// one carrying the control plane; comments, blank lines and whitespace
    /// around `=` are not part of the identity.
    #[test]
    fn expand_store_spec_reads_a_registry_file() {
        let path = std::env::temp_dir().join(format!("grovefs_reg_ok_{}.conf", std::process::id()));
        std::fs::write(
            &path,
            "# first entry = control plane\n\
             main  = postgres://grove:pw@10.0.0.1:5433/grovefs\n\n\
             team1 = postgres://grove:pw@10.0.0.2:5433/grovefs\n",
        )
        .unwrap();
        let book = expand_store_spec(&format!("file:{}", path.display()));
        let _ = std::fs::remove_file(&path);
        let book = book.unwrap();
        assert_eq!(book.names(), "main, team1");
        assert_eq!(
            book.control().uri,
            "postgres://grove:pw@10.0.0.1:5433/grovefs"
        );
        assert_eq!(book.by_name("team1").unwrap().name, "team1");
        assert!(book.by_name("nope").is_none());
    }

    /// A registry the process cannot read is an ERROR — never a silent
    /// downgrade to SQLite or to the first inline URI.
    #[test]
    fn expand_store_spec_refuses_an_unreadable_registry() {
        let err = expand_store_spec("file:/nonexistent/grovefs-registry-nosuch.conf").unwrap_err();
        assert!(err.contains("cannot read"), "{err}");
    }

    /// Bad registry lines carry their line number, and the failure classes
    /// stay distinct: missing `=`, invalid name, non-postgres URI, duplicate
    /// name, no instances at all.
    #[test]
    fn expand_store_spec_reports_bad_registry_lines() {
        let dir = std::env::temp_dir();
        let probe = |tag: &str, text: &str| {
            let path = dir.join(format!(
                "grovefs_reg_bad_{}_{}.conf",
                std::process::id(),
                tag
            ));
            std::fs::write(&path, text).unwrap();
            let r = expand_store_spec(&format!("file:{}", path.display()));
            let _ = std::fs::remove_file(&path);
            r.unwrap_err()
        };
        let e = probe("noeq", "postgres://a@h/db\n");
        assert!(e.contains(":1: expected `name = postgres://"), "{e}");
        let e = probe("badname", "bad name = postgres://a@h/db\n");
        assert!(e.contains("must be 1-24 chars"), "{e}");
        let e = probe("notpg", "x = sqlite://a@h/db\n");
        assert!(e.contains("is not a postgres:// URI"), "{e}");
        let e = probe("dup", "a = postgres://a@h/db\na = postgres://a@h/db2\n");
        assert!(e.contains(":2: duplicate instance name 'a'"), "{e}");
        let e = probe("empty", "# only a comment\n");
        assert!(e.contains("no instance lines"), "{e}");
    }

    /// The FIELD form of a registry line builds the same instance the URI form
    /// does — one line names the shard's address, account and database plainly,
    /// with no password to percent-encode by hand. Both forms mix in one file.
    #[test]
    fn expand_store_spec_reads_field_form_lines() {
        let path = std::env::temp_dir().join(format!("grovefs_reg_fields_{}.conf", std::process::id()));
        std::fs::write(
            &path,
            "# first entry = control plane\n\
             main | 10.0.0.1 | grove | s3cret | grovefs\n\
             shard2 | 10.0.0.2:5433 | grove | p@ss:w/rd% | grovefs\n\
             v6 | [::1]:5434 | grove | pw | grovefs\n\
             v6bare | ::1 | grove | pw | grovefs\n\
             team1 = postgres://grove:pw@10.0.0.3:5432/team1\n",
        )
        .unwrap();
        let book = expand_store_spec(&format!("file:{}", path.display()));
        let _ = std::fs::remove_file(&path);
        let book = book.unwrap();
        assert_eq!(book.names(), "main, shard2, v6, v6bare, team1");
        assert_eq!(book.control().name, "main", "the first line carries the control plane");
        // No port written: PostgreSQL's own default, spelled out in the URI.
        assert_eq!(
            book.control().uri,
            "postgres://grove:s3cret@10.0.0.1:5432/grovefs"
        );
        // Every character outside RFC 3986's unreserved set is encoded, so
        // `@`, `:`, `/` and `%` in a password cannot reshape the URI.
        assert_eq!(
            book.by_name("shard2").unwrap().uri,
            "postgres://grove:p%40ss%3Aw%2Frd%25@10.0.0.2:5433/grovefs"
        );
        assert_eq!(
            book.by_name("v6").unwrap().uri,
            "postgres://grove:pw@[::1]:5434/grovefs"
        );
        assert_eq!(
            book.by_name("v6bare").unwrap().uri,
            "postgres://grove:pw@[::1]:5432/grovefs"
        );
        assert_eq!(
            book.by_name("team1").unwrap().uri,
            "postgres://grove:pw@10.0.0.3:5432/team1"
        );
    }

    /// A bad field line is refused with its file, line number and the field
    /// that is wrong — and nothing is guessed from the rest of the line.
    #[test]
    fn expand_store_spec_reports_bad_field_lines() {
        let dir = std::env::temp_dir();
        let probe = |tag: &str, text: &str| {
            let path = dir.join(format!(
                "grovefs_reg_fbad_{}_{}.conf",
                std::process::id(),
                tag
            ));
            std::fs::write(&path, text).unwrap();
            let r = expand_store_spec(&format!("file:{}", path.display()));
            let _ = std::fs::remove_file(&path);
            r.unwrap_err()
        };
        let e = probe("fields", "main | 10.0.0.1 | grove | pw\n");
        assert!(e.contains(":1: expected 5 `|`-separated fields"), "{e}");
        assert!(e.contains("found 4"), "{e}");
        let e = probe("name", "bad name | 10.0.0.1 | grove | pw | db\n");
        assert!(e.contains(":1: instance name 'bad name' must be 1-24 chars"), "{e}");
        let e = probe("addr", "main | postgres://10.0.0.1/db | grove | pw | db\n");
        assert!(
            e.contains(":1: instance 'main': address 'postgres://10.0.0.1/db' is not a bare host[:port]"),
            "{e}"
        );
        let e = probe("port", "main | 10.0.0.1:70000 | grove | pw | db\n");
        assert!(e.contains(":1: instance 'main': port '70000' is not a TCP port number"), "{e}");
        let e = probe("portx", "main | 10.0.0.1:five | grove | pw | db\n");
        assert!(e.contains("port 'five' is not a TCP port number"), "{e}");
        let e = probe("user", "main | 10.0.0.1 | g@rove | pw | db\n");
        assert!(e.contains(":1: instance 'main': user 'g@rove' must be a role name"), "{e}");
        let e = probe("db", "main | 10.0.0.1 | grove | pw | a/b\n");
        assert!(e.contains(":1: instance 'main': database 'a/b' must be a database name"), "{e}");
        // A name is a name in either form: the second spelling of one is a
        // duplicate.
        let e = probe(
            "dupf",
            "a = postgres://a@h/db\na | 10.0.0.1 | grove | pw | db\n",
        );
        assert!(e.contains(":2: duplicate instance name 'a'"), "{e}");
    }

    /// A bare comma list auto-names its databases pg1..pgN positionally; the
    /// first one is the control plane, exactly as with a registry.
    #[test]
    fn expand_store_spec_names_inline_uris_positionally() {
        let book = expand_store_spec("postgres://a@h/db1,postgres://a@h/db2").unwrap();
        assert_eq!(book.names(), "pg1, pg2");
        assert_eq!(book.control().uri, "postgres://a@h/db1");
        assert_eq!(
            expand_store_spec("postgres://a@h/db").unwrap().names(),
            "pg1"
        );
    }

    /// The backend-selection predicate: both postgres:// spellings and `file:`
    /// registries are PG; everything else (a SQLite path, empty) is not.
    #[test]
    fn is_pg_store_accepts_uris_and_registries() {
        assert!(is_pg_store("postgres://a@h/db"));
        assert!(is_pg_store("postgresql://a@h/db"));
        assert!(is_pg_store("file:/etc/grovefs/instances.conf"));
        assert!(is_pg_store(" postgres://a@h/db "));
        assert!(!is_pg_store("/var/lib/grovefs"));
        assert!(!is_pg_store(""));
    }

    /// Instances are split on commas and trimmed; blanks are never an instance.
    #[test]
    fn store_instances_skips_blanks() {
        assert_eq!(
            store_instances("postgres://a/d1, ,postgres://a/d2 "),
            vec!["postgres://a/d1", "postgres://a/d2"]
        );
        assert_eq!(
            store_instances(" postgres://a/d1 "),
            vec!["postgres://a/d1"]
        );
        assert!(store_instances("").is_empty());
    }

    /// A brand-new node's `nlink`/`size` are deterministic, and `fresh_info`
    /// must return exactly what `finalize` would after a create — without any
    /// store read. This is the correctness contract behind the single-round-trip
    /// `create_node_with_attr` override (a fresh inode has one name and no
    /// children, so a `COUNT` would yield the same). Scalar fields pass through
    /// straight from the row the INSERT wrote.
    #[test]
    fn fresh_info_matches_finalize_for_new_nodes() {
        use super::{PgEngine, RawNode};
        use crate::meta::NodeKind;
        let base = |is_dir: i64, data_ref: Option<&str>, link: Option<&str>| RawNode {
            id: 7,
            parent_id: Some(3),
            name: "n".into(),
            is_dir,
            data_ref: data_ref.map(str::to_string),
            link_target: link.map(str::to_string),
            mode: 0o640,
            uid: 12,
            gid: 34,
            mtime: 99,
            atime: 99,
            ctime: 99,
            ino: 7,
        };
        let reg = PgEngine::fresh_info(&base(0, None, None));
        assert_eq!(reg.kind, NodeKind::Regular);
        assert_eq!((reg.nlink, reg.size), (1, 0));
        // A fresh file already naming a shared blob still reports size 0, and
        // carries the data_ref through — parity with what getattr returns.
        let reg2 = PgEngine::fresh_info(&base(0, Some("k"), None));
        assert_eq!((reg2.nlink, reg2.size), (1, 0));
        assert_eq!(reg2.data_ref.as_deref(), Some("k"));
        let dir = PgEngine::fresh_info(&base(1, None, None));
        assert_eq!(dir.kind, NodeKind::Dir);
        assert_eq!((dir.nlink, dir.size), (2, 4096));
        let sym = PgEngine::fresh_info(&base(0, None, Some("target")));
        assert_eq!(sym.kind, NodeKind::Symlink);
        assert_eq!((sym.nlink, sym.size), (1, 6));
        // scalar fields straight from the written row
        assert_eq!(
            (
                reg.id,
                reg.parent_id,
                reg.name.as_str(),
                reg.mode,
                reg.uid,
                reg.gid,
                reg.mtime,
                reg.ctime
            ),
            (7, 3, "n", 0o640, 12, 34, 99, 99),
        );
    }

    /// `finalize_counts` is the single kind -> nlink/size mapping that both the
    /// folded `getattr`/`lookup` (counts arrive as scalar subqueries on the row)
    /// and `finalize_batch` (counts from a grouped `COUNT ... GROUP BY`) feed.
    /// It must apply ONLY the count the kind needs — the other count is computed
    /// by the shared SQL shape but discarded — and reproduce the pre-fold scalar
    /// `finalize` byte for byte. Pure, so no store is needed.
    #[test]
    fn finalize_counts_applies_only_the_kinds_count() {
        use super::{PgEngine, RawNode};
        use crate::meta::NodeKind;
        let base = |is_dir: i64, link: Option<&str>| RawNode {
            id: 7,
            parent_id: Some(3),
            name: "n".into(),
            is_dir,
            data_ref: None,
            link_target: link.map(str::to_string),
            mode: 0o640,
            uid: 12,
            gid: 34,
            mtime: 99,
            atime: 99,
            ctime: 99,
            ino: 7,
        };
        // Directory: nlink is 2 + child-dir count; the holder count (garbage
        // here) must NOT leak in. size is the fixed 4096.
        let dir = PgEngine::finalize_counts(&base(1, None), 3, 999);
        assert_eq!(dir.kind, NodeKind::Dir);
        assert_eq!((dir.nlink, dir.size), (5, 4096));

        // Regular file: nlink is the hard-link (holder) count; the subdir count
        // (garbage here) must NOT leak in. size is 0.
        let file = PgEngine::finalize_counts(&base(0, None), 999, 4);
        assert_eq!(file.kind, NodeKind::Regular);
        assert_eq!((file.nlink, file.size), (4, 0));
        // The `.max(1)` guard: a holder count of 0 (never real, but the fold
        // could see it mid-unlink) still reports nlink 1, matching `finalize`.
        assert_eq!(PgEngine::finalize_counts(&base(0, None), 0, 0).nlink, 1);

        // Symlink: nlink 1, size = target length; BOTH counts are ignored.
        let sym = PgEngine::finalize_counts(&base(0, Some("/a/b")), 999, 999);
        assert_eq!(sym.kind, NodeKind::Symlink);
        assert_eq!((sym.nlink, sym.size), (1, 4));

        // A fresh node (child-dir count 0, holder count 1) must match what
        // `fresh_info` claims for the same row — the two entry points into the
        // same mapping agree, so create and a later getattr never disagree.
        let fresh_dir = PgEngine::finalize_counts(&base(1, None), 0, 1);
        assert_eq!((fresh_dir.nlink, fresh_dir.size), (2, 4096));
        assert_eq!(
            format!("{fresh_dir:?}"),
            format!("{:?}", PgEngine::fresh_info(&base(1, None)))
        );
        // non-derived columns pass straight through from the row
        assert_eq!(
            (dir.id, dir.parent_id, dir.mode, dir.uid, dir.gid, dir.mtime),
            (7, 3, 0o640, 12, 34, 99)
        );
    }
}

/// The pool bounds arithmetic, kept honest without a server: what the knobs
/// normalise to, what the CLI accepts, and which connections the idle reaper
/// is allowed to close. The dialling itself (open/checkout/reap against a real
/// backend) is the `view pool` section of `.build-bin/test_pg.sh`.
#[cfg(test)]
mod pool_tests {
    use super::{
        instance_report, parse_lane_spec, quoted_schema, reap_lane, redact_uri, LaneBounds,
        PG_POOL_IDLE_SECS, PG_READ_POOL_SIZE, PG_WRITE_POOL_SIZE, POOL_LANE_CAP,
    };
    use crate::control::CONTROL_POOL_SIZE;
    use crate::meta::{READ_POOL_RETAIN, READ_POOL_SIZE};
    use crate::remote::meta::shard::SHARD_POOL_MAX;

    /// The defaults every measurement in USAGE/docs was taken against must not
    /// have moved: a floor of 8 writers + 4 readers, a 60s window, and — the
    /// point of the split — a ceiling that defaults to the floor, so an
    /// untouched deployment can never hold an above-floor connection and the
    /// reaper has nothing to do.
    #[test]
    fn defaults_reproduce_the_single_knob_shape() {
        assert_eq!((PG_WRITE_POOL_SIZE, PG_READ_POOL_SIZE), (8, 4));
        assert_eq!(PG_POOL_IDLE_SECS, 60);
        let w = LaneBounds::resolve(PG_WRITE_POOL_SIZE, 0);
        let r = LaneBounds::resolve(PG_READ_POOL_SIZE, 0);
        assert_eq!((w.warm, w.max), (8, 8));
        assert_eq!((r.warm, r.max), (4, 4));
    }

    #[test]
    fn resolve_reads_no_ceiling_and_a_short_ceiling_as_the_floor() {
        // `0` is how the unset case arrives (the env/flag default), and a
        // ceiling under the floor is unrepresentable — the floor is retained by
        // definition, so the pair can only mean "no burst allowed".
        assert_eq!(LaneBounds::resolve(2, 0), LaneBounds { warm: 2, max: 2 });
        assert_eq!(LaneBounds::resolve(4, 2), LaneBounds { warm: 4, max: 4 });
        assert_eq!(LaneBounds::resolve(2, 8), LaneBounds { warm: 2, max: 8 });
        assert_eq!(LaneBounds::resolve(0, 4), LaneBounds { warm: 0, max: 4 });
        // Clamping keeps both sides under the cap AND keeps max >= warm.
        let b = LaneBounds::resolve(POOL_LANE_CAP + 100, POOL_LANE_CAP + 200);
        assert_eq!((b.warm, b.max), (POOL_LANE_CAP, POOL_LANE_CAP));
    }

    #[test]
    fn parse_lane_spec_accepts_both_spellings() {
        assert_eq!(parse_lane_spec("2").unwrap(), (2, None));
        assert_eq!(parse_lane_spec("2:8").unwrap(), (2, Some(8)));
        assert_eq!(parse_lane_spec("2:2").unwrap(), (2, Some(2)));
        assert_eq!(parse_lane_spec("0").unwrap(), (0, None));
        assert_eq!(parse_lane_spec("64").unwrap(), (64, None));
    }

    #[test]
    fn parse_lane_spec_refuses_what_the_pool_cannot_do() {
        let e = parse_lane_spec("8:2").unwrap_err();
        assert!(e.contains("below floor"), "{e}");
        assert!(parse_lane_spec("70").is_err());
        assert!(parse_lane_spec("2:70").is_err());
        assert!(parse_lane_spec("x").is_err());
        assert!(parse_lane_spec("2:x").is_err());
        // An empty side is a typo, not a request to inherit: the CLI has no
        // way to express "ceiling only" through this parser.
        assert!(parse_lane_spec(":8").is_err());
        assert!(parse_lane_spec("2:").is_err());
        assert!(parse_lane_spec("-1").is_err());
    }

    /// A lane is a `Vec` whose FRESHEST entry is at the back (`checkout_*` pops
    /// the tail), so reaping walks from the front and stops at the first entry
    /// still inside the window. Both halves matter: the floor is never touched,
    /// and a bursty view is not shed from the middle of its own pool.
    #[test]
    fn reap_lane_sheds_idle_entries_down_to_but_not_below_the_floor() {
        let stamp = |t: &u64| *t;
        let mut lane: Vec<u64> = vec![100, 200, 300, 400];
        // now=400, ttl=50: the two oldest are past the window, the two newest
        // are inside it.
        assert_eq!(reap_lane(&mut lane, 2, 50, 400, stamp), 2);
        assert_eq!(lane, vec![300, 400]);
        // Nothing above the floor left, however idle.
        assert_eq!(reap_lane(&mut lane, 2, 50, 100_000, stamp), 0);
        assert_eq!(lane, vec![300, 400]);
        // Floor 0 means "shed the whole lane once idle" — the knob an
        // aggressively-packed server can set; the walk still stops on the
        // first in-window entry.
        assert_eq!(reap_lane(&mut lane, 0, 50, 400, stamp), 1);
        assert_eq!(lane, vec![400]);
    }

    #[test]
    fn reap_lane_does_not_skip_ahead_past_a_fresh_entry() {
        // The walk is strictly front-to-back and stops dead: a lane whose head
        // is still inside the window is left alone even when older entries sit
        // behind it. Reaping by age instead would need a sort per sweep for no
        // benefit — with LIFO checkout the front IS the least-recently-used end
        // in every case that matters, and the slack is the hysteresis.
        let mut lane: Vec<u64> = vec![200, 900, 100];
        assert_eq!(reap_lane(&mut lane, 0, 150, 1000, |t| *t), 1);
        assert_eq!(lane, vec![900, 100]);
        // The tail entry (stamp 100) is the OLDEST in the lane and still
        // stays: one fresh connection ahead of it is enough to say "this view
        // is mid-burst", which is exactly the hysteresis a too-eager TTL
        // would cost in dial + PRAGMA + re-parse on the next op.
        assert_eq!(reap_lane(&mut lane, 2, 150, 5_000, |t| *t), 0);
    }

    #[test]
    fn quoted_schema_wraps_for_the_sql_interpolation() {
        // `schema_for` output is [0-9a-f]-only, but the ctrl lookups interpolate
        // it, so the quoting rule is worth pinning.
        assert_eq!(quoted_schema("9f86d081884c7d65"), "\"9f86d081884c7d65\"");
    }

    #[test]
    fn redact_uri_masks_only_the_password() {
        assert_eq!(
            redact_uri("postgres://grove:s3cr3t@10.0.0.9:5433/grovefs"),
            "postgres://grove:***@10.0.0.9:5433/grovefs"
        );
        assert_eq!(
            redact_uri("postgresql://u:p@h/db?connect_timeout=3"),
            "postgresql://u:***@h/db?connect_timeout=3"
        );
        // A password that itself contains '@': the LAST separator is the real
        // one (RFC 3986), so everything before it is userinfo.
        assert_eq!(
            redact_uri("postgres://u:p@ss@h/db"),
            "postgres://u:***@h/db"
        );
        // Nothing to mask stays byte-identical: a `file:` registry path is not
        // a secret, and host/port/dbname must survive so the line still names
        // the instance it came from.
        assert_eq!(
            redact_uri("file:/data/fdb/instances.conf"),
            "file:/data/fdb/instances.conf"
        );
        assert_eq!(redact_uri("postgres://h/db"), "postgres://h/db");
        assert_eq!(redact_uri("postgres://u@h/db"), "postgres://u@h/db");
        // A '@' inside a query parameter is not a credential separator.
        assert_eq!(
            redact_uri("postgres://h/db?options=-c%20a@b"),
            "postgres://h/db?options=-c%20a@b"
        );
    }

    /// The console's instance snapshot: names, control flag and — the point of
    /// the `store.info` field — the FULL URI, password included. Redaction is
    /// for logs and refusals, not for the Super-only deployment page.
    #[test]
    fn instance_report_keeps_credentials_and_orders_the_book() {
        let dir =
            std::env::temp_dir().join(format!("grovefs-instance-report-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("instances.conf");
        std::fs::write(
            &path,
            "# the first entry carries the control plane\n\
             main  = postgres://grove:secret-main@127.0.0.1:5432/grovefs\n\
             team1 = postgres://grove:secret-team@127.0.0.1:5432/team1\n",
        )
        .unwrap();
        let spec = format!("file:{}", path.display());
        let report = instance_report(&spec).unwrap();
        assert_eq!(report.instances.len(), 2);
        assert_eq!(report.instances[0].name, "main");
        assert!(report.instances[0].control);
        assert_eq!(
            report.instances[0].uri,
            "postgres://grove:secret-main@127.0.0.1:5432/grovefs"
        );
        assert_eq!(report.instances[1].name, "team1");
        assert!(!report.instances[1].control);
        // No control plane is reachable in this unit test, so placement is
        // reported as unreadable rather than as an empty (healthy) map.
        assert!(report.placement.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A single URI is the identity routing case: one instance, no placement
    /// query, no `placed_views` to report.
    #[test]
    fn instance_report_single_spec_skips_placement() {
        let report = instance_report("postgres://u:p@h/db").expect("a single URI is a valid book");
        assert_eq!(report.instances.len(), 1);
        assert!(report.instances[0].control);
        assert_eq!(report.instances[0].uri, "postgres://u:p@h/db");
        assert_eq!(report.instances[0].placed_views, None);
        assert!(!report.managed);
        assert!(report.placement.is_empty());
        assert!(report.error.is_none());
    }

    /// A registry the process cannot read is an error, not a silent downgrade
    /// to one instance — the message has to name the file.
    #[test]
    fn instance_report_missing_registry_names_the_path() {
        let path = std::env::temp_dir().join("grovefs-no-such-instances.conf");
        let err = instance_report(&format!("file:{}", path.display())).unwrap_err();
        assert!(err.contains("grovefs-no-such-instances.conf"), "{err}");
    }

    /// The WARM connection counts that this project states in TWO places — one
    /// Rust constant, one `NAME = number` claim in the documentation — read from
    /// the code side. `PG_WARM_PER_VIEW` deliberately has no constant of its own:
    /// it is the SUM the docs promise a single active view costs, so raising a
    /// floor moves the arithmetic here and the doc claim there, and the gate
    /// below is what makes the two halves move together.
    ///
    /// `SHARD_POOL_MAX` is the entry this ledger exists for. Its value used to be
    /// held up by a comment plus one measurement, which is not a gate: nothing
    /// turned red when the pool moved, and nothing turned red when the prose
    /// drifted off the number it had been written against.
    fn ledger_truth() -> Vec<(&'static str, usize)> {
        vec![
            ("CONTROL_POOL_SIZE", CONTROL_POOL_SIZE),
            ("SHARD_POOL_MAX", SHARD_POOL_MAX),
            ("READ_POOL_SIZE", READ_POOL_SIZE),
            ("READ_POOL_RETAIN", READ_POOL_RETAIN),
            ("PG_WRITE_POOL_SIZE", PG_WRITE_POOL_SIZE),
            ("PG_READ_POOL_SIZE", PG_READ_POOL_SIZE),
            ("PG_WARM_PER_VIEW", PG_WRITE_POOL_SIZE + PG_READ_POOL_SIZE),
        ]
    }

    /// The documents that restate those numbers. `docs/adr/0006-view-sharding.md`
    /// is in the list because the shard pool's share of the budget is argued
    /// there and nowhere else; the READMEs and the USAGE pair are in it because a
    /// figure an operator copies out of them is a figure they will deploy.
    const LEDGER_DOCS: [&str; 9] = [
        "README.md",
        "README.zh.md",
        "USAGE.md",
        "USAGE.en.md",
        "docs/docs.md",
        "docs/docs.en.md",
        "docs/deploy.md",
        "docs/deploy.en.md",
        "docs/adr/0006-view-sharding.md",
    ];

    /// The number to the right of one `NAME = n`, or `None` when what follows the
    /// name is not a bare count. Two boundary rules live here and both carry
    /// weight: digits with something glued AFTER them are not a count (`SHARD_DB_
    /// TIMEOUT = 2s` is a duration, `= 1.5` a ratio), and a name with something
    /// glued BEFORE it is not this name (`GROVEFS_PG_WRITE_POOL_SIZE = 8` is an
    /// environment variable whose tail happens to spell a constant).
    fn claim_value(rest: &str) -> Option<usize> {
        let rest = rest.trim_start().strip_prefix('=')?.trim_start();
        let end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        if end == 0 {
            return None;
        }
        let tail = rest[end..].chars().next();
        if matches!(tail, Some(c) if c.is_ascii_alphanumeric() || c == '.' || c == '_') {
            return None;
        }
        rest[..end].parse().ok()
    }

    /// Collect `NAME = n` claims for the ledger names out of one document, as
    /// `(name, value, file:line)`. Scanned line by line so the report can name the
    /// sentence to edit, and by explicit name list rather than by any-uppercase-
    /// then-digits pattern because the latter reads `M_CREATE = 1` in an op-code
    /// table as a pool claim.
    fn ledger_claims(text: &str, file: &str, names: &[&str]) -> Vec<(String, usize, String)> {
        let mut found = Vec::new();
        for (n, line) in text.lines().enumerate() {
            for name in names {
                let mut from = 0usize;
                while let Some(rel) = line[from..].find(name) {
                    let start = from + rel;
                    let end = start + name.len();
                    from = end;
                    if start > 0 {
                        let head = line.as_bytes()[start - 1];
                        if head.is_ascii_alphanumeric() || head == b'_' {
                            continue;
                        }
                    }
                    if let Some(value) = claim_value(&line[end..]) {
                        found.push(((*name).to_string(), value, format!("{file}:{}", n + 1)));
                    }
                }
            }
        }
        found
    }

    /// A doc that contradicts the code, PLUS a ledger name the doc no longer
    /// mentions. Silence is a failure on purpose: deleting the sentence is the
    /// cheapest way to pass a check that only ever compares what is written.
    fn ledger_diff(claims: &[(String, usize, String)], truth: &[(&str, usize)]) -> Vec<String> {
        let mut out = Vec::new();
        for (name, value, at) in claims {
            if let Some((_, want)) = truth.iter().find(|(n, _)| *n == name.as_str()) {
                if value != want {
                    out.push(format!("{at}: docs claim {name} = {value}, the code says {want}"));
                }
            }
        }
        for (name, want) in truth {
            if !claims.iter().any(|(c, _, _)| c.as_str() == *name) {
                out.push(format!("{name} is claimed nowhere in the docs (the code says {want})"));
            }
        }
        out
    }

    /// The gate: every WARM count in the docs IS the constant, checked in both
    /// directions. The docs are read from the crate root, the same way
    /// `remote::meta::server_ext::msg_shape_tests` reads its message sources — no
    /// path configuration, so a worktree checkout gates exactly like the main one.
    ///
    /// The first drift it caught was written by the commit that added it: the ADR
    /// paragraph describing the injected failure QUOTED the injected number, and a
    /// quotation is indistinguishable from a claim. So prose about a failure names
    /// the constant and the true value, never the fake figure — and there is no
    /// exemption syntax here on purpose, because "this number is only a quote" is
    /// the same hole as "this number is out of date".
    #[test]
    fn the_pool_counts_claimed_in_the_docs_match_the_constants() {
        let truth = ledger_truth();
        let names: Vec<&str> = truth.iter().map(|(n, _)| *n).collect();
        let mut claims = Vec::new();
        for rel in LEDGER_DOCS {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
            let src = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("read {rel} for the pool ledger: {e}"));
            claims.extend(ledger_claims(&src, rel, &names));
        }
        let offenders = ledger_diff(&claims, &truth);
        assert!(
            offenders.is_empty(),
            "the connection-count ledger drifted (edit the docs, or name the \
             constant you meant to change):\n{}",
            offenders.join("\n")
        );
    }

    /// A reconciliation that cannot fail is a decoration, so the same diff is fed
    /// fabricated documents — one clean, four broken in four DIFFERENT ways — and
    /// must classify every one. Same discipline as `doccheck.sh`, which runs its
    /// own `--selftest` for §2b and §6 because a gate nobody injects into is a
    /// gate nobody knows still works.
    #[test]
    fn the_pool_ledger_gate_fires_on_every_way_a_doc_could_lie() {
        let truth = ledger_truth();
        let names: Vec<&str> = truth.iter().map(|(n, _)| *n).collect();
        let lines: Vec<String> = truth.iter().map(|(n, v)| format!("{n} = {v}")).collect();
        let doc = |rows: &[String]| format!("{}\n", rows.join("\n"));
        let clean = doc(&lines);
        let check = |text: &str| ledger_diff(&ledger_claims(text, "fixture", &names), &truth);

        // 0. the shape that must stay green, and exactly one claim per name.
        assert_eq!(ledger_claims(&clean, "fixture", &names).len(), truth.len());
        assert!(check(&clean).is_empty());

        // 1. a cap raised in the code while the prose keeps the old number.
        let claimed = format!("SHARD_POOL_MAX = {SHARD_POOL_MAX}");
        let raised = clean.replace(&claimed, &format!("SHARD_POOL_MAX = {}", SHARD_POOL_MAX + 1));
        assert_ne!(raised, clean, "the fixture stopped carrying the claim");
        let off = check(&raised);
        assert_eq!(off.len(), 1, "{off:?}");
        let first = &off[0];
        assert!(first.contains("SHARD_POOL_MAX"), "{first}");
        assert!(first.contains("fixture:2"), "{first}");

        // 2. the claim deleted instead of corrected.
        let dropped: Vec<String> = lines
            .iter()
            .filter(|l| !l.starts_with("CONTROL_POOL_SIZE = "))
            .cloned()
            .collect();
        let off = check(&doc(&dropped));
        assert_eq!(off.len(), 1, "{off:?}");
        let first = &off[0];
        assert!(first.contains("claimed nowhere"), "{first}");

        // 3. the claim renamed under an env prefix: the boundary rule means it is
        //    NOT a claim for the constant, so the constant is then unclaimed.
        let renamed = clean.replace("PG_WARM_PER_VIEW = ", "GROVEFS_PG_WARM_PER_VIEW = ");
        assert_eq!(check(&renamed).len(), 1, "{:?}", check(&renamed));

        // 4. a duration wearing a count's clothes must not satisfy a claim, so it
        //    must read as ZERO claims for that name rather than as a wrong number.
        let mut durations = lines.clone();
        let i = durations
            .iter()
            .position(|l| l.starts_with("SHARD_POOL_MAX = "))
            .expect("the fixture carries the shard pool");
        durations[i] = format!("SHARD_POOL_MAX = {SHARD_POOL_MAX}s");
        let claims = ledger_claims(&doc(&durations), "fixture", &names);
        assert!(
            !claims.iter().any(|(n, _, _)| n == "SHARD_POOL_MAX"),
            "{claims:?}"
        );
    }
}

/// The managed registry's file-layer rules — the guards the console's
/// storage page runs on. All pure-filesystem: no database is dialed (the
/// trial connects live in `check_instance_uri`, covered by the PG suite).
#[cfg(test)]
mod registry_tests {
    use super::{
        adopt_inline_spec, is_managed_spec, managed_registry_path, pending_control_note, registry,
        registry_add, registry_remove, registry_update, set_control, CONTROL_PENDING_DIRECTIVE,
    };
    use std::path::{Path, PathBuf};

    /// A throwaway base directory, removed when the test ends.
    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("grovefs-registry-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn seeded(tag: &str) -> PathBuf {
        let d = dir(tag);
        std::fs::write(
            managed_registry_path(&d),
            "# GroveFS-managed\ncontrol = postgres://u:p@127.0.0.1:5432/a\nteam = postgres://u:p@127.0.0.1:5432/b\n",
        )
        .unwrap();
        d
    }

    fn names(path: &Path) -> Vec<String> {
        registry(path)
            .unwrap()
            .0
            .into_iter()
            .map(|(n, _)| n)
            .collect()
    }

    /// A fresh inline spec is adopted: the FIRST instance is named
    /// `control`, later ones keep their positional names so existing
    /// placement rows still resolve after the switch to `file:`.
    #[test]
    fn adopt_names_the_first_instance_control() {
        let d = dir("adopt");
        let spec = "postgres://u@h/db1,postgres://u@h/db2";
        let adopted = adopt_inline_spec(&d, spec).unwrap();
        assert_eq!(
            adopted,
            format!("file:{}", managed_registry_path(&d).display())
        );
        let book = super::expand_store_spec(&adopted).unwrap();
        assert_eq!(book.names(), "control, pg2");
        assert_eq!(book.control().uri, "postgres://u@h/db1");
        // Adoption is idempotent and CONSERVATIVE: once the file exists it
        // is the source of truth (console edits must survive a restart that
        // still passes the old inline flag).
        std::fs::write(managed_registry_path(&d), "solo = postgres://u@h/db9\n").unwrap();
        let again = adopt_inline_spec(&d, spec).unwrap();
        assert_eq!(again, adopted);
        let book = super::expand_store_spec(&again).unwrap();
        assert_eq!(book.names(), "solo");
        // A `file:` spec is returned untouched — adoption never rewrites an
        // registry the operator owns.
        assert_eq!(adopt_inline_spec(&d, &adopted).unwrap(), adopted);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A directive line is skipped by the ROUTER (routing stays on the first
    /// entry until the handover is applied) but read by `registry()` — the
    /// two parsers must disagree in exactly this one way.
    #[test]
    fn directive_lines_parse_for_the_registry_not_the_router() {
        let d = dir("directive");
        let path = managed_registry_path(&d);
        std::fs::write(
            &path,
            format!(
                "control = postgres://u@h/db1\n{CONTROL_PENDING_DIRECTIVE}team\nteam = postgres://u@h/db2\n"
            ),
        )
        .unwrap();
        let book = super::expand_store_spec(&format!("file:{}", path.display())).unwrap();
        assert_eq!(book.control().name, "control");
        assert_eq!(book.instances.len(), 2);
        let (insts, directives) = registry(&path).unwrap();
        assert_eq!(insts.len(), 2);
        assert_eq!(directives, vec!["team".to_string()]);
        assert_eq!(pending_control_note(&d).as_deref(), Some("team"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn managed_spec_recognizes_only_its_own_path() {
        let d = dir("ismgmt");
        let path = managed_registry_path(&d);
        std::fs::write(&path, "a = postgres://u@h/d\n").unwrap();
        assert!(is_managed_spec(&format!("file:{}", path.display()), &d));
        assert!(!is_managed_spec("file:/elsewhere/instances.conf", &d));
        assert!(!is_managed_spec("postgres://u@h/db", &d));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `storage.add` validates the NAME the same way the placement table
    /// must, and never dials a connection for a line it will not write.
    #[test]
    fn registry_add_validates_before_connecting() {
        let d = seeded("add");
        let path = managed_registry_path(&d);
        let err = registry_add(&d, "bad name!", "postgres://u@h/x").unwrap_err();
        assert!(err.contains("1-24 chars"), "{err}");
        let err = registry_add(&d, "control", "postgres://u@h/x").unwrap_err();
        assert!(err.contains("already exists"), "{err}");
        let err = registry_add(&d, "new1", "mysql://u@h/x").unwrap_err();
        assert!(err.contains("not a postgres://"), "{err}");
        // Nothing was written by any refusal.
        assert_eq!(names(&path), vec!["control", "team"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `storage.update` refuses an unchanged URI, refuses to re-point the
    /// control plane (that is a handover, not an edit), and a rename is not
    /// this verb's job (placement rows key on the name).
    #[test]
    fn registry_update_rejects_noop() {
        let d = seeded("upd");
        let err = registry_update(&d, "team", "postgres://u:p@127.0.0.1:5432/b").unwrap_err();
        assert!(err.contains("already uses this URI"), "{err}");
        let err = registry_update(&d, "ghost", "postgres://u@h/x").unwrap_err();
        assert!(err.contains("not in the registry"), "{err}");
        // The control plane (FIRST entry) URI is not editable in place — the
        // guard fires before any connection is dialed, so it holds offline.
        let err = registry_update(&d, "control", "postgres://u@h/other").unwrap_err();
        assert!(err.contains("control plane"), "{err}");
        assert!(err.contains("storage.set_control"), "{err}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `storage.set_control` stages a handover as a directive and refuses
    /// the no-ops; the instance list keeps its order until a restart
    /// applies the migration.
    #[test]
    fn set_control_stages_a_directive_without_reordering() {
        let d = seeded("setctl");
        let err = set_control(&d, "control").unwrap_err();
        assert!(err.contains("already carries the control plane"), "{err}");
        let err = set_control(&d, "ghost").unwrap_err();
        assert!(err.contains("not in the registry"), "{err}");
        // A real target needs a reachable source (the FK guard) — this box
        // has no listening PG, so staging refuses HERE rather than half-
        // staging a directive startup cannot apply.
        let _ = std::fs::remove_dir_all(&d);
        let d = dir("setctl-offline");
        let path2 = managed_registry_path(&d);
        std::fs::write(
            &path2,
            "control = postgres://u:pw@127.0.0.1:1/a\nteam = postgres://u:pw@127.0.0.1:1/b\n",
        )
        .unwrap();
        let err = set_control(&d, "team").unwrap_err();
        assert!(
            err.contains("cannot reach the current control plane"),
            "{err}"
        );
        // And a staged directive refuses to double-stage — the guard runs
        // BEFORE any connection is dialed, so it fires even offline.
        std::fs::write(
            &path2,
            format!(
                "control = postgres://u:pw@127.0.0.1:1/a\n{CONTROL_PENDING_DIRECTIVE}team\nteam = postgres://u:pw@127.0.0.1:1/b\n"
            ),
        )
        .unwrap();
        let err = set_control(&d, "team").unwrap_err();
        assert!(err.contains("already staged"), "{err}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `storage.remove` runs its guards against the LIVE placement ledger,
    /// so without a control plane to read it the removal is REFUSED (missing
    /// evidence refuses, never passes) and the registry stands unchanged.
    #[test]
    fn registry_remove_refuses_when_placement_is_unreadable() {
        let d = seeded("rm");
        let path = managed_registry_path(&d);
        let spec = format!("file:{}", path.display());
        let err = registry_remove(&spec, &d, "team").unwrap_err();
        assert!(err.contains("placement ledger"), "{err}");
        assert_eq!(names(&path), vec!["control", "team"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The atomic rewrite keeps directives ahead of instances, so a crash
    /// mid-write can never leave a registry whose pending handover was
    /// silently dropped.
    #[test]
    fn write_registry_keeps_directives_and_order() {
        let d = dir("write");
        let path = managed_registry_path(&d);
        super::write_registry(
            &path,
            &["backup".to_string()],
            &[
                ("main".into(), "postgres://u@h/a".into()),
                ("backup".into(), "postgres://u@h/b".into()),
            ],
        )
        .unwrap();
        let (insts, directives) = registry(&path).unwrap();
        assert_eq!(directives, vec!["backup".to_string()]);
        assert_eq!(
            insts,
            vec![
                ("main".to_string(), "postgres://u@h/a".to_string()),
                ("backup".to_string(), "postgres://u@h/b".to_string()),
            ]
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
