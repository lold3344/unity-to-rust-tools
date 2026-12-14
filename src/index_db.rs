//! Indexed (SQLite) tracking of GUID ↔ fileID ↔ path dependencies.

use rusqlite::{params, Connection};
use std::path::Path;

use crate::error::{Error, Result};

/// SQLite index filename used inside the project root.
pub const INDEX_DB_FILENAME: &str = ".unity-parse-index.db";
/// Version of the index schema.
pub const INDEX_DB_VERSION: u32 = 1;
/// File-list suffix for incremental updates.
pub const INDEX_FILES_SUFFIX: &str = ".files.tsv";

/// One file row.
#[derive(Debug, Clone)]
pub struct FileRow {
    pub path: String,
    pub guid: String,
    pub documents: usize,
}

/// One asset row.
#[derive(Debug, Clone)]
pub struct AssetRow {
    pub path: String,
    pub guid: String,
    pub main_object_file_id: i64,
}

/// One GUID row.
#[derive(Debug, Clone)]
pub struct GuidRow {
    pub guid: String,
    pub path: String,
}

/// One object row.
#[derive(Debug, Clone)]
pub struct ObjectRow {
    pub file_guid: String,
    pub anchor: i64,
    pub class_name: String,
}

/// One reference row.
#[derive(Debug, Clone)]
pub struct RefRow {
    pub from_guid: String,
    pub to_guid: String,
    pub from_anchor: i64,
    pub field_path: String,
}

/// In-memory or on-disk index.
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

/// Open (or create) an index database.
pub fn open(path: &Path) -> Result<IndexDb> {
    let conn = Connection::open(path).map_err(db_err)?;
    create_schema(&conn)?;
    Ok(IndexDb { conn })
}

fn create_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_version(version INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS files(
            path TEXT PRIMARY KEY,
            guid TEXT NOT NULL,
            documents INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS objects(
            file_guid TEXT NOT NULL,
            anchor INTEGER NOT NULL,
            class_name TEXT NOT NULL,
            PRIMARY KEY(file_guid, anchor)
         );
         CREATE TABLE IF NOT EXISTS refs(
            from_guid TEXT NOT NULL,
            to_guid TEXT NOT NULL,
            from_anchor INTEGER NOT NULL,
            field_path TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_refs_to ON refs(to_guid);",
    )
    .map_err(db_err)?;
    let has_version: i64 = conn
        .query_row("SELECT COUNT(*) FROM schema_version", [], |r| r.get(0))
        .map_err(db_err)?;
    if has_version == 0 {
        conn.execute(
            "INSERT INTO schema_version(version) VALUES (?1)",
            params![INDEX_DB_VERSION],
        )
        .map_err(db_err)?;
    }
    Ok(())
}

/// Insert a parsed file's documents into the index.
pub fn insert_file(index: &IndexDb, file: &crate::model::FileData) -> Result<()> {
    let guid = &file.meta_info.guid;
    let path = &file.file;
    index
        .conn
        .execute(
            "INSERT OR REPLACE INTO files(path, guid, documents) VALUES (?1, ?2, ?3)",
            params![path, guid, file.documents.len() as i64],
        )
        .map_err(db_err)?;
    for doc in &file.documents {
        if let Some(obj) = doc.as_object() {
            index
                .conn
                .execute(
                    "INSERT OR REPLACE INTO objects(file_guid, anchor, class_name) VALUES (?1, ?2, ?3)",
                    params![guid, obj.anchor, obj.object_name],
                )
                .map_err(db_err)?;
        }
    }
    Ok(())
}

/// Query all GUIDs referenced by scripts.
pub fn query_script_guids(index: &IndexDb) -> Result<Vec<(String, String)>> {
    let mut stmt = index
        .conn
        .prepare(
            "SELECT DISTINCT file_guid, class_name FROM objects WHERE class_name = 'MonoBehaviour'",
        )
        .map_err(db_err)?;
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(db_err)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(db_err)?);
    }
    Ok(out)
}

/// Parse an asset file and store it into the SQLite index.
pub fn parse_to_sqlite(path: &Path, index_path: &Path) -> Result<()> {
    let file = crate::parse::parse_file(path)?;
    let index = open(index_path)?;
    insert_file(&index, &file)
}

impl IndexDb {
    /// Run a simple callback per row over a SELECT statement.
    pub fn raw_query<T, F>(&self, sql: &str, f: F) -> Result<Vec<T>>
    where
        F: FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
    {
        let mut stmt = self.conn.prepare(sql).map_err(db_err)?;
        let rows = stmt.query_map([], f).map_err(db_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(db_err)?);
        }
        Ok(out)
    }

    /// Iterate indexed files.
    pub fn list_files(&self) -> Result<Vec<FileRow>> {
        self.raw_query("SELECT path, guid, documents FROM files", |r| {
            Ok(FileRow {
                path: r.get(0)?,
                guid: r.get(1)?,
                documents: r.get::<_, i64>(2)? as usize,
            })
        })
    }
}
