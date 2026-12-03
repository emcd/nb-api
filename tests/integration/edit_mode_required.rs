//! `edit_note` / `EditMode` removal (0.3.0). Body edits use replace/lines/substring.
//!
//! Hermetic (`NbTestEnv::new_hermetic()`, all platforms): native
//! commits have no background checkpoint to race, so the
//! pre-0.5.0 Unix gate (nb 7.24.0 auto-checkpoint under Git Bash,
//! `nb-api:todos/api/9`) is gone with the `nb` dependency.

use nb_api::testing::NbTestEnv;
use nb_api::{Config, NbClient, NoteTarget};

use crate::common::with_isolated_env;

fn config_for(env: &NbTestEnv) -> Config {
    Config {
        notebook: Some(env.notebook().to_string()),
        create_notebook: false,
        allow_top_level_notes: true,
        ..Config::default()
    }
}

#[tokio::test]
async fn replace_note_body_destroys_existing_body() {
    let env = NbTestEnv::new_hermetic().expect("native fixture");
    with_isolated_env(&env, false, || async {
        let client = NbClient::new(&config_for(&env)).expect("client");
        let mut tx = client.transaction(None).await.expect("tx");
        tx.add_note(
            "t.md",
            None,
            "original content that should be gone\n",
            &[],
        )
        .unwrap();
        tx.commit().await.expect("add");

        let shown = client.show_note("t.md", None).await.expect("show");
        client
            .replace_note_body(
                NoteTarget::path("t.md"),
                "fresh body\n",
                shown.fingerprint,
                None,
            )
            .await
            .expect("replace");

        let shown = client.show_note("t.md", None).await.expect("show2");
        let body = shown.body.clone();
        assert!(!body.contains("original content"), "{body}");
        assert!(body.contains("fresh body"), "{body}");
    })
    .await;
}
