//! An AI that does what it was told to, to try everything around one without
//! any: no program is run and nothing leaves the computer.

use crate::{Cancel, Provider, ProviderError, Question, ToolResult, Tools};
use serde_json::Value;

/// A provider that follows a script.
#[derive(Debug)]
pub struct Scripted {
    /// The tools it asks for at each question, in order.
    pub calls: Vec<(String, Value)>,
    /// What it answers afterwards.
    pub answer: Result<String, ProviderError>,
    /// Everything the tools gave it.
    pub received: Vec<ToolResult>,
    /// Every question as it reached it.
    pub questions: Vec<String>,
}

impl Scripted {
    /// Asks for `calls`, then answers `answer`.
    pub fn new(calls: Vec<(&str, Value)>, answer: &str) -> Self {
        Self {
            calls: calls
                .into_iter()
                .map(|(name, arguments)| (name.to_owned(), arguments))
                .collect(),
            answer: Ok(answer.to_owned()),
            received: Vec::new(),
            questions: Vec::new(),
        }
    }
}

impl Provider for Scripted {
    fn name(&self) -> String {
        "fake".to_owned()
    }

    fn model(&self) -> String {
        "scripted".to_owned()
    }

    fn ask(
        &mut self,
        question: &Question<'_>,
        tools: &mut dyn Tools,
        cancel: &Cancel,
    ) -> Result<String, ProviderError> {
        self.questions.push(question.text.to_owned());
        for (name, arguments) in &self.calls {
            if cancel.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            self.received.push(tools.call(name, arguments));
        }
        self.answer.clone()
    }
}
