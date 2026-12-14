//! `unity-parse` CLI: parse, scan, index, and query Unity project assets.

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use unity_parse as up;

#[derive(Debug, Parser)]
#[command(name = "unity-parse")]
#[command(version, about = "Parse Unity YAML assets (.prefab/.asset/.unity/.mat/.anim/...) into JSON", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Parse a single Unity asset file and emit JSON.
    Parse {
        /// Asset path (.prefab/.asset/.unity/.mat/.anim/.physicMaterial/...).
        #[arg(value_name = "FILE")]
        file: PathBuf,
        /// Compact summary instead of full tree.
        #[arg(long)]
        compact: bool,
    },
    /// Parse Unity YAML from standard input.
    ParseStdin {
        /// File name used only for extension detection (default: asset.prefab).
        #[arg(long, default_value = "asset.prefab")]
        name: String,
    },
    /// Walk a project tree and list supported assets.
    Scan {
        /// Root directory (typically the Assets folder).
        #[arg(value_name = "DIR")]
        root: PathBuf,
    },
    /// Build or update a SQLite index of GUIDs and objects.
    Index {
        /// Root directory to scan.
        #[arg(value_name = "DIR")]
        root: PathBuf,
        /// SQLite index file path (default: <root>/.unity-parse-index.db).
        #[arg(long)]
        db: Option<PathBuf>,
    },
    /// Query GUID index under a root.
    Guids {
        /// Root directory to walk (or the SQLite db if `--from-db` is set).
        #[arg(value_name = "DIR")]
        root: PathBuf,
        /// Filter by GUID prefix.
        #[arg(long)]
        prefix: Option<String>,
    },
    /// Print the machine-readable JSON schema of the parse output.
    Schema,
    /// Extract a subtree by dot-separated path from an asset file.
    Clip {
        /// Asset path.
        #[arg(value_name = "FILE")]
        file: PathBuf,
        /// Dot path (e.g. Material.m_SavedProperties.m_Floats._Glossiness).
        #[arg(value_name = "PATH")]
        path: String,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Cmd::Parse { file, compact } => cmd_parse(&file, compact),
        Cmd::ParseStdin { name } => cmd_parse_stdin(&name),
        Cmd::Scan { root } => cmd_scan(&root),
        Cmd::Index { root, db } => cmd_index(&root, db.as_deref()),
        Cmd::Guids { root, prefix } => cmd_guids(&root, prefix.as_deref()),
        Cmd::Schema => cmd_schema(),
        Cmd::Clip { file, path } => cmd_clip(&file, &path),
    }
}

fn print_json<T: serde::Serialize>(v: &T) -> Result<()> {
    let s = serde_json::to_string_pretty(v).context("serialize json")?;
    println!("{s}");
    Ok(())
}

fn cmd_parse(file: &Path, compact: bool) -> Result<()> {
    let data = up::parse::parse_file(file).map_err(|e| anyhow::anyhow!("{e}"))?;
    if compact {
        let summary = up::compact::compact_document(&data, &[]);
        print_json(&summary)
    } else {
        print_json(&data)
    }
}

fn cmd_parse_stdin(name: &str) -> Result<()> {
    let mut buf = Vec::new();
    std::io::stdin()
        .read_to_end(&mut buf)
        .context("read stdin")?;
    let ext = up::class_names::classify_extension(Path::new(name))
        .ok_or_else(|| anyhow::anyhow!("--name {name}: unknown unity extension"))?;
    let data =
        up::parse::parse_bytes(&buf, name.to_string(), ext).map_err(|e| anyhow::anyhow!("{e}"))?;
    print_json(&data)
}

fn cmd_scan(root: &Path) -> Result<()> {
    use walkdir::WalkDir;
    let mut files: Vec<String> = Vec::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let p = entry.path();
        if p.is_file() && up::class_names::classify_extension(p).is_some() {
            files.push(p.display().to_string());
        }
    }
    files.sort();
    let out = serde_json::json!({
        "root": root.display().to_string(),
        "count": files.len(),
        "files": files,
    });
    print_json(&out)
}

fn cmd_index(root: &Path, db: Option<&Path>) -> Result<()> {
    use walkdir::WalkDir;
    let db_path = db
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| root.join(up::index_db::INDEX_DB_FILENAME));
    // Recreate a fresh index for now (incremental updates are future work).
    let _ = std::fs::remove_file(&db_path);
    let index = up::index_db::open(&db_path).map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut files_seen = 0usize;
    let mut files_indexed = 0usize;
    let mut errors: Vec<String> = Vec::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        if up::class_names::classify_extension(p).is_none() {
            continue;
        }
        // Skip .meta files — we ingest them via the asset's sidecar loader.
        if p.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.eq_ignore_ascii_case("meta"))
            .unwrap_or(false)
        {
            continue;
        }
        files_seen += 1;
        match up::parse::parse_file(p) {
            Ok(file) => {
                if let Err(e) = up::index_db::insert_file(&index, &file) {
                    errors.push(format!("{}: {e}", p.display()));
                } else {
                    files_indexed += 1;
                }
            }
            Err(e) => errors.push(format!("{}: {e}", p.display())),
        }
    }
    let out = serde_json::json!({
        "db": db_path.display().to_string(),
        "filesSeen": files_seen,
        "filesIndexed": files_indexed,
        "errors": errors,
    });
    print_json(&out)
}

fn cmd_guids(root: &Path, prefix: Option<&str>) -> Result<()> {
    let index = up::meta_index::build_guids(root).map_err(|e| anyhow::anyhow!("{e}"))?;
    let summary = up::meta_index::query(&index, prefix);
    print_json(&summary)
}

fn cmd_schema() -> Result<()> {
    let v = up::compact::generate_schema();
    print_json(&v)
}

fn cmd_clip(file: &Path, path: &str) -> Result<()> {
    let data = up::parse::parse_file(file).map_err(|e| anyhow::anyhow!("{e}"))?;
    let segments: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
    let mut matches: Vec<serde_json::Value> = Vec::new();
    for doc in &data.documents {
        if let Some(obj) = doc.as_object() {
            if let Some(clip) = up::compact::make_clip(&obj.data, &segments) {
                matches.push(serde_json::json!({
                    "anchor": obj.anchor,
                    "className": obj.object_name,
                    "file": data.file,
                    "path": path,
                    "value": clip.value,
                }));
            }
        }
    }
    let out = serde_json::json!({
        "file": data.file,
        "path": path,
        "matches": matches,
        "matchCount": matches.len(),
    });
    print_json(&out)
}
