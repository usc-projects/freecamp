# Instructions for Coding Agents

These instructions apply to AI coding agents working in this repository.
Shared project principles, development practices, documentation policy,
versioning, changelog rules and release automation are defined in
[CONTRIBUTING.md](CONTRIBUTING.md). Follow that document instead of duplicating
its policies here.

## Before making changes

1. Read `CONTRIBUTING.md` and `README.md`.
2. Read the documentation pages relevant to the assigned task, especially the
   corresponding pages under `docs/`.
3. Inspect the actual branch, working-tree state, recent commits and configured
   remotes. Do not assume branch names or repository state.
4. Preserve all pre-existing work. Do not reset, overwrite, reformat or discard
   unrelated changes.

## While working

- Keep the change within the requested scope. Do not introduce unrelated
  refactoring, dependencies, features or persistent-data migrations.
- Follow the project architecture and shared policies in
  [CONTRIBUTING.md](CONTRIBUTING.md).
- Add or update focused tests for behavior changes and bug fixes.
- Keep the CLI automation interface stable: preserve established subcommands,
  `--json` output and exit codes unless the task explicitly changes them.
- Update the relevant documentation when behavior, interfaces, supported
  platforms or architecture change. Keep Russian documentation under
  `docs/` synchronized with the implementation.
- Do not add or alter author/contributor credits, package authorship or program
  attribution unless the maintainer explicitly requests it.

## GUI engineering requirements

- Before implementing a common GUI behavior, inspect the APIs and official
  examples for the exact egui/eframe version used by the workspace. Prefer
  maintained built-in components and established crates over custom
  implementations.
- Do not recreate standard window, modal, layout, table, text-editing,
  scrolling, docking or accessibility behavior without first checking the
  framework and operating-system facilities.
- If a custom implementation is still necessary, document which standard
  options were evaluated, why they do not meet the requirements, and how the
  custom behavior will be tested.
- Use shared design tokens and reusable components for spacing, typography,
  dimensions, borders and interaction states. Avoid scattered magic numbers
  and per-screen variations of common controls.
- Hover must not change widget geometry or border thickness. Keyboard focus
  must remain visible and accessible without causing layout shifts.
- Prefer in-viewport modal dialogs for ordinary Settings/About/confirmation
  dialogs. Do not combine a hand-drawn modal blocker with separate native
  viewports to simulate modality. Use independent native viewports only when
  the user experience requires a genuinely independent window.
- Preserve existing Queue/Collection behavior when replacing their renderer.
  A table implementation is not equivalent until selection, hierarchy,
  sorting, resizing, autosize, scrolling, metadata synchronization, context
  actions and large-list performance have been checked.
- Do not delete a working renderer or component until the replacement passes
  functional-equivalence tests and visual acceptance.
- A successful build, Clippy run or unit-test suite does not prove GUI quality.
  Desktop window behavior, DPI scaling, focus, minimize/restore, resizing and
  visual layout must be checked on a real supported desktop platform.
- Do not report visual acceptance unless it was actually performed. Include
  reproducible screenshots for significant GUI changes.

For the current GUI foundation work, follow
[GUI foundation modernization](docs/tasks/gui-foundation-modernization.md).
That task defines the selected Rust/egui upgrade, component evaluation,
compatibility boundaries and acceptance criteria.

## Git and release boundaries

- Work on the task branch or pull-request branch specified for the task,
  commit and publish changes.
- Do not commit directly to `master`.
- Verify the actual remote and branch before pushing.
- Do not force-push, merge a pull request, create a version tag, create or edit
  a GitHub Release, or publish release assets unless the maintainer explicitly
  requests that action.
- A documentation-only or workflow-only task must not change application
  version metadata.

## Verification and handoff

1. Run the applicable commands from the verification section in
   [CONTRIBUTING.md](CONTRIBUTING.md).
2. Inspect CI for the exact final commit. A pending, skipped, cancelled or
   missing check is not a pass.
3. Review the final diff for unrelated changes, stale documentation and
   mismatched version references.
4. Report the changed areas, final commit SHA, checks actually completed on
   each platform, pending checks and anything that remains unverified.
