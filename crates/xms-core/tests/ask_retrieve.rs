use xms_core::ask::build_messages;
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

#[test]
fn a_chinese_question_finds_the_passage_that_answers_it() {
    let (lib, _d) = library(&[
        ("合同.txt", "本合同自双方签字之日起生效，有效期为三年，到期前一个月可以续签。"),
        ("食谱.txt", "红烧肉需要五花肉、冰糖和酱油。"),
    ]);
    let ps = lib.retrieve("请问合同的有效期是多久？").unwrap();
    assert_eq!(ps.len(), 1, "{ps:?}");
    assert_eq!(ps[0].name, "合同.txt");
    assert!(ps[0].text.contains("有效期为三年"));
    assert_eq!(ps[0].page, None);
}

#[test]
fn an_english_question_ignores_filler_words() {
    let (lib, _d) = library(&[("a.txt", "The signature dictionary holds the byte range."), ("b.txt", "Nothing about it.")]);
    let ps = lib.retrieve("What does the signature dictionary hold?").unwrap();
    assert_eq!(ps.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["a.txt"]);
}

#[test]
fn a_question_with_nothing_to_search_for_finds_nothing() {
    let (lib, _d) = library(&[("a.txt", "text")]);
    assert!(lib.retrieve("？？").unwrap().is_empty());
}

#[test]
fn the_prompt_numbers_the_passages_and_ends_with_the_question() {
    let (lib, _d) = library(&[("合同.txt", "有效期为三年。")]);
    let ps = lib.retrieve("合同有效期").unwrap();
    let m = build_messages("合同有效期是多久？", &ps, "zh");
    assert_eq!(m[0].0, "system");
    assert_eq!(m[1].0, "user");
    assert!(m[1].1.contains("[1] 《合同.txt》") && m[1].1.contains("问题：合同有效期是多久？") && m[1].1.ends_with("答案只能用简体中文书写。）"), "{}", m[1].1);
}

#[test]
fn a_long_document_gives_the_chunk_that_answers_not_its_start() {
    let filler: String = (1..=80).map(|i| format!("第{i}条：本条款规定了与采购无关的一般事项。")).collect();
    let text = format!("{filler}特别约定：违约金为合同总额的百分之五。{filler}");
    let (lib, _d) = library(&[("长合同.txt", &text)]);
    let ps = lib.retrieve("违约金是多少？").unwrap();
    assert!(!ps.is_empty());
    assert!(ps[0].text.contains("违约金为合同总额的百分之五"), "{}", ps[0].text);
    assert!(ps[0].text.chars().count() < 700, "{}", ps[0].text.chars().count());
}

#[test]
fn extra_words_find_a_document_the_question_does_not_share_words_with() {
    let (lib, _d) = library(&[("服务协议.txt", "服务等级：响应时间不超过四小时，恢复时间不超过二十四小时。")]);
    let q = "多久会有人来处理故障？";
    assert!(lib.retrieve(q).unwrap().is_empty());
    let ps = lib.retrieve_with(q, &["响应时间".to_string()], None).unwrap();
    assert_eq!(ps.len(), 1);
    assert!(ps[0].text.contains("响应时间不超过四小时"));
}

#[test]
fn chunks_are_kept_with_the_document_and_go_with_it() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "第一句话。第二句话。").unwrap();
    std::fs::write(dir.path().join("b.txt"), "Another file. With two sentences.").unwrap();
    let mut lib = Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
    lib.scan_source(sid).unwrap();
    assert_eq!(lib.table_row_count("chunks").unwrap(), 2);
    assert_eq!(lib.count_unchunked().unwrap(), 0);

    // a changed file gets its chunks replaced
    std::fs::write(dir.path().join("a.txt"), "全新的内容，而且更长一些。").unwrap();
    lib.scan_source(sid).unwrap();
    assert_eq!(lib.table_row_count("chunks").unwrap(), 2);

    lib.remove_source(sid).unwrap();
    assert_eq!(lib.table_row_count("chunks").unwrap(), 0);
}

#[test]
fn a_chunk_close_in_meaning_is_found_without_any_shared_word() {
    let (lib, _d) = library(&[("服务协议.txt", "响应时间不超过四小时。"), ("食谱.txt", "红烧肉需要五花肉和冰糖。")]);
    let q = "多久会有人来处理故障？";
    assert!(lib.retrieve(q).unwrap().is_empty());
    // vectors as an embedding model might give them: the question is near the agreement
    for (id, t) in lib.chunks_to_embed("m", 10).unwrap() {
        let v = if t.contains("响应") { vec![0.9, 0.1] } else { vec![0.0, 1.0] };
        lib.store_vectors("m", &[(id, v)]).unwrap();
    }
    let ps = lib.retrieve_with(q, &[], Some(("m", &[1.0, 0.0]))).unwrap();
    assert_eq!(ps.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["服务协议.txt"]);
}

#[test]
fn a_chunk_found_by_words_and_by_meaning_comes_first() {
    let (lib, _d) = library(&[("a.txt", "合同的违约金为百分之五。"), ("b.txt", "合同的付款方式为分期。"), ("c.txt", "违约责任由乙方承担。")]);
    for (id, t) in lib.chunks_to_embed("m", 10).unwrap() {
        // b is nearest in meaning, but only a holds the words and is second by meaning
        let v = if t.contains("付款") { vec![1.0, 0.0] } else if t.contains("百分之五") { vec![0.95, 0.312] } else { vec![0.4, 0.9] };
        lib.store_vectors("m", &[(id, v)]).unwrap();
    }
    let ps = lib.retrieve_with("违约金是多少？", &[], Some(("m", &[1.0, 0.0]))).unwrap();
    assert_eq!(ps[0].name, "a.txt", "{:?}", ps.iter().map(|p| &p.name).collect::<Vec<_>>());
}

#[test]
fn the_prompt_asks_for_the_interface_language() {
    let (lib, _d) = library(&[("合同.txt", "有效期为三年。")]);
    let ps = lib.retrieve("合同有效期").unwrap();
    let m = build_messages("How long is the term?", &ps, "en");
    assert!(m[0].1.contains("Always write your answer in English") && m[0].1.contains("No relevant content was found"), "{}", m[0].1);
    assert!(m[1].1.starts_with("Sources:") && m[1].1.contains("[1] 《合同.txt》") && m[1].1.ends_with("(Write the answer in English only.)"), "{}", m[1].1);
    let zh = build_messages("How long is the term?", &ps, "zh");
    assert!(zh[0].1.contains("简体中文") && zh[1].1.starts_with("资料："));
}
