//! Project the Codex endpoint's Responses stream into the standard output
//! events. That stream is sparser than the Platform's (no sequence numbers,
//! items without IDs), so the Platform projector refuses it. Hellas validates
//! the projected transcript against the signed limits.
use hellas_adaptors::{
    OutputEvent, SseDecoder, StopReason, TextChannel, ToolCallArgumentsDelta, ToolCallEnd,
    ToolCallStart, Usage, WireEventData,
};
use hellas_executor::{
    FetchAdaptorError, FetchProjector, FetchProviderResponseHead, ProjectedFetch,
};
use hellas_rpc::fetch::{encode_fetch_event_payload, encode_fetch_terminal_payload};
use serde_json::Value;
use std::collections::BTreeSet;

pub(super) struct Projector {
    decoder: SseDecoder,
    /// Output items whose text already arrived as deltas.
    streamed: BTreeSet<u64>,
    tool_calls: usize,
    terminal: Option<OutputEvent>,
}

impl Projector {
    pub(super) fn new() -> Self {
        Self {
            decoder: SseDecoder::new(),
            streamed: BTreeSet::new(),
            tool_calls: 0,
            terminal: None,
        }
    }

    fn event(&mut self, event: &Value) -> Result<Vec<OutputEvent>, FetchAdaptorError> {
        let index = event["output_index"].as_u64();
        Ok(match event["type"].as_str().unwrap_or_default() {
            "response.output_text.delta" => {
                let index = index.ok_or_else(|| failed("Codex text delta has no output index"))?;
                self.streamed.insert(index);
                vec![text(index, &event["delta"], TextChannel::Output)?]
            }
            "response.output_item.done" => self.item(index.unwrap_or(0), &event["item"])?,
            "response.completed" => {
                let stop = if self.tool_calls == 0 {
                    StopReason::EndOfText
                } else {
                    StopReason::ToolCall
                };
                self.finish_with(&event["response"], stop)?
            }
            "response.incomplete"
                if event["response"]["incomplete_details"]["reason"] == "max_output_tokens" =>
            {
                self.finish_with(&event["response"], StopReason::MaxOutputTokens)?
            }
            "response.incomplete" => return Err(failed("Codex returned an incomplete response")),
            "response.failed" | "error" => return Err(failed("Codex reported an upstream error")),
            // Done items repeat everything these events carry.
            "response.created"
            | "response.in_progress"
            | "response.output_item.added"
            | "response.content_part.added"
            | "response.content_part.done"
            | "response.output_text.done"
            | "response.function_call_arguments.delta"
            | "response.function_call_arguments.done"
            | "response.reasoning_summary_part.added"
            | "response.reasoning_summary_part.done"
            | "response.reasoning_summary_text.delta"
            | "response.reasoning_summary_text.done"
            | "response.reasoning_text.delta" => vec![],
            _ => return Err(failed("unsupported Codex stream event")),
        })
    }

    fn item(&mut self, index: u64, item: &Value) -> Result<Vec<OutputEvent>, FetchAdaptorError> {
        let texts = |parts: &Value, kind: &str, channel: TextChannel| {
            parts
                .as_array()
                .ok_or_else(|| failed("Codex output item has no parts"))?
                .iter()
                .map(|part| {
                    if part["type"] == kind {
                        text(index, &part["text"], channel.clone())
                    } else {
                        Err(failed("unsupported Codex output part"))
                    }
                })
                .collect::<Result<Vec<_>, _>>()
        };
        match item["type"].as_str() {
            Some("message") if self.streamed.contains(&index) => Ok(vec![]),
            Some("message") => texts(&item["content"], "output_text", TextChannel::Output),
            Some("reasoning") => texts(&item["summary"], "summary_text", TextChannel::Reasoning),
            Some("function_call") => {
                let arguments = string(&item["arguments"])?;
                let index = self.tool_calls;
                self.tool_calls += 1;
                Ok(vec![
                    OutputEvent::ToolCallStart(ToolCallStart {
                        index,
                        id: Some(string(&item["call_id"])?),
                        name: string(&item["name"])?,
                    }),
                    OutputEvent::ToolCallArgumentsDelta(ToolCallArgumentsDelta {
                        index,
                        delta: arguments.clone(),
                    }),
                    OutputEvent::ToolCallEnd(ToolCallEnd {
                        index,
                        arguments: serde_json::from_str(&arguments)
                            .map_err(|_| failed("Codex function arguments are not JSON"))?,
                    }),
                ])
            }
            _ => Err(failed("unsupported Codex output item")),
        }
    }

    fn finish_with(
        &mut self,
        response: &Value,
        stop_reason: StopReason,
    ) -> Result<Vec<OutputEvent>, FetchAdaptorError> {
        let usage: Usage = serde_json::from_value(response["usage"].clone())
            .map_err(|_| failed("Codex completion has no usage"))?;
        self.terminal = Some(OutputEvent::Finished {
            stop_reason,
            usage: Some(usage),
        });
        Ok(vec![])
    }
}

impl FetchProjector for Projector {
    fn begin(
        &mut self,
        _: FetchProviderResponseHead,
    ) -> Result<Vec<ProjectedFetch>, FetchAdaptorError> {
        Ok(vec![])
    }

    fn project(&mut self, bytes: &[u8]) -> Result<Vec<ProjectedFetch>, FetchAdaptorError> {
        let frames = self
            .decoder
            .push(bytes)
            .map_err(|_| failed("invalid Codex SSE framing"))?;
        let mut events = Vec::new();
        for frame in frames {
            if self.terminal.is_some() {
                return Err(failed("Codex stream continued after completion"));
            }
            let data = match frame.data {
                WireEventData::Json(value) => Ok(value),
                WireEventData::Text(text) => serde_json::from_str(&text),
                WireEventData::Bytes(bytes) => serde_json::from_slice(&bytes),
            }
            .map_err(|_| failed("invalid Codex SSE JSON"))?;
            events.extend(self.event(&data)?);
        }
        events
            .iter()
            .map(|event| {
                encode_fetch_event_payload(event)
                    .map(ProjectedFetch::Event)
                    .map_err(|_| failed("Codex event encoding failed"))
            })
            .collect()
    }

    fn finish(&mut self) -> Result<Vec<ProjectedFetch>, FetchAdaptorError> {
        let terminal = self
            .terminal
            .take()
            .ok_or_else(|| failed("Codex stream ended without completing"))?;
        Ok(vec![ProjectedFetch::Terminal(
            encode_fetch_terminal_payload(&terminal)
                .map_err(|_| failed("Codex event encoding failed"))?,
        )])
    }
}

fn text(index: u64, text: &Value, channel: TextChannel) -> Result<OutputEvent, FetchAdaptorError> {
    Ok(OutputEvent::TextDelta {
        index: usize::try_from(index).map_err(|_| failed("Codex output index is too large"))?,
        delta: string(text)?,
        channel,
    })
}

fn string(value: &Value) -> Result<String, FetchAdaptorError> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| failed("Codex event is missing a text field"))
}

fn failed(message: &'static str) -> FetchAdaptorError {
    FetchAdaptorError::failed(message)
}
