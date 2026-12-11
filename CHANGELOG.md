# Changelog

## v2.2.0

- **Breaking**: `Client::new` now requires `config::AppConfig` argument. Use `Client::default()` for environment-based config.
- **New**: `Model::Cheap` and `Model::Translate` variants backed by local Ollama (`qwen3.5:4b` and `translategemma:4b`).
- **New**: `ollama` backend module — routes `Cheap`/`Translate` models to `http://localhost:11434/api/chat`.
- **Refactor**: `Backend` is now an internal trait; `Client` holds a `Box<dyn Backend>` selected at construction time. The old free functions (`ask_claude`, etc.) are gone; use the `Client` builder instead.
- **Preserved**: `oneshot()` and `conversation()` shortcuts in `src/shortcuts.rs` still work via `Client::default()`.

### v2.2.1

- Fix `main.rs` CLI entry point broken by the 2.2.0 refactor.

### v2.2.2

- Bump `v_utils` to `^2.15.30` (required for `SettingsError` in `derive(Settings)` macro).
- Move `.readme_assets/` → `docs/.readme_assets/` (v_flakes v1.6 convention).
- Update flake to `v_flakes` v1.6.

### v2.2.3

- **New**: `Model::DeepSeek` variant, backed by a new `deepseek` backend module hitting `https://api.deepseek.com/chat/completions` with `deepseek-v4-flash`.
  upd: nuked it. Not the correct mechanic to attach it through, agent who did this was wrong.
- **New**: `config::AppConfig::deepseek_token`, falling back to the `DEEPSEEK_KEY` env var.
- `ThinkingLevel` maps onto DeepSeek's `thinking` request param (`None` disables it explicitly, since the API enables thinking by default).

## v3.0.0

Anthropic backend rewritten against the current API — the previous request shape produced unconditional 400s on every live model.

- **Breaking**: `Client::temperature()` removed. The parameter is rejected by every current Anthropic model, and the Ollama/DeepSeek backends now pin it to `0.0`.
- **Breaking**: Claude tiers are now `Fast` → `claude-sonnet-5`, `Medium` → `claude-opus-5`, `Slow` → `claude-fable-5`. `claude-opus-4-1` was retired 2026-08-05, so `Model::Slow` had been 404ing.
- Haiku 4.5 dropped: it rejects both `adaptive` thinking and `output_config.effort`, so keeping it would force a second request shape.
- `ThinkingLevel` maps onto `output_config.effort` (`low`/`low`/`medium`/`high`), with `thinking: {"type": "adaptive"}` for everything but `None`. `budget_tokens` is gone. `None` omits the `thinking` key rather than sending `{"type": "disabled"}`, which Fable rejects outright and Opus rejects above `high` effort.
- `force_json` appends an instruction to the last user message instead of prefilling an assistant turn (prefill is a 400 on all current models).
- Fix: streamed `thinking_delta` chunks could be concatenated into `Response::text`.
- Fix: `thinking` content blocks have no `text` field, which broke deserialization of the whole non-streamed response.
- `stop_reason: "refusal"` is now surfaced as an error on the streaming path too, not just the REST one.
- `max_tokens` ceiling raised to 128k on all three tiers; dropped the no-op `output-128k-2025-02-19` beta header.

### v3.0.1

- Fix: adaptive thinking is billed against `max_tokens` and can consume all of it, so a tight budget returned an empty string with `stop_reason: "max_tokens"`. That now errors instead of silently reading as "the model had nothing to say". Hit `Medium`/`Slow` first, whose thinking runs even at `ThinkingLevel::None`.

## v3.1.0

- **Breaking**: `Model::DeepSeek` is gone. A provider is not a tier — `Model::Fast` now points at `deepseek-v4-flash`, so DeepSeek is reached by asking for the cheap remote tier rather than by naming it.
- **Breaking**: `Model` is `#[non_exhaustive]`.
- `Model::Fast` needs `DEEPSEEK_KEY` (or `config.deepseek_token`) instead of `CLAUDE_TOKEN`, and drops file/image support — the DeepSeek backend is text-only.
- Not published: the account 402s on every call until it is funded.
- **New**: `transcribe(path)` — speech to text, run locally through `whisper-cli`. The first capability here that reaches no provider, so it has no key, no balance and no rate limit; it sits outside `Client`/`Model` because it is audio-in/text-out rather than a conversation. Takes any format ffmpeg decodes, model from `$WHISPER_MODEL` or the whisper-cpp data dir.
- **New**: `ask_llm --transcribe <AUDIO>` on the CLI. `QUESTION` became optional to allow it, and is still required without the flag.
- **New**: `tts::run` — text to speech, moved here wholesale from book_parser so both audio directions live in one place. The progress bar did not come with it: the lib reports `(done, total)` through a callback and the caller renders it, so `indicatif` stays out of the dependency tree. Non-progress script output goes to `tracing` rather than stdout.

## v3.2.0

- **Fix**: cost read `prompt_tokens` flat, at the uncached rate, on every backend. Cached input is a tenth of that rate and a cache write is 1.25x it, so a long reused prefix was reported wrong in both directions — measured against gpt-5.6-luna at 7614 prompt tokens, the write turn was under-reported 20% and the hit turn over-reported 9.7x. `Cost` now carries all four rates and `Usage` normalizes the token counts, which each provider splits differently: Anthropic's `input_tokens` excludes the cache tiers, OpenAI's `prompt_tokens` and DeepSeek's hit/miss pair include them.
- **Fix**: DeepSeek was priced at 0.14/0.28. Current rates are 0.22 input / 0.007 cached / 0.66 output off-peak, doubling 01:00-04:00 and 06:00-10:00 UTC on weekdays. Nothing in the response says which window a request landed in, so it is taken from the clock.
- OpenAI cache rates: sol 0.4 read / 5.0 write, terra 0.2 / 2.5, luna 0.02 / 0.25. Anthropic's are uniformly 0.1x and 1.25x of base input. A 1-hour Anthropic cache write bills at 2x instead and `Cost` has no rate for it, so it asserts rather than under-reporting; nothing sets `cache_control` today, so it cannot fire yet.
- Long-context pricing is still not handled: OpenAI bills roughly double above ~272k input tokens, and the published table gives the rates but not the per-tier threshold.
- **Refactor**: what the four backends had each copied now lives once in `lib.rs` — `Cost` (declared twice, imported across a module boundary a third time) plus a `cents()` that owns the per-1M-to-cents arithmetic, `Role → &'static str`, the `force_json` prompt suffix, the 128k `max_tokens` ceiling, and `json_response`, which does the non-2xx-bail / debug-dump / deserialize sequence for every backend. Net −65 lines.
- **Fix**: the Anthropic streaming path divided by `1_000_000` where the field is cents, so every streamed response under-reported its cost 100×. Only the rest path was right; both go through `Cost::cents` now.
- `ClaudeModel::max_tokens`/`OpenAiModel::max_tokens` are gone. Both ignored `self` and returned the same constant, so the per-model shape was fiction; reintroduce a method when a model actually differs.
- Deepseek and Ollama now send the same `force_json` suffix as the others, which additionally names markdown fences.
- **New**: `openai` backend module, hitting `https://api.openai.com/v1/chat/completions` with the three GPT-5.6 tiers (`sol`/`terra`/`luna`). Only `terra` and `luna` are reachable through `Model`; `Sol` exists so a response can still be priced if one comes back.
- **Breaking**: `Model::Fast` → `gpt-5.6-luna` and `Model::Medium` → `gpt-5.6-terra`. `Medium` and `Slow` had both resolved to `claude-opus-5`, so the ladder had no middle rung. Both tiers now need `OPENAI_API_KEY` (or `config.openai_token`).
- **New**: `config::AppConfig::openai_token`.
- `Model::Fast` regains file/image support, walking back the note under v3.1.0 — file attachments go up as data URIs (`image_url` for images, `file` for PDFs, decoded text for everything else).
- `Client::stop_sequences` is applied to the returned text rather than the request: gpt-5.6 rejects the `stop` param outright. Output is the same, but generation past the cut is still billed.
- `ThinkingLevel` maps onto the flat `reasoning_effort` param (`none`/`low`/`medium`/`high`). The `xhigh`/`max` efforts and `reasoning.mode: "pro"` are unreachable — `ThinkingLevel` can't express either.
- The DeepSeek backend is kept but unreachable, so it builds with dead-code warnings.
- **Breaking**: a model whose provider has no key no longer panics. Key resolution moved off `Client::new`/`Client::model` and onto the request, and reports [`MissingToken`] — a `thiserror` + `miette` diagnostic naming the provider, the model that wanted it, and the three places the key can come from.
- **New**: `Client::claude_token`/`deepseek_token`/`openai_token` builders, so a consumer hands over keys for the providers it plans to use instead of assembling an `AppConfig`.
- **Fix**: the Anthropic backend never looked at the HTTP status. A rejected key returned `Ok` with an empty string — an invalid key was indistinguishable from a model with nothing to say. Both the streaming and rest paths now fail on non-2xx, as the OpenAI and Ollama backends already did.

### v3.2.1

- The cache-tier pricing above landed here rather than in 3.2.0.

### v3.2.2

- `Model::PriceInsensitive` targets `claude-fable-5-1`.

## v3.3.0

- **Breaking**: Claude is reached by shelling out to the `claude` CLI (`-p --output-format json`) instead of `POST /v1/messages`, so it bills the Max subscription rather than pay-as-you-go credits. `files` and `stop_sequences` have no CLI equivalent and now hard-error on `Model::Slow`/`PriceInsensitive`; images and documents cannot cross it either. The CLI runs with `--safe-mode --tools "" --no-session-persistence`, and `ANTHROPIC_API_KEY`/`CLAUDE_TOKEN` are scrubbed from its environment — an inherited one would bill credits, which is what this backend exists to stop. `config.claude_token` is now an `sk-ant-oat01-…` OAuth token, and is optional: with nothing set the CLI resolves its own keychain credentials.
- **Breaking**: every request path returns `ask_llm::Error` instead of `eyre::Report`. A failure names what happened and what to do about it, where the old string was reqwest's `Display` (`error sending request for url (…)`) with no way to tell offline from a revoked key from a retired model.
  - `Transport::{Unreachable, Timeout, Send}` — no HTTP response arrived at all, keyed off `reqwest::Error::is_connect()`/`is_timeout()`.
  - `Api::{Auth, Quota, ModelUnavailable, RateLimited, ContextLength, GeoBlocked, Overloaded, Other}` — the provider answered and refused. Classified once, in `json_response`, off the status, the error envelope and the `retry-after` header. Two envelopes are accepted: OpenAI's `{"error":{"message","type","code"}}` and Ollama's `{"error":"<string>"}`.
  - `Cli::{NotInstalled, Exit, Failed, Empty}` — the `claude` subprocess. `Empty` is the v3.0.1 case (thinking ate the output budget), which is not a refusal.
  - `MissingToken`, `Unsupported`, `Schema`, `Refused`, and `Other(eyre::Report)` for everything without a taxonomy.
  - No `is_transient()`/`is_auth()` predicates: the variants *are* the predicate, and every one carries a miette `help` naming the fix.
- **Breaking**: the DeepSeek backend, `config::AppConfig::deepseek_token` and `Client::deepseek_token` are gone. `into_backend` never constructed it after v3.2.0 pointed `Model::Fast` at OpenAI, so it was unreachable code failing `cargo clippy --tests -- -Dwarnings`.
- `transcribe()`, `tts::run()`, `extract_codeblock`, `extract_html_tag` and `append_file_from_path` keep `eyre::Result` — none is on a request path, and none has a provider taxonomy to classify.
- The `ask_llm` binary returns `miette::Report` rather than unwrapping, so the CLI renders the diagnostic with its `help` instead of a `Debug` dump.
- Dropped `derive-new`, `futures` and `bytes`, plus reqwest's `blocking` and `stream` features — all left over from the streaming path removed in v3.2.0.

### v3.3.1

- `Model::Medium` and `Model::Slow` both go to `claude-opus-5-5` through the `claude` CLI. `Medium` was `gpt-5.6-terra`, so it no longer accepts images or files: they return `Error::Unsupported`. Only `Model::Fast` (`gpt-5.6-luna`) takes images now.
- `gpt-5.6-terra` is gone from the OpenAI backend.
- `Model::PriceInsensitive` stays on `claude-fable-5-1`.

## v3.4.0

- **New**: `Client::watch(media, Watch)` reads anything ffmpeg decodes into timed text: `Watched { speech, shown, frames_read, cost_cents, model }`. Frames are taken where the picture changes (and every `Footage::Screen` 30s / `Footage::Filmed` 1s besides), stamped with their second, and read 24 to a request with the speech around them. Only frames an entry cites are kept, in `Watch::frames` as `<secs>.jpg`. `Api::RateLimited`/`Overloaded` are waited out inside it, so a long read does not lose what it already spent to one 429. Speech not handed over is transcribed by local whisper; media with no picture sends no request and needs no key.
- **New**: `Model::Video`, the tier for reading frames. `gpt-5.6-luna` for now.
- **New**: `ask_llm --watch <MEDIA> --footage <screen|filmed> --frames <DIR>`. `--model` no longer defaults in clap: a question takes `medium`, `--watch` takes `video`.
- `transcribe` runs whisper with timestamps (`-oj`) and joins the segments one per line; it was whisper's own `-nt` stdout.
- **Fix**: OpenAI's out-of-credit 429 (`type: insufficient_quota`, `code: credit_balance_exhausted`) is `Api::Quota`, as the variant documents, not `Api::RateLimited`. The envelope read `code` and dropped `type` whenever both were present.

## v3.5.0

- a `Model` tier enters a static fallback graph instead of naming one deployment (see `docs/ARCHITECTURE.md`). When the entry node fails, the next more capable one is tried: `Cheap` climbs `qwen3.5:4b` → `gpt-5.6-luna` → `claude-sonnet-5` → `claude-opus-5-5` → `claude-fable-5-1`; `Translate` enters below `qwen`; `Fast`/`Video` at `luna`; `Medium`/`Slow` at `opus`; `PriceInsensitive` at `fable`. `Response::model` names the node that answered. A spent OpenAI account no longer fails `Fast`.
- errors are grouped by what a caller can do, not by where they came from.
  - `Error::{Recoverable, Unrecoverable}(Exhausted)`: every node on the path failed. `Recoverable` if any of them failed on something that clears on its own, so backing off can help; `Unrecoverable` otherwise. `Exhausted::attempts` lists each node tried, with its `Provider`, model and `Failure`; miette renders all of them.
  - `Error::Other(eyre::Report)`: local tooling (ffmpeg, whisper, files); never reached a model.
  - `Failure::{Recoverable, Unrecoverable}` is what one node returned. `Recoverable::{Transport, RateLimited, Overloaded}`, `Unrecoverable::{MissingToken, Auth, Quota, GeoBlocked, ModelUnavailable, ContextLength, Unsupported, Refused, Schema, Cli, Other}`. Variant names and diagnostic codes are the old ones.
  - `Api` and the top-level `MissingToken` are gone; `Api::classify` is `Failure::classify`, taking a `Provider` instead of a string.
  - Every variant captures a backtrace and spantrace (`v_utils::macros::wrap_err`).
- `Client::watch` waits out any `Error::Recoverable`, taking the provider's `retry_after` when one was sent; it waited out only `RateLimited`/`Overloaded` before.
- `gpt-5.6-sol` pricing dropped: no tier reached it.

## v3.6.0

- the fallback graph's nodes are the `Model` variants themselves, chained by `Model::next`: `Translate` → `Cheap` → `Fast` → `Medium` → `Slow` → `PriceInsensitive`, with `Video` rejoining at `Medium`. `claude-sonnet-5` is no longer on any path, so a failed `Fast`/`Video` now lands on `Medium` (`claude-opus-5-5`).
- `Model` derives `Eq`/`PartialEq`.

## v3.7.0

- **Breaking**: `Watch` takes `pick: Pick` and `about: Option<String>`; neither has a default.
  - `Pick::Changes` is what `watch` did before: frames where the picture changes, over the whole recording.
  - `Pick::Likely { every }` has `Model::Fast` read the title, duration, `about` and every timed `Said`, and name the spans where something is likely shown. Frames are taken only inside them, where the picture changes, at least `every` seconds apart (and at most one a second, as a frame is named by its second). Empty speech, a span outside the recording, or no span at all is an error; nothing falls back to `Pick::Changes`.
- **New**: `Watched::picked_by` names the model that picked the spans; the pick's cost is in `cost_cents`.
- **New**: `ask_llm --watch` requires `--pick <changes|likely>`, with `--every` (0.5s) for `likely`.
- `Client` derives `Clone`.

### v3.7.1

- `Pick::Likely` where the picker names no span reads nothing and returns: `Watched { model: None, picked_by: Some(_), frames_read: 0 }`. It was an error.

## v3.9.0

- **New**: (dep `jiff`) every answered `Client` call appends a line to `$XDG_DATA_HOME/ask_llm/usage/<argv[0] stem>/<YYYY-MM>.jsonl`: requested `Model`, answering deployment, thinking, `cost_cents`, token counts by cache tier, duration and overhead. See `docs/ARCHITECTURE.md#usage-log`.
- Claude's `cost_cents` stays the CLI's `total_cost_usd`, which is notional under a subscription.

### v3.9.1

- **New**: `segment::segment`: an mp4 and a text prompt (plus optional frame-0 clicks) to a grey mask mp4 at the input's size and frame count, on fal SAM 3 / 3.1. Outside the fallback graph, like `video`.
- **New**: `AppConfig::fal_key`, falling back to `FAL_KEY`.

## Unreleased

- **Breaking**: `segment::segment` returns `segment::Mask`: the mask mp4 and the `Bill` of the call (vendor, model, USD).
- **New**: `segment::Model::Sam2_1`, SAM 2.1 Hiera Large on the local GPU through `ask_llm-sam2` (`nix shell .#sam2`: CUDA torch, pinned weights); Gemini 3 Flash boxes each object the prompt names on the frame it shows best, and each is tracked both ways from there. `segment::Model::ALL`, best first; `segment::Model::provider`.
- **New**: `Model::Segment` (fal SAM 3.1) and `Model::SegmentLocal` (`segment-local`, SAM 2.1): the best mask model of each kind, through `segment::Model::try_from`; outside the graph, and a conversation sent to them is `Unsupported`. `Provider::Fal`, `Provider::Local`.

## v3.11.0

- **Breaking for setups relying on it**: the Claude backend no longer reads `CLAUDE_CODE_OAUTH_TOKEN`, and strips it from the `claude -p` child. Without `claude_token`, it runs on the account `~/.claude/accounts/current` names (`CLAUDE_SECURESTORAGE_CONFIG_DIR`); with neither, the call fails `MissingToken`.
- **New**: `providers::claude::accounts`: `Accounts::{home, at, current, rotate, list}`; an `Account` displays as the one label every caller shows. See `docs/ARCHITECTURE.md#claude-accounts`.
- **New**: hidden `ask_llm dev claude-account <current | rotate N | list [--json]>`, for the `claude` launcher, `cl rotate-acc` and the rate-limit menu.

### v3.11.1

- `Accounts::list` waits 10s for usage, not 3s: the endpoints take 5-7s at times, which left every label stale.

## v3.12.0

- **Changed**: `transcribe` (and `watch`'s speech) defaults to the multilingual `ggml-large-v3-turbo-q5_0.bin`, not `base.en`: an English-only model writes "(speaking in foreign language)" for other languages, or invents English. Fetch it with `whisper-cpp-download-ggml-model large-v3-turbo-q5_0`; `$WHISPER_MODEL` still overrides.
- **Changed**: `Client::watch` reads and keeps frames as webp (`<secs>.webp`), not jpg: smaller, and still a format the model and browsers read. Link a kept frame by `Shown::frame`, not by a guessed name.

### v3.12.1

- **Changed**: TLS is rustls on ring, no longer aws-lc (a bundled C build per target dir). A client is built only after ring is installed as the process' default provider; a binary that already installed one keeps it.

## v3.13.0

- **Changed**: the walk goes **down**: `PriceInsensitive` → `Slow` → `Medium` → `Fast` → `Cheap`, and `Translate` → `Cheap`. `Cheap` and `Translate` no longer reach a remote model, and `Video` has nothing standing in. `Response::model` names who answered; a tier below the one asked for answering is a "falling back" warning.
- **Changed**: with `claude_token`, Claude is reached over http on the OAuth token, no `claude` binary needed. Its failures are now `Auth`, `Quota`, `RateLimited`, `LimitReached`, `Overloaded`, `Transport`, … where they were `Cli::*`, and recoverable ones are `Error::Recoverable` where all were `Unrecoverable`. `max_tokens`, `stop_sequences`, images and documents are honoured there. Without a token, the device login still answers plain text through the CLI; images, documents and stop sequences, which failed `Unsupported`, go over http on its access token.
- **New**: `Client::fallback_chain`: exactly these `Source`s, in order. A `Source` is a model (`Model`, `ClaudeModel`, `OpenAiModel`, or `Source::new(provider, name)`), and optionally its credential (`token`), where it is served (`at`), and that the credential is somebody else's (`theirs`: what its account refuses logs at warn).
- **New**: `Client::step` and `Step::resume`: one step of an agent loop over `Tool`s. Only the first step may be answered by another source; after it, a failure is `Error::Interrupted`. A refusal is `Stop::Refused`.
- **New**: `Client::json_schema` and `Response::json`: an answer held to a schema by the provider.
- **New**: `Response::{stop, usage, cents}`. `cents` is `None` where the model's price is unknown. **Deprecated**: `cost_cents`, NaN there; `Watched::cost_cents` is NaN once any read was.
- **New**: `Recoverable::LimitReached` (a subscription's window, with its reset); `Unrecoverable::Empty` (no text) and `Unrecoverable::Unusable` (not the json asked for, or stopped for a reason unknown), both with the `usage` billed.
- **New**: `Client::unlogged`: no usage log.
- **Changed**: `Unrecoverable::Schema`, and `Other` of a 2xx, no longer print the body; it is in the field.
- **Changed**: a credential refused, out of credit, a region refused or a retired model is an error-level event, once per call and credential.
- **Changed**: an answer with no text fails `Empty` on every provider; a binary attachment that is neither an image nor a PDF fails `Unsupported` on OpenAI too (it sent a placeholder); OpenAI goes through the Responses API, and `overhead` is zero where the wire does not tell it.
- **Changed**: a usage log that cannot be written, or has no home, is an error event, not a panic. Long-prompt rates are priced.
- (dep `genai`) `serde_json/preserve_order` and `tokio/test-util` are on in whatever depends on this.

## Unreleased

- **Breaking**: `transcribe(audio, model, &config)`: `transcribe::Model::Whisper` is what `transcribe(audio)` was; `transcribe::Model::Gpt4oTranscribe` is OpenAI's, its failures the same `Failure`s a `Client` call's are (`Quota`, `Auth`, `Transport`, …). Hearing nothing is an error on both.
- **New**: `transcribe::Model::ready`: whether a transcriber would answer now, by a real call on half a second of silence for OpenAI.
- **New**: CLI `--transcriber <whisper|gpt-4o-transcribe>` with `--transcribe`, which fails with an error and exit 1 where it panicked; hidden `ask_llm dev transcriber-ready <TRANSCRIBER>`: exit 0, or why on stdout and exit 1.
- **Fixed**: the `claude` CLI backend always passes `--system-prompt` (empty when the conversation has none), so the CLI's own coding-agent prompt (~2.4k tokens) is no longer sent with every call.
- **Fixed**: `Cli::Exit`'s `stderr` carries the last line the CLI printed to stdout, where stream-json reports its own failure; it used to be empty on exactly those exits (and so never read as a spent limit).

---

## v2.1.x and earlier

No changelog kept prior to v2.2.0.
