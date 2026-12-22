use std::io::Write;

use xms_core::{Library, SearchQuery};

fn make_docx(path: &std::path::Path, title: &str, body: &str) {
    let f = std::fs::File::create(path).unwrap();
    let mut z = zip::ZipWriter::new(f);
    let o = zip::write::SimpleFileOptions::default();
    z.start_file("word/document.xml", o).unwrap();
    write!(
        z,
        r#"<?xml version="1.0"?><w:document xmlns:w="x"><w:body><w:p><w:r><w:t>{body}</w:t></w:r></w:p></w:body></w:document>"#
    )
    .unwrap();
    z.start_file("docProps/core.xml", o).unwrap();
    write!(
        z,
        r#"<?xml version="1.0"?><cp:coreProperties xmlns:cp="a" xmlns:dc="b"><dc:title>{title}</dc:title><dc:creator>Alice</dc:creator></cp:coreProperties>"#
    )
    .unwrap();
    z.finish().unwrap();
}

fn q(text: &str) -> SearchQuery {
    SearchQuery { text: text.into(), limit: 20, ..Default::default() }
}

#[test]
fn scan_search_tag_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("notes.txt"), "quarterly budget review meeting").unwrap();
    std::fs::write(dir.path().join("中文.txt"), "合同付款条款与违约责任").unwrap();
    make_docx(&dir.path().join("report.docx"), "Annual Report", "revenue grew strongly");
    std::fs::write(dir.path().join("ignored.xyz"), "budget").unwrap();

    let mut lib = Library::open_in_memory().unwrap();
    let exts: Vec<String> = ["txt", "docx"].iter().map(|s| s.to_string()).collect();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &exts).unwrap();

    let r = lib.scan_source(sid).unwrap();
    assert_eq!((r.added, r.failed), (3, 0));

    // content search (FTS path)
    let hits = lib.search(&q("budget")).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].doc.name, "notes.txt");
    assert!(hits[0].snippet.as_deref().unwrap().contains("<mark>"));

    // CJK substring, 2 chars -> LIKE path; 4 chars -> FTS path
    assert_eq!(lib.search(&q("合同")).unwrap().len(), 1);
    assert_eq!(lib.search(&q("违约责任")).unwrap().len(), 1);

    // docx content + metadata
    let hits = lib.search(&q("revenue")).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].doc.title.as_deref(), Some("Annual Report"));
    assert_eq!(hits[0].doc.author.as_deref(), Some("Alice"));
    // title is searchable
    assert_eq!(lib.search(&q("Annual")).unwrap().len(), 1);

    // incremental rescan: nothing changes
    let r = lib.scan_source(sid).unwrap();
    assert_eq!((r.added, r.updated, r.unchanged), (0, 0, 3));

    // tags
    let id = hits[0].doc.id;
    lib.tag_document(id, "finance/report").unwrap();
    let tagged = lib.search(&SearchQuery { tags: vec!["finance/report".into()], limit: 10, ..Default::default() }).unwrap();
    assert_eq!(tagged.len(), 1);
    assert_eq!(tagged[0].doc.tags, vec!["finance/report"]);
    assert_eq!(lib.list_tags().unwrap()[0].count, 1);

    // removal is detected
    std::fs::remove_file(dir.path().join("notes.txt")).unwrap();
    let r = lib.scan_source(sid).unwrap();
    assert_eq!(r.removed, 1);
    assert!(lib.search(&q("budget")).unwrap().is_empty());
}

#[test]
fn recent_views_list_new_and_looked_at_documents() {
    let dir = tempfile::tempdir().unwrap();
    for n in ["a", "b", "c"] {
        std::fs::write(dir.path().join(format!("{n}.txt")), format!("note {n} budget")).unwrap();
    }
    let mut lib = Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
    lib.scan_source(sid).unwrap();
    let scoped = |scope: &str, text: &str| SearchQuery { text: text.into(), scope: Some(scope.into()), limit: 20, ..Default::default() };
    let names = |hits: Vec<xms_core::SearchHit>| hits.into_iter().map(|h| h.doc.name).collect::<Vec<_>>();

    assert_eq!(names(lib.search(&scoped("added", "")).unwrap()).len(), 3);
    assert!(lib.search(&scoped("accessed", "")).unwrap().is_empty(), "nothing looked at yet");

    let id_of = |n: &str| lib.search(&q(n)).unwrap().iter().find(|h| h.doc.name == format!("{n}.txt")).unwrap().doc.id;
    let (a, c) = (id_of("a"), id_of("c"));
    lib.touch_document(a).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    lib.touch_document(c).unwrap();
    assert_eq!(names(lib.search(&scoped("accessed", "")).unwrap()), ["c.txt", "a.txt"]);
    assert_eq!(names(lib.search(&scoped("accessed", "budget")).unwrap()).len(), 2, "text search stays inside the view");
}

/// The duplicates view lists only files whose content is shared, copies together; empty files are not duplicates.
#[test]
fn duplicates_view_groups_identical_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    std::fs::write(dir.path().join("a.txt"), "same words here").unwrap();
    std::fs::write(dir.path().join("sub").join("a copy.txt"), "same words here").unwrap();
    std::fs::write(dir.path().join("big.txt"), "x".repeat(500)).unwrap();
    std::fs::write(dir.path().join("big2.txt"), "x".repeat(500)).unwrap();
    std::fs::write(dir.path().join("other.txt"), "different words").unwrap();
    std::fs::write(dir.path().join("e1.txt"), "").unwrap();
    std::fs::write(dir.path().join("e2.txt"), "").unwrap();
    let mut lib = Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
    lib.scan_source(sid).unwrap();
    let dups = lib.search(&SearchQuery { scope: Some("duplicates".into()), limit: 50, ..Default::default() }).unwrap();
    let names: Vec<_> = dups.iter().map(|h| h.doc.name.as_str()).collect();
    assert_eq!(names, ["big.txt", "big2.txt", "a.txt", "a copy.txt"], "biggest first, each group together: {names:?}");
}

/// Font folders are remembered, deduplicated, and report how many font files they hold; a missing one is flagged.
#[test]
fn font_folders_are_saved_and_counted() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("deep")).unwrap();
    std::fs::write(dir.path().join("a.ttf"), b"not really a font").unwrap();
    std::fs::write(dir.path().join("deep").join("b.OTF"), b"nor this").unwrap();
    std::fs::write(dir.path().join("readme.txt"), b"x").unwrap();
    let lib = Library::open_in_memory().unwrap();
    assert!(lib.font_dirs().unwrap().is_empty());
    let d = dir.path().to_str().unwrap().to_string();
    let status = lib.set_font_dirs(vec![d.clone(), d.to_uppercase(), "Z:/no/such/folder".into(), "  ".into()]).unwrap();
    assert_eq!(status.len(), 2, "duplicate and blank entries are dropped");
    assert!(status[0].exists && status[0].files == 2, "{status:?}");
    assert!(!status[1].exists && status[1].files == 0);
    assert_eq!(lib.font_dirs().unwrap().len(), 2);
    assert_eq!(lib.font_dir_status().unwrap()[0].files, 2);
}

#[test]
fn source_stats_count_formats_statuses_the_largest_and_failures() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "hello").unwrap();
    std::fs::write(dir.path().join("b.txt"), "hello world, a bit longer").unwrap();
    std::fs::write(dir.path().join("c.md"), "# title").unwrap();
    // a Word file that is not one: it fails to be read
    std::fs::write(dir.path().join("bad.docx"), "not a word file").unwrap();
    let mut lib = Library::open_in_memory().unwrap();
    let empty = lib.add_source(tempfile::tempdir().unwrap().path().to_str().unwrap(), &["txt".to_string()]).unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string(), "md".to_string(), "docx".to_string()]).unwrap();
    lib.list_source_with(sid, &mut |_| {}).unwrap();
    let before = lib.source_stats().unwrap();
    let s = before.iter().find(|s| s.source_id == sid).unwrap();
    assert_eq!(s.files, 4);
    assert_eq!(s.statuses.iter().find(|t| t.key == "pending").map(|t| t.files), Some(4));

    lib.process_pending(&mut |_, _| {}).unwrap();
    let all = lib.source_stats().unwrap();
    let s = all.iter().find(|s| s.source_id == sid).unwrap();
    assert_eq!(s.formats.iter().map(|t| (t.key.as_str(), t.files)).collect::<Vec<_>>(), [("txt", 2), ("docx", 1), ("md", 1)]);
    assert_eq!(s.bytes, 5 + 25 + 7 + 15);
    assert_eq!(s.largest.as_ref().map(|b| (b.name.as_str(), b.size)), Some(("b.txt", 25)));
    let st = |k: &str| s.statuses.iter().find(|t| t.key == k).map(|t| t.files).unwrap_or(0);
    assert_eq!((st("ok"), st("pending"), st("error")), (3, 0, 1));
    assert_eq!(s.failed.len(), 1);
    assert_eq!(s.failed[0].name, "bad.docx");
    assert!(s.failed[0].error.is_some());
    // a folder without files has empty statistics
    let e = all.iter().find(|s| s.source_id == empty).unwrap();
    assert_eq!((e.files, e.bytes, e.largest.is_none(), e.formats.len()), (0, 0, true, 0));
}

#[test]
fn format_counts_list_the_formats_most_files_first() {
    let dir = tempfile::tempdir().unwrap();
    for n in ["a.txt", "b.txt", "c.md"] {
        std::fs::write(dir.path().join(n), "x").unwrap();
    }
    let mut lib = Library::open_in_memory().unwrap();
    assert!(lib.format_counts().unwrap().is_empty());
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string(), "md".to_string()]).unwrap();
    lib.scan_source(sid).unwrap();
    assert_eq!(lib.format_counts().unwrap(), [("txt".to_string(), 2), ("md".to_string(), 1)]);
    lib.mark_source_removed(sid).unwrap();
    assert!(lib.format_counts().unwrap().is_empty());
}
