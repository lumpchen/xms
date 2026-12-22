//! A local chat model (GGUF) run in-process through llama.cpp. Nothing leaves the machine.

use std::num::NonZeroU32;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use anyhow::{anyhow, Result};
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::{LlamaChatMessage, LlamaModel};
use llama_cpp_2::sampling::LlamaSampler;

/// Threads for inference: `XMS_LLM_THREADS`, else half the logical cores, at most 8. ggml's workers
/// spin-wait for each other: using every logical core (16 here) made an answer take minutes instead of a second.
pub(crate) fn threads() -> i32 {
    std::env::var("XMS_LLM_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| (std::thread::available_parallelism().map(|n| n.get() as i32).unwrap_or(4) / 2).clamp(2, 8))
}

/// llama.cpp may be initialised once per process.
pub(crate) fn backend() -> Result<&'static LlamaBackend> {
    static B: OnceLock<std::result::Result<LlamaBackend, String>> = OnceLock::new();
    let b = B.get_or_init(|| {
        let mut b = LlamaBackend::init().map_err(|e| e.to_string())?;
        b.void_logs();
        Ok(b)
    });
    b.as_ref().map_err(|e| anyhow!("llama.cpp: {e}"))
}

/// The context (prompt plus answer) the model is asked to hold, in tokens.
const CONTEXT: u32 = 8192;

pub struct Llm {
    model: LlamaModel,
    pub name: String,
}

impl Llm {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.is_file() {
            return Err(anyhow!("model file not found: {}", path.display()));
        }
        let model = LlamaModel::load_from_file(backend()?, path, &LlamaModelParams::default()).map_err(|e| anyhow!("cannot load the model: {e}"))?;
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Ok(Self { model, name })
    }

    /// Runs the conversation `messages` (role, text) and streams the answer through `on_text`, which
    /// returns false to stop. Returns the whole answer. Stops early when `cancel` is set.
    pub fn chat(&self, messages: &[(String, String)], max_new: usize, cancel: &AtomicBool, on_text: &mut dyn FnMut(&str) -> bool) -> Result<String> {
        let backend = backend()?;
        let tmpl = self.model.chat_template(None).map_err(|e| anyhow!("the model has no chat template: {e}"))?;
        let msgs = messages
            .iter()
            .map(|(r, c)| LlamaChatMessage::new(r.clone(), c.clone()).map_err(|e| anyhow!("bad message: {e}")))
            .collect::<Result<Vec<_>>>()?;
        let prompt = self.model.apply_chat_template(&tmpl, &msgs, true).map_err(|e| anyhow!("chat template: {e}"))?;

        let vocab = self.model.vocab();
        // the template writes the special tokens itself
        let tokens = vocab.tokenize(prompt.as_bytes(), false, true);
        let n_ctx = CONTEXT.min(self.model.n_ctx_train().max(1024));
        if tokens.len() + max_new > n_ctx as usize {
            return Err(anyhow!("the question and passages are too long for the model ({} tokens)", tokens.len()));
        }
        let threads = threads();
        let t0 = std::time::Instant::now();
        let params = LlamaContextParams::default().with_n_ctx(NonZeroU32::new(n_ctx)).with_n_batch(n_ctx).with_n_threads(threads).with_n_threads_batch(threads);
        let mut ctx = self.model.new_context(backend, params).map_err(|e| anyhow!("cannot create the context: {e}"))?;

        let mut batch = LlamaBatch::new(n_ctx as usize, 1);
        let last = tokens.len() - 1;
        for (i, t) in tokens.iter().enumerate() {
            batch.add(*t, i as i32, &[0], i == last).map_err(|e| anyhow!("{e}"))?;
        }
        ctx.decode(&mut batch).map_err(|e| anyhow!("decode: {e}"))?;
        if std::env::var_os("XMS_LLM_DEBUG").is_some() {
            eprintln!("prompt {} tokens, {} threads, prefill {:?}", tokens.len(), threads, t0.elapsed());
        }

        // Plain greedy decoding makes a small model fall into loops ("…He is a versatile artist. He is a versatile
        // artist. …") that only end at the length limit. A repetition penalty over the recent text, a little
        // temperature (low: the answers must stay close to the passages) and a seeded draw keep it moving.
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(1);
        let mut sampler = LlamaSampler::chain_simple([
            LlamaSampler::penalties(self.model.n_vocab(), 256, 1.15, 0.0, 0.0),
            LlamaSampler::top_k(40),
            LlamaSampler::top_p(0.9, 1),
            LlamaSampler::temp(0.3),
            LlamaSampler::dist(seed),
        ]);
        let mut made = 0usize;
        let mut pos = tokens.len() as i32;
        let mut pending: Vec<u8> = Vec::new();
        let mut answer = String::new();
        for _ in 0..max_new {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let token = sampler.sample(&ctx, batch.n_tokens() - 1);
            sampler.accept(token);
            if vocab.is_eog(token) {
                break;
            }
            pending.extend(vocab.token_to_piece(token, false, None));
            // a character can be split between tokens: send only what is complete
            let ok = match std::str::from_utf8(&pending) {
                Ok(s) => s.len(),
                Err(e) => e.valid_up_to(),
            };
            if ok > 0 {
                let piece = String::from_utf8_lossy(&pending[..ok]).into_owned();
                pending.drain(..ok);
                answer.push_str(&piece);
                if !on_text(&piece) {
                    break;
                }
                // a loop that got through anyway: the same stretch four times in a row ends the answer
                made += 1;
                if made % 8 == 0 && ends_in_a_loop(&answer) {
                    break;
                }
            }
            batch.clear();
            batch.add(token, pos, &[0], true).map_err(|e| anyhow!("{e}"))?;
            pos += 1;
            ctx.decode(&mut batch).map_err(|e| anyhow!("decode: {e}"))?;
        }
        Ok(answer)
    }
}

/// Whether the text ends with the same stretch (12 to 400 bytes) repeated four times in a row.
fn ends_in_a_loop(text: &str) -> bool {
    let b = text.as_bytes();
    (12..=400).any(|len| b.len() >= len * 4 && (1..4).all(|k| b[b.len() - len..] == b[b.len() - len * (k + 1)..b.len() - len * k]))
}

#[cfg(test)]
mod loop_tests {
    use super::ends_in_a_loop;

    #[test]
    fn a_repeating_tail_is_caught_and_normal_text_is_not() {
        let looped = format!("Intro. {}", "他是一位多才多艺的艺术家，他的作品包括作曲、演唱和设计。".repeat(5));
        assert!(ends_in_a_loop(&looped));
        assert!(!ends_in_a_loop("Josef Veider was a German composer and singer, born in 1935, known for songs about feelings."));
        assert!(!ends_in_a_loop(&"他是一位艺术家。".repeat(3)), "three copies are not yet a loop");
    }
}
