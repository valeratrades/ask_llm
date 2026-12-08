use std::{
	os::unix::process::CommandExt as _,
	path::PathBuf,
	process::{Command, Stdio},
	time::{Duration, Instant},
};

use genai::{
	adapter::AdapterKind,
	chat::{ChatMessage, MessageContent, ReasoningEffort, ToolResponse},
	resolver::AuthData,
};

use crate::{
	ContentPart, Failure, Request, Source, ThinkingLevel, Unrecoverable,
	wire::{self, Answer},
};

pub(crate) async fn call(source: &Source, request: &Request<'_>) -> Result<Answer, Failure> {
	if !request.files.is_empty() {
		return Err(Unrecoverable::new_unsupported("file attachments", "drop the attachment, or pick a remote `Model`".to_string()).into());
	}
	if !request.conversation.0.iter().all(|m| m.content.parts().iter().all(|p| matches!(p, ContentPart::Text(_)))) {
		return Err(Unrecoverable::new_unsupported("images and documents", "pick a remote `Model`".to_string()).into());
	}

	let mut chat = wire::tools(request);
	chat.messages = wire::messages(request)?;
	for round in request.rounds {
		chat.messages.push(ChatMessage::assistant(round.turn.said.clone()));
		for (call, result) in round.calls.iter().zip(&round.results) {
			let response = ToolResponse::new(&call.id, result);
			chat.messages.push(ChatMessage::tool(MessageContent::from_tool_responses(vec![response]))); // of several in one message genai keeps the last
		}
	}

	let mut options = wire::options(request).with_temperature(0.).with_reasoning_effort(match request.thinking {
		ThinkingLevel::None => ReasoningEffort::Zero,
		_ => ReasoningEffort::Budget(0), // `think: true`: most models take no level
	});
	options.max_tokens = request.max_tokens.map(|n| u32::try_from(n).expect("a token cap fits u32"));
	if let Some(sequences) = &request.stop_sequences {
		options = options.with_stop_sequences(sequences.iter().map(|s| s.to_string()).collect());
	}

	if source.origin.is_none() {
		served().await;
	}
	let origin = source.origin.as_deref().unwrap_or("http://localhost:11434");
	let mut response = wire::exec(source, AdapterKind::Ollama, format!("{origin}/"), AuthData::None, chat, options).await?;
	// it omits what is zero
	response.usage.prompt_tokens.get_or_insert(0);
	response.usage.completion_tokens.get_or_insert(0);
	let raw = response.captured_raw_body.as_ref().expect("asked for in `options`");
	let nanos = |field: &str| raw[field].as_u64().unwrap_or(0);
	let overhead = Duration::from_nanos(nanos("load_duration") + nanos("prompt_eval_duration"));
	let usage = wire::usage(&response)?;
	wire::answer(source, request, response, usage, overhead)
}

/// Where a server this crate starts writes its output.
pub(crate) fn log() -> PathBuf {
	PathBuf::from(v_utils::io::xdg::xdg_state_fallback()).join("ask_llm/ollama.log")
}

/// The local server listening, started when nothing does: in its own process group, so it outlives this process,
/// as another call may be on it by the time this one ends; it unloads idle models itself. No `ollama` here, or one
/// that never listens, leaves the call to fail unreachable.
async fn served() {
	const AT: &str = "localhost:11434";
	let listening = || std::net::TcpStream::connect(AT).is_ok(); // local, so it answers or refuses at once
	if listening() {
		return;
	}
	let log = log();
	std::fs::create_dir_all(log.parent().expect("a file in a directory")).unwrap_or_else(|e| panic!("{}: {e}", log.display()));
	let out = std::fs::OpenOptions::new()
		.create(true)
		.append(true)
		.open(&log)
		.unwrap_or_else(|e| panic!("{}: {e}", log.display()));
	let err = out.try_clone().expect("a file handle clones");
	if let Err(e) = Command::new("ollama").arg("serve").process_group(0).stdin(Stdio::null()).stdout(out).stderr(err).spawn() {
		tracing::info!(error = %e, "`ollama serve` could not be started");
		return;
	}
	let deadline = Instant::now() + Duration::from_secs(15);
	while Instant::now() < deadline {
		if listening() {
			tracing::info!("started `ollama serve`");
			return;
		}
		tokio::time::sleep(Duration::from_millis(100)).await;
	}
	tracing::warn!(log = %log.display(), "`ollama serve` started but did not listen within 15s");
}
