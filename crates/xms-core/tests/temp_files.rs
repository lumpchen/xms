use xms_core::Library;

#[test]
fn editor_temp_files_are_not_indexed_and_are_dropped_if_already_there() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("real.txt"), "hello").unwrap();
    std::fs::write(dir.path().join("~$real.txt"), "lock").unwrap();
    std::fs::write(dir.path().join(".~lock.real.txt#"), "lock").unwrap();
    std::fs::write(dir.path().join("~WRL0001.tmp"), "x").unwrap();
    std::fs::write(dir.path().join(".hidden.txt"), "x").unwrap();
    let mut lib = Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string(), "tmp".to_string()]).unwrap();
    assert_eq!(lib.scan_source(sid).unwrap().added, 1);
    assert_eq!(lib.list_documents(10, 0).unwrap()[0].name, "real.txt");
}
