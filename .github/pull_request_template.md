<!--
Title: same rules as a commit header, e.g. `feat(storage): add WebDAV backend`
(see CONTRIBUTING.md §5). With a squash merge it becomes the commit on main.
-->

## What and why

<!-- What does this change do, and why is it needed? -->

## References

<!-- Feature IDs (BUF-02…), ADRs, issues: `Refs: BUF-02` / `Closes: #42` -->

## How it was tested

<!-- Unit / integration tests, manual checks, hardware used (GPU, driver, OS). -->

## Performance impact

<!-- Required for changes to the critical path (capture → encode → buffer → mux):
setup, before, after. Otherwise write "None". -->

## Checklist

- [ ] `cargo fmt`, `cargo clippy -- -D warnings` and the tests pass
- [ ] Tests added or updated
- [ ] Documentation updated (`docs/features.md`, `docs/roadmap.md`, ADR if structural)
- [ ] User-facing strings go through Fluent (EN + FR)
- [ ] Commit messages follow [CONTRIBUTING.md §5](../CONTRIBUTING.md#5-commit-messages)
