use xms_core::{Library, SearchQuery};

fn names(lib: &Library, text: &str, sort: &str, desc: bool, offset: usize, limit: usize) -> Vec<String> {
    let q = SearchQuery { text: text.into(), sort: Some(sort.into()), desc, limit, offset, ..Default::default() };
    lib.search(&q).unwrap().into_iter().map(|h| h.doc.name).collect()
}

#[test]
fn an_explicit_sort_orders_by_name_size_and_type_in_either_direction_and_pages() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("banana.txt"), "fruit report 12345678901234567890").unwrap();
    std::fs::write(dir.path().join("Apple.md"), "fruit report 1").unwrap();
    std::fs::write(dir.path().join("cherry.txt"), "fruit report 1234567890").unwrap();
    let mut lib = Library::open_in_memory().unwrap();
    let exts: Vec<String> = ["txt", "md"].iter().map(|s| s.to_string()).collect();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &exts).unwrap();
    lib.scan_source(sid).unwrap();

    // names sort without regard to case; with and without search text, FTS and LIKE paths
    for text in ["", "fruit", "fr"] {
        assert_eq!(names(&lib, text, "name", false, 0, 10), ["Apple.md", "banana.txt", "cherry.txt"], "{text:?}");
        assert_eq!(names(&lib, text, "name", true, 0, 10), ["cherry.txt", "banana.txt", "Apple.md"], "{text:?}");
        assert_eq!(names(&lib, text, "size", true, 0, 10), ["banana.txt", "cherry.txt", "Apple.md"], "{text:?}");
        assert_eq!(names(&lib, text, "size", false, 0, 10), ["Apple.md", "cherry.txt", "banana.txt"], "{text:?}");
        assert_eq!(names(&lib, text, "type", false, 0, 10)[0], "Apple.md", "{text:?}");
    }
    // pages of a sorted list line up
    assert_eq!(names(&lib, "", "name", false, 0, 2), ["Apple.md", "banana.txt"]);
    assert_eq!(names(&lib, "", "name", false, 2, 2), ["cherry.txt"]);
}
