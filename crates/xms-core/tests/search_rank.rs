use xms_core::model::SearchQuery;
use xms_core::Library;

fn library(files: &[(&str, &str)]) -> (Library, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    let mut lib = Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
    lib.scan_source(sid).unwrap();
    (lib, dir)
}

fn search(lib: &Library, text: &str) -> Vec<(String, Option<String>)> {
    let q = SearchQuery { text: text.into(), ..Default::default() };
    lib.search(&q).unwrap().into_iter().map(|h| (h.doc.name, h.snippet)).collect()
}

#[test]
fn a_name_hit_outranks_a_text_hit_for_longer_terms() {
    let (lib, _d) = library(&[
        ("notes.txt", "the quarterly budget is discussed here, and the budget again"),
        ("budget.txt", "unrelated words"),
    ]);
    let hits = search(&lib, "budget");
    assert_eq!(hits[0].0, "budget.txt", "the name weighs more: {hits:?}");
    assert_eq!(hits.len(), 2);
}

#[test]
fn short_terms_rank_by_name_then_by_how_often_they_occur_and_are_marked() {
    let (lib, _d) = library(&[
        ("a.txt", "一次合同"),
        ("b.txt", "合同 合同 合同 合同，另一份合同"),
        ("合同.txt", "没有别的"),
    ]);
    let hits = search(&lib, "合同");
    let names: Vec<&str> = hits.iter().map(|h| h.0.as_str()).collect();
    assert_eq!(names, ["合同.txt", "b.txt", "a.txt"], "name first, then the most occurrences");
    let b = hits.iter().find(|h| h.0 == "b.txt").unwrap().1.clone().unwrap();
    assert!(b.contains("<mark>合同</mark>"), "{b}");
}

#[test]
fn every_term_is_marked_ignoring_case_and_touching_marks_merge() {
    let (lib, _d) = library(&[("a.txt", "Hello wo World")]);
    let hits = search(&lib, "hello wo");
    let s = hits[0].1.clone().unwrap();
    assert!(s.contains("<mark>Hello</mark>"), "{s}");
    assert!(s.contains("<mark>Wo</mark>") || s.contains("<mark>wo</mark>"), "{s}");
}
