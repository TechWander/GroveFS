//! API-key authentication and a call-audit log for the MCP governance server
//! and for `meta-server`/`data-server` mount admission.
//!
//! The `grovefs mcp` server is a control-plane entrance onto view governance. By
//! default it trusts whoever can spawn the process (the same OS-level boundary
//! as a local `mount`). That is fine for a single operator on one machine, but
//! an agent runtime often fronts the server to MANY distinct callers, each of
//! whom should be (a) authenticated by a revocable credential and (b) audited.
//! This module adds exactly that, WITHOUT changing the default (auth stays
//! opt-in via `grovefs mcp --require-api-key`, so the plain server and every
//! existing suite behave identically).
//!
//! The same credential store also gates the MOUNT plane: a `meta-server` or
//! `data-server` started with `--require-api-key` admits only connections that
//! present a live key whose [`Scope`] fits the plane, so mount access becomes
//! per-caller (mintable, revocable, attributable) instead of one static
//! cluster-wide `--token` baked into the server's command line. Revocation
//! reaches ESTABLISHED connections too: both servers re-verify the key behind a
//! live session at most once per second and then refuse it (see
//! [`ApiKeyStore::is_live`]).
//!
//! Design:
//! - **Authentication reads a digest; recovery reads a wrapped copy.**
//!   `grovefs apikey create` mints a random secret, persists
//!   `SHA-256(secret)` (the only thing the handshake ever consults) plus, since
//!   the recoverable-copy change, `secret_enc` — the full `<id>:<secret>` under
//!   [`crate::secretbox`], which is what [`ApiKeyStore::reveal`] opens so a lost
//!   credential no longer forces a rotate. The `id` half is only a lookup index
//!   (not a secret); the `secret` half is the bearer capability.
//! - **A leaked credential table is still not a leaked cluster.** Opening a
//!   wrapped copy needs the store's wrapping material as well as the row, so a
//!   `pg_dump`, a replica or a database backup pasted into a ticket hands out no
//!   usable credential. Losing that material costs recovery, never
//!   authentication; recovery itself goes through one named path
//!   ([`ApiKeyStore::reveal`], reached by `apikey secret` and the `apikey.secret`
//!   control op, owner-or-superuser gated, and written to the server's audit
//!   trail when a server is the one answering).
//! - **Authentication is per-session.** The stdio transport has no header
//!   channel, so the caller presents its key in the `initialize` params
//!   (`{"apiKey": "<id>:<secret>"}`); an operator may also pre-authenticate a
//!   whole server by exporting `GROVEFS_MCP_API_KEY` (for clients that cannot
//!   customize the handshake). `initialize`/`ping` stay open; `tools/list` and
//!   `tools/call` are refused until a key authenticates.
//! - **Every tool call is appended to `mcp_calls`** (timestamp, key id/label,
//!   tool, success, a compact detail) — attribution and a replayable audit trail,
//!   queryable with `grovefs apikey calls`.
//!
//! Storage FOLLOWS the metadata backend — one system of record, never two:
//! - under SQLite (the default) keys live in one local file,
//!   `<base>/meta/_control/api_keys.db`;
//! - under PostgreSQL (`--meta-store postgres://…`) the SAME two tables live in the
//!   shared `grovefs_control` schema ([`crate::control`]) — a key minted or
//!   revoked against the URI is authoritative for every meta-server, MCP
//!   server and CLI pointing at it, with no per-node file to colocate.
//!
//! The backend is picked once at open time ([`ApiKeyStore::open`] for the
//! local file, [`ApiKeyStore::open_pg`] for a PG URI;
//! [`ApiKeyStore::open_for`] routes like the view backend). Both
//! expose identical columns, semantics and refusal strings.
//! Mount gating reuses one store per metadata root (or per URI); a
//! `data-server` on a node without the control plane sets `--meta-dir
//! <base>` (see the CLI help).
//!
//! Honest boundary: a key answers WHO may connect and — via its optional
//! `view` binding — WHICH single tree they may open (`None` = any view, a
//! system-level key). A key's `ro` flag is enforced server-side: the meta- and
//! data-servers refuse every write-intent op from a read-only key, so "read-
//! only" no longer depends on the client honouring `mount -o ro`. The flag is
//! not frozen at mint — `apikey set-ro` flips it in place, and the live-session
//! re-check ([`ApiKeyStore::live_state`]) reads the CURRENT row each
//! [`KEY_RECHECK`] window, so the write verdict hot-swaps on an established
//! mount (the kernel-side `-o ro` an `--ro` handshake nudged an honest client
//! into still needs a remount to lift, but the authoritative server gate
//! refuses or admits the op either way). Both access
//! axes — WHICH single tree a key may open (`view` binding) and whether it may
//! write at all (`ro`) — live in the credential itself; the self-reported uid
//! stays advisory, and the key is the real gate against a malicious peer. What
//! a database copy gives an attacker is digests and wrapped blobs, not
//! credentials — see the two bullets above for what that costs and what it does
//! not cover.

use rusqlite::{params, Connection};
use std::path::Path;

use crate::control::PgPool;

/// A successfully authenticated key's identity (never the secret or hash).
///
/// Beyond *who* connected, a mount key can now carry *which* view it is bound
/// to and whether it is read-only — both encoded directly in the credential.
/// `view: None` means "any view" (a
/// system-level key); `Some(v)` locks the key to that one physical view. `ro`
/// marks a key read-only: the server refuses every write-intent op from it, so
/// "read-only" is enforced server-side rather than by asking the client to mount
/// `ro`.
#[derive(Debug, Clone)]
pub struct AuthedKey {
    pub id: String,
    /// The ACCOUNT this credential belongs to (human-chosen, e.g. a person or
    /// a team). `None` for keys minted before accounts existed — such rows keep
    /// authenticating and are attributed by `label` alone.
    pub owner: Option<String>,
    pub label: String,
    pub view: Option<String>,
    pub ro: bool,
}

impl AuthedKey {
    /// Does this key's view binding admit `view`? An unbound key (`view: None`,
    /// a system-level credential) admits any view; a bound key only its own.
    pub fn binds_to(&self, view: &str) -> bool {
        self.view.as_deref().is_none_or(|v| v == view)
    }
}

/// The live-session re-check verdict for one authenticated id: still
/// admitted, plus the key's CURRENT `ro` flag — so `apikey set-ro` reaches an
/// established mount within the re-check window instead of only the next
/// handshake.
#[derive(Debug, Clone, Copy)]
pub struct LiveState {
    pub live: bool,
    pub ro: bool,
}

/// Which entrance(s) a key may open. Stored as a lowercase string.
///
/// `Any` is the default and what every pre-existing row carries, so minting
/// mount-gated credentials never invalidates an MCP deployment (and vice
/// versa). Narrowing is opt-in: `--for mount` hands a client a key that cannot
/// touch the governance API, `--for mcp` the opposite — least privilege for
/// agents that should only reshape views, or mounts that should only read data.
///
/// `Admin` is the governance entrance of a `meta-server --control-listen`: it
/// lets an operator on ANY machine drive view/key/ledger changes with a
/// revocable account credential instead of a database password baked into a
/// URI, while the server process stays the only holder of the backend
/// connection. It is deliberately NOT implied by `Any` (see [`Scope::admits`]):
/// otherwise every pre-existing `--for any` credential would silently become a
/// cluster administrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Any,
    Mcp,
    Mount,
    Admin,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Any => "any",
            Scope::Mcp => "mcp",
            Scope::Mount => "mount",
            Scope::Admin => "admin",
        }
    }

    /// Parse a user-supplied scope (`--for <SCOPE>`); unknown words are an
    /// error so a typo cannot silently widen a credential.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "any" => Ok(Scope::Any),
            "mcp" => Ok(Scope::Mcp),
            "mount" => Ok(Scope::Mount),
            "admin" => Ok(Scope::Admin),
            other => Err(format!(
                "unknown api key scope '{other}' (expected any|mcp|mount|admin)"
            )),
        }
    }

    /// Does a key stored with `self` qualify for an entrance wanting `want`?
    ///
    /// Explicit table, on purpose: `Any` covers the two per-caller entrances it
    /// has always covered (mount + MCP) and STOPS there, so adding `Admin`
    /// cannot widen an existing credential. `Admin` is a superset — an
    /// administrator may of course mount and use MCP — while every narrower
    /// scope only admits its own entrance.
    pub fn admits(self, want: Scope) -> bool {
        match (self, want) {
            (Scope::Any, Scope::Mount | Scope::Mcp) => true,
            (Scope::Admin, _) => true,
            (own, want) => own == want,
        }
    }
}

/// Operator-facing metadata about one stored key (no secret material).
#[derive(Debug, Clone)]
pub struct KeyInfo {
    pub id: String,
    /// Account the credential belongs to (`None` on pre-account rows).
    pub owner: Option<String>,
    pub label: String,
    pub scope: String,
    pub view: Option<String>,
    pub ro: bool,
    pub created_at: String,
    pub last_used_at: Option<String>,
    pub revoked_at: Option<String>,
    /// Free-text remark the operator attaches to a key (`apikey update
    /// --note`) — the field that makes a 200-row registry greppable.
    pub note: Option<String>,
    /// RFC 3339 deadline, `None` = never expires.
    pub expires_at: Option<String>,
    /// The SERVER's verdict on `expires_at` (the same comparison the auth path
    /// makes), so no client re-implements it and `list` cannot disagree with
    /// what actually authenticates.
    pub expired: bool,
    /// Account that MINTED the key — deliberately distinct from `owner`, who
    /// the key belongs to. An admin minting for a colleague is the common case.
    pub created_by: Option<String>,
    /// Masked fingerprint of the secret (`a1b2…c3d4`): enough to recognise one
    /// credential in a list, far too little to be a credential. See
    /// [`secret_hint`] for what is actually revealed.
    pub secret_hint: Option<String>,
    /// Does the row keep a recoverable copy of the credential? A flag, never the
    /// secret: it exists so a console can offer Reveal on the rows that can
    /// answer it and say why on the ones that cannot ([`ApiKeyStore::reveal`]).
    /// False for every row minted before the wrapped copy existed.
    pub secret_available: bool,
}

/// One recorded MCP tool invocation.
#[derive(Debug, Clone)]
pub struct CallLog {
    pub ts: String,
    pub key_id: Option<String>,
    pub key_label: Option<String>,
    pub method: String,
    pub tool: String,
    pub ok: bool,
    pub detail: String,
}

/// What one credential's stored copy can say (`apikey secret`,
/// `apikey.secret`). Four answers because the operator's next action differs for
/// each: hand the credential over, rotate it, fix the wrapping material on THIS
/// node, or stop trusting the row. Collapsing them into one refusal string is
/// how a support thread ends with someone rotating a key that was fine all
/// along.
#[derive(Debug, Clone)]
pub enum StoredSecret {
    /// The full `<id>:<secret>`, verified against the row's live digest.
    Recoverable(String),
    /// Nothing was kept: the row predates the wrapped copy, or this store had no
    /// material when the key was minted. Rotate gets a recoverable secret for
    /// the same id.
    NeverStored,
    /// A copy is in the row but THIS process cannot open it — no material, or a
    /// different node's. The text names where it looked.
    Unopenable(String),
    /// The copy opens, but its secret no longer matches the row's digest: the
    /// wrapped value and the live credential diverged (a restore from an older
    /// backup, a store-key swap). What is in the row authenticates nothing, so
    /// handing it out would be a worse answer than refusing.
    Stale,
}

impl StoredSecret {
    /// The credential, when that is the answer. A method rather than a field, so
    /// a caller cannot read a string out of a row that refused it.
    pub fn recoverable(&self) -> Option<&str> {
        match self {
            StoredSecret::Recoverable(key) => Some(key),
            _ => None,
        }
    }

    /// The sentence for the three no-answers, written ONCE: the control plane,
    /// the CLI's remote arm and the CLI's local arm all have to say it, and a
    /// refusal that reads differently per entrance is a refusal the operator has
    /// to shop between.
    pub fn refusal(&self) -> Option<&str> {
        match self {
            StoredSecret::Recoverable(_) => None,
            StoredSecret::NeverStored => Some(
                "this store kept no copy of the credential: it predates the recoverable copy, or \
                 was minted while the store had no wrapping material. Rotate mints a secret that \
                 later reads can recover.",
            ),
            StoredSecret::Unopenable(why) => Some(why),
            StoredSecret::Stale => Some(
                "the stored copy no longer matches this row's digest: it authenticates nothing, so \
                 it is refused rather than printed. Rotate to get a credential both paths agree on.",
            ),
        }
    }
}

fn now_iso() -> String {
    chrono::Local::now().to_rfc3339()
}

/// Lowercase hex SHA-256 of a string (the at-rest key credential digest).
fn sha256_hex(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    let out = h.finalize();
    let mut buf = [0u8; 32];
    buf.copy_from_slice(&out[..]);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// 32 hex chars (128 bits nominal, 122 of them random — the v4 version/variant
/// bits are fixed) of secret from one v4 UUID (already a dependency). 122 bits
/// is comfortably past the 112-bit bar NIST asks of a symmetric credential: an
/// attacker who steals the store still faces 2^122 SHA-256 preimages, which is
/// as unreachable as 2^256 was, and the online path cannot be brute-forced at
/// any rate. The shorter half the operator actually pastes is the point.
fn gen_secret() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// The masked fingerprint stored beside the digest: FOUR hex chars from the
/// front of the secret and four from the back, joined by an ellipsis
/// (`a1b2…c3d4`). This is what the console's key list displays, so an operator
/// can recognise a credential without a table of live secrets — the reversible
/// copy, when the store has wrapping material, sits in its own column and is
/// opened only by [`ApiKeyStore::reveal`], under an access rule and into the
/// audit trail. What the hint gives away is 32 of the secret's 122 random bits
/// — an attacker who already stole the database still faces 2^90 work per key,
/// which is the same answer as facing 2^122: none. Revealing a CONTIGUOUS run
/// would be worse (a prefix is what typo-brute-forcing and grep-adjacency
/// exploit), hence the two short halves.
fn secret_hint(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() < 12 {
        return String::new();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}\u{2026}{tail}")
}

/// How long a remark may be. A registry field, not a document: past this the
/// column stops being scannable and starts being a place to hide payloads, so
/// the store refuses it at the door instead of truncating silently.
pub const NOTE_MAX: usize = 500;

fn check_note(note: Option<&str>) -> Result<(), String> {
    match note {
        Some(t) if t.chars().count() > NOTE_MAX => Err(format!(
            "that note is {} characters — the limit is {NOTE_MAX}, which is already more than a remark needs",
            t.chars().count()
        )),
        _ => Ok(()),
    }
}

/// Turn a TTL spelling (`30m`, `24h`, `7d`, `365d`, `never`, or empty) into the
/// instant it expires at, written in the store's own clock as the same RFC 3339
/// shape [`now_iso`] stamps everywhere else — an operator reading a row sees
/// local wall time, while [`expiry_passed`] compares the parsed instants, so the
/// display format costs nothing in correctness. `None` means "never expires"
/// and is stored as NULL.
/// The count-and-unit parser behind both duration spellings an operator types:
/// a key's deadline (`expires_from_ttl` below, measured FORWARD from now) and
/// an audit retention window (`cutoff_from_age`, measured BACKWARD from now).
/// `None` means "never". The refusal text keeps saying `bad ttl` verbatim —
/// README/USAGE/docs.html quote it character for character as CLI output.
pub fn duration_secs(ttl: &str) -> Result<Option<i64>, String> {
    let t = ttl.trim().to_lowercase();
    if t.is_empty() || t == "never" || t == "none" || t == "0" {
        return Ok(None);
    }
    // Peel the unit off the LAST CHARACTER OF THE STRING, not off byte `len - 1`:
    // a multi-byte tail (`30秒`, or a stray full-width digit) makes `split_at(len
    // - 1)` land inside a code point and panic the whole CLI. Refusing with the
    // same wording as any other bad unit is the correct answer there.
    let Some((cut, _)) = t.char_indices().next_back() else {
        return Ok(None); // unreachable: the empty spellings are handled above
    };
    let (digits, unit) = t.split_at(cut);
    let n: i64 = digits.parse().map_err(|_| {
        format!("bad ttl '{ttl}': expected a count and a unit, like 45m, 24h or 7d")
    })?;
    if n <= 0 {
        return Err(format!(
            "bad ttl '{ttl}': the count must be positive (or `never`)"
        ));
    }
    // Checked: `n * 86400` on an operator typo (`9999999999999d`) must not wrap
    // into a small or negative deadline that then gets stored as truth. Release
    // builds wrap silently, so a key minted "forever" would expire immediately —
    // or, worse, expire at some unrelated future instant nobody asked for.
    let secs = match unit {
        "s" => Some(n),
        "m" => n.checked_mul(60),
        "h" => n.checked_mul(3_600),
        "d" => n.checked_mul(86_400),
        other => {
            return Err(format!(
                "bad ttl '{ttl}': unit '{other}' is unknown — use s(econds), m(inutes), h(ours) or d(ays), or `never`"
            ))
        }
    }
    .ok_or_else(|| {
        format!("bad ttl '{ttl}': {digits}{unit} is larger than any deadline can hold")
    })?;
    Ok(Some(secs))
}

/// Turn a TTL spelling (`30m`, `24h`, `7d`, `365d`, `never`, or empty) into the
/// instant it expires at, written in the store's own clock as the same RFC 3339
/// shape [`now_iso`] stamps everywhere else — an operator reading a row sees
/// local wall time, while [`expiry_passed`] compares the parsed instants, so the
/// display format costs nothing in correctness. `None` means "never expires"
/// and is stored as NULL.
pub fn expires_from_ttl(ttl: &str) -> Result<Option<String>, String> {
    let Some(secs) = duration_secs(ttl)? else {
        return Ok(None);
    };
    let when = chrono::Local::now()
        + chrono::Duration::try_seconds(secs).ok_or_else(|| format!("ttl '{ttl}' overflows"))?;
    Ok(Some(when.to_rfc3339()))
}

/// The stamp `ago` back from now — the boundary an audit retention window
/// keeps everything on or after. Same `to_rfc3339` shape [`log_call`] writes,
/// which is what makes comparing them as TEXT meaningful; the deadline side of
/// the store has relied on that ordering convention throughout.
///
/// [`log_call`]: Self::log_call
pub fn cutoff_from_age(ago: &str) -> Result<String, String> {
    let Some(secs) = duration_secs(ago)? else {
        return Err(format!(
            "bad retention '{ago}': audit rows need a real window like 90d, 24h or 365d (`never` would keep everything)"
        ));
    };
    let when = chrono::Local::now()
        - chrono::Duration::try_seconds(secs)
            .ok_or_else(|| format!("retention '{ago}' overflows"))?;
    Ok(when.to_rfc3339())
}

/// One row reader shared by both backends' map closures (column access lives
/// in the per-backend `query`, this normalizes the error plumbing).
fn cell<T>(row: &rusqlite::Row, i: usize) -> Result<Option<T>, rusqlite::Error>
where
    Option<T>: rusqlite::types::FromSql,
{
    row.get::<_, Option<T>>(i)
}

/// The per-base API-key + call-log store: one local SQLite file under the
/// SQLite backend, the shared `grovefs_control` tables under PostgreSQL.
pub struct ApiKeyStore {
    backend: Backend,
    /// The material `secret_enc` is wrapped under ([`load_wrap`]). Held on the
    /// store rather than re-read per call, so minting a row and revealing it
    /// cannot disagree about which key was in force.
    wrap: WrapMaterial,
}

/// The two backend spellings of the same key/audit schema. SQLite keeps the
/// `rowid`; PG gets a serial identity so `ORDER BY <identity> DESC`
/// matches the file's `rowid DESC` audit ordering.
const KEYS_DDL_SQLITE: &str = "CREATE TABLE IF NOT EXISTS api_keys (
                 id          TEXT PRIMARY KEY,
                 label       TEXT NOT NULL,
                 secret_hash TEXT NOT NULL,
                 created_at  TEXT NOT NULL,
                 last_used_at TEXT,
                 revoked_at  TEXT,
                 scope       TEXT NOT NULL DEFAULT 'any',
                 view        TEXT,
                 ro          INTEGER NOT NULL DEFAULT 0,
                 owner       TEXT,
                 note        TEXT,
                 expires_at  TEXT,
                 created_by  TEXT,
                 secret_hint TEXT,
                 secret_enc  TEXT
             );";
const CALLS_DDL_SQLITE: &str = "CREATE TABLE IF NOT EXISTS mcp_calls (
                 ts        TEXT NOT NULL,
                 key_id    TEXT,
                 key_label TEXT,
                 method    TEXT NOT NULL,
                 tool      TEXT NOT NULL,
                 ok        INTEGER NOT NULL,
                 detail    TEXT NOT NULL
             );";

const KEYS_DDL_PG: &str = "CREATE TABLE IF NOT EXISTS grovefs_control.api_keys (
    seq          BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    id           TEXT NOT NULL UNIQUE,
    label        TEXT NOT NULL,
    secret_hash  TEXT NOT NULL,
    created_at   TEXT NOT NULL,
    last_used_at TEXT,
    revoked_at   TEXT,
    scope        TEXT NOT NULL DEFAULT 'any',
    view_name    TEXT,
    ro           BOOLEAN NOT NULL DEFAULT false,
    owner        TEXT,
    note         TEXT,
    expires_at   TEXT,
    created_by   TEXT,
    secret_hint  TEXT,
    secret_enc   TEXT
)";
/// Column additions for stores minted before those columns existed. NOT a table
/// upgrade (nothing is rewritten, no row is touched): they only make the extra
/// columns visible, so the single SELECT/INSERT spelling works against an old
/// file or schema. `(column, SQLite ALTER, PG ALTER)` in application order; the
/// SQLite arm needs the `table_info` probe because SQLite has no
/// `ADD COLUMN IF NOT EXISTS`, while PG's is idempotent on its own.
const KEY_MIGRATIONS: &[(&str, &str, &str)] = &[
    (
        "owner",
        "ALTER TABLE api_keys ADD COLUMN owner TEXT",
        "ALTER TABLE grovefs_control.api_keys ADD COLUMN IF NOT EXISTS owner TEXT",
    ),
    (
        "note",
        "ALTER TABLE api_keys ADD COLUMN note TEXT",
        "ALTER TABLE grovefs_control.api_keys ADD COLUMN IF NOT EXISTS note TEXT",
    ),
    (
        "expires_at",
        "ALTER TABLE api_keys ADD COLUMN expires_at TEXT",
        "ALTER TABLE grovefs_control.api_keys ADD COLUMN IF NOT EXISTS expires_at TEXT",
    ),
    (
        "created_by",
        "ALTER TABLE api_keys ADD COLUMN created_by TEXT",
        "ALTER TABLE grovefs_control.api_keys ADD COLUMN IF NOT EXISTS created_by TEXT",
    ),
    (
        "secret_hint",
        "ALTER TABLE api_keys ADD COLUMN secret_hint TEXT",
        "ALTER TABLE grovefs_control.api_keys ADD COLUMN IF NOT EXISTS secret_hint TEXT",
    ),
    (
        "secret_enc",
        "ALTER TABLE api_keys ADD COLUMN secret_enc TEXT",
        "ALTER TABLE grovefs_control.api_keys ADD COLUMN IF NOT EXISTS secret_enc TEXT",
    ),
];
const CALLS_DDL_PG: &str = "CREATE TABLE IF NOT EXISTS grovefs_control.mcp_calls (
    seq       BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    ts        TEXT NOT NULL,
    key_id    TEXT,
    key_label TEXT,
    method    TEXT NOT NULL,
    tool      TEXT NOT NULL,
    ok        BOOLEAN NOT NULL,
    detail    TEXT NOT NULL
)";

/// The retention sweep runs `DELETE … WHERE ts < cutoff` on a timer; without
/// this index every pass is a full scan of the audit table. Kept beside the
/// DDL so an existing store gets it the next time it opens.
const CALLS_TS_INDEX_SQLITE: &str = "CREATE INDEX IF NOT EXISTS mcp_calls_ts ON mcp_calls(ts)";
const CALLS_TS_INDEX_PG: &str =
    "CREATE INDEX IF NOT EXISTS mcp_calls_ts ON grovefs_control.mcp_calls(ts)";

/// Where this credential store physically lives.
enum Backend {
    Sqlite(parking_lot::Mutex<Connection>),
    /// The process-wide control-plane pool (see [`crate::control::shared`]):
    /// an `Arc` because the definitions, credential and web-account stores all
    /// hand their DDL and traffic through ONE set of sessions per database.
    Pg(std::sync::Arc<PgPool>),
}

/// Environment override for the wrapping material: 64 hex characters, read once
/// per process. The escape hatch for a deployment that would rather keep the
/// material off the data directory than next to the table it protects.
const STORE_KEY_ENV: &str = "GROVEFS_STORE_KEY";

/// The file the LOCAL store's wrapping material lives in when the env does not
/// set it: `<base>/meta/_control/store.key`, in the same slot as `api_keys.db`
/// whose rows it wraps (and, like that db, cold-copied with the control plane).
/// This path belongs to the backend that OWNS `<base>` — SQLite, and a treedb
/// deployment's beside-meta-server local store. PostgreSQL NEVER consults it:
/// a shared `api_keys` table has no per-node home for such a file, so a node
/// reading its own `--meta-dir` copy is exactly how a deployment drifts into
/// rows nobody can open. PG is env-only (see [`WrapMode`]).
const STORE_KEY_FILE: &str = crate::meta::STORE_KEY_FILE;

/// The store's wrapping material, resolved once at open. Two states rather than
/// an `Option`, because the refusals it produces have to name themselves: "this
/// store never had material" and "your `GROVEFS_STORE_KEY` is 61 characters" are
/// different things to fix, and an operator handed the first for the second
/// wastes the afternoon.
enum WrapMaterial {
    Ready {
        key: [u8; crate::secretbox::KEY_BYTES],
        source: String,
    },
    Absent(String),
}

impl WrapMaterial {
    /// Where the material came from (or why there is none), for a refusal that
    /// an operator can act on without reading this file first.
    fn source(&self) -> String {
        match self {
            WrapMaterial::Ready { source, .. } => source.clone(),
            WrapMaterial::Absent(why) => why.clone(),
        }
    }
}

/// Which backend's directory, if any, may hold this process's wrapping
/// material. The two backends are kept fully independent: a LOCAL store
/// (SQLite, or a treedb deployment's local control plane) keeps its material in
/// the `<base>` tree it owns, cold-copying key and table together. A SHARED
/// PostgreSQL table has NO per-node file at all — its material is the
/// deployment-wide `GROVEFS_STORE_KEY` env and nothing else, so a PG process
/// neither reads nor writes a `<meta-dir>` path (backend isolation).
enum WrapMode {
    Local,
    /// PostgreSQL: env-only material; the local `store.key` slot is never
    /// consulted or created, because a shared table has no per-node home for it.
    SharedTable,
}

/// Resolve the wrapping material: [`STORE_KEY_ENV`] first (backend-neutral). If
/// the env is unset, the backend decides and the two never share a path:
/// [`WrapMode::Local`] falls back to `<base>/meta/`[`STORE_KEY_FILE`] beside
/// `api_keys.db`, minting it `0600` if absent; [`WrapMode::SharedTable`]
/// (PostgreSQL) reads NOTHING from the filesystem and stays `Absent` — a shared
/// table has no per-node home for a key, so the env is its only source.
///
/// A store without material mints show-once keys, exactly as it did before the
/// `secret_enc` column: `Absent` is a degraded mode and never a reason to write
/// a plaintext. It is not a reason to fail the open either — the digest path
/// authenticates without any of this, and refusing to start a meta-server
/// because a recovery-only key is unwritable would take live mounts down with
/// it. The cost is stated where it is paid: [`ApiKeyStore::reveal`] says so.
fn load_wrap(base: &Path, mode: WrapMode) -> WrapMaterial {
    if let Some(raw) = std::env::var_os(STORE_KEY_ENV) {
        let raw = raw.to_string_lossy();
        return match crate::secretbox::key_from_hex(&raw) {
            Some(key) => WrapMaterial::Ready {
                key,
                source: format!("environment {STORE_KEY_ENV}"),
            },
            None => WrapMaterial::Absent(format!(
                "{STORE_KEY_ENV} is set but is not {} hex characters — refusing to wrap \
                 anything under a key that is not what it declares",
                crate::secretbox::KEY_BYTES * 2
            )),
        };
    }
    // No env. A PostgreSQL run touches NO SQLite-layout path — this is the
    // whole point of keeping the backends independent, and it is what stops a
    // node aimed at a leftover `--meta-dir /data/fdb/sqlite/...` from ever
    // reading (or minting) a `store.key` the shared table was not wrapped under.
    // PG's material is the deployment-wide env and nothing else; an unset env is
    // a show-once store, never a read of a path PG does not own.
    if let WrapMode::SharedTable = mode {
        return WrapMaterial::Absent(format!(
            "{STORE_KEY_ENV} is not set. A PostgreSQL control plane wraps secrets ONLY under \
             the deployment-wide material exported as {STORE_KEY_ENV} — by design there is no \
             per-node store.key under PG, so every meta-server and CLI arm sharing one \
             `api_keys` table agrees on the material. Keys still authenticate by digest; \
             `apikey secret`/reveal and `rotate` re-wrap need that env set identically on \
             every process. If this deployment once kept material in a file, export its \
             {} hex contents as {STORE_KEY_ENV} rather than pointing PG back at a local path.",
            crate::secretbox::KEY_BYTES * 2
        ));
    }
    // LOCAL: the file beside api_keys.db, in the directory this backend owns.
    // Key and table cold-copy together, so a private mint can never disagree
    // with the rows it will meet.
    let path = crate::meta::control_dir(base).join(STORE_KEY_FILE);
    if let Ok(existing) = std::fs::read_to_string(&path) {
        return match crate::secretbox::key_from_hex(&existing) {
            Some(key) => WrapMaterial::Ready {
                key,
                source: path.display().to_string(),
            },
            None => WrapMaterial::Absent(format!(
                "{} exists but is not {} hex characters",
                path.display(),
                crate::secretbox::KEY_BYTES * 2
            )),
        };
    }
    match write_store_key(&path) {
        Ok(key) => WrapMaterial::Ready {
            key,
            source: format!("{} (created)", path.display()),
        },
        Err(e) => {
            WrapMaterial::Absent(format!("{} cannot be created or read: {e}", path.display()))
        }
    }
}

/// Mint and persist a `0600` store key — or take the one a concurrent opener
/// just wrote. `create_new` is the lock: two meta-servers starting against the
/// same fresh directory must not each invent a key and then disagree about every
/// row the other wrapped.
fn write_store_key(path: &Path) -> Result<[u8; crate::secretbox::KEY_BYTES], std::io::Error> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let key = crate::secretbox::random_key();
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true).mode(0o600);
    match opts.open(path) {
        Ok(mut f) => {
            f.write_all(crate::secretbox::key_to_hex(&key).as_bytes())?;
            f.write_all(b"\n")?;
            Ok(key)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let raw = std::fs::read_to_string(path)?;
            crate::secretbox::key_from_hex(&raw).ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "the file another process just wrote is not a hex key",
                )
            })
        }
        Err(e) => Err(e),
    }
}

/// One credential row as the VERIFICATION path reads it: the column subset
/// [`ApiKeyStore::authenticate_for`] and [`ApiKeyStore::live_state`] need, in one
/// shape so that "which rows authenticate" is decided in one place instead of
/// once per backend.
struct StoredKey {
    label: String,
    secret_hash: String,
    scope: String,
    revoked_at: Option<String>,
    view: Option<String>,
    ro: bool,
    owner: Option<String>,
    expires_at: Option<String>,
}

/// Milliseconds since the epoch, for the deadline comparison. Instant-based on
/// purpose: `expires_at` is written as a LOCAL RFC 3339 string (so an operator
/// reading the row sees their own wall clock), and comparing those strings
/// lexically would be wrong for two rows minted on either side of a DST shift.
fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Has this row's deadline passed on the store's clock? One place decides it,
/// so the handshake ([`ApiKeyStore::authenticate_for`]), the live-session
/// re-check ([`ApiKeyStore::live_state`]) and what `list` reports cannot
/// disagree about which keys still work. A NULL `expires_at` never expires; a
/// deadline that will NOT parse counts as EXPIRED, since failing open would make
/// a corrupted `expires_at` a way to hand a credential immortality.
fn expiry_passed(expires_at: Option<&str>, now_ms: i64) -> bool {
    let Some(raw) = expires_at else {
        return false;
    };
    match chrono::DateTime::parse_from_rfc3339(raw) {
        Ok(when) => when.timestamp_millis() <= now_ms,
        Err(_) => true,
    }
}

/// One row reader for both backends: fetch column `i` as `Option<String>`.
fn cell_str(row: &postgres::Row, i: usize) -> Option<String> {
    row.get::<_, Option<String>>(i)
}

impl ApiKeyStore {
    /// Open the LOCAL SQLite store at `<base>/meta/_control/api_keys.db` (see
    /// [`ApiKeyStore::open_for`] for backend-routing).
    pub fn open(base: &Path) -> Result<Self, String> {
        let path = crate::meta::control_db_path(base, "api_keys");
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = Connection::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        conn.execute_batch(&format!(
            "PRAGMA busy_timeout=5000;
             PRAGMA journal_mode=WAL;
             {KEYS_DDL_SQLITE}
             {CALLS_DDL_SQLITE}
             {CALLS_TS_INDEX_SQLITE}"
        ))
        .map_err(|e| e.to_string())?;
        // A store from before the bookkeeping columns (`owner`, `note`,
        // `expires_at`, `created_by`, `secret_hint`) lacks them; add each in
        // place, once. Fresh stores get them from the DDL above, so this loop
        // is a no-op there.
        let mut names = conn
            .prepare("PRAGMA table_info(api_keys)")
            .and_then(|mut s| {
                let names = s
                    .query_map([], |r| r.get::<_, String>(1))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(names)
            })
            .map_err(|e| e.to_string())?;
        for (column, sqlite, _) in KEY_MIGRATIONS {
            if !names.iter().any(|n| n == column) {
                conn.execute(sqlite, []).map_err(|e| e.to_string())?;
                names.push((*column).to_string());
            }
        }
        Ok(Self {
            backend: Backend::Sqlite(parking_lot::Mutex::new(conn)),
            wrap: load_wrap(base, WrapMode::Local),
        })
    }

    /// Open the PostgreSQL control-plane store: the same two tables in the
    /// shared `grovefs_control` schema (idempotent DDL, cross-process safe —
    /// see [`crate::control::shared`]). A PG deployment keeps ONE credential/audit
    /// system of record: every meta-server, MCP server and CLI aimed at the
    /// same URI authenticates against the same rows, and a revoke reaches all
    /// of them within the re-check window.
    ///
    /// `base` is this process's metadata root, accepted for signature symmetry
    /// but NEVER read under PG. A shared `api_keys` table has no per-node home
    /// for a local `store.key`, and consulting one node's `--meta-dir` is
    /// precisely how a PG deployment drifts into wrapped rows nobody else can
    /// open (the reported runtime error). PG's wrapping material is the
    /// deployment-wide `GROVEFS_STORE_KEY` env and nothing else — set it
    /// identically on every meta-server and CLI arm sharing the URI. A process
    /// without it runs show-once (keys still authenticate by digest; reveal
    /// says so). Backend isolation: a PG run reads no SQLite-layout path.
    pub fn open_pg(uri: &str, base: &Path) -> Result<Self, String> {
        // PG's ALTERs are idempotent, so the DDL and the migrations go in one
        // ordered batch (see [`crate::control::shared`]). The pool itself is the
        // process's one pool for this control database, shared with the
        // definitions and web-account stores — see the registry's doc.
        let mut ddl: Vec<&str> = vec![KEYS_DDL_PG, CALLS_DDL_PG, CALLS_TS_INDEX_PG];
        ddl.extend(KEY_MIGRATIONS.iter().map(|(_, _, pg)| *pg));
        let pool = crate::control::shared(uri, &ddl)?;
        // `base` is passed only for the signature; under SharedTable
        // [`load_wrap`] resolves the env and never touches it — a PG run reads
        // no SQLite-layout path (see the method's doc).
        Ok(Self {
            backend: Backend::Pg(pool),
            wrap: load_wrap(base, WrapMode::SharedTable),
        })
    }

    /// The store for a metadata-backend selection: a `postgres[ql]://` URI
    /// routes to the PG control schema, anything else (including `None`) to the
    /// local file under `base` — the same routing rule the view definitions
    /// follow ([`crate::mcp::control_store_for`]). A `scheme://` URI neither
    /// backend serves is refused rather than quietly read from a local file.
    pub fn open_for(base: &Path, store_uri: Option<&str>) -> Result<Self, String> {
        match store_uri {
            // `postgres://…` — or a `file:` instance registry listing them
            // ([`crate::pg_store::is_pg_store`]); the pool binds the registry's
            // FIRST entry, where the control schema lives.
            Some(u) if crate::pg_store::is_pg_store(u) => Self::open_pg(u, base),
            // A treedb tree store keeps the control plane (keys included) in
            // the LOCAL SQLite beside its meta-server — the same local file a
            // SQLite deployment reads. Refusing the scheme here would lock a
            // treedb deployment out of its own `--require-api-key` boot.
            #[cfg(feature = "treedb")]
            Some(u) if crate::treedb_store::is_treedb_store(u) => Self::open(base),
            Some(u) if u.contains("://") => Err(format!(
                "`{u}` is not a --meta-store scheme GroveFS supports: credentials live in a local SQLite file or PostgreSQL (`postgres://…`)"
            )),
            _ => Self::open(base),
        }
    }

    /// Read one credential row by id, whichever backend holds it. The
    /// verification rules themselves live in [`Self::authenticate_for`] and
    /// [`Self::live_state`], so they cannot drift per backend.
    fn fetch_key(&self, id: &str) -> Result<Option<StoredKey>, String> {
        let mut rows = self.query2(
            "SELECT label, secret_hash, scope, revoked_at, view, ro, owner, expires_at FROM api_keys WHERE id = ?1",
            params![id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    cell::<String>(r, 3)?,
                    cell::<String>(r, 4)?,
                    r.get::<_, i64>(5)?,
                    cell::<String>(r, 6)?,
                    cell::<String>(r, 7)?,
                ))
            },
            "SELECT label, secret_hash, scope, revoked_at, view_name, ro, owner, expires_at FROM grovefs_control.api_keys WHERE id = $1",
            &[&id],
            |r| {
                (
                    r.get::<_, String>(0),
                    r.get::<_, String>(1),
                    r.get::<_, String>(2),
                    cell_str(r, 3),
                    cell_str(r, 4),
                    r.get::<_, bool>(5) as i64,
                    cell_str(r, 6),
                    cell_str(r, 7),
                )
            },
        )?;
        Ok(rows.pop().map(
            |(label, secret_hash, scope, revoked_at, view, ro, owner, expires_at)| StoredKey {
                label,
                secret_hash,
                scope,
                revoked_at,
                view,
                ro: ro != 0,
                owner,
                expires_at,
            },
        ))
    }

    /// Record that `id` just authenticated. A no-op for an id that vanished
    /// between the read and this stamp (the SQL UPDATE matches no row), which is
    /// the same behaviour a revoke racing an authentication has always had.
    fn stamp_used(&self, id: &str) -> Result<(), String> {
        let ts = now_iso();
        self.exec2(
            "UPDATE api_keys SET last_used_at = ?1 WHERE id = ?2",
            params![ts, id],
            "UPDATE grovefs_control.api_keys SET last_used_at = $1 WHERE id = $2",
            &[&ts, &id],
        )
    }

    /// One parameterized statement, backend-routed: the SQLite and PG spellings
    /// of the same op are passed side by side (identical text where the
    /// dialects agree). Parameters are aligned by position across both lists.
    fn exec2(
        &self,
        sql_s: &str,
        ps: &[&dyn rusqlite::ToSql],
        sql_p: &str,
        pp: &[&(dyn postgres::types::ToSql + Sync)],
    ) -> Result<(), String> {
        match &self.backend {
            Backend::Sqlite(m) => m
                .lock()
                .execute(sql_s, ps)
                .map(|_| ())
                .map_err(|e| e.to_string()),
            Backend::Pg(pool) => pool.execute(sql_p, pp).map(|_| ()),
            // Unreachable by construction: every public verb delegates to the
            // cluster table before it reaches a SQL spelling. Reported instead of
            // `unreachable!()` so a future method that forgot the delegation is a
            // refusal rather than a panic inside a server.
        }
    }

    /// One parameterized SELECT, backend-routed, with per-dialect row mappers.
    fn query2<T, FS, FP>(
        &self,
        sql_s: &str,
        ps: &[&dyn rusqlite::ToSql],
        ms: FS,
        sql_p: &str,
        pp: &[&(dyn postgres::types::ToSql + Sync)],
        mp: FP,
    ) -> Result<Vec<T>, String>
    where
        FS: Fn(&rusqlite::Row) -> Result<T, rusqlite::Error>,
        FP: Fn(&postgres::Row) -> T + Clone,
    {
        match &self.backend {
            Backend::Sqlite(m) => {
                let c = m.lock();
                let mut stmt = c.prepare(sql_s).map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map(ps, ms)
                    .map_err(|e| e.to_string())?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| e.to_string())?;
                Ok(rows)
            }
            Backend::Pg(pool) => pool.query(sql_p, pp, mp),
            // See `exec2`: the public verbs route around this.
        }
    }

    /// Mint a new unrestricted key for `label` (see [`Self::create_for`]).
    pub fn create(&self, label: &str) -> Result<(String, String), String> {
        self.create_for(label, Scope::Any)
    }

    /// Mint a new key for `label` limited to `scope` (unbound view, read-write).
    /// See [`Self::create_bound`] for the full view/ro knobs.
    pub fn create_for(&self, label: &str, scope: Scope) -> Result<(String, String), String> {
        self.create_bound(label, scope, None, false, None)
    }

    /// Mint a new key: `label`, entrance `scope`, optional `view` binding
    /// (`None` = any view), a `ro` read-only flag and an optional `owner`
    /// ACCOUNT (a human-chosen name such as a person or a team; one account may
    /// hold several keys). Returns `(id, full_plaintext_key)`; the plaintext
    /// (`"<id>:<secret>"`) is produced here and NEVER stored — only its SHA-256
    /// goes to disk. The caller must show it once and tell the operator to save
    /// it. Keys minted without the bookkeeping fields have no note, no deadline
    /// and no recorded minter — see [`Self::create_extended`] for those.
    pub fn create_bound(
        &self,
        label: &str,
        scope: Scope,
        view: Option<&str>,
        ro: bool,
        owner: Option<&str>,
    ) -> Result<(String, String), String> {
        // One minting path only: the extra fields are simply absent, which is
        // exactly how a key minted before `--ttl`/`--note` existed looked.
        self.create_extended(label, scope, view, ro, owner, None, None, None)
    }

    /// Mint a new key with the full bookkeeping set (see [`Self::create_bound`]
    /// for the identity fields, plus): `note` (free-text remark), `expires_at`
    /// (an [`expires_from_ttl`] instant, `None` = never) and `created_by` — the
    /// ACCOUNT that minted it, which is NOT the same as `owner` (an admin
    /// minting for a colleague). The plaintext goes to disk twice over: as the
    /// digest authentication consults, and as the wrapped copy
    /// [`Self::reveal`] opens. With no wrapping material in force the second
    /// copy is simply NULL and the key is show-once, as it was before the
    /// column — never a plaintext instead.
    #[allow(clippy::too_many_arguments)]
    pub fn create_extended(
        &self,
        label: &str,
        scope: Scope,
        view: Option<&str>,
        ro: bool,
        owner: Option<&str>,
        note: Option<&str>,
        expires_at: Option<&str>,
        created_by: Option<&str>,
    ) -> Result<(String, String), String> {
        check_note(note)?;
        // The id is a lookup index, not a secret (auth rests on the digest
        // comparison), so 64 random bits — with the PRIMARY KEY as the
        // collision net — keeps it unguessable and short enough to paste.
        let id = uuid::Uuid::new_v4().simple().to_string()[..16].to_string();
        let secret = gen_secret();
        let hash = sha256_hex(&secret);
        let hint = secret_hint(&secret);
        let full_key = format!("{id}:{secret}");
        let enc = match &self.wrap {
            WrapMaterial::Ready { key, .. } => Some(crate::secretbox::seal(key, &full_key)),
            WrapMaterial::Absent(_) => None,
        };
        let ts = now_iso();
        let sc = scope.as_str();
        self.exec2(
            "INSERT INTO api_keys (id, label, secret_hash, created_at, scope, view, ro, owner, note, expires_at, created_by, secret_hint, secret_enc) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![id, label, hash, ts, sc, view, ro as i64, owner, note, expires_at, created_by, hint, enc],
            "INSERT INTO grovefs_control.api_keys (id, label, secret_hash, created_at, scope, view_name, ro, owner, note, expires_at, created_by, secret_hint, secret_enc) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
            &[
                &id,
                &label,
                &hash,
                &ts,
                &sc,
                &view,
                &ro,
                &owner,
                &note,
                &expires_at,
                &created_by,
                &hint,
                &enc,
            ],
        )?;
        Ok((id, full_key))
    }

    /// Authenticate a key presented to the MCP governance entrance.
    pub fn authenticate(&self, key: &str) -> Result<AuthedKey, String> {
        self.authenticate_for(key, Scope::Mcp)
    }

    /// Authenticate a key presented by a mount (`meta-server`/`data-server`).
    pub fn authenticate_mount(&self, key: &str) -> Result<AuthedKey, String> {
        self.authenticate_for(key, Scope::Mount)
    }

    /// Authenticate a key presented to a `meta-server --control-listen`
    /// governance entrance (the remote control plane).
    pub fn authenticate_admin(&self, key: &str) -> Result<AuthedKey, String> {
        self.authenticate_for(key, Scope::Admin)
    }

    /// Authenticate a presented `"<id>:<secret>"` key for an entrance wanting
    /// `want`: look up the id, reject revoked rows and rows whose [`Scope`]
    /// does not admit this entrance, then compare the secret's digest. On
    /// success stamps `last_used_at` and returns the identity; any failure
    /// returns a distinct human-readable refusal (so the operator can tell an
    /// unknown id from a wrong secret, a revoked key or a wrong-scope one).
    pub fn authenticate_for(&self, key: &str, want: Scope) -> Result<AuthedKey, String> {
        if key.is_empty() {
            // The most common operator-visible case: a client that was never
            // configured for a gated server. Name the missing knob instead of a
            // format complaint, so the fix is one command away.
            return Err(format!(
                "no api key presented: this server requires one (pass `mount --api-key ID:SECRET` or export GROVEFS_API_KEY; mint with `grovefs apikey create --for {}`)",
                want.as_str()
            ));
        }
        let (id, secret) = key
            .split_once(':')
            .ok_or_else(|| "malformed api key (expected '<id>:<secret>')".to_string())?;
        let k = self
            .fetch_key(id)?
            .ok_or_else(|| "authentication failed: unknown api key id".to_string())?;
        if k.revoked_at.is_some() {
            return Err("authentication failed: this api key has been revoked".to_string());
        }
        // Checked before the digest, exactly like `revoked_at`: the deadline is
        // a property of the row the caller already proved to own, and naming it
        // is the difference between "rotate your credential" and a mystery.
        if expiry_passed(k.expires_at.as_deref(), now_ms()) {
            return Err(format!(
                "authentication failed: this api key expired at {} (extend it with `grovefs apikey update --id {id} --ttl <dur>`, or mint a fresh one)",
                k.expires_at.as_deref().unwrap_or("?")
            ));
        }
        if sha256_hex(secret) != k.secret_hash {
            return Err("authentication failed: invalid api key secret".to_string());
        }
        let scope = Scope::parse(&k.scope).unwrap_or(Scope::Any);
        if !scope.admits(want) {
            return Err(format!(
                "authentication failed: this api key is scoped to '{}', not '{}'",
                scope.as_str(),
                want.as_str()
            ));
        }
        self.stamp_used(id)?;
        Ok(AuthedKey {
            id: id.to_string(),
            owner: k.owner,
            label: k.label,
            view: k.view,
            ro: k.ro,
        })
    }

    /// Is a previously authenticated id STILL usable? Used by the mount
    /// servers to re-verify an established connection (at most once per
    /// [`KEY_RECHECK`] per session, on arriving traffic), so a revoke reaches
    /// live mounts instead of only the next handshake. Read-only (no
    /// `last_used_at` stamp: this runs on a periodic path, not an
    /// authentication event).
    ///
    /// Kept as the boolean shim over [`Self::live_state`] for callers that
    /// only gate on liveness.
    pub fn is_live(&self, id: &str, want: Scope) -> bool {
        self.live_state(id, want).map(|s| s.live).unwrap_or(false)
    }

    /// The re-check result for a live session: still admitted, and the
    /// key's CURRENT read-only flag. Same primary-key lookup as
    /// [`Self::is_live`] plus the `ro` column, so `apikey set-ro` hot-swaps a
    /// live mount's write verdict within the re-check window WITHOUT a
    /// reconnect: the mount servers refresh their cached gate from this row
    /// each `KEY_RECHECK` tick, not just the revoke verdict.
    ///
    /// Deliberately op-driven rather than timer-driven: the re-check runs when
    /// a request reaches the server, so a session that serves nothing at all is
    /// never probed (an idle socket grants no access by itself). Reads answered
    /// purely from a client's kernel cache likewise land before the next
    /// round-trip — the bound is "first server round-trip after the window",
    /// not wall-clock. Unknown id, revoked row, a row whose deadline has passed
    /// or a scope that no longer fits the entrance all report `None` — so an
    /// `--ttl` cuts a live mount off on this same path, not only at the next
    /// handshake.
    pub fn live_state(&self, id: &str, want: Scope) -> Option<LiveState> {
        let k = self.fetch_key(id).ok()??;
        if k.revoked_at.is_some()
            || expiry_passed(k.expires_at.as_deref(), now_ms())
            || !Scope::parse(&k.scope).unwrap_or(Scope::Any).admits(want)
        {
            return None;
        }
        Some(LiveState {
            live: true,
            ro: k.ro,
        })
    }

    /// Why an id that WAS accepted at handshake is now refused by the
    /// re-check tick, in the same words [`Self::authenticate_for`] uses for a
    /// fresh attempt. The two mount servers used to answer every mid-session
    /// cut with "has been revoked", which sent operators off to re-mint a
    /// credential that only needed `apikey update --ttl` — an expired row and a
    /// revoked row are different repairs, and the sentence a live mount prints
    /// on stderr is often the only one they see.
    ///
    /// Reads the row a second time, right after [`Self::live_state`] said
    /// `None`: one extra primary-key lookup on a path that only runs when a
    /// session is already being closed, never on the per-op hot path. The two
    /// reads are not one transaction, so a `--ttl` pushed forward between them
    /// can make the row look live again; that case says so plainly instead of
    /// claiming a cause that no longer holds.
    pub fn dead_reason(&self, id: &str, want: Scope) -> String {
        let k = match self.fetch_key(id) {
            Ok(Some(k)) => k,
            // Revoked rows are never deleted, so an absent id means the store
            // itself changed under the session (a fresh file, a wiped table).
            _ => return "authentication failed: unknown api key id".to_string(),
        };
        if k.revoked_at.is_some() {
            return "authentication failed: this api key has been revoked".to_string();
        }
        if expiry_passed(k.expires_at.as_deref(), now_ms()) {
            return format!(
                "authentication failed: this api key expired at {} (extend it with `grovefs apikey update --id {id} --ttl <dur>`, or mint a fresh one)",
                k.expires_at.as_deref().unwrap_or("?")
            );
        }
        let scope = Scope::parse(&k.scope).unwrap_or(Scope::Any);
        if !scope.admits(want) {
            return format!(
                "authentication failed: this api key is scoped to '{}', not '{}'",
                scope.as_str(),
                want.as_str()
            );
        }
        "authentication failed: this api key was refused by the live-credential re-check"
            .to_string()
    }

    /// Re-verify a credential a LIVE connection already pinned, and stamp it as
    /// used. The control plane needs both halves: it stopped presenting the key
    /// on every request (see `control_remote::GovPool`), so the store has to be
    /// consulted on the connection instead — otherwise a pinned session would
    /// sail through a revoke, and `apikey list` would keep reporting a key
    /// constantly in use as never used again.
    ///
    /// Two control-plane queries per [`KEY_RECHECK`] window per connection, on
    /// arriving traffic — never per request, and never for an idle socket.
    ///
    /// The digest is deliberately NOT re-compared, and that is what makes a
    /// rotation a rotation: `apikey rotate` replaces the credential for the NEXT
    /// handshake and leaves established sessions alone (its own help says so),
    /// while `revoke` and an elapsed `--ttl` are columns this reads, so they cut
    /// a pinned session off within the window exactly as they cut a live mount.
    pub fn revalidate_live(&self, id: &str, want: Scope) -> Result<(), String> {
        if self.live_state(id, want).is_none() {
            return Err(self.dead_reason(id, want));
        }
        self.stamp_used(id)
    }

    /// Flip the read-only flag of an ACTIVE key in place (`apikey set-ro`).
    /// Returns false if no active row matched `id` — a revoked key is NOT
    /// resurrected and never authenticates again, and silently flipping a
    /// dead row would make `list` lie about what revoke did. The new value is
    /// picked up by every live session on its next [`KEY_RECHECK`] tick
    /// ([`Self::live_state`]); a session established AFTER this call reads
    /// the flag at `authenticate_for` as usual.
    pub fn set_ro(&self, id: &str, ro: bool) -> Result<bool, String> {
        // Same rows-affected path shape as `revoke`: one conditional UPDATE
        // whose count distinguishes "flipped now" from "no active row".
        let n = match &self.backend {
            Backend::Sqlite(m) => m
                .lock()
                .execute(
                    "UPDATE api_keys SET ro = ?1 WHERE id = ?2 AND revoked_at IS NULL",
                    params![ro as i64, id],
                )
                .map_err(|e| e.to_string())?,
            Backend::Pg(pool) => pool.execute(
                "UPDATE grovefs_control.api_keys SET ro = $1 WHERE id = $2 AND revoked_at IS NULL",
                &[&ro, &id],
            )? as usize,
        };
        Ok(n > 0)
    }

    /// Every key, newest first. No secret MATERIAL is in the row set: what
    /// `list` can say about a secret is the masked [`secret_hint`] fingerprint
    /// and the `secret_available` flag that a recoverable copy exists. The blob
    /// itself is never selected here — a list is the one query that reaches
    /// every screen in the console, and shipping 150 rows of wrapped credentials
    /// through it would put the whole registry one response-log away from a
    /// brute-force job.
    pub fn list(&self) -> Result<Vec<KeyInfo>, String> {
        let rows = self.query2(
            "SELECT id, label, scope, view, ro, created_at, last_used_at, revoked_at, owner,
                    note, expires_at, created_by, secret_hint, (secret_enc IS NOT NULL)
             FROM api_keys ORDER BY created_at DESC",
            &[],
            |r| {
                Ok(KeyInfo {
                    id: r.get(0)?,
                    owner: cell(r, 8)?,
                    label: r.get(1)?,
                    scope: r.get(2)?,
                    view: cell(r, 3)?,
                    ro: r.get::<_, i64>(4)? != 0,
                    created_at: r.get(5)?,
                    last_used_at: cell(r, 6)?,
                    revoked_at: cell(r, 7)?,
                    note: cell(r, 9)?,
                    expires_at: cell(r, 10)?,
                    created_by: cell(r, 11)?,
                    secret_hint: cell(r, 12)?,
                    secret_available: r.get::<_, i64>(13)? != 0,
                    expired: false,
                })
            },
            "SELECT id, label, scope, view_name, ro, created_at, last_used_at, revoked_at, owner,
                    note, expires_at, created_by, secret_hint, (secret_enc IS NOT NULL)
             FROM grovefs_control.api_keys ORDER BY created_at DESC, seq DESC",
            &[],
            |r| KeyInfo {
                id: r.get(0),
                owner: cell_str(r, 8),
                label: r.get(1),
                scope: r.get(2),
                view: cell_str(r, 3),
                ro: r.get(4),
                created_at: r.get(5),
                last_used_at: cell_str(r, 6),
                revoked_at: cell_str(r, 7),
                note: cell_str(r, 9),
                expires_at: cell_str(r, 10),
                created_by: cell_str(r, 11),
                secret_hint: cell_str(r, 12),
                secret_available: r.get(13),
                expired: false,
            },
        )?;
        // `expired` is the SERVER's verdict, stamped from one clock reading for
        // the whole pass, so what a list claims and what the handshake enforces
        // cannot drift — and no client has to compare timestamp strings written
        // in another machine's timezone.
        let now = now_ms();
        Ok(rows
            .into_iter()
            .map(|mut k| {
                k.expired = expiry_passed(k.expires_at.as_deref(), now);
                k
            })
            .collect())
    }

    /// Rotate the secret of an ACTIVE key in place (`apikey rotate`): mint a
    /// new secret, store its digest, its new masked fingerprint and its new
    /// wrapped copy, return the new plaintext `"<id>:<secret>"` — same contract
    /// as [`Self::create_bound`]. Everything else (id, label, scope, view
    /// binding, ro, owner, `created_at`) survives untouched, so audit rows and
    /// view bindings keep their attribution. Returns `None` if no ACTIVE row
    /// matched `id` — a revoked key stays dead, the same rule [`Self::set_ro`]
    /// follows. The OLD secret fails its next handshake (the digest no longer
    /// matches); a session already established on it lives until its next
    /// reconnect — [`Self::live_state`] re-checks liveness and `ro`, not the
    /// secret. To kill a credential NOW rather than replace it, revoke.
    ///
    /// `secret_enc` is rewritten in the SAME statement as the digest, on
    /// purpose: a row whose wrapped copy is the retired secret would open into a
    /// credential that authenticates nowhere, and [`Self::reveal`] would have to
    /// guess which of the two columns the operator meant.
    pub fn rotate(&self, id: &str) -> Result<Option<String>, String> {
        let secret = gen_secret();
        let hash = sha256_hex(&secret);
        // The fingerprint follows the secret in the same statement: a list that
        // still showed the retired key's hint would point at a credential that
        // no longer exists.
        let hint = secret_hint(&secret);
        let full_key = format!("{id}:{secret}");
        let enc = match &self.wrap {
            WrapMaterial::Ready { key, .. } => Some(crate::secretbox::seal(key, &full_key)),
            // A store without material keeps rotating show-once secrets; the row
            // is set back to NULL rather than left holding the RETIRED
            // credential's copy.
            WrapMaterial::Absent(_) => None,
        };
        let n = match &self.backend {
            Backend::Sqlite(m) => m
                .lock()
                .execute(
                    "UPDATE api_keys SET secret_hash = ?1, secret_hint = ?2, secret_enc = ?3 WHERE id = ?4 AND revoked_at IS NULL",
                    params![hash, hint, enc, id],
                )
                .map_err(|e| e.to_string())?,
            Backend::Pg(pool) => pool
                .execute(
                    "UPDATE grovefs_control.api_keys SET secret_hash = $1, secret_hint = $2, secret_enc = $3 WHERE id = $4 AND revoked_at IS NULL",
                    &[&hash, &hint, &enc, &id],
                )? as usize,
        };
        Ok(if n > 0 { Some(full_key) } else { None })
    }

    /// Open one credential's recoverable copy. Authentication is untouched by
    /// this: the digest at [`Self::authenticate_for`] remains the only thing a
    /// handshake consults, and this path ENDS by checking the digest too, so it
    /// can only ever return a string the store would actually accept.
    pub fn reveal(&self, id: &str) -> Result<StoredSecret, String> {
        let rows = self.query2(
            "SELECT secret_hash, secret_enc FROM api_keys WHERE id = ?1",
            params![id],
            |r| Ok((r.get::<_, String>(0)?, cell::<String>(r, 1)?)),
            "SELECT secret_hash, secret_enc FROM grovefs_control.api_keys WHERE id = $1",
            &[&id],
            |r| (r.get::<_, String>(0), cell_str(r, 1)),
        )?;
        let Some((hash, blob)) = rows.into_iter().next() else {
            return Err(format!("no api key with id '{id}'"));
        };
        let Some(blob) = blob else {
            return Ok(StoredSecret::NeverStored);
        };
        let key = match &self.wrap {
            WrapMaterial::Ready { key, .. } => *key,
            WrapMaterial::Absent(why) => {
                return Ok(StoredSecret::Unopenable(format!(
                    "the row holds a wrapped copy but this process has no wrapping material \
                     to open it: {why}"
                )));
            }
        };
        let Some(full) = crate::secretbox::unseal(&key, &blob) else {
            // The two backends fail this way for different reasons, and the
            // fix each names is different: a local store was restored around a
            // rotated/foreign key file; a shared table has rows that OTHER
            // processes wrapped with material this one never got.
            let why = match &self.backend {
                Backend::Sqlite(_) => "it was wrapped by a different store key".to_string(),
                Backend::Pg(_) => format!(
                    "it was wrapped under different material. This table is SHARED and PG keeps \
                     no per-node store.key: every meta-server and CLI arm aimed at it must \
                     export the same {STORE_KEY_ENV}. Rotating this key re-wraps its copy under \
                     the material this process holds; the live credential authenticates \
                     unchanged either way."
                ),
            };
            return Ok(StoredSecret::Unopenable(format!(
                "the wrapped copy does not open under this process's material ({}): {why}",
                self.wrap.source()
            )));
        };
        let secret = full.split_once(':').map(|(_, s)| s).unwrap_or(&full);
        if sha256_hex(secret) != hash {
            return Ok(StoredSecret::Stale);
        }
        Ok(StoredSecret::Recoverable(full))
    }

    /// Does THIS process keep a recoverable copy of what it mints? Exactly
    /// whether the wrapping material was found (see [`load_wrap`]), which
    /// is the difference between the two sentences an operator needs before
    /// they close a secret dialog: "shown once, `rotate` is the only way back"
    /// and "the registry holds a copy, `apikey secret` reads it back". It is a
    /// property of the deployment, not of a row, so the create/rotate replies
    /// state it without a second query — and a store that answers `false` still
    /// authenticates by digest, byte for byte the same as one that answers
    /// `true`.
    pub fn keeps_copies(&self) -> bool {
        matches!(self.wrap, WrapMaterial::Ready { .. })
    }

    /// Edit the bookkeeping fields of an ACTIVE key in place (`apikey update`):
    /// the remark and/or the deadline. `note` is written verbatim when given (an
    /// empty string clears it); `expires_at` distinguishes three cases —
    /// `None` leave alone, `Some(None)` remove the deadline ("never"),
    /// `Some(Some(instant))` set it (from [`expires_from_ttl`]). Returns false
    /// when no ACTIVE row matched: a REVOKED key is not editable, because
    /// editing a credential that can never authenticate again would make `list`
    /// advertise a live deadline on a dead key. Revoking is terminal by design
    /// (see [`Self::set_ro`] for the same rule).
    pub fn update_fields(
        &self,
        id: &str,
        note: Option<&str>,
        expires_at: Option<Option<&str>>,
    ) -> Result<bool, String> {
        check_note(note)?;
        let mut sets: Vec<&str> = Vec::new();
        if note.is_some() {
            sets.push("note");
        }
        if expires_at.is_some() {
            sets.push("expires_at");
        }
        if sets.is_empty() {
            return Err("nothing to update: pass --note and/or --ttl".to_string());
        }
        // Built from the same column list for both dialects, so the two
        // parameter vectors stay aligned by position (`exec2`'s contract) and a
        // new field costs one `push`, not two hand-written statements.
        let mut sql_s = String::from("UPDATE api_keys SET ");
        let mut sql_p = String::from("UPDATE grovefs_control.api_keys SET ");
        for (i, column) in sets.iter().enumerate() {
            if i > 0 {
                sql_s.push_str(", ");
                sql_p.push_str(", ");
            }
            let n = i + 1;
            sql_s.push_str(&format!("{column} = ?{n}"));
            sql_p.push_str(&format!("{column} = ${n}"));
        }
        // Bound at function scope: the parameter vectors hold references into
        // these, so they must outlive the statement, not an `if` arm.
        // An empty remark is stored as NULL — the shape `create_extended` writes
        // for a key without one — so a reader never has to tell "no note" apart
        // from "a note of zero length".
        let note_text: Option<&str> = note.map(str::trim).filter(|t| !t.is_empty());
        let deadline: Option<&str> = expires_at.unwrap_or(None);
        let mut ps: Vec<&dyn rusqlite::ToSql> = Vec::new();
        let mut pp: Vec<&(dyn postgres::types::ToSql + Sync)> = Vec::new();
        if note.is_some() {
            ps.push(&note_text);
            pp.push(&note_text);
        }
        if expires_at.is_some() {
            ps.push(&deadline);
            pp.push(&deadline);
        }
        let n = sets.len() + 1;
        sql_s.push_str(&format!(" WHERE id = ?{n} AND revoked_at IS NULL"));
        sql_p.push_str(&format!(" WHERE id = ${n} AND revoked_at IS NULL"));
        ps.push(&id);
        pp.push(&id);
        let rows = match &self.backend {
            Backend::Sqlite(m) => m
                .lock()
                .execute(&sql_s, ps.as_slice())
                .map_err(|e| e.to_string())?,
            Backend::Pg(pool) => pool.execute(&sql_p, pp.as_slice())? as usize,
        };
        Ok(rows > 0)
    }

    /// Revoke a key by id (idempotent: returns false if no ACTIVE row matched,
    /// so the caller can distinguish "revoked now" from "already revoked /
    /// never existed"). Revoked keys fail authentication but stay in the table
    /// so historical `mcp_calls` rows keep their attribution.
    pub fn revoke(&self, id: &str) -> Result<bool, String> {
        let ts = now_iso();
        let n = match &self.backend {
            Backend::Sqlite(m) => m
                .lock()
                .execute(
                    "UPDATE api_keys SET revoked_at = ?1 WHERE id = ?2 AND revoked_at IS NULL",
                    params![ts, id],
                )
                .map_err(|e| e.to_string())?,
            Backend::Pg(pool) => pool
                .execute(
                    "UPDATE grovefs_control.api_keys SET revoked_at = $1 WHERE id = $2 AND revoked_at IS NULL",
                    &[&ts, &id],
                )? as usize,
        };
        Ok(n > 0)
    }

    /// Delete a key by id, permanently. Returns false when no row matched, so
    /// the console can distinguish "deleted now" from "already gone".
    ///
    /// This is the hard cleanup verb; revoke is the reversible one and stays
    /// the recommended way to disable a credential. `mcp_calls` has no foreign
    /// key, so historical audit rows keep their `key_id`/`key_label`
    /// attribution after the key itself is gone — the trail is not shortened by
    /// deleting the key.
    pub fn delete(&self, id: &str) -> Result<bool, String> {
        let n = match &self.backend {
            Backend::Sqlite(m) => m
                .lock()
                .execute("DELETE FROM api_keys WHERE id = ?1", params![id])
                .map_err(|e| e.to_string())?,
            Backend::Pg(pool) => {
                pool.execute("DELETE FROM grovefs_control.api_keys WHERE id = $1", &[&id])? as usize
            }
        };
        Ok(n > 0)
    }

    /// Append one audit row. `key` is the authenticated identity when the call
    /// was authenticated (an unauthenticated/failed attempt logs `None` with an
    /// `ok=false` refusal in `detail`). The table (`mcp_calls`) is the generic
    /// key-call audit: the MCP server logs `method`/`tool` pairs, and the mount
    /// servers log their handshakes as `method="meta"|"data"`,
    /// `tool="M_OPEN"|"OP_OPEN"` (plus a `"key revoked"` row when they drop a
    /// live session), all visible through `grovefs apikey calls`.
    pub fn log_call(
        &self,
        key: Option<&AuthedKey>,
        method: &str,
        tool: &str,
        ok: bool,
        detail: &str,
    ) -> Result<(), String> {
        let key_id = key.map(|k| k.id.clone());
        let key_label = key.map(|k| k.label.clone());
        let ts = now_iso();
        self.exec2(
            "INSERT INTO mcp_calls (ts, key_id, key_label, method, tool, ok, detail)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![ts, key_id, key_label, method, tool, ok as i64, detail],
            "INSERT INTO grovefs_control.mcp_calls (ts, key_id, key_label, method, tool, ok, detail)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
            &[&ts, &key_id, &key_label, &method, &tool, &ok, &detail],
        )
    }

    /// Most recent `limit` audit rows (newest first — insertion order, which
    /// is the storage identity on both backends: SQLite `rowid`, PG `seq`).
    pub fn recent_calls(&self, limit: usize) -> Result<Vec<CallLog>, String> {
        let rows = self.query2(
            "SELECT ts, key_id, key_label, method, tool, ok, detail
             FROM mcp_calls ORDER BY rowid DESC LIMIT ?1",
            params![limit as i64],
            |r| {
                Ok(CallLog {
                    ts: r.get(0)?,
                    key_id: cell(r, 1)?,
                    key_label: cell(r, 2)?,
                    method: r.get(3)?,
                    tool: r.get(4)?,
                    ok: r.get::<_, i64>(5)? == 1,
                    detail: r.get(6)?,
                })
            },
            "SELECT ts, key_id, key_label, method, tool, ok, detail
             FROM grovefs_control.mcp_calls ORDER BY seq DESC LIMIT $1",
            &[&(limit as i64)],
            |r| CallLog {
                ts: r.get(0),
                key_id: cell_str(r, 1),
                key_label: cell_str(r, 2),
                method: r.get(3),
                tool: r.get(4),
                ok: r.get(5),
                detail: r.get(6),
            },
        )?;
        Ok(rows)
    }

    /// How many audit rows are strictly older than `cutoff` (a stamp in the
    /// shape [`cutoff_from_age`] produces). This is the dry-run half of
    /// retention: an operator sees the size of the cut before taking it.
    pub fn count_calls_older_than(&self, cutoff: &str) -> Result<usize, String> {
        let mut rows = self.query2(
            "SELECT count(*) FROM mcp_calls WHERE ts < ?1",
            params![cutoff],
            |r| r.get::<_, i64>(0),
            "SELECT count(*) FROM grovefs_control.mcp_calls WHERE ts < $1",
            &[&cutoff],
            |r| r.get::<_, i64>(0),
        )?;
        Ok(rows.pop().map(|n| n.max(0) as usize).unwrap_or(0))
    }

    /// Drop the audit rows older than `cutoff` and report how many went.
    ///
    /// Deliberately blunt: an audit trail is the one table where a partial or
    /// reordered delete would be worse than none, so the predicate is exactly
    /// what it says (`ts < cutoff`, no sampling, no cap) and the answer is a
    /// count the caller has to print. Rows are never updated in place, so a
    /// `ts` written at insert time is the row's own age for the rest of its
    /// life; comparing them as TEXT is the same convention the key deadlines in
    /// this table already rely on.
    ///
    /// The MCP/audit surface is shared by every tenant in the deployment, so
    /// this is a SUPERUSER verb — see the gate in the control plane.
    pub fn purge_calls_older_than(&self, cutoff: &str) -> Result<usize, String> {
        match &self.backend {
            Backend::Sqlite(m) => m
                .lock()
                .execute("DELETE FROM mcp_calls WHERE ts < ?1", params![cutoff])
                .map_err(|e| e.to_string()),
            Backend::Pg(pool) => pool
                .execute(
                    "DELETE FROM grovefs_control.mcp_calls WHERE ts < $1",
                    &[&cutoff],
                )
                .map(|n| n as usize),
        }
    }
}

/// How often a live mount session re-verifies its API key against the store.
/// Bounds how long a revoked credential can keep working on an ESTABLISHED
/// connection: the refusal lands on the first op after this window. One
/// primary-key `SELECT` per session per interval (a control-plane query, not a
/// hot-path cost), which is why the gate can be honest about revoke latency.
pub const KEY_RECHECK: std::time::Duration = std::time::Duration::from_millis(1000);

#[cfg(test)]
mod tests {
    use super::*;

    /// The TTL parser must never panic on what an operator can type, and must
    /// never invent a deadline out of an overflowing multiplication.
    #[test]
    fn duration_secs_refuses_without_ever_panicking() {
        // Ordinary spellings.
        assert_eq!(duration_secs("30m").unwrap(), Some(1800));
        assert_eq!(duration_secs("24h").unwrap(), Some(86400));
        assert_eq!(duration_secs("7d").unwrap(), Some(604800));
        assert_eq!(duration_secs("45s").unwrap(), Some(45));
        for never in ["", "never", "none", "0"] {
            assert_eq!(duration_secs(never).unwrap(), None, "'{never}' = no deadline");
        }
        // A multi-byte unit used to be sliced at `len - 1`, i.e. inside a code
        // point: that panicked instead of refusing.
        for odd in ["30\u{79d2}", "\u{65e5}", "7\u{ff24}", "\u{1f600}"] {
            let e = duration_secs(odd).err().expect("must refuse, not panic");
            assert!(e.starts_with("bad ttl '"), "{e}");
        }
        // Overflow: i64 seconds, not a wrapped value.
        let e = duration_secs("9223372036854775807d").unwrap_err();
        assert!(e.contains("larger than any deadline"), "{e}");
        // Non-numeric counts keep the original wording verbatim.
        assert!(duration_secs("abc").unwrap_err().contains("expected a count and a unit"));
        assert!(duration_secs("0m").unwrap_err().contains("must be positive"));
    }

    #[cfg(feature = "treedb")]
    #[test]
    fn treedb_uri_routes_keys_to_the_local_file() {
        // The treedb tier's control plane is local SQLite by design (only the
        // trees live in the engine), so `open_for` must NOT refuse the scheme —
        // this is the gate a `--require-api-key` treedb meta-server boots
        // through. An unknown scheme keeps being refused, word for word.
        let base = tempfile::tempdir().expect("tempdir");
        let s = ApiKeyStore::open_for(base.path(), Some("treedb://127.0.0.1:7777,127.0.0.1:7778"))
            .expect("treedb uri must open the local store");
        let (id, key) = s.create("treedb-era").expect("mint");
        assert!(s.authenticate(&key).is_ok());
        assert!(!id.is_empty());
        assert!(base.path().join("meta/_control/api_keys.db").exists());
        drop(s);
        let e = ApiKeyStore::open_for(base.path(), Some("mysql://h/db")).err();
        let e = e.expect("an unknown scheme must stay refused");
        assert!(e.contains("not a --meta-store scheme"), "{e}");
    }

    fn store() -> ApiKeyStore {
        let dir = tempfile::tempdir().unwrap();
        // Leak the temp dir so the file handle outlives this call (test-only).
        let p = dir.path().to_path_buf();
        std::mem::forget(dir);
        ApiKeyStore::open(&p).unwrap()
    }

    /// Backend isolation: a PostgreSQL run touches no SQLite-layout path. With
    /// no env set, `load_wrap` under `SharedTable` stays `Absent` AND — the
    /// regression guard for the reported runtime error — never reads or creates
    /// a `store.key` inside this node's `--meta-dir`, so a node aimed at a
    /// leftover SQLite tree can no longer open (or mint) material the shared
    /// table disagrees with.
    #[test]
    fn pg_resolves_no_material_and_writes_no_sqlite_file() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let key_file = crate::meta::control_dir(base).join(STORE_KEY_FILE);
        assert!(
            std::env::var_os(STORE_KEY_ENV).is_none(),
            "the wrap tests assume GROVEFS_STORE_KEY is unset in the harness"
        );
        let m = load_wrap(base, WrapMode::SharedTable);
        assert!(matches!(m, WrapMaterial::Absent(_)));
        assert!(
            !key_file.exists(),
            "a PG resolve must never create a store.key"
        );
        let why = m.source();
        assert!(why.contains(STORE_KEY_ENV), "{why}");
        assert!(why.contains("no per-node store.key"), "{why}");
    }

    /// The LOCAL backend still owns its `--meta-dir` tree: with no env it mints
    /// the file beside `api_keys.db`, and a second resolve takes the same key
    /// back (the `create_new` lock) — exactly the behavior PG does NOT have.
    #[test]
    fn local_still_mints_and_rereads_its_own_file() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let key_file = crate::meta::control_dir(base).join(STORE_KEY_FILE);
        assert!(std::env::var_os(STORE_KEY_ENV).is_none());
        let m = load_wrap(base, WrapMode::Local);
        assert!(matches!(m, WrapMaterial::Ready { .. }));
        assert!(key_file.exists(), "the local store owns its material file");
        assert!(m.source().contains("(created)"), "{}", m.source());
        // A second resolve reads the same file back — the create_new lock held.
        let m2 = load_wrap(base, WrapMode::Local);
        match (m, m2) {
            (WrapMaterial::Ready { key: a, .. }, WrapMaterial::Ready { key: b, .. }) => {
                assert_eq!(a, b, "the file the first resolve minted is read back")
            }
            _ => panic!("a local store with material must resolve Ready"),
        }
    }

    #[test]
    fn create_then_authenticate_round_trip() {
        let s = store();
        let (id, key) = s.create("claude-desktop").unwrap();
        let authed = s.authenticate(&key).unwrap();
        assert_eq!(authed.id, id);
        assert_eq!(authed.label, "claude-desktop");
        // Only the hash is on disk — the plaintext secret is never recoverable
        // (the store hands out no secret column at all, which IS the proof).
        let stored = match &s.backend {
            Backend::Sqlite(m) => m
                .lock()
                .query_row(
                    "SELECT secret_hash FROM api_keys WHERE id=?1",
                    params![id],
                    |r| r.get::<_, String>(0),
                )
                .unwrap(),
            Backend::Pg(_) => unreachable!("unit store is the file backend"),
        };
        assert_eq!(stored.len(), 64);
        assert_ne!(stored, key.split_once(':').unwrap().1);
    }

    /// The short format: 16-hex id + 32-hex secret = a 49-char key an operator
    /// can actually eyeball and paste.
    #[test]
    fn minted_keys_use_the_short_format() {
        let s = store();
        let (id, key) = s.create("short").unwrap();
        assert_eq!(id.len(), 16, "id is 16 hex chars");
        let (kid, secret) = key.split_once(':').unwrap();
        assert_eq!(kid, id);
        assert_eq!(secret.len(), 32, "secret is 32 hex chars");
        assert_eq!(key.len(), 49);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(secret.chars().all(|c| c.is_ascii_hexdigit()));
    }

    /// A legacy long key (32-hex id, 64-hex secret) keeps authenticating:
    /// the digest compare never looked at lengths, so shortening the mint
    /// format is zero-migration — old and new keys coexist in one table.
    #[test]
    fn legacy_long_keys_still_authenticate() {
        let s = store();
        let secret = format!(
            "{:032x}{:032x}",
            uuid::Uuid::new_v4().as_u128(),
            uuid::Uuid::new_v4().as_u128(),
        );
        let ts = now_iso();
        s.exec2(
            "INSERT INTO api_keys (id, label, secret_hash, created_at, scope, view, ro, owner) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params!["deadbeefcafe0123456789abcdef0123", "legacy", sha256_hex(&secret), ts, "any", None::<String>, 0i64, None::<String>],
            "INSERT INTO grovefs_control.api_keys (id, label, secret_hash, created_at, scope, view_name, ro, owner) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            &[&"deadbeefcafe0123456789abcdef0123", &"legacy", &sha256_hex(&secret), &ts, &"any", &None::<String>, &0i64, &None::<String>],
        )
        .unwrap();
        let authed = s
            .authenticate(&format!("deadbeefcafe0123456789abcdef0123:{secret}"))
            .unwrap();
        assert_eq!(authed.label, "legacy");
    }

    /// `rotate` replaces only the secret: the id (and with it every audit row,
    /// view binding and the label/scope/ro/owner columns) survives, the new
    /// plaintext authenticates and the old one stops to.
    #[test]
    fn rotate_swaps_the_secret_and_keeps_the_identity() {
        let s = store();
        let (id, old_key) = s
            .create_bound("rotator", Scope::Mcp, Some("team"), true, Some("alice"))
            .unwrap();
        let new_key = s.rotate(&id).unwrap().expect("active row rotated");
        let (nid, _) = new_key.split_once(':').unwrap();
        assert_eq!(nid, id, "the id is stable across rotation");
        assert_ne!(new_key, old_key);
        // New secret lives, old secret dies at the next handshake…
        assert_eq!(s.authenticate(&new_key).unwrap().id, id);
        assert!(s.authenticate(&old_key).is_err());
        // …while identity and policy are untouched.
        let authed = s.authenticate(&new_key).unwrap();
        assert_eq!(authed.label, "rotator");
        assert!(authed.ro);
        assert_eq!(authed.owner.as_deref(), Some("alice"));
        assert!(authed.binds_to("team") && !authed.binds_to("other"));
        // Revoked stays revoked — rotate never half-resurrects a key.
        s.revoke(&id).unwrap();
        assert!(s.rotate(&id).unwrap().is_none());
        assert!(s.rotate("nosuchid").unwrap().is_none());
    }

    #[test]
    fn wrong_secret_and_unknown_id_are_distinct_failures() {
        let s = store();
        let (_id, key) = s.create("agent").unwrap();
        let (_id2, key2) = s.create("other").unwrap();
        let good_secret = key.split_once(':').unwrap().1;
        // Right id, wrong secret.
        let bad = format!("{}:{}", _id, "deadbeef");
        assert!(s
            .authenticate(&bad)
            .unwrap_err()
            .contains("invalid api key secret"));
        // An id that exists but with another key's secret.
        let cross = format!("{}:{}", key2.split_once(':').unwrap().0, good_secret);
        assert!(s.authenticate(&cross).is_err());
        // A made-up id.
        assert!(s
            .authenticate("nosuchid:somesecret")
            .unwrap_err()
            .contains("unknown api key id"));
    }

    #[test]
    fn revoked_key_is_rejected_but_stays_listed() {
        let s = store();
        let (id, key) = s.create("temp").unwrap();
        assert!(s.revoke(&id).unwrap());
        assert!(s.authenticate(&key).unwrap_err().contains("revoked"));
        // Revoking twice is a no-op reported as false (not an active row).
        assert!(!s.revoke(&id).unwrap());
        let listed = s.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].revoked_at.is_some());
    }

    /// Scope is the least-privilege axis: a `mount` key cannot open the MCP
    /// governance entrance and an `mcp` key cannot gate a mount, while the
    /// default `any` (what every pre-scope row carries) is admitted by both.
    #[test]
    fn scope_narrows_which_entrance_a_key_opens() {
        let s = store();
        let (_mid, mkey) = s.create_for("mounter", Scope::Mount).unwrap();
        let (_aid, akey) = s.create_for("governor", Scope::Mcp).unwrap();
        let (_did, dkey) = s.create("unscoped").unwrap();
        assert_eq!(s.list().unwrap()[0].scope, "any", "default is unrestricted");
        // Right entrance: authenticates.
        assert_eq!(s.authenticate_mount(&mkey).unwrap().label, "mounter");
        assert_eq!(s.authenticate(&akey).unwrap().label, "governor");
        assert!(s.authenticate_mount(&dkey).is_ok());
        assert!(s.authenticate(&dkey).is_ok());
        // Wrong entrance: refused with a scope-specific message (so an
        // operator can tell this from a wrong secret or a revoke).
        assert!(s
            .authenticate(&mkey)
            .unwrap_err()
            .contains("scoped to 'mount', not 'mcp'"));
        assert!(s
            .authenticate_mount(&akey)
            .unwrap_err()
            .contains("scoped to 'mcp', not 'mount'"));
    }

    /// The live-session re-check: `is_live` follows a revoke (and an unknown
    /// id) without re-proving the secret, and honors scope both ways.
    #[test]
    fn is_live_tracks_revoke_and_scope() {
        let s = store();
        let (id, _k) = s.create_for("mounter", Scope::Mount).unwrap();
        let (anyid, _) = s.create("anyone").unwrap();
        assert!(s.is_live(&id, Scope::Mount));
        assert!(
            !s.is_live(&id, Scope::Mcp),
            "scope still enforced on re-check"
        );
        assert!(s.is_live(&anyid, Scope::Mcp));
        assert!(s.revoke(&id).unwrap());
        assert!(
            !s.is_live(&id, Scope::Mount),
            "revoke reaches live sessions"
        );
        assert!(!s.is_live("nosuchid", Scope::Mount));
    }

    /// `live_state` is `is_live` plus the CURRENT `ro` column: the mount
    /// servers refresh their cached write gate from it every `KEY_RECHECK`
    /// tick, so `set_ro` hot-swaps a live session without a reconnect.
    #[test]
    fn live_state_carries_the_current_ro_flag() {
        let s = store();
        let (id, _k) = s
            .create_bound("toggler", Scope::Mount, None, true, None)
            .unwrap();
        assert!(s.live_state(&id, Scope::Mount).unwrap().ro, "minted --ro");
        assert!(s.set_ro(&id, false).unwrap());
        assert!(
            !s.live_state(&id, Scope::Mount).unwrap().ro,
            "re-check sees the flip to rw"
        );
        // A new handshake reads the same value the re-check path reports.
        assert!(!s.authenticate_mount(&_k).unwrap().ro);
        assert!(s.set_ro(&id, true).unwrap());
        assert!(
            s.live_state(&id, Scope::Mount).unwrap().ro,
            "and back to ro"
        );
        // Liveness semantics match `is_live` exactly (scope + revoke).
        assert!(
            s.live_state(&id, Scope::Mcp).is_none(),
            "scope still gates re-check"
        );
        assert!(s.revoke(&id).unwrap());
        assert!(
            s.live_state(&id, Scope::Mount).is_none(),
            "revoke reaches live sessions"
        );
    }

    /// A pinned session is re-verified without ever presenting the secret, so
    /// this is the one function standing between connection reuse and a
    /// credential that outlived its revoke. Three things it must get right, all
    /// asserted here: a live row passes, a revoked or expired row refuses with
    /// the SAME sentence a fresh handshake would use (an operator reading an
    /// audit line cannot tell one wording from another by repair cost — one says
    /// `--ttl`, the other says re-mint), and a pass stamps `last_used_at`,
    /// because a gateway using a key all day is using it.
    #[test]
    fn revalidating_a_pinned_session_refuses_the_dead_and_stamps_the_live() {
        let s = store();
        let (id, _key) = s.create_for("governor", Scope::Admin).unwrap();
        let stamp = |s: &ApiKeyStore| {
            s.list()
                .unwrap()
                .into_iter()
                .find(|k| k.id == id)
                .unwrap()
                .last_used_at
        };
        // Never presented, never used — and still revalidatable, which is the
        // whole point: the connection is the thing that authenticated.
        assert_eq!(stamp(&s), None, "a minted key has not been used yet");
        s.revalidate_live(&id, Scope::Admin).unwrap();
        assert!(stamp(&s).is_some(), "a passing re-check IS a use");
        // Revoked: refused, in the revoke's own words.
        s.revoke(&id).unwrap();
        let why = s.revalidate_live(&id, Scope::Admin).unwrap_err();
        assert!(why.contains("revoked") && !why.contains("expired"), "{why}");
        // Expired: the opposite repair, and the opposite sentence.
        let (eid, _) = s.create_for("shortlived", Scope::Admin).unwrap();
        s.update_fields(&eid, None, Some(Some(&deadline_from_now(-1))))
            .unwrap();
        let why = s.revalidate_live(&eid, Scope::Admin).unwrap_err();
        assert!(why.contains("expired at") && why.contains("--ttl"), "{why}");
        // Scoped elsewhere: an `mcp` key cannot hold a governance session, even
        // one established before the scope mattered.
        let (mid, _) = s.create_for("mcp only", Scope::Mcp).unwrap();
        let why = s.revalidate_live(&mid, Scope::Admin).unwrap_err();
        assert!(why.contains("'mcp'") && why.contains("'admin'"), "{why}");
        // An id the store has never heard of.
        assert_eq!(
            s.revalidate_live("ffffffffffffffff", Scope::Admin)
                .unwrap_err(),
            "authentication failed: unknown api key id"
        );
    }

    /// `set_ro` only touches an ACTIVE row: it reports false (and changes
    /// nothing) for a revoked or unknown id — a revoke is never silently
    /// reversed by a permission flip.
    #[test]
    fn set_ro_refuses_revoked_and_unknown_ids() {
        let s = store();
        let (id, _k) = s
            .create_bound("gone", Scope::Mount, None, false, None)
            .unwrap();
        assert!(!s.set_ro("nosuchid", true).unwrap());
        assert!(s.revoke(&id).unwrap());
        assert!(
            !s.set_ro(&id, true).unwrap(),
            "a revoked row is not flipped"
        );
        assert!(!s.list().unwrap()[0].ro, "ro stayed as it was");
    }

    /// A key can now carry a view binding and a read-only flag. An unbound key
    /// admits any view (`binds_to` always true); a bound one only its own. The
    /// round-trip through `authenticate_mount` must carry both fields back so
    /// the server can enforce them at M_OPEN and on every write-intent op.
    #[test]
    fn view_binding_and_ro_travel_with_the_identity() {
        let s = store();
        let (_sid, sys) = s
            .create_bound("system", Scope::Mount, None, false, None)
            .unwrap();
        let (_vid, vw) = s
            .create_bound("viewer", Scope::Mount, Some("alice"), true, Some("alice"))
            .unwrap();
        let sys = s.authenticate_mount(&sys).unwrap();
        assert_eq!(sys.view, None, "system key is unbound");
        assert!(!sys.ro, "system key is read-write");
        assert!(
            sys.binds_to("alice") && sys.binds_to("bob"),
            "unbound admits every view"
        );
        let vw = s.authenticate_mount(&vw).unwrap();
        assert_eq!(vw.view.as_deref(), Some("alice"));
        assert!(vw.ro, "read-only flag survives auth");
        assert!(vw.binds_to("alice"), "bound key opens its view");
        assert!(!vw.binds_to("bob"), "bound key refused on another view");
    }

    /// The scope admission table is what keeps the governance entrance from
    /// being reachable with a credential that was issued for something else.
    /// `Any` is the dangerous one: every key minted before scopes existed
    /// carries it, so if `Any` admitted `Admin` an upgrade would silently
    /// promote a fleet of mount credentials into administrators.
    #[test]
    fn admits_is_a_table_so_any_never_means_administrator() {
        assert!(Scope::Any.admits(Scope::Mount), "any admits mount");
        assert!(Scope::Any.admits(Scope::Mcp), "any admits mcp");
        assert!(
            !Scope::Any.admits(Scope::Admin),
            "any must NEVER admit admin (that would promote pre-scope keys)"
        );
        assert!(Scope::Admin.admits(Scope::Admin));
        // An administrator is a superset of a user: it may mount and use MCP,
        // which also means one key can operate a deployment end to end.
        assert!(Scope::Admin.admits(Scope::Mount));
        assert!(Scope::Admin.admits(Scope::Mcp));
        assert!(!Scope::Mount.admits(Scope::Admin));
        assert!(!Scope::Mcp.admits(Scope::Admin));
        assert!(!Scope::Mount.admits(Scope::Mcp));
        assert!(!Scope::Mcp.admits(Scope::Mount));
    }

    /// An admin key is attributed to an ACCOUNT and admits every entrance, and
    /// the account survives the round trip through storage (that is what makes
    /// `apikey list` and the control-plane audit name a person rather than a
    /// label). A mount-scope key is still refused at the governance gate.
    #[test]
    fn admin_key_carries_its_account_and_gates_the_control_plane() {
        let s = store();
        let (id, key) = s
            .create_bound("ops-laptop", Scope::Admin, None, false, Some("alice"))
            .unwrap();
        let a = s.authenticate_admin(&key).unwrap();
        assert_eq!(a.owner.as_deref(), Some("alice"));
        assert_eq!(a.id, id);
        // One credential, every entrance: the same key mounts and speaks MCP.
        assert!(s.authenticate_for(&key, Scope::Mount).is_ok());
        assert!(s.authenticate_for(&key, Scope::Mcp).is_ok());
        let row = s.list().unwrap().into_iter().find(|r| r.id == id).unwrap();
        assert_eq!(row.owner.as_deref(), Some("alice"));
        assert_eq!(row.scope, "admin");
        // …and the reverse direction is closed.
        let (_mid, mkey) = s
            .create_bound("phone", Scope::Mount, None, false, Some("bob"))
            .unwrap();
        assert!(
            s.authenticate_admin(&mkey).is_err(),
            "a mount key must not open the governance entrance"
        );
        // A revoke closes the control plane immediately (the same row the
        // server re-checks per call).
        assert!(s.revoke(&id).unwrap());
        assert!(s.authenticate_admin(&key).is_err());
    }

    #[test]
    fn calls_are_logged_and_attributed() {
        let s = store();
        let (_id, key) = s.create("worker").unwrap();
        let a = s.authenticate(&key).unwrap();
        s.log_call(
            Some(&a),
            "tools/call",
            "define_derived_view",
            true,
            "name=release",
        )
        .unwrap();
        s.log_call(None, "tools/call", "list_views", false, "unauthorized")
            .unwrap();
        let recent = s.recent_calls(10).unwrap();
        assert_eq!(recent.len(), 2);
        // newest first
        assert_eq!(recent[0].tool, "list_views");
        assert!(!recent[0].ok);
        assert!(recent[0].key_id.is_none());
        assert_eq!(recent[1].tool, "define_derived_view");
        assert_eq!(recent[1].key_label.as_deref(), Some("worker"));
    }

    /// A store plus the ROOT its files live under, for the tests that check what
    /// is actually on disk: the column lists are the store's own description of
    /// itself, the bytes are the evidence. The root is what a test needs, not the
    /// file — reaching the file is [`crate::meta::control_db_path`]'s job.
    fn store_on_disk() -> (ApiKeyStore, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().to_path_buf();
        std::mem::forget(dir);
        (ApiKeyStore::open(&p).unwrap(), p)
    }

    /// An RFC 3339 stamp `secs` from now on the store's own clock — what
    /// [`expires_from_ttl`] writes for a TTL of that length (negative for a
    /// deadline already passed, which no TTL can produce but a waiting operator
    /// certainly will).
    fn deadline_from_now(secs: i64) -> String {
        let d = chrono::Duration::try_seconds(secs).unwrap();
        (chrono::Local::now() + d).to_rfc3339()
    }

    /// What the store keeps about a secret: a 9-character mask, and nothing that
    /// assembles into a credential. The plaintext is searched for in the raw
    /// file bytes (and the WAL, where a fresh write actually lands) — the one
    /// assertion that means "recoverable" rather than "not selected by `list`".
    #[test]
    fn the_store_holds_a_mask_never_a_secret() {
        let (s, root) = store_on_disk();
        let path = crate::meta::control_db_path(&root, "api_keys");
        let (id, key) = s
            .create_extended(
                "laptop",
                Scope::Any,
                None,
                false,
                Some("alice"),
                Some("back on the 3rd"),
                None,
                Some("admin"),
            )
            .unwrap();
        let secret = key.split_once(':').unwrap().1;
        let mut bytes = std::fs::read(&path).unwrap();
        // WAL keeps a recent write out of the main file; check both, so this
        // cannot pass just because the row had not been checkpointed yet.
        if let Ok(wal) = std::fs::read(path.with_extension("db-wal")) {
            bytes.extend_from_slice(&wal);
        }
        let hay = String::from_utf8_lossy(&bytes);
        assert!(
            !hay.contains(secret),
            "the plaintext secret reached the file"
        );
        assert!(!hay.contains(&key), "nor the assembled key");
        assert!(
            hay.contains(&sha256_hex(secret)),
            "the digest is what authentication reads"
        );
        // The recoverable copy IS in the file — as a wrapped blob, which is the
        // whole point of checking the plaintext above against a store that now
        // keeps a copy. `sbx1` is the format tag.
        assert!(
            hay.contains("sbx1."),
            "the wrapped copy never reached the file, so reveal would find nothing"
        );
        let row = s.list().unwrap().into_iter().find(|k| k.id == id).unwrap();
        assert!(row.secret_available, "a minted key is a recoverable one");
        let hint = row.secret_hint.clone().unwrap();
        assert_eq!(hint.chars().count(), 9, "4 hex, an ellipsis, 4 hex: {hint}");
        let head: String = hint.chars().take(4).collect();
        let tail: String = hint.chars().skip(5).collect();
        assert!(secret.starts_with(&head) && secret.ends_with(&tail));
        // The middle stays hidden: 96 hex digits' worth of it, which is why the
        // mask is safe to print in a list.
        assert!(!hint.contains(&secret[4..secret.len() - 4]));
        assert!(!row.expired, "no deadline set is not a deadline passed");
        assert_eq!(row.note.as_deref(), Some("back on the 3rd"));
        assert_eq!(row.created_by.as_deref(), Some("admin"));
        assert_eq!(
            row.owner.as_deref(),
            Some("alice"),
            "whose key it is and who minted it are different columns"
        );
    }

    /// The recovery path as an operator actually uses it: a SECOND process over
    /// the same store directory (`apikey secret`, the console's Reveal) reads
    /// back the credential the mint printed.
    #[test]
    fn a_minted_credential_is_recoverable_from_another_process() {
        let (s, root) = store_on_disk();
        let (id, key) = s.create("laptop").unwrap();
        let again = ApiKeyStore::open(&root).unwrap();
        match again.reveal(&id).unwrap() {
            StoredSecret::Recoverable(full) => assert_eq!(full, key),
            other => panic!("a minted credential should be recoverable, got {other:?}"),
        }
        // And what came back is a credential: the recovery path and the
        // authentication path agree, which is the promise `Reveal` makes.
        again.authenticate(&key).unwrap();
    }

    /// Rotating re-wraps in the same statement that replaces the digest, so the
    /// copy a later reveal returns IS the credential that still authenticates —
    /// and the one it replaced does not.
    #[test]
    fn rotate_rewraps_so_reveal_follows_the_current_secret() {
        let (s, root) = store_on_disk();
        let (id, old) = s.create("ci").unwrap();
        let new = s.rotate(&id).unwrap().unwrap();
        assert_ne!(new, old);
        let again = ApiKeyStore::open(&root).unwrap();
        match again.reveal(&id).unwrap() {
            StoredSecret::Recoverable(full) => assert_eq!(full, new),
            other => panic!("rotate left no recoverable copy: {other:?}"),
        }
        // The retired secret is dead where it always was decided: authentication,
        // which never consulted the wrapped copy.
        assert!(again.authenticate(&old).is_err());
    }

    /// The ways a reveal says no are not one sentence, because they are not one
    /// repair: rotate the key, fix THIS node's material, distrust the row.
    #[test]
    fn each_no_answer_names_its_own_repair() {
        let (s, root) = store_on_disk();
        let base = root.as_path();
        let key_file = crate::meta::control_dir(base).join(STORE_KEY_FILE);
        // The material the row was wrapped under, kept so the test can put it
        // back and tell "wrong key" apart from "wrong row".
        let original = std::fs::read_to_string(&key_file).unwrap();
        let (id, _) = s.create("worker").unwrap();

        // (a) A process with no material in hand at all.
        let mut blind = ApiKeyStore::open(base).unwrap();
        blind.wrap = WrapMaterial::Absent("test: nothing on this node".to_string());
        match blind.reveal(&id).unwrap() {
            StoredSecret::Unopenable(why) => {
                assert!(why.contains("nothing on this node"), "{why}");
            }
            other => panic!("a store without material must say so, got {other:?}"),
        }

        // (b) A process holding a DIFFERENT key: the row opens for whoever wrapped
        // it and for no one else, and the refusal says that rather than blaming
        // the operator's spelling.
        std::fs::write(&key_file, format!("{}\n", "11".repeat(32))).unwrap();
        let foreign = ApiKeyStore::open(base).unwrap();
        match foreign.reveal(&id).unwrap() {
            StoredSecret::Unopenable(why) => {
                assert!(why.contains("different store key"), "{why}");
            }
            other => panic!("a foreign key must not open the row, got {other:?}"),
        }

        // (c) The right key, a row whose digest moved without its wrapped copy (a
        // restore from an older backup, a repair that touched one column). The
        // copy OPENS and is still refused: the string in the row authenticates
        // nothing, and printing it would be the lie.
        std::fs::write(&key_file, &original).unwrap();
        let s2 = ApiKeyStore::open(base).unwrap();
        assert!(
            matches!(s2.reveal(&id).unwrap(), StoredSecret::Recoverable(_)),
            "the material is back, so this is the same row that opened a moment ago"
        );
        s2.exec2(
            "UPDATE api_keys SET secret_hash = ?1 WHERE id = ?2",
            params!["not-the-current-digest", id],
            "UPDATE grovefs_control.api_keys SET secret_hash = $1 WHERE id = $2",
            &[&"not-the-current-digest", &id],
        )
        .unwrap();
        assert!(
            matches!(s2.reveal(&id).unwrap(), StoredSecret::Stale),
            "a copy that no longer matches the digest is refused, not printed"
        );

        // (d) A row that never kept a copy: what every pre-change key is.
        s2.exec2(
            "UPDATE api_keys SET secret_enc = NULL WHERE id = ?1",
            params![id],
            "UPDATE grovefs_control.api_keys SET secret_enc = NULL WHERE id = $1",
            &[&id],
        )
        .unwrap();
        assert!(
            matches!(s2.reveal(&id).unwrap(), StoredSecret::NeverStored),
            "no copy is a different answer from an unopenable one"
        );
        assert!(
            !s2.list().unwrap()[0].secret_available,
            "and `list` says so"
        );
    }

    /// A key with a deadline is refused AFTER it and the refusal says so —
    /// "expired" and "revoked" need different repairs, and an operator who gets
    /// the wrong one of those words wastes the afternoon.
    #[test]
    fn an_expired_key_is_refused_and_says_so() {
        let s = store();
        let (id, key) = s
            .create_extended(
                "temp",
                Scope::Any,
                None,
                false,
                None,
                None,
                Some(&deadline_from_now(3600)),
                Some("admin"),
            )
            .unwrap();
        assert!(
            s.authenticate(&key).is_ok(),
            "a FUTURE deadline changes nothing"
        );
        let listed = s.list().unwrap();
        assert!(!listed[0].expired);
        assert!(listed[0].expires_at.is_some());
        // Move the deadline into the past the only way there is from here.
        s.update_fields(&id, None, Some(Some(&deadline_from_now(-60))))
            .unwrap();
        let err = s.authenticate(&key).unwrap_err();
        assert!(err.contains("expired"), "{err}");
        assert!(
            err.contains("--ttl"),
            "the refusal should name the repair: {err}"
        );
        assert!(
            s.list().unwrap()[0].expired,
            "`list`'s verdict and the handshake's must agree"
        );
    }

    /// The deadline is not only a handshake rule: a mount that authenticated
    /// while the key was valid loses its ESTABLISHED session on the re-check
    /// path, on the same ≤1s latency `revoke` advertises. `--ttl never` puts it
    /// back — an expired key is deferred, not dead (a revoked one is not).
    #[test]
    fn expiry_cuts_a_live_session_off() {
        let s = store();
        let (id, key) = s.create_for("mounter", Scope::Mount).unwrap();
        s.authenticate_mount(&key).unwrap();
        assert!(s.is_live(&id, Scope::Mount));
        s.update_fields(&id, None, Some(Some(&deadline_from_now(-1))))
            .unwrap();
        assert!(!s.is_live(&id, Scope::Mount));
        assert!(s.live_state(&id, Scope::Mount).is_none());
        s.update_fields(&id, None, Some(None)).unwrap();
        assert!(s.is_live(&id, Scope::Mount));
        assert!(s.authenticate_mount(&key).is_ok());
    }

    /// The sentence a mount prints when the re-check cuts it off must name the
    /// cause, because the two repairs are opposites: an expired key is extended
    /// with `apikey update --ttl`, a revoked one is gone and needs re-minting.
    /// Both used to print "has been revoked".
    #[test]
    fn the_mid_session_cut_names_the_real_reason() {
        let s = store();
        // Expired: the deadline and the repair both belong in the refusal.
        let (eid, _) = s.create_for("mounter", Scope::Mount).unwrap();
        s.update_fields(&eid, None, Some(Some(&deadline_from_now(-1))))
            .unwrap();
        assert!(s.live_state(&eid, Scope::Mount).is_none());
        let why = s.dead_reason(&eid, Scope::Mount);
        assert!(why.contains("expired at"), "{why}");
        assert!(
            why.contains("--ttl") && !why.contains("revoked"),
            "an expired key is extended, not re-minted: {why}"
        );
        // Revoked: the opposite wording, and no expiry invented for it.
        let (rid, _) = s.create_for("mounter", Scope::Mount).unwrap();
        s.revoke(&rid).unwrap();
        let why = s.dead_reason(&rid, Scope::Mount);
        assert!(why.contains("revoked"), "{why}");
        assert!(!why.contains("expired"), "{why}");
        // Re-scoped away from this entrance.
        let (mid, _) = s.create_for("mcp only", Scope::Mcp).unwrap();
        let why = s.dead_reason(&mid, Scope::Mount);
        assert!(why.contains("'mcp'") && why.contains("'mount'"), "{why}");
        // A row the re-check never found at all.
        assert_eq!(
            s.dead_reason("ffffffffffffffff", Scope::Mount),
            "authentication failed: unknown api key id"
        );
        // Still live (the two reads raced an `--ttl` pushed forward): do not
        // claim a cause the row does not have.
        let (lid, _) = s.create_for("mounter", Scope::Mount).unwrap();
        assert!(s
            .dead_reason(&lid, Scope::Mount)
            .contains("live-credential re-check"));
    }

    /// A typo in a TTL must not read as "no deadline": the whole point of the
    /// column is that a key can be given a finite life, so an unparseable
    /// spelling is an error at the door.
    #[test]
    fn ttl_spelling_is_validated_at_the_door() {
        // The empty string is the one blank allowed, and it means "no deadline"
        // (it is what an unset form field arrives as).
        assert!(expires_from_ttl("").unwrap().is_none());
        for never in ["never", "NEVER", " none ", "0"] {
            assert!(
                expires_from_ttl(never).unwrap().is_none(),
                "'{never}' means never"
            );
        }
        for dur in ["45m", "24h", "7d", "365d", "30s"] {
            assert!(
                expires_from_ttl(dur).unwrap().is_some(),
                "'{dur}' is a deadline"
            );
        }
        for bad in ["7", "7x", "1w", "-3d", "0d", "d", "h", "1.5d", "some"] {
            assert!(
                expires_from_ttl(bad).is_err(),
                "'{bad}' must not silently mean 'never'"
            );
        }
    }

    /// `apikey update` edits the bookkeeping and NOTHING else: it refuses an
    /// empty call and an over-long remark instead of pretending, leaves the
    /// fields it was not given alone, stores a blank remark as NULL (no "blank
    /// but present" state for a reader to distinguish), and will not touch a
    /// revoked row.
    #[test]
    fn update_edits_the_bookkeeping_columns_only() {
        let s = store();
        let (id, key) = s
            .create_bound("keep", Scope::Mcp, Some("team1"), true, Some("alice"))
            .unwrap();
        let row = || s.list().unwrap().into_iter().find(|k| k.id == id).unwrap();
        assert!(
            s.update_fields(&id, None, None).is_err(),
            "an update that changes nothing should say so"
        );
        assert!(s
            .update_fields(&id, Some("hand over on the 3rd"), None)
            .unwrap());
        assert_eq!(row().note.as_deref(), Some("hand over on the 3rd"));
        assert_eq!(row().scope, "mcp");
        assert_eq!(row().view.as_deref(), Some("team1"));
        assert!(row().ro);
        assert_eq!(row().owner.as_deref(), Some("alice"));
        assert!(
            s.authenticate(&key).is_ok(),
            "a remark is metadata, not a new credential"
        );
        // Setting one field leaves the other alone.
        s.update_fields(&id, None, Some(Some(&deadline_from_now(86400))))
            .unwrap();
        assert_eq!(row().note.as_deref(), Some("hand over on the 3rd"));
        assert!(!row().expired);
        // A blank remark is no remark.
        s.update_fields(&id, Some("   "), None).unwrap();
        assert_eq!(row().note, None);
        // Over-long is refused, not silently truncated — and a refused update
        // must not have written half a row.
        let long = "x".repeat(NOTE_MAX + 1);
        assert!(s.update_fields(&id, Some(&long), None).is_err());
        assert!(
            row().expires_at.is_some(),
            "the earlier deadline survived a refused note"
        );
        // Revoke is final.
        s.revoke(&id).unwrap();
        assert!(!s.update_fields(&id, Some("x"), None).unwrap());
        assert!(!s.update_fields("nosuchid", Some("x"), None).unwrap());
    }

    /// Delete removes the credential — authentication stops, a second delete
    /// says "nothing matched" — but the audit rows it wrote keep their
    /// attribution, because `mcp_calls` is the record of what happened, not a
    /// child of the key row.
    #[test]
    fn delete_removes_the_key_but_not_its_audit_trail() {
        let s = store();
        let (id, key) = s.create("cleanup").unwrap();
        let authed = s.authenticate(&key).unwrap();
        s.log_call(Some(&authed), "mcp", "tools/call", true, "read")
            .unwrap();
        assert!(s
            .recent_calls(10)
            .unwrap()
            .iter()
            .any(|c| c.key_id.as_deref() == Some(id.as_str())));

        assert!(s.delete(&id).unwrap(), "the row was there");
        assert!(!s.delete(&id).unwrap(), "a second delete matches nothing");
        assert!(
            s.authenticate(&key).is_err(),
            "a deleted secret cannot authenticate"
        );
        let kept = s
            .recent_calls(10)
            .unwrap()
            .into_iter()
            .find(|c| c.key_id.as_deref() == Some(id.as_str()))
            .expect("the audit row outlives the credential");
        assert_eq!(kept.key_label.as_deref(), Some("cleanup"));
    }

    /// A store written before the bookkeeping columns existed: opening it ADDS
    /// them in place and reads the old rows as unknown (`None`), rather than
    /// failing or inventing a value. This is the zero-migration promise the PG
    /// path shares with the file path, asserted on the file the operator has.
    #[test]
    fn a_pre_bookkeeping_store_is_upgraded_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let path = crate::meta::control_db_path(dir.path(), "api_keys");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE api_keys (id TEXT PRIMARY KEY, label TEXT NOT NULL,
                        secret_hash TEXT NOT NULL, created_at TEXT NOT NULL,
                        last_used_at TEXT, revoked_at TEXT,
                        scope TEXT NOT NULL DEFAULT 'any', view TEXT,
                        ro INTEGER NOT NULL DEFAULT 0);
                 INSERT INTO api_keys (id, label, secret_hash, created_at, scope)
                        VALUES ('legacyid', 'old', 'hash', '2026-01-01T00:00:00+08:00', 'any');",
            )
            .unwrap();
        }
        let s = ApiKeyStore::open(dir.path()).unwrap();
        let row = &s.list().unwrap()[0];
        assert_eq!(row.id, "legacyid");
        assert_eq!(row.owner, None);
        assert_eq!(row.note, None);
        assert_eq!(row.expires_at, None);
        assert_eq!(row.secret_hint, None);
        assert!(
            !row.secret_available,
            "a row from before the wrapped copy existed has nothing to reveal"
        );
        assert!(!row.expired, "a row with no deadline is not an expired one");
        // Opening it a second time is a no-op, not a duplicate-column failure.
        assert!(ApiKeyStore::open(dir.path()).is_ok());
    }
}
