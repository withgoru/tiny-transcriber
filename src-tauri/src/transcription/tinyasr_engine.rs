use std::path::PathBuf;

use tinyasr::{DEFAULT_BEAM, DEFAULT_CONTEXT_SCORE, Models, Transcription, Word};

use super::{Engine, Recognizer};

const LANGUAGE: &str = "ko";

#[derive(Clone)]
pub struct TinyAsr {
    asr: PathBuf,
    vad: PathBuf,
}

impl TinyAsr {
    pub fn new(asr: PathBuf, vad: PathBuf) -> Self {
        Self { asr, vad }
    }
}

impl Engine for TinyAsr {
    type Model = Models;

    fn load(&self) -> Result<Models, String> {
        Models::load_file(&self.asr, &self.vad).map_err(str::to_owned)
    }

    fn recognizer<'m>(
        &self,
        model: &'m Models,
        phrases: &[String],
    ) -> Result<Box<dyn Recognizer + 'm>, String> {
        let mut transcription = Transcription::new(model, LANGUAGE, DEFAULT_BEAM)?;
        let phrases: Vec<&str> = phrases.iter().map(String::as_str).collect();
        // Before any audio, and empty means no bias.
        transcription.set_context_phrases(&phrases, DEFAULT_CONTEXT_SCORE);
        Ok(Box::new(transcription))
    }
}

impl Recognizer for Transcription<'_> {
    fn push(&mut self, pcm: &[f32]) {
        Transcription::push(self, pcm);
    }

    fn finish(&mut self) {
        Transcription::finish(self);
    }

    fn next_segment(&mut self) -> Option<(f64, f64, String)> {
        let words = self.next()?;
        let (start, end) = (words.first()?.start, words.last()?.end);
        Some((start.into(), end.into(), join(&words)))
    }
}

fn join(words: &[Word]) -> String {
    let mut text = String::new();
    for word in words {
        if !text.is_empty() && !word.join {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
    text
}
