use anyhow::{Context, Result, ensure};
use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use serde_json::{Value, json};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use unity_parse::parse_file;

mod index;

#[derive(Parser)]
#[command(version, about, after_help="Output: UTF-8 JSON Lines. Use --limit 0 for all rows. Paths in the index are relative to ROOT.")]
struct Cli {
    #[command(subcommand)]
    action: Action,
    /// Shared SQLite index. Defaults to unity.sqlite in the current directory.
    #[arg(long, global=true)]
    db: Option<PathBuf>,
}

#[derive(Args)]
struct Page {
    /// Number of results; 0 = all.
    #[arg(long, default_value_t=20)]
    limit: u32,
    #[arg(long, default_value_t=0)]
    offset: u32,
}

impl Page {
    fn count(&self) -> i64 { if self.limit == 0 { -1 } else { self.limit.into() } }
}

#[derive(Args)]
struct Select {
    /// Exact Unity class, e.g. MonoBehaviour.
    #[arg(long)]
    class: Option<String>,
    /// Signed Unity object ID, scoped to a source file.
    #[arg(long, allow_negative_numbers=true)]
    file_id: Option<String>,
    #[command(flatten)]
    page: Page,
}

#[derive(Args)]
struct Parse {
    /// File path; with --db, relative paths start at the indexed ROOT.
    file: PathBuf,
    #[command(flatten)]
    select: Select,
    /// Omit object data; report names, headers and reference counts.
    #[arg(long, conflicts_with_all=["field", "full"])]
    summary: bool,
    /// Return only this JSON Pointer relative to data, e.g. /m_Component/0.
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
        #[arg(long, default_value="/_typelessdata")]
        field: String,
        #[arg(long, allow_negative_numbers=true)]
        file_id: Option<String>,
        #[arg(long)]
        out: PathBuf,
    },
    /// Build or refresh the project index from a directory of Unity files.
    Index { root: PathBuf },
    /// Summarize indexed extensions, classes, references and parse errors.
    Stats,
    /// Find objects by class, path, GUID, name or fileID.
    Find {
        #[command(flatten)]
        select: Select,
        /// Substring of m_Name or the owning GameObject's name.
        #[arg(long)]
        name: Option<String>,
        /// Substring of the relative file path.
        #[arg(long)]
        path: Option<String>,
        #[arg(long)]
        guid: Option<String>,
    },
    /// Look up a GUID, including scripts, imported textures and other sidecar targets.
    Resolve { guid: String },
    /// Follow edges out of a file/object, or find its users with --incoming.
    Refs {
        /// Exact path relative to ROOT (as reported by find or resolve).
        path: String,
        #[arg(long, allow_negative_numbers=true)]
        file_id: Option<String>,
        #[arg(long)]
        incoming: bool,
        /// Only references carrying an external GUID.
        #[arg(long)]
        external: bool,
        #[command(flatten)]
        page: Page,
    },
    /// List files that failed to parse or have conflicting GUIDs.
    Errors { #[command(flatten)] page: Page },
}

fn emit(record: &impl Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(&serde_json::to_vec(record)?)?;
    out.write_all(b"\n")?;
    Ok(())
}

// A preview is always valid JSON. The caller can follow a pointer into an
// omitted container, or request --full for the exact original value.
fn compact(value: &mut Value, budget: &mut usize) {
    *budget = budget.saturating_sub(1);
    match value {
        Value::String(s) if s.len() > 512 => {
            *value = json!({"$omitted":"string", "utf8_bytes":s.len()});
        }
        Value::Array(v) if v.len() > 16 || v.len() > *budget => {
            *value = json!({"$omitted":"array", "count": v.len()});
        }
        Value::Object(m) if m.len() > 96 || m.len() > *budget => {
            *value = json!({"$omitted":"object", "count":m.len()});
        }
        Value::Array(v) => v.iter_mut().for_each(|item| compact(item, budget)),
        Value::Object(m) => m.values_mut().for_each(|item| compact(item, budget)),
        _ => {}
    }
}

fn input(file: &Path, db: Option<&Path>) -> Result<PathBuf> {
    if file.is_relative() && let Some(db) = db {
        return Ok(index::root(db)?.join(file));
    }
    Ok(file.to_owned())
}

fn parse(args: Parse, db: Option<&Path>) -> Result<()> {
    let docs = parse_file(input(&args.file, db)?)?;
    let query = args.select;
    let mut found = 0;
    for mut d in docs.into_iter()
        .filter(|d| query.file_id.is_none() || query.file_id == d.file_id)
        .filter(|d| query.class.as_ref().is_none_or(|c| c == &d.class))
        .filter(|d| args.field.as_ref().is_none_or(|p| d.data.pointer(p).is_some()))
        .skip(query.page.offset as usize).take(query.page.count() as usize)
    {
        let mut row = json!({"path":args.file, "class":d.class, "class_id":d.class_id,
            "file_id":d.file_id, "line":d.line, "stripped":d.stripped, "name":d.name()});
        if let Some(g) = d.guid() { row["guid"] = g.into(); }
        if args.summary {
            row["ref_count"] = d.references().len().into();
        } else {
            let mut data = if let Some(p) = &args.field {
                row["field"] = p.as_str().into();
                d.data.pointer_mut(p).unwrap().take()
            } else { d.data };
            if !args.full { compact(&mut data, &mut 512); }
            row["data"] = data;
        }
        emit(&row)?;
        found += 1;
    }
    ensure!(found != 0 || query.page.offset > 0, "no matching Unity object or field");
    Ok(())
}

fn run(cli: Cli) -> Result<()> {
    let db = cli.db.as_deref();
    match cli.action {
        Action::Parse(args) => parse(args, db),
        Action::Extract {file, field, file_id, out} => {
            let docs = parse_file(input(&file, db)?)?;
            let mut matches = docs.iter().filter(|d| file_id.is_none() || d.file_id == file_id)
                .filter(|d| d.data.pointer(&field).is_some());
            let doc = matches.next().context("no matching object or field")?;
            ensure!(matches.next().is_none(), "multiple matching objects; specify --file-id");
            let bytes = doc.bytes(&field)?;
            let mut dest = std::fs::File::create_new(&out).with_context(|| out.display().to_string())?;
            dest.write_all(&bytes)?;
            emit(&json!({"out":out, "bytes":bytes.len(), "field":field, "file_id":doc.file_id}))
        }
        action => index::run(db.unwrap_or(Path::new("unity.sqlite")), action),
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", json!({"error":format!("{e:#}")}));
            ExitCode::FAILURE
        }
    }
}
