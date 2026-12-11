//! The `claude` CLI, stood in for by a script on PATH under a home of its own.
use std::{fs, os::unix::fs::PermissionsExt as _};

use ask_llm::{Cli, Client, Conversation, Error, Failure, Role, Source, Unrecoverable, providers::claude::ClaudeModel};

#[tokio::test]
async fn a_failing_cli_is_told_by_its_last_envelope() {
	let home = tempfile::tempdir().unwrap();
	fs::create_dir_all(home.path().join(".claude/accounts/a")).unwrap();
	std::os::unix::fs::symlink("a", home.path().join(".claude/accounts/current")).unwrap();
	let bin = home.path().join("bin");
	fs::create_dir(&bin).unwrap();
	fs::write(
		bin.join("claude"),
		r#"#!/bin/sh
cat >/dev/null
echo '{"type":"system","subtype":"init","tools":[]}'
echo '{"type":"result","subtype":"success","is_error":true,"result":"Claude AI usage limit reached"}'
exit 1
"#,
	)
	.unwrap();
	fs::set_permissions(bin.join("claude"), fs::Permissions::from_mode(0o755)).unwrap();
	// SAFETY: no other test reads HOME or spawns `claude` off PATH
	unsafe {
		std::env::set_var("HOME", home.path());
		std::env::set_var("PATH", format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()));
	}

	let mut question = Conversation::new();
	question.add(Role::User, "hi");
	let failed = Client::default().fallback_chain([Source::from(ClaudeModel::Sonnet5_5)]).conversation(&question).await;
	let Err(Error::Unrecoverable(exhausted)) = failed else { panic!("{failed:?}") };
	let Failure::Unrecoverable(Unrecoverable::Cli(Cli::Exit { stderr, .. })) = &exhausted.attempts[0].failure else {
		panic!("{exhausted:?}")
	};
	assert!(stderr.contains("usage limit reached"), "{stderr}");
	assert!(!stderr.contains("init"), "only the last envelope: {stderr}");
}
