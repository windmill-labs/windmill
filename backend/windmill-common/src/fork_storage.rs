//! Where a workspace's object keys live in a storage it may share with its fork ancestors.
//!
//! A fork that isolates a storage (a `fork_storage_namespace` row) writes logical key `k` at
//! `__wm_forks/<fork segment>/k` and reads `k` from the first of its own and its ancestors'
//! locations that has it. Everything under `__wm_forks/` is reachable only through the areas of
//! the workspace's own chain, which is also what DuckLake's fork namespaces live in: those keys
//! arrive already prefixed and pass through unchanged. Workspace volumes (`volumes/`) are written
//! only by the volume code; a key under them is readable only through a mapping granted that
//! one volume ([`ForkStorageKeys::with_volume_reads`]).

use std::sync::Arc;

use quick_cache::sync::Cache;

use crate::error::{Error, Result};
use crate::workspaces::{
    fork_data_dir_segment, lfs_entry_storage_ref, workspace_with_fork_ancestors,
    FORK_DUCKLAKE_DATA_DIR,
};
use crate::DB;

/// How one workspace's logical keys map to physical keys in one of its storages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkStorageKeys {
    /// Prefix of every write: `__wm_forks/<segment>/` in an isolating fork, `""` otherwise.
    write_prefix: String,
    /// Prefixes a read tries in order, nearest first.
    read_prefixes: Vec<String>,
    /// `__wm_forks/<segment>/` of this workspace, writable as is.
    own_area: String,
    /// The fork areas of this workspace and its ancestors, readable as is.
    readable_areas: Vec<String>,
    /// `volumes/<workspace>/<volume>`, readable (and listable) as is: volumes are not mapped.
    volume_read_area: Option<String>,
}

/// A listing request translated to the physical storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListMapping {
    pub physical_prefix: String,
    /// Stripped from each physical key to get the logical key returned to the caller.
    strip: String,
    /// Logical keys under `__wm_forks/` or `volumes/` are dropped: each is reached only by
    /// listing that area itself.
    hide_reserved_areas: bool,
}

impl ListMapping {
    /// Whether listed keys differ from what the caller may see: false lets a listing response
    /// be passed through untouched.
    pub fn rewrites(&self) -> bool {
        let fork_dir = format!("{FORK_DUCKLAKE_DATA_DIR}/");
        let volumes_dir = format!("{VOLUMES_DIR}/");
        !self.strip.is_empty()
            || (self.hide_reserved_areas
                && (fork_dir.starts_with(&self.physical_prefix)
                    || volumes_dir.starts_with(&self.physical_prefix)))
    }

    /// The physical form of a logical key of this listing, e.g. a start-after cursor.
    pub fn physical_key(&self, logical: &str) -> String {
        format!("{}{logical}", self.strip)
    }

    /// The logical key for a listed physical key, or None when the caller must not see it.
    pub fn logical_key(&self, physical: &str) -> Option<String> {
        let logical = physical.strip_prefix(self.strip.as_str())?;
        if self.hide_reserved_areas && (in_fork_area(logical) || in_volume_area(logical)) {
            return None;
        }
        Some(logical.to_string())
    }
}

/// Top-level directory of workspace volume objects (`volumes/<workspace>/...`), written with the
/// storage's own client by the volume routes and the worker, under the volumes' own permissions.
pub const VOLUMES_DIR: &str = "volumes";

fn in_dir(key: &str, dir: &str) -> bool {
    key.strip_prefix(dir)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn in_fork_area(key: &str) -> bool {
    in_dir(key, FORK_DUCKLAKE_DATA_DIR)
}

fn in_volume_area(key: &str) -> bool {
    in_dir(key, VOLUMES_DIR)
}

/// A volume's objects, its link manifest included, are restored into the jobs of everyone who
/// may use it, so they follow the volume's permissions rather than the storage's.
fn volume_refused(key: &str) -> Error {
    Error::NotAuthorized(format!(
        "`{key}` is in the workspace volumes area (`{VOLUMES_DIR}/`), which only volumes write: \
         read a volume's files as a user of that volume through `{VOLUMES_DIR}/<workspace>/<volume>/`, \
         and keep other objects outside `{VOLUMES_DIR}/`"
    ))
}

fn fork_area(w_id: &str) -> String {
    format!("{FORK_DUCKLAKE_DATA_DIR}/{}/", fork_data_dir_segment(w_id))
}

fn forbidden(key: &str) -> Error {
    Error::NotAuthorized(format!(
        "`{key}` is in another workspace's fork namespace (`{FORK_DUCKLAKE_DATA_DIR}/`)"
    ))
}

/// The S3 proxy forwards mapped keys in a URL, where clients and signers collapse `.` and `..`
/// segments: `<fork area>../../k` would reach the parent's `k`.
fn reject_dot_segments(key: &str) -> Result<&str> {
    let key = key.trim_start_matches('/');
    if key.split('/').any(|s| s == "." || s == "..") {
        return Err(Error::BadRequest(format!(
            "`{key}` has a `.` or `..` path segment, which object storage keys may not use here"
        )));
    }
    Ok(key)
}

/// One workspace of a fork chain, nearest first, as the storage mapping needs it.
#[derive(Debug, Clone)]
pub struct ChainLink {
    pub w_id: String,
    /// Identity of the storage in this workspace's settings (`lfs_entry_storage_ref`).
    pub storage_ref: Option<String>,
    pub isolated: bool,
}

impl ForkStorageKeys {
    /// The mapping of `chain[0]`. Reads stop at the first ancestor whose storage is a different
    /// one: its keys are not in this bucket.
    pub fn from_chain(chain: &[ChainLink]) -> Self {
        let own = &chain[0];
        let mut read_prefixes = vec![];
        let mut reached_root = true;
        for link in chain {
            if link.storage_ref != own.storage_ref {
                reached_root = false;
                break;
            }
            if link.isolated {
                read_prefixes.push(fork_area(&link.w_id));
            }
        }
        if reached_root || read_prefixes.is_empty() {
            read_prefixes.push(String::new());
        }
        Self {
            write_prefix: read_prefixes[0].clone(),
            read_prefixes,
            own_area: fork_area(&own.w_id),
            readable_areas: chain.iter().map(|l| fork_area(&l.w_id)).collect(),
            volume_read_area: None,
        }
    }

    /// The same mapping, also reading `volumes/<w_id>/<volume>`. The caller must have checked
    /// that the requester may use that volume.
    pub fn with_volume_reads(&self, w_id: &str, volume: &str) -> Self {
        Self { volume_read_area: Some(format!("{VOLUMES_DIR}/{w_id}/{volume}")), ..self.clone() }
    }

    fn volume_readable(&self, key: &str) -> Result<()> {
        match &self.volume_read_area {
            Some(area) if in_dir(key, area) => Ok(()),
            _ => Err(volume_refused(key)),
        }
    }

    /// Whether logical keys map to themselves (only the fork-area boundary applies).
    pub fn is_identity(&self) -> bool {
        self.write_prefix.is_empty() && self.read_prefixes.len() == 1
    }

    /// The same mapping with reads confined to the workspace's own copy, for sizing what a
    /// write replaces: an ancestor's object is not overwritten by it.
    pub fn own_only(&self) -> Self {
        Self { read_prefixes: vec![self.write_prefix.clone()], ..self.clone() }
    }

    /// The physical key a write (put, multipart, delete, copy destination) of `key` goes to.
    pub fn write_key(&self, key: &str) -> Result<String> {
        let key = reject_dot_segments(key)?;
        if in_volume_area(key) {
            return Err(volume_refused(key));
        }
        if in_fork_area(key) {
            return if key.starts_with(&self.own_area) {
                Ok(key.to_string())
            } else {
                Err(forbidden(key))
            };
        }
        Ok(format!("{}{key}", self.write_prefix))
    }

    /// The physical keys a read of `key` tries, in order, until one exists.
    pub fn read_keys(&self, key: &str) -> Result<Vec<String>> {
        let key = reject_dot_segments(key)?;
        if in_volume_area(key) {
            self.volume_readable(key)?;
            return Ok(vec![key.to_string()]);
        }
        if in_fork_area(key) {
            return if self.readable_areas.iter().any(|a| key.starts_with(a)) {
                Ok(vec![key.to_string()])
            } else {
                Err(forbidden(key))
            };
        }
        Ok(self
            .read_prefixes
            .iter()
            .map(|p| format!("{p}{key}"))
            .collect())
    }

    /// A listing of `prefix` covers this workspace's own objects only: an isolating fork does
    /// not list its ancestors' keys.
    pub fn list(&self, prefix: &str) -> Result<ListMapping> {
        let prefix = reject_dot_segments(prefix)?;
        let in_reserved_area = if in_volume_area(prefix) {
            self.volume_readable(prefix)?;
            true
        } else if in_fork_area(prefix) {
            if !self.readable_areas.iter().any(|a| prefix.starts_with(a)) {
                return Err(forbidden(prefix));
            }
            true
        } else {
            false
        };
        if in_reserved_area {
            return Ok(ListMapping {
                physical_prefix: prefix.to_string(),
                strip: String::new(),
                hide_reserved_areas: false,
            });
        }
        Ok(ListMapping {
            physical_prefix: format!("{}{prefix}", self.write_prefix),
            strip: self.write_prefix.clone(),
            hide_reserved_areas: true,
        })
    }
}

lazy_static::lazy_static! {
    static ref FORK_STORAGE_KEYS_CACHE: Cache<(String, String), (Arc<ForkStorageKeys>, i64)> =
        Cache::new(1000);
}

/// Drop the cached mappings of a workspace whose isolation rows or lineage just changed.
pub fn invalidate_fork_storage_keys_cache(w_id: &str) {
    FORK_STORAGE_KEYS_CACHE.retain(|(w, _), _| w != w_id);
}

pub fn clear_fork_storage_keys_cache() {
    FORK_STORAGE_KEYS_CACHE.clear();
}

/// `storage` as the registry keys it: '' for the default storage.
pub fn registry_storage_name(storage: Option<&str>) -> &str {
    match storage {
        None | Some("") | Some(windmill_types::s3::DEFAULT_STORAGE) => "",
        Some(s) => s,
    }
}

/// The storage entry named `storage` (registry form) in a `large_file_storage` value.
pub fn lfs_entry<'a>(lfs: &'a serde_json::Value, storage: &str) -> Option<&'a serde_json::Value> {
    if storage.is_empty() {
        Some(lfs)
    } else {
        lfs.get("secondary_storage")?.get(storage)
    }
}

/// How `w_id`'s keys map in `storage`. Reads lineage for any `w_id` with no authorization
/// check, like [`workspace_with_fork_ancestors`]: callers must be authorized for `w_id`.
pub async fn fork_storage_keys(
    db: &DB,
    w_id: &str,
    storage: Option<&str>,
) -> Result<Arc<ForkStorageKeys>> {
    let storage = registry_storage_name(storage).to_string();
    let cache_key = (w_id.to_string(), storage.clone());
    let now = chrono::Utc::now().timestamp();
    if let Some((keys, expiry)) = FORK_STORAGE_KEYS_CACHE.get(&cache_key) {
        if expiry > now {
            return Ok(keys);
        }
    }

    let chain_ids = workspace_with_fork_ancestors(db, w_id).await?;
    let rows = sqlx::query!(
        r#"SELECT c.id AS "id!", ws.large_file_storage,
                  EXISTS (SELECT 1 FROM fork_storage_namespace f
                          WHERE f.workspace_id = c.id AND f.storage = $2) AS "isolated!"
           FROM unnest($1::text[]) WITH ORDINALITY AS c(id, ord)
           LEFT JOIN workspace_settings ws ON ws.workspace_id = c.id
           ORDER BY c.ord"#,
        &chain_ids,
        &storage,
    )
    .fetch_all(db)
    .await?;
    let chain: Vec<ChainLink> = rows
        .into_iter()
        .map(|r| ChainLink {
            storage_ref: r
                .large_file_storage
                .as_ref()
                .and_then(|lfs| lfs_entry(lfs, &storage))
                .and_then(lfs_entry_storage_ref),
            w_id: r.id,
            isolated: r.isolated,
        })
        .collect();
    let keys = Arc::new(if chain.is_empty() {
        ForkStorageKeys::from_chain(&[ChainLink {
            w_id: w_id.to_string(),
            storage_ref: None,
            isolated: false,
        }])
    } else {
        ForkStorageKeys::from_chain(&chain)
    });
    FORK_STORAGE_KEYS_CACHE.insert(cache_key, (keys.clone(), now + 30));
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(w_id: &str, storage_ref: &str, isolated: bool) -> ChainLink {
        ChainLink { w_id: w_id.into(), storage_ref: Some(storage_ref.into()), isolated }
    }

    #[test]
    fn root_is_identity_but_keeps_fork_areas_out_of_reach() {
        let keys = ForkStorageKeys::from_chain(&[link("prod", "S3Storage:u/a/s3", false)]);
        assert!(keys.is_identity());
        assert_eq!(keys.write_key("a/b.csv").unwrap(), "a/b.csv");
        assert_eq!(keys.read_keys("a/b.csv").unwrap(), vec!["a/b.csv"]);
        let other = fork_area("wm-fork-x");
        assert!(keys.write_key(&format!("{other}a")).is_err());
        assert!(keys.read_keys(&format!("{other}a")).is_err());
        let listing = keys.list("").unwrap();
        assert_eq!(listing.logical_key("a/b.csv").as_deref(), Some("a/b.csv"));
        assert_eq!(listing.logical_key(&format!("{other}a")), None);
    }

    #[test]
    fn isolated_fork_writes_its_area_and_reads_through_to_ancestors() {
        let s = "S3Storage:u/a/s3";
        let chain = [
            link("wm-fork-b", s, true),
            link("wm-fork-a", s, false),
            link("dev", s, true),
            link("prod", s, false),
        ];
        let keys = ForkStorageKeys::from_chain(&chain);
        let (b, dev) = (fork_area("wm-fork-b"), fork_area("dev"));
        assert_eq!(keys.write_key("x.csv").unwrap(), format!("{b}x.csv"));
        assert_eq!(
            keys.read_keys("x.csv").unwrap(),
            vec![
                format!("{b}x.csv"),
                format!("{dev}x.csv"),
                "x.csv".to_string()
            ]
        );
        // DuckLake's own fork namespace and its ancestors' pass through as is.
        assert_eq!(
            keys.write_key(&format!("{b}lake/f")).unwrap(),
            format!("{b}lake/f")
        );
        let a = fork_area("wm-fork-a");
        assert_eq!(
            keys.read_keys(&format!("{a}lake/f")).unwrap(),
            vec![format!("{a}lake/f")]
        );
        assert!(keys.write_key(&format!("{a}lake/f")).is_err());
        let listing = keys.list("dir/").unwrap();
        assert_eq!(listing.physical_prefix, format!("{b}dir/"));
        assert_eq!(
            listing.logical_key(&format!("{b}dir/f")).as_deref(),
            Some("dir/f")
        );
    }

    #[test]
    fn shared_fork_writes_where_its_parent_does() {
        let s = "S3Storage:u/a/s3";
        let keys = ForkStorageKeys::from_chain(&[
            link("wm-fork-c", s, false),
            link("dev", s, true),
            link("prod", s, false),
        ]);
        let dev = fork_area("dev");
        assert_eq!(keys.write_key("x").unwrap(), format!("{dev}x"));
        assert_eq!(
            keys.read_keys("x").unwrap(),
            vec![format!("{dev}x"), "x".into()]
        );
    }

    #[test]
    fn reads_stop_at_an_ancestor_on_another_storage() {
        let keys = ForkStorageKeys::from_chain(&[
            link("wm-fork-d", "S3Storage:u/a/other", true),
            link("prod", "S3Storage:u/a/s3", false),
        ]);
        let d = fork_area("wm-fork-d");
        assert_eq!(keys.read_keys("x").unwrap(), vec![format!("{d}x")]);
    }

    #[test]
    fn dot_segments_cannot_climb_out_of_the_fork_area() {
        let keys = ForkStorageKeys::from_chain(&[
            link("wm-fork-a", "S3Storage:u/a/s3", true),
            link("prod", "S3Storage:u/a/s3", false),
        ]);
        let area = fork_area("wm-fork-a");
        assert!(keys.write_key("../../prod.csv").is_err());
        assert!(keys.write_key(&format!("{area}lake/../../x")).is_err());
        assert!(keys.read_keys("a/./b").is_err());
        assert!(keys.list("..").is_err());
        assert_eq!(
            keys.write_key("a..b/c.d").unwrap(),
            format!("{area}a..b/c.d")
        );
    }

    #[test]
    fn volume_objects_are_read_only_through_a_granted_volume() {
        let s = "S3Storage:u/a/s3";
        for keys in [
            ForkStorageKeys::from_chain(&[link("prod", s, false)]),
            ForkStorageKeys::from_chain(&[link("wm-fork-a", s, true), link("prod", s, false)]),
        ] {
            for key in [
                "volumes",
                "volumes/prod/v/f",
                "/volumes/prod/.meta/v/symlinks.json",
            ] {
                assert!(keys.write_key(key).is_err(), "{key}");
                assert!(keys.read_keys(key).is_err(), "{key}");
                assert!(keys.list(key).is_err(), "{key}");
            }
            assert!(keys.write_key("volumes_old/f").is_ok());
            let granted = keys.with_volume_reads("prod", "v");
            assert_eq!(
                granted.read_keys("volumes/prod/v/f").unwrap(),
                vec!["volumes/prod/v/f"]
            );
            assert_eq!(
                granted.list("volumes/prod/v").unwrap().physical_prefix,
                "volumes/prod/v"
            );
            assert!(granted.write_key("volumes/prod/v/f").is_err());
            for other in [
                "volumes/prod/v2/f",
                "volumes/prod/.meta/v/symlinks.json",
                "volumes/prod",
            ] {
                assert!(granted.read_keys(other).is_err(), "{other}");
                assert!(granted.list(other).is_err(), "{other}");
            }
            let listing = keys.list("").unwrap();
            assert!(listing.rewrites());
            let own = listing.physical_key("");
            assert_eq!(listing.logical_key(&format!("{own}volumes/prod/v/f")), None);
            assert_eq!(listing.logical_key(&format!("{own}volumes")), None);
            assert!(listing
                .logical_key(&format!("{own}volumes_old/f"))
                .is_some());
        }
    }

    #[test]
    fn fork_area_match_is_on_whole_segments() {
        assert!(in_fork_area("__wm_forks/a"));
        assert!(!in_fork_area("__wm_forks_backup/a"));
        let keys = ForkStorageKeys::from_chain(&[link("prod", "S3Storage:u/a/s3", false)]);
        assert_eq!(
            keys.write_key("__wm_forks_backup/a").unwrap(),
            "__wm_forks_backup/a"
        );
    }
}
