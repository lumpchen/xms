use xms_core::{Library, SearchQuery};

fn lib_with_files(n: usize) -> (tempfile::TempDir, Library, i64) {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..n {
        std::fs::write(dir.path().join(format!("doc{i}.txt")), format!("invoice number {i}")).unwrap();
    }
    let mut lib = Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
    assert_eq!(lib.scan_source(sid).unwrap().added, n);
    (dir, lib, sid)
}

fn count(lib: &Library, table: &str) -> i64 {
    lib.table_row_count(table).unwrap()
}

#[test]
fn marked_folder_is_hidden_at_once_then_purged_in_batches() {
    // more than one purge batch (2000)
    let (_dir, lib, sid) = lib_with_files(2100);
    let id = lib.list_documents(1, 0).unwrap()[0].id;
    lib.tag_document(id, "keep-me").unwrap();
    assert_eq!(lib.list_tags().unwrap()[0].count, 1);

    lib.mark_source_removed(sid).unwrap();
    // hidden everywhere immediately, though no row has been deleted yet
    assert_eq!(lib.count_documents().unwrap(), 0);
    assert!(lib.list_sources().unwrap().is_empty());
    assert!(lib.list_documents(10, 0).unwrap().is_empty());
    let q = SearchQuery { text: "invoice".into(), limit: 10, ..Default::default() };
    assert!(lib.search(&q).unwrap().is_empty());
    assert_eq!(lib.list_tags().unwrap()[0].count, 0);
    assert!(lib.has_removed_sources().unwrap());
    assert_eq!(count(&lib, "documents"), 2100);

    let mut last = 0;
    lib.purge_removed_sources(&mut |n| last = n).unwrap();
    assert_eq!(last, 2100);
    assert!(!lib.has_removed_sources().unwrap());
    for t in ["documents", "doc_fts", "thumbnails", "document_tags", "sources"] {
        assert_eq!(count(&lib, t), 0, "{t} should be empty");
    }
}

#[test]
fn other_folders_are_untouched() {
    let (_d1, mut lib, s1) = lib_with_files(3);
    let d2 = tempfile::tempdir().unwrap();
    std::fs::write(d2.path().join("other.txt"), "invoice other").unwrap();
    let s2 = lib.add_source(d2.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
    lib.scan_source(s2).unwrap();

    lib.mark_source_removed(s1).unwrap();
    lib.purge_removed_sources(&mut |_| {}).unwrap();
    assert_eq!(lib.count_documents().unwrap(), 1);
    let q = SearchQuery { text: "invoice".into(), limit: 10, ..Default::default() };
    assert_eq!(lib.search(&q).unwrap().len(), 1);
    assert_eq!(lib.list_sources().unwrap().len(), 1);
    assert_eq!(count(&lib, "doc_fts"), 1);
}
