//! A local embedding model (GGUF) run in-process through llama.cpp: text in, a unit vector out, so that
//! texts that mean the same come out close together. Nothing leaves the machine.

use std::num::NonZeroU32;
use std::path::Path;

use anyhow::{anyhow, Result};
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::LlamaModel;

use crate::llm::{backend, threads};

/// Longest text embedded, in tokens (longer ones are cut), and how many texts share one pass.
const MAX_TOKENS: usize = 510;
const SEQS: usize = 8;

pub struct Embedder {
    model: LlamaModel,
    /// the model's name (its file name without `.gguf`): vectors of different models are not comparable
    pub name: String,
    pub dim: usize,
}

impl Embedder {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.is_file() {
            return Err(anyhow!("embedding model not found: {}", path.display()));
        }
        let model = LlamaModel::load_from_file(backend()?, path, &LlamaModelParams::default()).map_err(|e| anyhow!("cannot load the embedding model: {e}"))?;
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let dim = model.n_embd().max(0) as usize;
        Ok(Self { model, name, dim })
    }

    /// The vector of each text, normalised to length 1 (so a dot product is the cosine).
    pub fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let backend = backend()?;
        let n = MAX_TOKENS * SEQS;
        let t = threads();
        let params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(n as u32))
            .with_n_batch(n as u32)
            .with_n_ubatch(n as u32)
            .with_n_seq_max(SEQS as u32)
            .with_embeddings(true)
            .with_n_threads(t)
            .with_n_threads_batch(t);
        let mut ctx = self.model.new_context(backend, params).map_err(|e| anyhow!("cannot create the context: {e}"))?;
        let vocab = self.model.vocab();
        let mut out = Vec::with_capacity(texts.len());
        for group in texts.chunks(SEQS) {
            let mut batch = LlamaBatch::new(n, SEQS as i32);
            for (s, text) in group.iter().enumerate() {
                let mut tokens = vocab.tokenize(text.as_bytes(), true, false);
                tokens.truncate(MAX_TOKENS);
                let last = tokens.len().saturating_sub(1);
                for (i, tok) in tokens.iter().enumerate() {
                    batch.add(*tok, i as i32, &[s as i32], i == last).map_err(|e| anyhow!("{e}"))?;
                }
            }
            ctx.clear_kv_cache();
            ctx.decode(&mut batch).map_err(|e| anyhow!("decode: {e}"))?;
            for s in 0..group.len() {
                let v = ctx.embeddings_seq_ith(s as i32).map_err(|e| anyhow!("no embedding: {e}"))?;
                out.push(normalized(v));
            }
        }
        Ok(out)
    }
}

fn normalized(v: &[f32]) -> Vec<f32> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        v.iter().map(|x| x / norm).collect()
    } else {
        v.to_vec()
    }
}
