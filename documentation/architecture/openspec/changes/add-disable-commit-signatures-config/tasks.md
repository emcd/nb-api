## 1. Configuration

- [ ] 1.1 Add `disable_commit_signatures: bool` (default `true`) to `Config` and its `Default` impl, with rustdoc covering override-vs-defer semantics and the server-context agent/pinentry guidance
- [ ] 1.2 Store the value on `NbClient` at construction; audit in-crate exhaustive `Config` literals

## 2. Git plumbing

- [ ] 2.1 Thread the flag into both production commit sites in `src/git.rs` (checkpoint commit and initialization commit): append `--no-gpg-sign` iff the flag is `true`, omit it entirely iff `false`; no other argv or config changes
- [ ] 2.2 Verify by argv construction review that the default (`true`) argv at both sites is byte-identical to pre-change

## 3. Tests

- [ ] 3.1 Stub-signer harness: tempdir stub program (records invocation to a marker file, exits 1) wired via isolated fixture HOME gitconfig (`commit.gpgsign=true`, `gpg.program` + `gpg.openpgp.program`) set before client creation
- [ ] 3.2 Initialization pins through the real initializer (missing notebook): default succeeds with stub never invoked; `false` invokes stub and fails typed with no committable notebook produced
- [ ] 3.3 Transaction pins on an existing notebook: default commits with stub never invoked; `false` invokes stub, fails typed, and HEAD/index/worktree are unchanged (rollback contract)
- [ ] 3.4 Opt-out common case: `false` with `commit.gpgsign=false` in HOME config — stub never invoked, commits succeed
- [ ] 3.5 Regression: existing lifecycle/transaction suites pass unchanged under the default; hermetic gate green with `NB_API_TEST_NB=/nonexistent/nb`

## 4. Release notes

- [ ] 4.1 Add the pre-1.0 breaking-change audit + migration note for the new field (default preserves behavior; exhaustive literals add the field or use `..Default::default()`) and the `false`-mode agent/pinentry guidance; the frozen 0.5.0 audit is not modified
