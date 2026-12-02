---
name: "plasmite-release-manager"
description: "Run Plasmite releases end to end: prepare and check one candidate commit, build it from a tag, publish to crates.io, npm, PyPI, GitHub, Homebrew and the Go module, and verify public installs. Use when asked to prepare, rehearse, publish, verify or recover a release, including publish-only reruns after a credential fix."
---

# Plasmite Release Manager

A release turns one reviewed commit into packages on every channel. Two workflows do the heavy work: pushing a `vX.Y.Z` tag runs `release.yml`, which builds and smoke-tests every target and publishes nothing; dispatching `release-publish.yml` takes that build, checks its provenance and publishes it. You handle the steps around them: the candidate, the tag, the Homebrew tap, the Go tag and the delivery checks. [Releasing](../../docs/record/releasing.md) explains the policy behind each step.

Before you start, note the target (`vX.Y.Z`), the previous release tag, and whether this is a dry run or a live release. Honor any review or publication hold. Push, tag or publish only when the person running the release has authorized that step.

## Rules

- **Ship what was reviewed.** Every artifact comes from one commit that passed CI. A change after that point makes a new candidate.
- **Stop when unsure.** A failed or missing check, or a registry state you can't explain, stops the release until you understand it.
- **Never change what users may have.** Don't move a tag, overwrite a published version or replace a release asset. Fix forward with a new version.
- **A release is done when every channel passes.** One registry succeeding says nothing about the others.
- **Record as you go.** Put the target, source commit and each run's ID on the release's Ergo task with `ergo result`, so anyone can resume from those facts instead of the newest workflow run.

## 1. Prepare the candidate

1. Check `gh auth status`, and keep a clean checkout of `../homebrew-tap` beside this one.
2. Read the diff since the previous release. In CHANGELOG.md, give the release its date and add an empty `[Unreleased]` heading above it. The publish workflow uses that section as the release notes and adds install instructions.
3. Run `bash scripts/bump_version.sh <version>`, then `bash scripts/check-version-alignment.sh`.
4. Run `just release-gate` and `just audit`. For hot-path or storage changes, compare against the previous release as [benchmarking](../../docs/performance/benchmarking.md) describes. A failure blocks the release: file it with `ergo new task "<what failed>" --epic <blockers epic>`, under an epic named `Release blockers: <target>`.
5. A local dry run stops here. Otherwise commit and push the candidate with a clean working tree, then wait for CI on that exact commit:

   ```bash
   release_sha="$(git rev-parse HEAD)"
   gh run list --workflow ci.yml --commit "$release_sha" --limit 5 --json headSha,status,conclusion,url
   ```

   Continue only when a run for `release_sha` shows `completed` and `success`.

## 2. Build

Tag the candidate and push the tag. This starts `release.yml`, and every job must pass.

```bash
git tag <target> "$release_sha"
git push origin <target>
```

Record the build run ID.

## 3. Rehearse when the release machinery changed

Rehearse when workflows, packaging, targets or registry credentials changed since the last release, or for a hosted dry run:

```bash
gh workflow run release-publish.yml -f release_tag=<target> -f rehearsal=true
```

A rehearsal runs every check, including a temporary Homebrew formula, and publishes nothing. It must pass. A dry run stops here. An unchanged routine release skips this step.

## 4. Publish

```bash
gh workflow run release-publish.yml -f release_tag=<target> -f rehearsal=false
```

Record the run ID and require every job to pass. The workflow finds the build for the tag and rejects it if its tag, version, source commit or workflow don't match. It then publishes crates.io, npm and PyPI in parallel, creates the GitHub Release only after all three succeed, and checks the public SDK downloads against the build's checksums.

## 5. Update Homebrew

Only after the publish run passes:

```bash
bash scripts/update_homebrew_formula.sh <target> ../homebrew-tap --build-run-id <build run ID>
```

The script checks the public downloads against the build's checksums before it replaces the formula. If it fails, leave the tap alone. Commit only `Formula/plasmite.rb` as `plasmite: update to <version>` and push it. CI never pushes the tap.

## 6. Tag the Go module

```bash
git tag "bindings/go/<target>" "$release_sha"
git push origin "refs/tags/bindings/go/<target>"
```

On a retry, check that the existing Go tag points to `release_sha` and leave it in place.

## 7. Verify public installs

1. Dispatch the delivery checks once the tap is updated:

   ```bash
   gh workflow run post-release-smoke.yml -f release_version=<version>
   ```

   It installs the published npm, PyPI and crates.io packages on Linux, PyPI on macOS, and the Homebrew formula on macOS, retrying while registries catch up. Every job must pass.
2. Check the Go module on macOS or Linux with Go, a C compiler and `pkg-config`: extract the release SDK for your host and run `bash scripts/go_module_smoke.sh <target> /path/to/sdk`.
3. Record both results on the release task. A missing or failed channel means the release isn't done.

## Recover

1. Read the failure: `gh run view <run ID> --log-failed`. An HTTP 403 means an authorization problem, not that something published.
2. Check the exact version on each registry separately. Before accepting a version that already exists, compare its npm or PyPI hashes with the build, or confirm the crate's source commit.
3. Fix the specific cause, then rerun the publish workflow with the same `release_tag`. After a credential fix, rehearse first. The workflow skips channels that already hold the exact version, keeps an existing GitHub Release's notes and assets, and fails if a public asset is missing or differs. Repair a missing asset only from the verified build; investigate a mismatch instead of replacing anything.
4. Pass `build_run_id` instead of `release_tag` only to publish a specific verified build during recovery.

When you resume, start from the target, source commit and run IDs recorded on the release task, recheck the remote tag, and recheck CI for that commit.
