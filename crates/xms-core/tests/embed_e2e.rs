//! Real-model check. Run: XMS_EMBED_MODEL=<gguf> cargo test --release -p xms-core --features llm --test embed_e2e -- --ignored --nocapture
#![cfg(feature = "llm")]
use xms_core::embed::Embedder;

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[test]
#[ignore]
fn related_texts_are_closer_than_unrelated_ones() {
    let path = std::env::var("XMS_EMBED_MODEL").expect("XMS_EMBED_MODEL");
    let e = Embedder::load(std::path::Path::new(&path)).unwrap();
    println!("model {} dim {}", e.name, e.dim);
    let docs: Vec<String> = ["本合同有效期为三年，到期前一个月可以续签。", "服务等级：响应时间不超过四小时，恢复时间不超过二十四小时。", "红烧肉需要五花肉、冰糖和酱油，小火炖煮一个小时。"].iter().map(|s| s.to_string()).collect();
    let t = std::time::Instant::now();
    let dv = e.embed(&docs).unwrap();
    println!("3 chunks in {:?}", t.elapsed());
    assert!(dv.iter().all(|v| v.len() == e.dim && (dot(v, v) - 1.0).abs() < 1e-3));
    for (q, want) in [("出了故障多久会有人来处理？", 1), ("合同什么时候到期？", 0), ("做红烧肉要放什么调料？", 2)] {
        let qv = e.embed(&[q.to_string()]).unwrap().remove(0);
        let sims: Vec<f32> = dv.iter().map(|d| dot(&qv, d)).collect();
        println!("{q} -> {sims:?}");
        let best = sims.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0;
        assert_eq!(best, want, "{q}");
    }
}

#[test]
#[ignore]
fn the_chunks_of_a_library_get_vectors_and_the_nearest_is_the_answer() {
    use xms_core::chunks::decode_vec;
    let path = std::env::var("XMS_EMBED_MODEL").expect("XMS_EMBED_MODEL");
    let e = Embedder::load(std::path::Path::new(&path)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("合同.txt"), "本合同有效期为三年，到期前一个月可以续签。").unwrap();
    std::fs::write(dir.path().join("协议.txt"), "服务等级：响应时间不超过四小时。").unwrap();
    std::fs::write(dir.path().join("食谱.txt"), "红烧肉需要五花肉、冰糖和酱油。").unwrap();
    let mut lib = xms_core::Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
    lib.scan_source(sid).unwrap();
    assert_eq!(lib.embedding_counts(&e.name).unwrap(), (0, 3));
    loop {
        let todo = lib.chunks_to_embed(&e.name, 2).unwrap();
        if todo.is_empty() {
            break;
        }
        let vs = e.embed(&todo.iter().map(|(_, t)| t.clone()).collect::<Vec<_>>()).unwrap();
        lib.store_vectors(&e.name, &todo.iter().map(|(i, _)| *i).zip(vs).collect::<Vec<_>>()).unwrap();
    }
    assert_eq!(lib.embedding_counts(&e.name).unwrap(), (3, 3));
    let q = e.embed(&["出了故障多久会有人来处理？".to_string()]).unwrap().remove(0);
    let mut best = (f32::MIN, String::new());
    for (_, text, blob) in lib.all_vectors(&e.name).unwrap() {
        let s = dot(&q, &decode_vec(&blob));
        if s > best.0 {
            best = (s, text);
        }
    }
    println!("nearest: {best:?}");
    assert!(best.1.contains("响应时间"));
}

#[test]
#[ignore]
fn hybrid_retrieval_finds_what_words_alone_miss() {
    let path = std::env::var("XMS_EMBED_MODEL").expect("XMS_EMBED_MODEL");
    let e = Embedder::load(std::path::Path::new(&path)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let filler: String = (1..=40).map(|i| format!("第{i}条：本条款规定了与采购无关的一般事项。")).collect();
    std::fs::write(dir.path().join("采购合同.txt"), format!("{filler}本合同有效期为三年，到期前一个月可以续签。违约金为合同总额的百分之五。{filler}")).unwrap();
    std::fs::write(dir.path().join("服务协议.txt"), "服务等级：响应时间不超过四小时，恢复时间不超过二十四小时。").unwrap();
    std::fs::write(dir.path().join("食谱.txt"), "红烧肉需要五花肉、冰糖和酱油，小火炖煮一个小时。").unwrap();
    let mut lib = xms_core::Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
    lib.scan_source(sid).unwrap();
    loop {
        let todo = lib.chunks_to_embed(&e.name, 16).unwrap();
        if todo.is_empty() {
            break;
        }
        let vs = e.embed(&todo.iter().map(|(_, t)| t.clone()).collect::<Vec<_>>()).unwrap();
        lib.store_vectors(&e.name, &todo.iter().map(|(i, _)| *i).zip(vs).collect::<Vec<_>>()).unwrap();
    }
    for (q, want) in [("出了故障多久会有人来处理？", Some("服务协议.txt")), ("合同什么时候到期？", Some("采购合同.txt")), ("违约金是多少？", Some("采购合同.txt")), ("做红烧肉要放什么调料？", Some("食谱.txt")), ("公司今年的营收是多少？", None)] {
        let qv = e.embed(&[q.to_string()]).unwrap().remove(0);
        let words = lib.retrieve(q).unwrap();
        let both = lib.retrieve_with(q, &[], Some((&e.name, &qv))).unwrap();
        println!("\n{q}\n  words: {:?}\n  both : {:?}", words.iter().map(|p| &p.name).collect::<Vec<_>>(), both.iter().map(|p| (&p.name, p.text.chars().take(14).collect::<String>())).collect::<Vec<_>>());
        if let Some(w) = want {
            assert_eq!(both.first().map(|p| p.name.as_str()), Some(w), "{q}");
        }
    }
}

#[test]
#[ignore]
fn the_chat_model_declines_when_the_found_passages_do_not_answer() {
    use std::sync::atomic::AtomicBool;
    let path = std::env::var("XMS_EMBED_MODEL").expect("XMS_EMBED_MODEL");
    let llm_path = std::env::var("XMS_LLM_MODEL").expect("XMS_LLM_MODEL");
    let e = Embedder::load(std::path::Path::new(&path)).unwrap();
    let llm = xms_core::llm::Llm::load(std::path::Path::new(&llm_path)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let filler: String = (1..=40).map(|i| format!("第{i}条：本条款规定了与采购无关的一般事项。")).collect();
    std::fs::write(dir.path().join("采购合同.txt"), format!("{filler}本合同有效期为三年，到期前一个月可以续签。违约金为合同总额的百分之五。{filler}")).unwrap();
    std::fs::write(dir.path().join("服务协议.txt"), "服务等级：响应时间不超过四小时，恢复时间不超过二十四小时。").unwrap();
    let mut lib = xms_core::Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
    lib.scan_source(sid).unwrap();
    loop {
        let todo = lib.chunks_to_embed(&e.name, 16).unwrap();
        if todo.is_empty() {
            break;
        }
        let vs = e.embed(&todo.iter().map(|(_, t)| t.clone()).collect::<Vec<_>>()).unwrap();
        lib.store_vectors(&e.name, &todo.iter().map(|(i, _)| *i).zip(vs).collect::<Vec<_>>()).unwrap();
    }
    for q in ["出了故障多久会有人来处理？", "违约金是多少？", "公司今年的营收是多少？", "董事长是谁？"] {
        let qv = e.embed(&[q.to_string()]).unwrap().remove(0);
        let ps = lib.retrieve_with(q, &[], Some((&e.name, &qv))).unwrap();
        let ans = llm.chat(&xms_core::ask::build_messages(q, &ps, "zh"), 200, &AtomicBool::new(false), &mut |_| true).unwrap();
        println!("\n{q}  [{} passages]\n  -> {ans}", ps.len());
    }
}
