//! Real-model check. Run: XMS_LLM_MODEL=<gguf> cargo test --release -p xms-core --features llm --test ask_llm_e2e -- --ignored --nocapture
#![cfg(feature = "llm")]
use std::sync::atomic::AtomicBool;
use xms_core::ask::{build_messages, parse_keywords, rewrite_messages};
use xms_core::llm::Llm;
use xms_core::Library;

#[test]
#[ignore]
fn rewritten_questions_find_and_answer() {
    let model = std::env::var("XMS_LLM_MODEL").expect("XMS_LLM_MODEL");
    let dir = tempfile::tempdir().unwrap();
    let filler: String = (1..=60).map(|i| format!("第{i}条：本条款规定了与本问题无关的一般事项。")).collect();
    let docs = [
        ("采购合同.txt", format!("{filler}本合同自双方签字之日起生效，有效期为三年，到期前一个月可以续签。付款方式：合同签订后十个工作日内支付30%预付款。{filler}")),
        ("服务协议.txt", "服务等级：响应时间不超过四小时，恢复时间不超过二十四小时。".to_string()),
        ("食谱.txt", "红烧肉需要五花肉、冰糖和酱油，小火炖煮一个小时。".to_string()),
    ];
    for (n, t) in &docs { std::fs::write(dir.path().join(n), t).unwrap(); }
    let mut lib = Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
    lib.scan_source(sid).unwrap();
    let llm = Llm::load(std::path::Path::new(&model)).unwrap();
    let no = AtomicBool::new(false);
    for q in ["合同什么时候到期？", "出了故障多久会有人来处理？", "做红烧肉要放什么调料？"] {
        let t = std::time::Instant::now();
        let kw = parse_keywords(&llm.chat(&rewrite_messages(q), 60, &no, &mut |_| true).unwrap());
        let tk = t.elapsed();
        let plain: Vec<_> = lib.retrieve(q).unwrap().iter().map(|p| p.name.clone()).collect();
        let ps = lib.retrieve_with(q, &kw, None).unwrap();
        println!("\n=== {q}\n keywords ({tk:?}): {kw:?}\n without: {plain:?}\n with: {:?}", ps.iter().map(|p| (&p.name, p.text.chars().count())).collect::<Vec<_>>());
        let t = std::time::Instant::now();
        let ans = llm.chat(&build_messages(q, &ps, "zh"), 300, &no, &mut |_| true).unwrap();
        println!(" answer ({:?}): {ans}", t.elapsed());
    }
}

#[test]
#[ignore]
fn answers_follow_the_interface_language() {
    let model = std::env::var("XMS_LLM_MODEL").expect("XMS_LLM_MODEL");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("合同.txt"), "本合同有效期为三年，到期前一个月可以续签。违约金为合同总额的百分之五。").unwrap();
    std::fs::write(dir.path().join("spec.txt"), "The service responds within four hours. Recovery takes at most twenty-four hours.").unwrap();
    let mut lib = Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
    lib.scan_source(sid).unwrap();
    let llm = Llm::load(std::path::Path::new(&model)).unwrap();
    for (q, lang) in [("合同的有效期是多久？", "en"), ("How long is the contract term? 合同有效期", "en"), ("How quickly does the service respond?", "zh"), ("资料里有没有提到董事长？", "en"), ("Who is the chairman?", "zh")] {
        let ps = lib.retrieve(q).unwrap();
        let ans = llm.chat(&build_messages(q, &ps, lang), 200, &AtomicBool::new(false), &mut |_| true).unwrap();
        println!("\n[{lang}] {q}  ({} passages)\n  -> {ans}", ps.len());
    }
}

/// A chat with a model about watermarks: each turn gets the history and the watermarks the document has.
#[test]
#[ignore]
fn a_conversation_edits_the_watermarks() {
    use xms_core::ai_edit::{edit_messages, parse_edit_answer, EditOp, MarkState};
    let model = std::env::var("XMS_LLM_MODEL").expect("XMS_LLM_MODEL");
    let llm = Llm::load(std::path::Path::new(&model)).unwrap();
    let mut history: Vec<(String, String)> = Vec::new();
    let mut marks: Vec<MarkState> = Vec::new();
    for req in [
        "在 odd page 上加上 watermark “dasfjlwe124 42”",
        "改成红色，透明度 70",
        "字体小一点",
        "角度30",
        "再淡一点",
        "再加一个蓝色的 DRAFT 水印，放在内容下面",
        "把第一个水印删掉",
        "只要偶数页",
        "你能做什么？",
        "把水印都删掉",
    ] {
        let t = std::time::Instant::now();
        let ans = llm.chat(&edit_messages(req, &history, &marks), 300, &AtomicBool::new(false), &mut |_| true).unwrap();
        match parse_edit_answer(&ans, req, &marks) {
            Ok(a) => {
                for op in &a.ops {
                    match op {
                        EditOp::Add { plan } => {
                            let id = marks.iter().map(|m| m.id).max().unwrap_or(0) + 1;
                            marks.push(MarkState { id, plan: plan.clone() });
                        }
                        EditOp::Update { id, plan } => marks.iter_mut().filter(|m| m.id == *id).for_each(|m| m.plan = plan.clone()),
                        EditOp::Remove { id } => marks.retain(|m| m.id != *id),
                        EditOp::RemoveAll => marks.clear(),
                    }
                }
                println!("{req}  ({:?})\n   {}\n   reply={:?}", t.elapsed(), a.raw, a.reply);
                history.push(("user".into(), req.into()));
                history.push(("assistant".into(), a.raw));
            }
            Err(e) => println!("{req} -> refused: {e} | raw {}", ans.replace('\n', " ")),
        }
    }
    println!("left: {}", marks.len());
}
