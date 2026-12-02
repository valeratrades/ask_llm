use std::{
	path::{Path, PathBuf},
	process::Stdio,
	time::Duration,
};

use eyre::{Result, bail};
use tokio::process::Command;

use crate::{Failure, Provider, Said, Transport, Unrecoverable, config::AppConfig};

/// Who turns speech into text. Outside the [`Model`](crate::Model) graph, as [`video`](crate::video) is: the caller names
/// one and gets its transcript or its error.
#[derive(Clone, Copy, Debug, Eq, PartialEq, derive_more::Display)]
pub enum Model {
	/// whisper-cli on this machine: no key, no balance, no rate limit. The model file is `$WHISPER_MODEL`, else
	/// `ggml-large-v3-turbo-q5_0.bin` in the whisper-cpp data directory.
	#[display("whisper")]
	Whisper,
	#[display("gpt-4o-transcribe")]
	Gpt4oTranscribe,
}
impl Model {
	/// Whether a call would answer now, found by making one: a models lookup still answers on an account out of credit.
	pub async fn ready(self, config: &AppConfig) -> Result<()> {
		match self {
			Self::Whisper => whisper_ready().await.map(drop),
			Self::Gpt4oTranscribe => openai(self, config, silence(), Duration::from_secs(10)).await.map(drop),
		}
	}
}

/// Speech to text, by `model`. Takes anything ffmpeg can decode; hearing nothing is an error.
pub async fn transcribe(audio: impl AsRef<Path>, model: Model, config: &AppConfig) -> Result<String> {
	let audio = audio.as_ref();
	match model {
		Model::Whisper => Ok(said(audio).await?.into_iter().map(|s| s.text).collect::<Vec<_>>().join("\n")),
		Model::Gpt4oTranscribe => {
			preflight("ffmpeg").await?;
			let dir = tempfile::tempdir()?;
			let wav = std::fs::read(decode(audio, dir.path()).await?)?;
			let text = openai(model, config, wav, Duration::from_mins(10)).await?; // what OpenAI's own SDKs give a call
			if text.trim().is_empty() {
				bail!("{model} heard no speech in {}", audio.display());
			}
			Ok(text)
		}
	}
}

/// [`transcribe`] by whisper, one entry per segment, each at the second it starts.
pub(crate) async fn said(audio: &Path) -> Result<Vec<Said>> {
	let model = whisper_ready().await?;
	let dir = tempfile::tempdir()?;
	let wav = decode(audio, dir.path()).await?;

	let base = dir.path().join("audio");
	let out = Command::new("whisper-cli")
		.arg("-m")
		.arg(&model)
		.args(["-l", "auto", "-np", "-oj", "-f"])
		.arg(&wav)
		.arg("-of")
		.arg(&base)
		.stdin(Stdio::null())
		.output()
		.await?;
	// whisper-cli exits 0 even when it never read the audio, so the status is worthless here and an
	// empty transcript is the only signal that anything went wrong.
	let json = match std::fs::read_to_string(base.with_extension("json")) {
		Ok(json) => json,
		Err(e) => {
			bail!("whisper-cli wrote no transcript for {} ({e}): {}", audio.display(), String::from_utf8_lossy(&out.stderr).trim());
		}
	};
	let parsed: Whisper = serde_json::from_str(&json)?;
	let said: Vec<Said> = parsed
		.transcription
		.into_iter()
		.map(|s| Said {
			secs: s.offsets.from as f64 / 1000.,
			text: s.text.trim().to_string(),
		})
		.filter(|s| !s.text.is_empty())
		.collect();
	if said.is_empty() {
		bail!("whisper-cli produced no transcript for {}: {}", audio.display(), String::from_utf8_lossy(&out.stderr).trim());
	}
	Ok(said)
}

#[derive(serde::Deserialize)]
struct Whisper {
	transcription: Vec<Segment>,
}
#[derive(serde::Deserialize)]
struct Segment {
	offsets: Offsets,
	text: String,
}
#[derive(serde::Deserialize)]
struct Offsets {
	/// ms
	from: u64,
}

/// 16 kHz mono wav, what both engines are given.
async fn decode(audio: &Path, dir: &Path) -> Result<PathBuf> {
	if !audio.is_file() {
		bail!("audio file not found: {}", audio.display());
	}
	let wav = dir.join("audio.wav");
	let decode = Command::new("ffmpeg")
		.args(["-y", "-loglevel", "error", "-i"])
		.arg(audio)
		.args(["-vn", "-ar", "16000", "-ac", "1"])
		.arg(&wav)
		.output()
		.await?;
	if !decode.status.success() {
		bail!("ffmpeg failed to decode {}: {}", audio.display(), String::from_utf8_lossy(&decode.stderr).trim());
	}
	Ok(wav)
}

async fn whisper_ready() -> Result<PathBuf> {
	let model = whisper_model()?;
	preflight("ffmpeg").await?;
	preflight("whisper-cli").await?;
	Ok(model)
}

/// docs: https://platform.openai.com/docs/api-reference/audio/createTranscription
async fn openai(model: Model, config: &AppConfig, wav: Vec<u8>, timeout: Duration) -> Result<String> {
	let failed = |failure: Failure| eyre::Report::new(failure).wrap_err(format!("{} `{model}`", Provider::OpenAi));
	let key = config.openai_token.clone().or_else(|| std::env::var("OPENAI_API_KEY").ok()).ok_or_else(|| {
		failed(Unrecoverable::new_missing_token("put `openai_token` in ~/.config/ask_llm.nix, set it on the `AppConfig` passed in, or export OPENAI_API_KEY".to_string()).into())
	})?;
	let _ = rustls::crypto::ring::default_provider().install_default(); // Err: a provider is already installed
	let file = reqwest::multipart::Part::bytes(wav).file_name("audio.wav").mime_str("audio/wav").expect("a valid media type");
	let form = reqwest::multipart::Form::new().text("model", model.to_string()).part("file", file);
	let response = reqwest::Client::builder()
		.timeout(timeout)
		.build()
		.expect("the TLS backend initialises")
		.post("https://api.openai.com/v1/audio/transcriptions")
		.bearer_auth(key)
		.multipart(form)
		.send()
		.await
		.map_err(|e| failed(Transport::classify(Provider::OpenAi, e).into()))?;
	let status = response.status().as_u16();
	let headers = response.headers().clone();
	let body = response.text().await.map_err(|e| failed(Transport::classify(Provider::OpenAi, e).into()))?;
	if !(200..300).contains(&status) {
		return Err(failed(Failure::of_response(Provider::OpenAi, status, &headers, &body)));
	}
	#[derive(serde::Deserialize)]
	struct Transcript {
		text: String,
	}
	serde_json::from_str::<Transcript>(&body)
		.map(|t| t.text)
		.map_err(|e| failed(Unrecoverable::new_schema(e, body).into()))
}

/// Half a second of 16 kHz mono silence, as wav.
fn silence() -> Vec<u8> {
	const RATE: u32 = 16_000;
	const DATA: u32 = RATE; // 2 bytes a sample
	let mut wav = Vec::with_capacity(44 + DATA as usize);
	wav.extend_from_slice(b"RIFF");
	wav.extend_from_slice(&(36 + DATA).to_le_bytes());
	wav.extend_from_slice(b"WAVEfmt ");
	wav.extend_from_slice(&16u32.to_le_bytes());
	wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
	wav.extend_from_slice(&1u16.to_le_bytes()); // mono
	wav.extend_from_slice(&RATE.to_le_bytes());
	wav.extend_from_slice(&(RATE * 2).to_le_bytes());
	wav.extend_from_slice(&2u16.to_le_bytes());
	wav.extend_from_slice(&16u16.to_le_bytes());
	wav.extend_from_slice(b"data");
	wav.extend_from_slice(&DATA.to_le_bytes());
	wav.resize(44 + DATA as usize, 0);
	wav
}

fn whisper_model() -> Result<PathBuf> {
	if let Ok(path) = std::env::var("WHISPER_MODEL") {
		let path = PathBuf::from(path);
		if !path.is_file() {
			bail!("$WHISPER_MODEL points at a missing file: {}", path.display());
		}
		return Ok(path);
	}

	let dir = PathBuf::from(v_utils::io::xdg::xdg_data_fallback()).join("whisper-cpp/models");
	let default = dir.join("ggml-large-v3-turbo-q5_0.bin"); // multilingual: an `.en` model turns other languages into "(speaking in foreign language)"
	if default.is_file() {
		return Ok(default);
	}

	let available: Vec<String> = match std::fs::read_dir(&dir) {
		Ok(entries) => entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
		Err(_) => Vec::new(),
	};
	bail!(
		"no whisper model at {}. Fetch one with `whisper-cpp-download-ggml-model large-v3-turbo-q5_0`, or point $WHISPER_MODEL at it. Present in that directory: {available:?}",
		default.display()
	);
}
pub(crate) async fn preflight(bin: &str) -> Result<()> {
	match Command::new(bin).arg("--help").stdout(Stdio::null()).stderr(Stdio::null()).status().await {
		Ok(_) => Ok(()),
		Err(e) => {
			bail!("`{bin}` is required but could not be run: {e}");
		}
	}
}
