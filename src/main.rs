use anyhow::{ensure, Context, Result};
use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use unity_parse::index_db;
use unity_parse::{parse_file, Document, PPtr, UnityNode};

#[derive(Parser)]
#[command(
    version,
    about,
    after_help = "Output: UTF-8 JSON Lines. Use --limit 0 for all rows. Paths in the index are stored as given to the indexer."
)]
struct Cli {
    #[command(subcommand)]
    action: Action,
    /// Shared SQLite index. Defaults to unity.sqlite in the current directory.
    #[arg(long, global = true)]
    db: Option<PathBuf>,
}

#[derive(Args)]
struct Page {
    /// Number of results; 0 = all.
    #[arg(long, default_value_t = 20)]
    limit: u32,
    #[arg(long, default_value_t = 0)]
    offset: u32,
}

impl Page {
    fn count(&self) -> i64 {
        if self.limit == 0 {
            -1
        } else {
            self.limit.into()
        }
    }
}

#[derive(Args)]
struct Select {
    /// Exact Unity class, e.g. MonoBehaviour.
    #[arg(long)]
    class: Option<String>,
    /// Signed Unity object ID (document anchor), scoped to a source file.
    #[arg(long, allow_negative_numbers = true)]
    file_id: Option<i64>,
    #[command(flatten)]
    page: Page,
}

#[derive(Args)]
struct Parse {
    /// File path.
    file: PathBuf,
    #[command(flatten)]
    select: Select,
    /// Omit object data; report names, headers and reference counts.
    #[arg(long, conflicts_with_all=["field", "full"])]
    summary: bool,
    /// Return only this child field of the object body, e.g. m_Name.
    #[arg(long)]
    field: Option<String>,
    /// Disable compact previews for large strings, arrays and mappings.
    #[arg(long)]
    full: bool,
}

#[derive(Subcommand)]
enum Action {
    /// Read a Unity YAML file or importer .meta. No index required.
    Parse(Parse),
    /// Decode one inline hex field into a new raw binary file.
    Extract {
        file: PathBuf,
        #[arg(long, default_value = "_typelessdata")]
        field: String,
        #[arg(long, allow_negative_numbers = true)]
        file_id: Option<i64>,
        #[arg(long)]
        out: PathBuf,
    },
    /// Build or refresh the project index from a directory of Unity files.
    Index { root: PathBuf },
    /// Summarize indexed files and objects.
    Stats,
    /// Find objects by class, path or fileID.
    Find {
        #[command(flatten)]
        select: Select,
        /// Substring of the indexed file path.
        #[arg(long)]
        path: Option<String>,
    },
    /// Look up which file a GUID belongs to.
    Resolve { guid: String },
    /// List files that failed to parse cleanly.
    Errors {
        #[command(flatten)]
        page: Page,
    },
}

fn emit(record: &impl Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(&serde_json::to_vec(record)?)?;
    out.write_all(b"\n")?;
    Ok(())
}

/// Serialize one parsed object as JSON: a `{ ClassName: { ...fields } }`
/// mapping built from the node tree, with compact previews applied.
fn object_to_json(obj: &unity_parse::Object, full: bool) -> Value {
    // The root node name is the class name; its children are the fields.
    let fields = node_children_json(&obj.data, full);
    let mut m = serde_json::Map::new();
    m.insert(obj.data.name.clone(), fields);
    Value::Object(m)
}

fn node_children_json(node: &UnityNode, full: bool) -> Value {
    // Group children by key; repeated keys (sequences) become arrays.
    let mut map = serde_json::Map::new();
    for (name, child) in node.children_iter() {
        let v = node_to_json(child, full);
        match map.entry(name.to_string()) {
            serde_json::map::Entry::Vacant(e) => {
                e.insert(v);
            }
            serde_json::map::Entry::Occupied(mut e) => {
                let prev = e.get_mut();
                if let Value::Array(arr) = prev {
                    arr.push(v);
                } else {
                    let first = std::mem::take(prev);
                    *prev = json!([first, v]);
                }
            }
        }
    }
    Value::Object(map)
}

fn node_to_json(node: &UnityNode, full: bool) -> Value {
    if node.children.is_empty() {
        return leaf_to_json(node, full);
    }
    let children = node_children_json(node, full);
    if node.value.is_null() {
        children
    } else {
        // Scalar with children (rare): keep both.
        json!({"value": leaf_to_json(node, full), "children": children})
    }
}

fn leaf_to_json(node: &UnityNode, full: bool) -> Value {
    let v = serde_json::to_value(&node.value).unwrap_or(Value::Null);
    if full {
        return v;
    }
    match v {
        Value::String(s) if s.len() > 512 => json!({"$omitted":"string","utf8_bytes":s.len()}),
        other => other,
    }
}

/// Count `{fileID: ...}` references anywhere in the object tree.
fn count_refs(node: &UnityNode) -> usize {
    let here = PPtr::from_node(node).map_or(0, |p| (!p.is_null()) as usize);
    here + node
        .children_iter()
        .map(|(_, c)| count_refs(c))
        .sum::<usize>()
}

fn object_row(file: &str, obj: &unity_parse::Object) -> Value {
    json!({
        "path": file,
        "class": obj.object_name,
        "file_id": obj.anchor,
        "line": obj.line,
        "name": obj.data.str(&["m_Name"]),
    })
}

fn parse(args: Parse, _db: Option<&Path>) -> Result<()> {
    let data = parse_file(&args.file)?;
    let query = args.select;
    let mut found = 0usize;
    for doc in data
        .documents
        .iter()
        .filter_map(Document::as_object)
        .filter(|d| query.file_id.is_none() || query.file_id == Some(d.anchor))
        .filter(|d| query.class.as_ref().is_none_or(|c| *c == d.object_name))
        .filter(|d| {
            args.field.as_ref().is_none_or(|f| {
                d.data
                    .children
                    .first()
                    .and_then(|root| root.child(f))
                    .is_some()
            })
        })
        .skip(query.page.offset as usize)
        .take(query.page.count() as usize)
    {
        let mut row = object_row(&args.file.display().to_string(), doc);
        if !data.meta_info.guid.is_empty() {
            row["guid"] = data.meta_info.guid.clone().into();
        }
        if args.summary {
            row["ref_count"] = count_refs(&doc.data).into();
        } else if let Some(f) = &args.field {
            let Some(node) = doc.data.children.first().and_then(|root| root.child(f)) else {
                continue;
            };
            row["field"] = f.as_str().into();
            row["data"] = node_to_json(node, args.full);
        } else {
            row["data"] = object_to_json(doc, args.full);
        }
        emit(&row)?;
        found += 1;
    }
    ensure!(
        found != 0 || query.page.offset > 0,
        "no matching Unity object or field"
    );
    Ok(())
}

/// Decode a hex text field ("00ff0180...") into bytes.
fn decode_hex(s: &str) -> Result<Vec<u8>> {
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    ensure!(
        clean.len().is_multiple_of(2),
        "hex field has odd length {}",
        clean.len()
    );
    (0..clean.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&clean[i..i + 2], 16).context("invalid hex digit"))
        .collect()
}

fn run(cli: Cli) -> Result<()> {
    let db = cli.db.as_deref();
    match cli.action {
        Action::Parse(args) => parse(args, db),
        Action::Extract {
            file,
            field,
            file_id,
            out,
        } => {
            let data = parse_file(&file)?;
            let mut matches = data
                .documents
                .iter()
                .filter_map(Document::as_object)
                .filter(|d| file_id.is_none() || Some(d.anchor) == file_id)
                .filter(|d| d.data.child(&field).is_some());
            let doc = matches.next().context("no matching object or field")?;
            ensure!(
                matches.next().is_none(),
                "multiple matching objects; specify --file-id"
            );
            let text = doc
                .data
                .child(&field)
                .and_then(|n| n.value.as_str())
                .with_context(|| format!("field {field} is not a text (hex) value"))?;
            let bytes = decode_hex(text)?;
            let mut dest =
                std::fs::File::create_new(&out).with_context(|| out.display().to_string())?;
            dest.write_all(&bytes)?;
            emit(&json!({"out":out, "bytes":bytes.len(), "field":field, "file_id":doc.anchor}))
        }
        Action::Index { root } => cmd_index(&root, db),
        Action::Stats => cmd_stats(db),
        Action::Find { select, path } => cmd_find(db, &select, path.as_deref()),
        Action::Resolve { guid } => cmd_resolve(db, &guid),
        Action::Errors { page } => cmd_errors(db, &page),
    }
}

fn db_path(db: Option<&Path>) -> PathBuf {
    db.map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("unity.sqlite"))
}

fn open_db(db: Option<&Path>) -> Result<index_db::IndexDb> {
    let p = db_path(db);
    index_db::open(&p).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))
}

fn cmd_index(root: &Path, db: Option<&Path>) -> Result<()> {
    use walkdir::WalkDir;
    let p = db_path(db);
    // Recreate a fresh index (incremental updates are future work).
    let _ = std::fs::remove_file(&p);
    let index = index_db::open(&p).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))?;
    let mut files_seen = 0usize;
    let mut files_indexed = 0usize;
    let mut errors: Vec<String> = Vec::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let path = entry.path();
        if !path.is_file() || unity_parse::classify_extension(path).is_none() {
            continue;
        }
        if unity_parse::is_meta_entry(path) {
            continue; // ingested via the asset's sidecar
        }
        files_seen += 1;
        match parse_file(path) {
            Ok(file) => match index_db::insert_file(&index, &file) {
                Ok(()) => files_indexed += 1,
                Err(e) => errors.push(format!("{}: {e}", path.display())),
            },
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    emit(&json!({
        "db": p.display().to_string(),
        "filesSeen": files_seen,
        "filesIndexed": files_indexed,
        "errors": errors,
    }))
}

fn cmd_stats(db: Option<&Path>) -> Result<()> {
    let index = open_db(db)?;
    let files = index.list_files().map_err(|e| anyhow::anyhow!("{e}"))?;
    let classes: Vec<(String, i64)> = index
        .raw_query(
            "SELECT class_name, COUNT(*) FROM objects GROUP BY class_name ORDER BY 2 DESC",
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    emit(&json!({
        "files": files.len(),
        "documents": files.iter().map(|f| f.documents).sum::<usize>(),
        "classes": classes.iter().map(|(c, n)| json!({"class": c, "count": n})).collect::<Vec<_>>(),
    }))
}

fn cmd_find(db: Option<&Path>, sel: &Select, path: Option<&str>) -> Result<()> {
    let index = open_db(db)?;
    let mut sql = String::from(
        "SELECT files.path, objects.class_name, objects.anchor FROM objects \
         JOIN files ON files.guid = objects.file_guid WHERE 1=1",
    );
    if let Some(c) = &sel.class {
        sql.push_str(&format!(
            " AND objects.class_name = '{}'",
            c.replace('\'', "''")
        ));
    }
    if let Some(fid) = sel.file_id {
        sql.push_str(&format!(" AND objects.anchor = {fid}"));
    }
    if let Some(p) = path {
        sql.push_str(&format!(
            " AND files.path LIKE '%{}%'",
            p.replace('\'', "''")
        ));
    }
    sql.push_str(&format!(
        " LIMIT {} OFFSET {}",
        if sel.page.limit == 0 {
            -1
        } else {
            sel.page.limit as i64
        },
        sel.page.offset
    ));
    let rows = index
        .raw_query(&sql, |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    ensure!(!rows.is_empty(), "no matching Unity object");
    for (path, class, anchor) in rows {
        emit(&json!({"path": path, "class": class, "file_id": anchor}))?;
    }
    Ok(())
}

fn cmd_resolve(db: Option<&Path>, guid: &str) -> Result<()> {
    let index = open_db(db)?;
    let rows = index
        .raw_query(
            &format!(
                "SELECT path, documents FROM files WHERE guid = '{}'",
                guid.replace('\'', "''")
            ),
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        )
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    ensure!(!rows.is_empty(), "guid not indexed: {guid}");
    for (path, docs) in rows {
        emit(&json!({"guid": guid, "path": path, "documents": docs}))?;
    }
    Ok(())
}

fn cmd_errors(db: Option<&Path>, page: &Page) -> Result<()> {
    let index = open_db(db)?;
    let rows = index
        .raw_query(
            &format!(
                "SELECT path FROM files WHERE documents = 0 LIMIT {} OFFSET {}",
                if page.limit == 0 {
                    -1
                } else {
                    page.limit as i64
                },
                page.offset
            ),
            |r| r.get::<_, String>(0),
        )
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    for path in rows {
        emit(&json!({"path": path}))?;
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e)
            if e.downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe) =>
        {
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{}", json!({"error":format!("{e:#}")}));
            ExitCode::FAILURE
        }
    }
}
