use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use xms_core::Library;

#[test]
fn cancelled_scan_stops_and_keeps_existing_documents() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..5 {
        std::fs::write(dir.path().join(format!("f{i}.txt")), format!("hello {i}")).unwrap();
    }
    let mut lib = Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
    assert_eq!(lib.scan_source(sid).unwrap().added, 5);

    // a cancelled rescan must not mistake the unvisited files for deleted ones
    let flag = Arc::new(AtomicBool::new(true));
    lib.set_cancel_flag(flag.clone());
    let r = lib.scan_source(sid).unwrap();
    assert_eq!(r.removed, 0);
    assert_eq!(lib.count_documents().unwrap(), 5);

    // and a cancelled first scan of new files registers nothing, without error
    std::fs::write(dir.path().join("new.txt"), "x").unwrap();
    assert_eq!(lib.scan_source(sid).unwrap().added, 0);
    flag.store(false, Ordering::SeqCst);
    assert_eq!(lib.scan_source(sid).unwrap().added, 1);
}

#[test]
fn removing_a_source_drops_its_documents() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "hello").unwrap();
    let mut lib = Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
    lib.scan_source(sid).unwrap();
    assert_eq!(lib.count_documents().unwrap(), 1);
    lib.remove_source(sid).unwrap();
    assert_eq!(lib.count_documents().unwrap(), 0);
    assert!(lib.list_sources().unwrap().is_empty());
}
