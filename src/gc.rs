//! Offline orphan-object audit and reclaim for a LOCAL store.
//!
//! An object is an ORPHAN when nothing names its bytes anymore: the page
//! `<data-dir>/blocks/<2hex>/<key>` exists, no surviving view tree carries a
//! `node.data_ref = key`, and the cross-view ledger (`meta/_control/refs.db`)
//! does not book it either. That residue is produced by two documented
//! accidents:
//!
//! - a view tree removed out-of-band (`rm -r meta/<view>/`): its tree vanishes,
//!   so its blobs lose their last namer, but no unlink ever ran;
//! - a crash between `backend.create` and the node INSERT.
//!
//! The scan is deliberately OFFLINE (or at least snapshot-sound): it reads every
//! surviving tree directory and FAILS when one cannot be read, because a skipped
//! tree would make every blob it names look orphaned. `--apply` is
//! gated by the CLI on "no live mount of this store on this machine / no local
//! grovefs process using it", and never deletes an object younger than the
//! grace window.
//!
//! Striped layouts: a tree names `s<N>:<stripe>:<base>` while the bytes live on
//! data-server roots as `<base>#<i>` chunks. A chunk is KEPT when any tree names
//! a layout with that base; only chunks whose base is unknown to every tree are
//! reported as orphans. A sharded backend never materializes the logical key,
//! so the reverse confusion (deleting a live layout's bytes) cannot happen.
//!
//! The ledger is a second safety net: a key still booked in `refs.db` is
//! reported as `held` and NEVER deleted, even when no tree names it — that is
//! the documented over-count from an out-of-band tree removal. Run
//! `grovefs refs rebuild` first and the same object becomes reclaimable.
//!
//! The same verdict serves deployments whose trees are NOT local files: the
//! control plane reads a PG store where it lives ([`Picture`]) and
//! lists the objects through the data servers, so an operator on another machine
//! audits the deployment's real bytes instead of a `<data-dir>` that does not
//! exist on their host. Only the listing changes; [`audit`] is the one rule that
//! decides what may be deleted.

use rusqlite::{Connection, OpenFlags};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Object flavour, decided by the key's shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    /// A whole object named by its key (`<uuid>`, an imported key, ...).
    Plain,
    /// One `<base>#<i>` chunk of a striped layout living on a data-server root.
    Chunk,
}

impl ObjectKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ObjectKind::Plain => "plain",
            ObjectKind::Chunk => "chunk",
        }
    }
}

/// One orphan/held object, with everything the report needs.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub key: String,
    /// Exact on-disk page that would be removed.
    pub path: PathBuf,
    /// The `--data-dir` this page was found under.
    pub data_root: PathBuf,
    pub size: u64,
    pub mtime: SystemTime,
    pub kind: ObjectKind,
    /// Younger than the grace window: reported, never deleted this pass.
    pub within_grace: bool,
}

impl Candidate {
    pub fn kind_str(&self) -> &'static str {
        self.kind.as_str()
    }
}

/// Result of a scan (read-only, deletes nothing).
#[derive(Debug)]
pub struct Report {
    pub meta_root: PathBuf,
    pub data_roots: Vec<PathBuf>,
    pub views: Vec<String>,
    /// Distinct `data_ref` keys across every surviving tree.
    pub refs: usize,
    /// Distinct striped layouts (`s<N>:<stripe>:<base>`) among those refs.
    pub striped_layouts: usize,
    pub objects: usize,
    pub objects_bytes: u64,
    /// Objects kept because a tree names them (or their striped base).
    pub matched: usize,
    pub orphans: Vec<Candidate>,
    /// Unreferenced but still booked in `refs.db`: never deleted here.
    pub held: Vec<Candidate>,
    /// Entries deliberately left alone (unreadable/non-object/non-UTF8).
    pub skipped: Vec<String>,
    pub grace: Duration,
}

impl Report {
    pub fn orphan_bytes(&self) -> u64 {
        self.orphans.iter().map(|c| c.size).sum()
    }

    pub fn reclaimable(&self) -> usize {
        self.orphans.iter().filter(|c| !c.within_grace).count()
    }

    pub fn reclaimable_bytes(&self) -> u64 {
        self.orphans
            .iter()
            .filter(|c| !c.within_grace)
            .map(|c| c.size)
            .sum()
    }

    pub fn within_grace(&self) -> usize {
        self.orphans.len() - self.reclaimable()
    }

    pub fn held_bytes(&self) -> u64 {
        self.held.iter().map(|c| c.size).sum()
    }
}

/// Outcome of [`reclaim`].
#[derive(Debug, Default)]
pub struct Reclaimed {
    pub deleted: usize,
    pub bytes: u64,
    pub within_grace: usize,
    pub failed: Vec<String>,
}

/// Parse `--older-than`: a bare integer is seconds; suffixes are s/m/h/d
/// (case-insensitive). `0` disables the grace window.
pub fn parse_age(s: &str) -> Result<Duration, String> {
    let t = s.trim();
    if t.is_empty() {
        return Err("--older-than must be a duration like 30m, 24h, 7d, or 0".to_string());
    }
    let (digits, unit) = match t.char_indices().last() {
        Some((i, c)) if c.is_ascii_alphabetic() => (&t[..i], Some(c.to_ascii_lowercase())),
        _ => (t, None),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "bad duration '{s}' (use seconds, or a suffix s/m/h/d, e.g. 30m, 24h, 7d)"
        ));
    }
    let n: u64 = digits
        .parse()
        .map_err(|_| format!("duration '{s}' is out of range"))?;
    let mult = match unit {
        None | Some('s') => 1,
        Some('m') => 60,
        Some('h') => 60 * 60,
        Some('d') => 24 * 60 * 60,
        Some(c) => {
            return Err(format!(
                "unknown duration unit '{c}' in '{s}' (use s/m/h/d)"
            ))
        }
    };
    Ok(Duration::from_secs(n.saturating_mul(mult)))
}

/// How long ago `t` was, in seconds (0 for a future timestamp).
pub fn age_secs(t: SystemTime) -> u64 {
    SystemTime::now()
        .duration_since(t)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn older_than(t: SystemTime, age: Duration) -> bool {
    if age.is_zero() {
        return true;
    }
    match SystemTime::now().duration_since(t) {
        Ok(d) => d >= age,
        // A timestamp in the future is never "old": keep the object.
        Err(_) => false,
    }
}

/// `<base>#<i>` -> `Some(base)`; anything else (including a non-numeric
/// suffix) is not a chunk name.
fn chunk_base(key: &str) -> Option<&str> {
    let (base, idx) = key.rsplit_once('#')?;
    if base.is_empty() || idx.is_empty() || !idx.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(base)
}

/// `s<N>:<stripe>[:<fp>]:<base>` -> `Some(base)`. Delegates to the ONE grammar
/// reader in `backend::sharded` — a local re-parse here once silently missed
/// the identity-pinned 4-field form and made every striped chunk look orphaned.
fn layout_base(key: &str) -> Option<String> {
    crate::backend::sharded::layout_base(key)
}

/// Every physical view tree this SQLite store holds (sorted). One enumerator
/// ([`crate::meta::list_view_trees`]) decides what a tree is, and the layout
/// guard runs FIRST because this list is the delete decision's input: a flat v1
/// directory would enumerate as EMPTY under layout v2, every live blob would
/// look orphaned, and `--apply` would reclaim the store.
pub fn physical_views(meta_root: &Path) -> Result<Vec<String>, String> {
    crate::meta::layout_guard(meta_root)?;
    crate::meta::require_meta_dir(meta_root)?;
    Ok(crate::meta::list_view_trees(meta_root))
}

/// The tree side of a [`Picture`]: every surviving view and the content keys
/// (plus striped layout bases) they name.
pub struct Refs {
    pub views: Vec<String>,
    pub keys: HashSet<String>,
    pub striped: HashSet<String>,
}

impl Refs {
    /// Build the tree side from an already-read key set. The PG arm
    /// hands over decoded content keys, so the striped-base rule has to be
    /// applied here — identically to [`collect_refs`], which is the whole point
    /// of every backend sharing one [`Picture`].
    pub fn from_keys(views: Vec<String>, keys: impl IntoIterator<Item = String>) -> Self {
        let mut striped = HashSet::new();
        let mut set = HashSet::new();
        for k in keys {
            if let Some(base) = layout_base(&k) {
                striped.insert(base);
            }
            set.insert(k);
        }
        Self {
            views,
            keys: set,
            striped,
        }
    }
}

/// Union of every surviving tree's DISTINCT `data_ref` values. A tree that
/// cannot be opened aborts the scan: skipping it would misreport its blobs as
/// orphans, and this module's whole contract is "never guess when deleting".
///
/// The same contract covers a scan that opens but cannot be FINISHED. Every row
/// this loop fails to read is a reference that goes missing, and a missing
/// reference is a delete licence, so a per-row error aborts just like a missing
/// file does.
fn collect_refs(meta_root: &Path) -> Result<Refs, String> {
    crate::meta::layout_guard(meta_root)?;
    // A MISSING metadata root enumerates as "no trees", and that empty list is
    // the delete decision: every object in the data root would read as an
    // orphan. Refuse the path instead of reclaiming a store over a typo.
    crate::meta::require_meta_dir(meta_root)?;
    let mut views = Vec::new();
    let mut keys = HashSet::new();
    let mut striped = HashSet::new();
    for name in crate::meta::list_view_trees(meta_root) {
        let p = crate::meta::view_db_path(meta_root, &name);
        let conn = Connection::open_with_flags(&p, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| format!("cannot read view tree {}: {e}", p.display()))?;
        conn.busy_timeout(Duration::from_millis(5000))
            .map_err(|e| format!("cannot configure {}: {e}", p.display()))?;
        let mut stmt = conn
            .prepare("SELECT DISTINCT data_ref FROM node WHERE data_ref IS NOT NULL")
            .map_err(|e| {
                format!(
                    "cannot read view tree {} (not a view tree?): {e}",
                    p.display()
                )
            })?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| format!("cannot read view tree {}: {e}", p.display()))?;
        for dr in rows {
            let dr = dr.map_err(|e| {
                format!(
                    "cannot read every reference in view tree {}: {e}",
                    p.display()
                )
            })?;
            if let Some(base) = layout_base(&dr) {
                striped.insert(base);
            }
            keys.insert(dr);
        }
        views.push(name);
    }
    views.sort();
    Ok(Refs {
        views,
        keys,
        striped,
    })
}

/// The ledger side of a [`Picture`]: keys the cross-view ledger still books.
pub struct Ledger {
    pub keys: HashSet<String>,
    pub striped: HashSet<String>,
}

impl Ledger {
    /// Build the ledger side from an already-read holder set (`holders > 0`).
    pub fn from_keys(keys: impl IntoIterator<Item = String>) -> Self {
        let mut striped = HashSet::new();
        let mut set = HashSet::new();
        for k in keys {
            if let Some(base) = layout_base(&k) {
                striped.insert(base);
            }
            set.insert(k);
        }
        Self { keys: set, striped }
    }
}

/// Keys the cross-view ledger still books (`holders > 0`). A missing or
/// table-less ledger means "no holds", never an error — but only when the probe
/// actually ANSWERED. `rusqlite::Error::QueryReturnedNoRows` is the empty result
/// that means "no such table"; any other failure means the ledger could not be
/// read at all, and reading it as "no holds" would hand every `Held` blob a
/// delete ticket on a busy or damaged day.
fn collect_ledger(meta_root: &Path) -> Result<Ledger, String> {
    let p = crate::meta::control_db_path(meta_root, "refs");
    let mut keys = HashSet::new();
    let mut striped = HashSet::new();
    if !p.is_file() {
        return Ok(Ledger { keys, striped });
    }
    let conn = Connection::open_with_flags(&p, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("cannot read the ledger {}: {e}", p.display()))?;
    conn.busy_timeout(Duration::from_millis(5000))
        .map_err(|e| format!("cannot configure {}: {e}", p.display()))?;
    let has_table = match conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name='holders'",
        [],
        |_| Ok(()),
    ) {
        Ok(()) => true,
        Err(rusqlite::Error::QueryReturnedNoRows) => false,
        Err(e) => {
            return Err(format!(
                "cannot probe the ledger {} for its holders table: {e}",
                p.display()
            ));
        }
    };
    if !has_table {
        return Ok(Ledger { keys, striped });
    }
    let mut stmt = conn
        .prepare("SELECT data_ref FROM holders WHERE holders > 0")
        .map_err(|e| format!("cannot read the ledger {}: {e}", p.display()))?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| format!("cannot read the ledger {}: {e}", p.display()))?;
    for dr in rows {
        // A dropped holder row is a blob that stops looking booked, which the
        // verdict then reports as a free-to-delete orphan.
        let dr = dr.map_err(|e| {
            format!("cannot read every holder in the ledger {}: {e}", p.display())
        })?;
        if let Some(base) = layout_base(&dr) {
            striped.insert(base);
        }
        keys.insert(dr);
    }
    Ok(Ledger { keys, striped })
}

/// What the surviving trees name and what the shared ledger books — the two
/// halves every deletion verdict needs, with no assumption about WHERE the trees
/// live.
///
/// The SQLite arm fills this from the tree directories under `meta/`
/// ([`picture_sqlite`]); the control plane fills it from a PG schema set.
/// Keeping the two sets identical is what lets one deployment audit be the same
/// decision in a file store and a database.
pub struct Picture {
    pub refs: Refs,
    pub ledger: Ledger,
}

/// Read the [`Picture`] of a local store: every tree directory under `<meta>`
/// and `meta/_control/refs.db`. A tree that cannot be read aborts (the same
/// refusal [`scan`] makes).
pub fn picture_sqlite(meta_root: &Path) -> Result<Picture, String> {
    Ok(Picture {
        refs: collect_refs(meta_root)?,
        ledger: collect_ledger(meta_root)?,
    })
}

/// One judged object as a report needs it: no path, because the bytes may live
/// on a data server that no path on this host can name.
#[derive(Debug, Clone)]
pub struct Judged {
    pub key: String,
    pub size: u64,
    pub mtime: SystemTime,
    pub kind: ObjectKind,
    pub within_grace: bool,
}

impl Judged {
    pub fn kind_str(&self) -> &'static str {
        self.kind.as_str()
    }
}

/// Outcome of [`audit`]: the totals a report states plus the two object lists.
#[derive(Debug, Default)]
pub struct Audit {
    pub objects: usize,
    pub objects_bytes: u64,
    pub matched: usize,
    pub orphans: Vec<Judged>,
    /// Unreferenced but still booked: never deleted by any caller.
    pub held: Vec<Judged>,
}

impl Audit {
    pub fn orphan_bytes(&self) -> u64 {
        self.orphans.iter().map(|c| c.size).sum()
    }

    pub fn reclaimable(&self) -> usize {
        self.orphans.iter().filter(|c| !c.within_grace).count()
    }

    pub fn reclaimable_bytes(&self) -> u64 {
        self.orphans
            .iter()
            .filter(|c| !c.within_grace)
            .map(|c| c.size)
            .sum()
    }

    pub fn within_grace(&self) -> usize {
        self.orphans.len() - self.reclaimable()
    }

    pub fn held_bytes(&self) -> u64 {
        self.held.iter().map(|c| c.size).sum()
    }
}

/// Judge a listed object set against a [`Picture`].
///
/// This is the ONE rule both listings share: the local [`scan`] walks
/// `<data-dir>/blocks` and the control plane walks a data server's object pages,
/// and both hand the same `(key, size, mtime)` triples here. A new listing path
/// therefore cannot invent a laxer rule than the one an offline scan applies.
pub fn audit(
    objects: impl IntoIterator<Item = (String, u64, SystemTime)>,
    pic: &Picture,
    grace: Duration,
) -> Audit {
    let mut out = Audit::default();
    for (key, size, mtime) in objects {
        out.objects += 1;
        out.objects_bytes = out.objects_bytes.saturating_add(size);
        let judged = |kind| Judged {
            key: key.clone(),
            size,
            mtime,
            kind,
            within_grace: !older_than(mtime, grace),
        };
        match verdict(&key, &pic.refs, &pic.ledger) {
            Verdict::Referenced => out.matched += 1,
            Verdict::Held(kind) => out.held.push(judged(kind)),
            Verdict::Orphan(kind) => out.orphans.push(judged(kind)),
        }
    }
    out.orphans
        .sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.key.cmp(&b.key)));
    out.held
        .sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.key.cmp(&b.key)));
    out
}

enum Verdict {
    Referenced,
    Held(ObjectKind),
    Orphan(ObjectKind),
}

fn verdict(key: &str, refs: &Refs, ledger: &Ledger) -> Verdict {
    if refs.keys.contains(key) {
        return Verdict::Referenced;
    }
    if let Some(base) = chunk_base(key) {
        if refs.striped.contains(base) {
            return Verdict::Referenced;
        }
        if ledger.striped.contains(base) {
            return Verdict::Held(ObjectKind::Chunk);
        }
        return Verdict::Orphan(ObjectKind::Chunk);
    }
    if ledger.keys.contains(key) {
        return Verdict::Held(ObjectKind::Plain);
    }
    Verdict::Orphan(ObjectKind::Plain)
}

fn scan_root(
    blocks: &Path,
    data_root: &Path,
    refs: &Refs,
    ledger: &Ledger,
    grace: Duration,
    rep: &mut Report,
) -> Result<(), String> {
    let rd = match fs::read_dir(blocks) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            rep.skipped.push(format!(
                "{}: no blocks/ directory under this data root (wrong --data-dir?)",
                data_root.display()
            ));
            return Ok(());
        }
        Err(e) => return Err(format!("cannot list {}: {e}", blocks.display())),
    };
    for bucket in rd {
        // A dropped bucket hides objects instead of inventing them, so it cannot
        // cause a deletion — but it does shrink the report, and a report that
        // under-counts in silence is not one an operator can act on. Say so in
        // `skipped`, the way every other deliberate pass-over is recorded.
        let bucket = match bucket {
            Ok(b) => b,
            Err(e) => {
                rep.skipped
                    .push(format!("{}: readdir: {e}", blocks.display()));
                continue;
            }
        };
        let bp = bucket.path();
        let bmd = match fs::symlink_metadata(&bp) {
            Ok(m) => m,
            Err(e) => {
                rep.skipped.push(format!("{}: {e}", bp.display()));
                continue;
            }
        };
        if !bmd.is_dir() {
            // The backend only ever puts pages inside bucket directories; a
            // loose file here is foreign and is never deleted.
            rep.skipped
                .push(format!("{}: file outside the bucket layout", bp.display()));
            continue;
        }
        let entries = match fs::read_dir(&bp) {
            Ok(e) => e,
            Err(e) => {
                rep.skipped.push(format!("{}: {e}", bp.display()));
                continue;
            }
        };
        for entry in entries {
            let ent = match entry {
                Ok(e) => e,
                Err(e) => {
                    rep.skipped
                        .push(format!("{}: readdir: {e}", bp.display()));
                    continue;
                }
            };
            let p = ent.path();
            let md = match fs::symlink_metadata(&p) {
                Ok(m) => m,
                Err(e) => {
                    rep.skipped.push(format!("{}: {e}", p.display()));
                    continue;
                }
            };
            if !md.is_file() {
                rep.skipped.push(format!(
                    "{}: not a regular file (symlink or directory)",
                    p.display()
                ));
                continue;
            }
            let Some(key) = ent.file_name().to_str().map(str::to_string) else {
                rep.skipped
                    .push(format!("{}: object name is not valid UTF-8", p.display()));
                continue;
            };
            rep.objects += 1;
            rep.objects_bytes = rep.objects_bytes.saturating_add(md.len());
            let mtime = md.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            match verdict(&key, refs, ledger) {
                Verdict::Referenced => rep.matched += 1,
                Verdict::Held(kind) => rep.held.push(Candidate {
                    key,
                    path: p,
                    data_root: data_root.to_path_buf(),
                    size: md.len(),
                    mtime,
                    kind,
                    within_grace: !older_than(mtime, grace),
                }),
                Verdict::Orphan(kind) => rep.orphans.push(Candidate {
                    key,
                    path: p,
                    data_root: data_root.to_path_buf(),
                    size: md.len(),
                    mtime,
                    kind,
                    within_grace: !older_than(mtime, grace),
                }),
            }
        }
    }
    Ok(())
}

/// Scan `data_roots` against the trees under `meta_root` (read-only).
pub fn scan(meta_root: &Path, data_roots: &[PathBuf], grace: Duration) -> Result<Report, String> {
    let pic = picture_sqlite(meta_root)?;
    let refs = &pic.refs;
    let ledger = &pic.ledger;
    let mut rep = Report {
        meta_root: meta_root.to_path_buf(),
        data_roots: Vec::new(),
        views: refs.views.clone(),
        refs: refs.keys.len(),
        striped_layouts: refs.striped.len(),
        objects: 0,
        objects_bytes: 0,
        matched: 0,
        orphans: Vec::new(),
        held: Vec::new(),
        skipped: Vec::new(),
        grace,
    };
    let mut seen = HashSet::new();
    for root in data_roots {
        let canon = fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        if !seen.insert(canon.clone()) {
            continue;
        }
        rep.data_roots.push(root.clone());
        scan_root(&canon.join("blocks"), root, refs, ledger, grace, &mut rep)?;
    }
    rep.orphans
        .sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.key.cmp(&b.key)));
    rep.held
        .sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.key.cmp(&b.key)));
    Ok(rep)
}

/// Delete the candidates that are old enough; idempotent per page (a missing
/// file is not an error). Held candidates are never passed here.
pub fn reclaim(cands: &[Candidate], age: Duration) -> Reclaimed {
    let mut out = Reclaimed::default();
    for c in cands {
        if !older_than(c.mtime, age) {
            out.within_grace += 1;
            continue;
        }
        match fs::remove_file(&c.path) {
            Ok(()) => {
                out.deleted += 1;
                out.bytes = out.bytes.saturating_add(c.size);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Someone else already removed it: treat as reclaimed.
                out.deleted += 1;
            }
            Err(e) => out.failed.push(format!("{}: {e}", c.key)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::{MetaEngine, ROOT_INO};
    use std::io::Write;

    fn set_age(p: &Path, age: Duration) {
        let f = fs::OpenOptions::new().write(true).open(p).unwrap();
        f.set_modified(SystemTime::now() - age).unwrap();
    }

    #[test]
    fn ages_parse_with_units_and_reject_junk() {
        assert_eq!(parse_age("0").unwrap(), Duration::ZERO);
        assert_eq!(parse_age("90").unwrap(), Duration::from_secs(90));
        assert_eq!(parse_age("30m").unwrap(), Duration::from_secs(1800));
        assert_eq!(parse_age("24h").unwrap(), Duration::from_secs(86400));
        assert_eq!(parse_age(" 7D ").unwrap(), Duration::from_secs(7 * 86400));
        assert!(parse_age("").is_err());
        assert!(parse_age("h").is_err());
        assert!(parse_age("12x").is_err());
        assert!(parse_age("-1h").is_err());
    }

    #[test]
    fn key_shapes_match_the_sharded_backend() {
        assert_eq!(
            layout_base("s2:1024:abcd-uuid"),
            Some("abcd-uuid".to_string())
        );
        // The identity-pinned 4-field form (a `--member-id` stripe): the GC side
        // must read the SAME base the data plane names its chunk files by, or
        // every striped chunk of such a deployment looks orphaned (the drift a
        // local re-parse once caused).
        assert_eq!(
            layout_base("s2:16777216:692558b056101a44:f0739fca-5dfd-4b92-8ed0-2995f070dcdc"),
            Some("f0739fca-5dfd-4b92-8ed0-2995f070dcdc".to_string())
        );
        assert_eq!(
            layout_base("s1:1:a:b"),
            Some("b".to_string()),
            "a single hex digit is a valid fingerprint: 4-field identity-pinned"
        );
        assert_eq!(layout_base("s0:1:x"), None, "N=0 is not a layout");
        assert_eq!(layout_base("s2:0:x"), None, "stripe=0 is not a layout");
        assert_eq!(layout_base("s2:x:y"), None);
        assert_eq!(layout_base("uuid-1234"), None);

        assert_eq!(chunk_base("abcd-uuid#0"), Some("abcd-uuid"));
        assert_eq!(chunk_base("abcd-uuid#123"), Some("abcd-uuid"));
        assert_eq!(chunk_base("abcd-uuid#x"), None);
        assert_eq!(chunk_base("abcd-uuid"), None);
        assert_eq!(chunk_base("#0"), None);
    }

    #[test]
    fn scan_separates_referenced_orphan_held_and_striped_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("store");
        let meta = base.join("meta");
        fs::create_dir_all(meta.join("team")).unwrap();
        {
            let e = MetaEngine::open(&meta.join("team/team.db")).unwrap();
            e.create_node(ROOT_INO, "live", false, Some("k-live"), 0o644, 1000, 1000)
                .unwrap();
            e.create_node(
                ROOT_INO,
                "striped",
                false,
                Some("s2:1024:base-live"),
                0o644,
                1000,
                1000,
            )
            .unwrap();
        }
        crate::meta::rebuild_ledger(&base).unwrap();
        // A stale holder no surviving tree names: reported as held, not deleted.
        let conn = Connection::open(crate::meta::control_db_path(&base, "refs")).unwrap();
        conn.execute(
            "INSERT INTO holders (data_ref, holders) VALUES ('k-held', 1)",
            [],
        )
        .unwrap();
        drop(conn);

        let blocks = base.join("blocks").join("aa");
        fs::create_dir_all(&blocks).unwrap();
        for k in [
            "k-live",
            "k-orphan",
            "base-live#0",
            "base-orphan#0",
            "k-held",
        ] {
            fs::File::create(blocks.join(k))
                .unwrap()
                .write_all(b"x")
                .unwrap();
        }

        let data_roots = [base.clone()];
        let rep = scan(&base, &data_roots, Duration::ZERO).unwrap();
        assert_eq!(rep.views, vec!["team"]);
        assert_eq!(rep.refs, 2);
        assert_eq!(rep.striped_layouts, 1);
        assert_eq!(rep.objects, 5);
        assert_eq!(rep.matched, 2, "k-live and base-live#0 are referenced");
        let orphans: Vec<&str> = rep.orphans.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(orphans.len(), 2, "{orphans:?}");
        assert!(orphans.contains(&"k-orphan"));
        assert!(orphans.contains(&"base-orphan#0"));
        assert_eq!(rep.held.len(), 1);
        assert_eq!(rep.held[0].key, "k-held");
        assert_eq!(rep.held[0].kind, ObjectKind::Plain);

        // The control plane judges a data server's listing through `audit`
        // instead of walking a local tree: the SAME keys must land in the same
        // buckets, or a remote `gc --apply` would delete by a different rule
        // than the offline scan the operator validated with.
        let pic = picture_sqlite(&base).unwrap();
        let listed = [
            "k-live",
            "k-orphan",
            "base-live#0",
            "base-orphan#0",
            "k-held",
        ]
        .iter()
        .map(|k| (k.to_string(), 1u64, SystemTime::UNIX_EPOCH));
        let aud = audit(listed, &pic, Duration::ZERO);
        assert_eq!(aud.objects, 5);
        assert_eq!(aud.matched, 2);
        let mut k: Vec<&str> = aud.orphans.iter().map(|c| c.key.as_str()).collect();
        k.sort();
        assert_eq!(k, vec!["base-orphan#0", "k-orphan"]);
        assert_eq!(aud.held.len(), 1);
        assert_eq!(aud.held[0].kind, ObjectKind::Plain);
        assert_eq!(aud.orphan_bytes(), 2);
    }

    #[test]
    fn an_unreadable_view_tree_aborts_instead_of_faking_orphans() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("store/meta/broken");
        fs::create_dir_all(&meta).unwrap();
        fs::write(meta.join("broken.db"), b"not a sqlite database").unwrap();
        let err = scan(
            &dir.path().join("store"),
            &[dir.path().join("store")],
            Duration::ZERO,
        )
        .unwrap_err();
        assert!(err.contains("broken.db"), "{err}");
    }

    /// H6: a damaged ledger must not be read as an EMPTY one. The "does the
    /// holders table exist" probe used `query_row(..).is_ok()`, so any failure
    /// — busy, corrupt, unreadable header — answered "nothing is booked", and a
    /// blob that was only held by the ledger (`Held`, never deleted by design)
    /// dropped straight through to `Orphan`, which is what `gc --apply` removes.
    #[test]
    fn an_unreadable_ledger_is_not_read_as_an_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("store");
        let meta = base.join("meta");
        fs::create_dir_all(meta.join("team")).unwrap();
        {
            let e = MetaEngine::open(&meta.join("team/team.db")).unwrap();
            e.create_node(ROOT_INO, "live", false, Some("k-live"), 0o644, 1000, 1000)
                .unwrap();
        }
        crate::meta::rebuild_ledger(&base).unwrap();
        fs::write(
            crate::meta::control_db_path(&base, "refs"),
            b"not a sqlite database at all, longer than a header",
        )
        .unwrap();
        let blocks = base.join("blocks").join("aa");
        fs::create_dir_all(&blocks).unwrap();
        fs::File::create(blocks.join("k-orphan")).unwrap();

        // Before the fix this returned Ok: the ledger read as empty and the scan
        // went on to hand out verdicts built on it.
        let err = scan(&base, std::slice::from_ref(&base), Duration::ZERO).unwrap_err();
        assert!(err.contains("refs.db"), "{err}");
    }

    /// H6, the reference side: a row that cannot be read used to be dropped by
    /// `rows.flatten()`, so the scan reported a smaller `refs` set than the tree
    /// actually holds and every blob named only by a dropped row became an
    /// orphan. Partial knowledge is not a delete licence.
    #[test]
    fn an_unreadable_reference_row_aborts_the_scan() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("store");
        let meta = base.join("meta");
        fs::create_dir_all(meta.join("team")).unwrap();
        // Hand-written, because the column needs BLOB affinity for the value to
        // come back as an INTEGER at all: the production schema's TEXT affinity
        // coerces an integer to text on the way in, and the row then reads fine.
        {
            let conn = Connection::open(meta.join("team/team.db")).unwrap();
            conn.execute("CREATE TABLE node (data_ref BLOB)", [])
                .unwrap();
            conn.execute("INSERT INTO node (data_ref) VALUES ('k-live')", [])
                .unwrap();
            conn.execute("INSERT INTO node (data_ref) VALUES (12345)", [])
                .unwrap();
        }
        let blocks = base.join("blocks").join("aa");
        fs::create_dir_all(&blocks).unwrap();
        for k in ["k-live", "k-second"] {
            fs::File::create(blocks.join(k)).unwrap();
        }

        let err = scan(&base, std::slice::from_ref(&base), Duration::ZERO).unwrap_err();
        assert!(err.contains("cannot read every reference"), "{err}");
    }

    /// The other side of the same hunk: "the ledger has no holders table" IS an
    /// answer, not a failure. A store that has never shared a blob still scans.
    #[test]
    fn a_ledger_without_a_holders_table_is_empty_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("store");
        let meta = base.join("meta");
        fs::create_dir_all(meta.join("team")).unwrap();
        {
            let e = MetaEngine::open(&meta.join("team/team.db")).unwrap();
            e.create_node(ROOT_INO, "live", false, Some("k-live"), 0o644, 1000, 1000)
                .unwrap();
        }
        fs::create_dir_all(meta.join("_control")).unwrap();
        let ledger = crate::meta::control_db_path(&base, "refs");
        // Start from a file we control: the point is a database that exists and
        // answers the probe with "no such table", which is a fact about the store,
        // not a read failure.
        let _ = fs::remove_file(&ledger);
        Connection::open(&ledger)
            .unwrap()
            .execute_batch("CREATE TABLE unrelated (x)")
            .unwrap();
        let blocks = base.join("blocks").join("aa");
        fs::create_dir_all(&blocks).unwrap();
        fs::File::create(blocks.join("k-live")).unwrap();
        fs::File::create(blocks.join("k-orphan")).unwrap();

        let rep = scan(&base, std::slice::from_ref(&base), Duration::ZERO).unwrap();
        assert_eq!(rep.matched, 1, "k-live is referenced");
        assert_eq!(rep.held.len(), 0, "an unbooked ledger holds nothing");
        assert_eq!(rep.orphans.len(), 1);
        assert_eq!(rep.orphans[0].key, "k-orphan");
    }

    #[test]
    fn reclaim_respects_the_grace_window() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old");
        let young = dir.path().join("young");
        fs::write(&old, b"old").unwrap();
        fs::write(&young, b"young").unwrap();
        set_age(&old, Duration::from_secs(2 * 3600));
        let cand = |p: &Path, size: u64| Candidate {
            key: p.file_name().unwrap().to_string_lossy().into_owned(),
            path: p.to_path_buf(),
            data_root: dir.path().to_path_buf(),
            size,
            mtime: fs::metadata(p).unwrap().modified().unwrap(),
            kind: ObjectKind::Plain,
            within_grace: false,
        };
        let out = reclaim(&[cand(&old, 3), cand(&young, 5)], Duration::from_secs(3600));
        assert_eq!(out.deleted, 1);
        assert_eq!(out.bytes, 3);
        assert_eq!(out.within_grace, 1);
        assert!(!old.exists());
        assert!(young.exists());
    }
}
