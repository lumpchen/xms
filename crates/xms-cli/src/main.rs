use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use xms_core::{Library, SearchQuery, DEFAULT_EXTENSIONS};

/// xms-app — offline personal document assistant (CLI front-end for xms-core)
#[derive(Parser)]
#[command(name = "xms-app", version)]
struct Cli {
    /// Library database file
    #[arg(long, env = "XMS_DB", default_value = "xms.db")]
    db: PathBuf,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Manage watched folders
    Source {
        #[command(subcommand)]
        cmd: SourceCmd,
    },
    /// Scan all sources (incremental)
    Scan,
    /// Full-text search
    Search {
        text: String,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long)]
        ext: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Show document metadata (and text with --content)
    Show {
        id: i64,
        #[arg(long)]
        content: bool,
    },
    /// Write a preview PNG of a document page to a file
    Preview {
        id: i64,
        out: PathBuf,
        #[arg(long, default_value_t = 0)]
        page: usize,
        #[arg(long, default_value_t = 1.0)]
        scale: f64,
        /// Write the cached scan-time thumbnail instead of rendering
        #[arg(long)]
        thumb: bool,
    },
    /// Make a copy of a PDF for a recipient, with an invisible watermark that names the copy
    Deliver {
        pdf: PathBuf,
        /// who a copy is for; repeat for several recipients (one file each)
        #[arg(long)]
        to: Vec<String>,
        /// a text file with one recipient per line (blank lines and lines starting with # are skipped)
        #[arg(long)]
        list: Option<PathBuf>,
        #[arg(long, default_value = "")]
        note: String,
        /// folder for the copy (default: next to the PDF)
        #[arg(long)]
        out: Option<PathBuf>,
        /// size of the texture in levels out of 255 (1.4 is faint and read back from all the tested treatments)
        #[arg(long, default_value_t = 1.4)]
        strength: f32,
    },
    /// Read the delivery ID from a leaked screenshot and say who the copy was for
    Trace {
        /// a screenshot, a picture or a PDF
        image: PathBuf,
        /// print the answer as JSON (`null` when nothing was found)
        #[arg(long)]
        json: bool,
    },
    /// Answer detection requests over HTTP on this machine only: POST a picture or PDF to /detect, get JSON back
    Serve {
        #[arg(long, default_value_t = 8787)]
        port: u16,
    },
    /// List the copies handed out
    Deliveries,
    /// Manage tags
    Tag {
        #[command(subcommand)]
        cmd: TagCmd,
    },
}

#[derive(Subcommand)]
enum SourceCmd {
    /// Add a folder; --ext is a comma-separated list (default: common document types)
    Add {
        dir: PathBuf,
        #[arg(long, value_delimiter = ',')]
        ext: Vec<String>,
    },
    List,
    Remove { id: i64 },
}

#[derive(Subcommand)]
enum TagCmd {
    List,
    Add { doc_id: i64, name: String },
    Remove { doc_id: i64, name: String },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut lib = Library::open(&cli.db)?;
    match cli.cmd {
        Cmd::Source { cmd } => match cmd {
            SourceCmd::Add { dir, ext } => {
                let dir = dir.canonicalize()?;
                let ext = if ext.is_empty() {
                    DEFAULT_EXTENSIONS.iter().map(|s| s.to_string()).collect()
                } else {
                    ext
                };
                let shown = dir.to_string_lossy();
                let shown = shown.strip_prefix(r"\\?\").unwrap_or(&shown).to_string();
                let id = lib.add_source(&shown, &ext)?;
                println!("source {id}: {shown}");
            }
            SourceCmd::List => {
                for s in lib.list_sources()? {
                    println!("{}\t{}\t{}", s.id, s.path, s.extensions.join(","));
                }
            }
            SourceCmd::Remove { id } => lib.remove_source(id)?,
        },
        Cmd::Scan => {
            if !lib.ocr_config().available() {
                eprintln!("note: tesseract not found, images will not be OCR'd (set XMS_TESSERACT)");
            }
            let r = lib.scan_all()?;
            println!(
                "added {} updated {} unchanged {} removed {} failed {}",
                r.added, r.updated, r.unchanged, r.removed, r.failed
            );
        }
        Cmd::Search { text, tags, ext, limit } => {
            for h in lib.search(&SearchQuery { text, tags, ext, scope: None, limit, offset: 0, sort: None, desc: false })? {
                let d = &h.doc;
                println!("[{}] {} ({})  {}", d.id, d.name, d.status, d.tags.join(","));
                if let Some(s) = h.snippet {
                    println!("    {}", s.replace('\n', " "));
                }
            }
        }
        Cmd::Show { id, content } => match lib.get_document(id)? {
            Some(d) => {
                println!("{}", serde_json::to_string_pretty(&d)?);
                if content {
                    println!("---\n{}", lib.get_content(id)?.unwrap_or_default());
                }
            }
            None => eprintln!("no such document"),
        },
        Cmd::Deliver { pdf, to, list, note, out, strength } => {
            #[cfg(feature = "pdf-edit")]
            {
                let mut names = to;
                if let Some(l) = list {
                    for line in std::fs::read_to_string(&l)?.lines() {
                        let line = line.trim();
                        if !line.is_empty() && !line.starts_with('#') {
                            names.push(line.to_string());
                        }
                    }
                }
                anyhow::ensure!(!names.is_empty(), "who are the copies for? give --to or --list");
                let dir = out.unwrap_or_else(|| pdf.parent().map(|p| p.to_path_buf()).unwrap_or_default());
                let mut session = xms_core::pdf_edit::EditSession::open(0, &pdf.to_string_lossy())?;
                let todo: Vec<(String, String)> = names.iter().map(|n| (n.clone(), note.clone())).collect();
                let mut failed = 0;
                for (r, n) in lib.deliver_batch(&mut session, &todo, &dir, strength)?.into_iter().zip(&names) {
                    match r {
                        Ok(d) => println!("delivery {} for {}: {}", d.id, d.recipient, d.output),
                        Err(e) => {
                            failed += 1;
                            eprintln!("{n}: {e}");
                        }
                    }
                }
                anyhow::ensure!(failed == 0, "{failed} of {} copies failed", names.len());
            }
            #[cfg(not(feature = "pdf-edit"))]
            {
                let _ = (pdf, to, list, note, out, strength);
                anyhow::bail!("built without the pdf-edit feature");
            }
        }
        Cmd::Serve { port } => {
            #[cfg(feature = "pdf-edit")]
            serve(&lib, port)?;
            #[cfg(not(feature = "pdf-edit"))]
            {
                let _ = port;
                anyhow::bail!("built without the pdf-edit feature");
            }
        }
        Cmd::Trace { image, json } => {
            #[cfg(feature = "pdf-edit")]
            match lib.trace_file(&image)? {
                t if json => println!("{}", serde_json::to_string(&t)?),
                None => println!("no watermark found"),
                Some(t) => {
                    let d = &t.detection;
                    println!("delivery ID {} (zoom {:.2}, sync {:.1}, weakest bit {:.1}σ, repaired {})", d.id, d.scale, d.sync, d.confidence, d.repaired);
                    match t.delivery {
                        Some(x) => println!("  for {}  ({}){}\n  made from {}", x.recipient, x.output, if x.note.is_empty() { String::new() } else { format!("  note: {}", x.note) }, x.document),
                        None => println!("  this ID is not in this library"),
                    }
                }
            }
            #[cfg(not(feature = "pdf-edit"))]
            {
                let _ = image;
                anyhow::bail!("built without the pdf-edit feature");
            }
        }
        Cmd::Deliveries => {
            for d in lib.list_deliveries()? {
                println!("{}\t{}\t{}\t{}\tv{} s{}", d.id, d.recipient, d.document, d.output, d.algo, d.strength);
            }
        }
        Cmd::Preview { id, out, page, scale, thumb } => {
            let png = if thumb {
                lib.get_thumbnail(id)?.ok_or_else(|| anyhow::anyhow!("no thumbnail for document {id}"))?
            } else {
                lib.render_preview(id, page, scale)?
            };
            std::fs::write(&out, png)?;
            println!("{}", out.display());
        }
        Cmd::Tag { cmd } => match cmd {
            TagCmd::List => {
                for t in lib.list_tags()? {
                    println!("{}\t{}\t{}", t.id, t.name, t.count);
                }
            }
            TagCmd::Add { doc_id, name } => lib.tag_document(doc_id, &name)?,
            TagCmd::Remove { doc_id, name } => lib.untag_document(doc_id, &name)?,
        },
    }
    Ok(())
}

/// A small HTTP endpoint for detection, on 127.0.0.1 only (there is no login: do not expose it).
/// `POST /detect` with the bytes of a picture or PDF as the body answers `{"found": false}` or
/// `{"found": true, "detection": {...}, "delivery": {...}}`; `GET /health` answers `ok`.
#[cfg(feature = "pdf-edit")]
fn serve(lib: &xms_core::Library, port: u16) -> anyhow::Result<()> {
    use std::io::{BufRead, BufReader, Read, Write};
    const MAX_BODY: usize = 64 << 20;
    let listener = std::net::TcpListener::bind(("127.0.0.1", port))?;
    eprintln!("detection API on http://127.0.0.1:{port}  (POST /detect)");
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let reply = |stream: &mut std::net::TcpStream, code: &str, body: &str| {
            let _ = write!(stream, "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        };
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            continue;
        }
        let (method, path) = {
            let mut p = line.split_whitespace();
            (p.next().unwrap_or("").to_string(), p.next().unwrap_or("").to_string())
        };
        let mut length = 0usize;
        loop {
            let mut h = String::new();
            if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':') {
                if k.eq_ignore_ascii_case("content-length") {
                    length = v.trim().parse().unwrap_or(0);
                }
            }
        }
        match (method.as_str(), path.as_str()) {
            ("GET", "/health") => reply(&mut stream, "200 OK", "\"ok\""),
            ("POST", "/detect") if length > 0 && length <= MAX_BODY => {
                let mut body = vec![0u8; length];
                if reader.read_exact(&mut body).is_err() {
                    reply(&mut stream, "400 Bad Request", "{\"error\":\"body cut short\"}");
                    continue;
                }
                let ext = if body.starts_with(b"%PDF") { "pdf" } else { "img" };
                let tmp = std::env::temp_dir().join(format!("xms-detect-{}-{port}.{ext}", std::process::id()));
                let out = std::fs::write(&tmp, &body).map_err(anyhow::Error::from).and_then(|_| lib.trace_file(&tmp));
                let _ = std::fs::remove_file(&tmp);
                match out {
                    Ok(Some(t)) => reply(&mut stream, "200 OK", &serde_json::json!({ "found": true, "detection": t.detection, "delivery": t.delivery }).to_string()),
                    Ok(None) => reply(&mut stream, "200 OK", "{\"found\":false}"),
                    Err(e) => reply(&mut stream, "422 Unprocessable Entity", &serde_json::json!({ "error": e.to_string() }).to_string()),
                }
            }
            ("POST", "/detect") => reply(&mut stream, "413 Payload Too Large", "{\"error\":\"send the file as the body (up to 64 MB)\"}"),
            _ => reply(&mut stream, "404 Not Found", "{\"error\":\"POST /detect or GET /health\"}"),
        }
    }
    Ok(())
}
