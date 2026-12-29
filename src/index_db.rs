//! Indexed (SQLite) tracking of GUID ↔ fileID ↔ path dependencies.

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use std::path::Path;

use crate::error::{Error, Result};
use crate::values::{PPtr, UnityNode};

/// SQLite index filename used inside the project root.
pub const INDEX_DB_FILENAME: &str = ".unity-parse-index.db";
/// Version of the index schema.
pub const INDEX_DB_VERSION: u32 = 2;
/// File-list suffix for incremental updates.
pub const INDEX_FILES_SUFFIX: &str = ".files.tsv";

#[derive(Debug, Clone)]
pub struct FileRow {
    pub path: String,
    pub guid: String,
    pub documents: usize,
}
#[derive(Debug, Clone)]
pub struct AssetRow {
    pub path: String,
    pub guid: String,
    pub main_object_file_id: i64,
}
#[derive(Debug, Clone)]
pub struct GuidRow {
    pub guid: String,
    pub path: String,
}
#[derive(Debug, Clone)]
pub struct ObjectRow {
    pub file_guid: String,
    pub anchor: i64,
    pub class_name: String,
}
#[derive(Debug, Clone)]
pub struct RefRow {
    pub from_guid: String,
    pub to_guid: String,
    pub from_anchor: i64,
    pub field_path: String,
}

pub struct IndexDb {
    conn: Connection,
}

impl std::fmt::Debug for IndexDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IndexDb").finish_non_exhaustive()
    }
}

fn db_err(e: rusqlite::Error) -> Error {
    Error::Db {
        note: e.to_string(),
    }
}

pub fn open(path: &Path) -> Result<IndexDb> {
    let conn = Connection::open(path).map_err(db_err)?;
    create_schema(&conn)?;
    Ok(IndexDb { conn })
}

fn create_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_version(version INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS files(path TEXT PRIMARY KEY, guid TEXT NOT NULL, documents INTEGER NOT NULL, digest TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS objects(file_path TEXT NOT NULL, file_guid TEXT NOT NULL, anchor INTEGER NOT NULL, class_name TEXT NOT NULL, PRIMARY KEY(file_path, anchor));
         CREATE TABLE IF NOT EXISTS refs(file_path TEXT NOT NULL, from_guid TEXT NOT NULL, to_guid TEXT NOT NULL, from_anchor INTEGER NOT NULL, field_path TEXT NOT NULL, PRIMARY KEY(file_path, from_anchor, field_path, to_guid));
         CREATE INDEX IF NOT EXISTS idx_refs_to ON refs(to_guid);
         CREATE INDEX IF NOT EXISTS idx_objects_guid_anchor ON objects(file_guid, anchor);"
    ).map_err(db_err)?;
    let mut stmt = conn
        .prepare("SELECT version FROM schema_version")
        .map_err(db_err)?;
    let versions = stmt
        .query_map([], |r| r.get::<_, i64>(0))
        .map_err(db_err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(db_err)?;
    drop(stmt);
    if versions.is_empty() {
        conn.execute(
            "INSERT INTO schema_version(version) VALUES (?1)",
            params![INDEX_DB_VERSION],
        )
        .map_err(db_err)?;
    } else if versions.len() != 1 || versions[0] != i64::from(INDEX_DB_VERSION) {
        return Err(Error::Db {
            note: format!(
                "unsupported index schema version(s) {versions:?}; expected {INDEX_DB_VERSION}"
            ),
        });
    }
    Ok(())
}

fn valid_guid(guid: &str) -> bool {
    guid.len() == 32 && guid.bytes().all(|b| b.is_ascii_hexdigit())
}

fn digest_file(file: &crate::model::FileData) -> String {
    let bytes = serde_json::to_vec(file).unwrap_or_default();
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn collect_refs(node: &UnityNode, path: &str, refs: &mut Vec<(String, String)>) {
    if PPtr::from_node(node).is_some_and(|p| p.file_id != 0 && valid_guid(&p.guid)) {
        let ptr = PPtr::from_node(node).unwrap();
        refs.push((
            ptr.guid,
            if path.is_empty() {
                node.name.clone()
            } else {
                path.to_string()
            },
        ));
    }
    for (index, child) in node.children.iter().enumerate() {
        let part = if child.name.is_empty() {
            format!("[{index}]")
        } else {
            child.name.clone()
        };
        let child_path = if path.is_empty() {
            part
        } else {
            format!("{path}.{part}")
        };
        collect_refs(child, &child_path, refs);
    }
}

/// Insert or replace one parsed file atomically. Files with malformed or absent
/// asset GUIDs remain visible in `files`, but do not claim GUID-owned objects.
pub fn insert_file(index: &IndexDb, file: &crate::model::FileData) -> Result<()> {
    if crate::classify_extension(Path::new(&file.file)).is_none()
        || crate::is_meta_entry(Path::new(&file.file))
    {
        return Ok(());
    }
    let guid = file.meta_info.guid.trim().to_ascii_lowercase();
    let guid = if valid_guid(&guid) {
        guid
    } else {
        String::new()
    };
    let digest = digest_file(file);
    let tx = index.conn.unchecked_transaction().map_err(db_err)?;
    let previous: Option<(String, String)> = tx
        .query_row(
            "SELECT guid, digest FROM files WHERE path = ?1",
            params![file.file],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(db_err)?;
    if previous
        .as_ref()
        .is_some_and(|(old_guid, old_digest)| old_guid == &guid && old_digest == &digest)
    {
        return tx.commit().map_err(db_err);
    }
    if previous.is_some() {
        delete_file_rows(&tx, &file.file)?;
    }
    tx.execute("INSERT INTO files(path, guid, documents, digest) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(path) DO UPDATE SET guid=excluded.guid, documents=excluded.documents, digest=excluded.digest",
        params![file.file, guid, i64::try_from(file.documents.len()).unwrap_or(i64::MAX), digest]).map_err(db_err)?;
    if !guid.is_empty() {
        let mut seen = std::collections::HashSet::new();
        for doc in &file.documents {
            let Some(obj) = doc.as_object() else { continue };
            // The first valid anchor wins; malformed duplicates cannot overwrite the source record.
            if !seen.insert(obj.anchor) {
                continue;
            }
            tx.execute("INSERT INTO objects(file_path, file_guid, anchor, class_name) VALUES (?1, ?2, ?3, ?4)", params![file.file, guid, obj.anchor, obj.object_name]).map_err(db_err)?;
            let mut refs = Vec::new();
            collect_refs(&obj.data, "", &mut refs);
            let mut seen_refs = std::collections::HashSet::new();
            for (to_guid, field_path) in refs {
                if seen_refs.insert((to_guid.clone(), field_path.clone())) {
                    tx.execute("INSERT INTO refs(file_path, from_guid, to_guid, from_anchor, field_path) VALUES (?1, ?2, ?3, ?4, ?5)", params![file.file, guid, to_guid, obj.anchor, field_path]).map_err(db_err)?;
                }
            }
        }
    }
    tx.commit().map_err(db_err)
}

fn delete_file_rows(tx: &Transaction<'_>, path: &str) -> Result<()> {
    tx.execute("DELETE FROM objects WHERE file_path = ?1", params![path])
        .map_err(db_err)?;
    tx.execute("DELETE FROM refs WHERE file_path = ?1", params![path])
        .map_err(db_err)?;
    tx.execute("DELETE FROM files WHERE path = ?1", params![path])
        .map_err(db_err)?;
    Ok(())
}

/// Remove a deleted or renamed source file and its owned rows.
pub fn remove_file(index: &IndexDb, path: &str) -> Result<bool> {
    let tx = index.conn.unchecked_transaction().map_err(db_err)?;
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE path=?1)",
            params![path],
            |r| r.get(0),
        )
        .map_err(db_err)?;
    tx.execute("DELETE FROM objects WHERE file_path=?1", params![path])
        .map_err(db_err)?;
    tx.execute("DELETE FROM refs WHERE file_path=?1", params![path])
        .map_err(db_err)?;
    tx.execute("DELETE FROM files WHERE path=?1", params![path])
        .map_err(db_err)?;
    tx.commit().map_err(db_err)?;
    Ok(exists)
}

/// Return references whose GUID has no indexed asset owner.
pub fn unresolved_refs(index: &IndexDb) -> Result<Vec<RefRow>> {
    index.raw_query("SELECT r.from_guid, r.to_guid, r.from_anchor, r.field_path FROM refs r WHERE NOT EXISTS (SELECT 1 FROM files f WHERE f.guid=r.to_guid) ORDER BY r.file_path, r.from_anchor, r.field_path", |r| Ok(RefRow { from_guid:r.get(0)?, to_guid:r.get(1)?, from_anchor:r.get(2)?, field_path:r.get(3)? }))
}

pub fn query_script_guids(index: &IndexDb) -> Result<Vec<(String, String)>> {
    index.raw_query(
        "SELECT DISTINCT file_guid, class_name FROM objects WHERE class_name = 'MonoBehaviour'",
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
}

pub fn parse_to_sqlite(path: &Path, index_path: &Path) -> Result<()> {
    if crate::classify_extension(path).is_none() || crate::is_meta_entry(path) {
        return Ok(());
    }
    let file = crate::parse::parse_file(path)?;
    let index = open(index_path)?;
    insert_file(&index, &file)
}

impl IndexDb {
    pub fn raw_query<T, F>(&self, sql: &str, f: F) -> Result<Vec<T>>
    where
        F: FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
    {
        let mut stmt = self.conn.prepare(sql).map_err(db_err)?;
        let rows = stmt.query_map([], f).map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
    }

    pub fn list_files(&self) -> Result<Vec<FileRow>> {
        self.raw_query(
            "SELECT path, guid, documents FROM files ORDER BY path",
            |r| {
                Ok(FileRow {
                    path: r.get(0)?,
                    guid: r.get(1)?,
                    documents: r.get::<_, i64>(2)?.max(0) as usize,
                })
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse_str;

    const G1: &str = "0123456789abcdef0123456789abcdef";
    const G2: &str = "abcdef0123456789abcdef0123456789";
    fn file(path: &str, guid: &str, yaml: &str) -> crate::model::FileData {
        let mut f = parse_str(yaml, path).unwrap();
        f.meta_info.guid = guid.into();
        f
    }
    fn db() -> IndexDb {
        open(Path::new(":memory:")).unwrap()
    }

    #[test]
    fn duplicate_guids_and_anchors_are_path_scoped_and_idempotent() {
        let db = db();
        let a = file("Assets/a.prefab", G1, "--- !u!1 &7\nGameObject:\n  m_Name: a\n--- !u!1 &7\nGameObject:\n  m_Name: duplicate\n");
        let b = file(
            "Assets/b.prefab",
            G1,
            "--- !u!1 &7\nGameObject:\n  m_Name: b\n",
        );
        insert_file(&db, &a).unwrap();
        insert_file(&db, &b).unwrap();
        insert_file(&db, &a).unwrap();
        let rows: Vec<(String, i64)> = db
            .raw_query(
                "SELECT file_path, anchor FROM objects ORDER BY file_path",
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            rows,
            vec![("Assets/a.prefab".into(), 7), ("Assets/b.prefab".into(), 7)]
        );
    }

    #[test]
    fn refs_unresolved_become_resolved_and_file_removal_cleans_rows() {
        let db = db();
        let from = file(
            "Assets/from.prefab",
            G1,
            &format!(
                "--- !u!114 &1\nMonoBehaviour:\n  m_Script: {{fileID: 2, guid: {G2}, type: 3}}\n"
            ),
        );
        insert_file(&db, &from).unwrap();
        assert_eq!(unresolved_refs(&db).unwrap().len(), 1);
        let target = file(
            "Assets/target.asset",
            G2,
            "--- !u!1 &2\nGameObject:\n  m_Name: target\n",
        );
        insert_file(&db, &target).unwrap();
        assert!(unresolved_refs(&db).unwrap().is_empty());
        assert!(remove_file(&db, "Assets/target.asset").unwrap());
        assert_eq!(unresolved_refs(&db).unwrap().len(), 1);
        insert_file(
            &db,
            &file(
                "Assets/from.prefab",
                G1,
                "--- !u!114 &9\nMonoBehaviour:\n  m_Name: changed\n",
            ),
        )
        .unwrap();
        let anchors: Vec<i64> = db
            .raw_query(
                "SELECT anchor FROM objects WHERE file_path='Assets/from.prefab'",
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(anchors, vec![9]);
    }

    #[test]
    fn malformed_guid_and_unsupported_extension_are_handled_without_partial_rows() {
        let db = db();
        insert_file(
            &db,
            &file(
                "Assets/bad.prefab",
                "not-guid",
                "--- !u!1 &1\nGameObject:\n  m_Name: bad\n",
            ),
        )
        .unwrap();
        let mut unsupported = crate::model::FileData::new("Assets/readme.txt", "txt");
        unsupported.meta_info.guid = G1.into();
        insert_file(&db, &unsupported).unwrap();
        assert_eq!(db.list_files().unwrap().len(), 1);
        let count: i64 = db
            .raw_query("SELECT COUNT(*) FROM objects", |r| r.get(0))
            .unwrap()[0];
        assert_eq!(count, 0);
    }

    #[test]
    fn schema_version_mismatch_is_rejected() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute("CREATE TABLE schema_version(version INTEGER NOT NULL)", [])
            .unwrap();
        conn.execute("INSERT INTO schema_version VALUES (1)", [])
            .unwrap();
        assert!(create_schema(&conn).is_err());
    }
}
