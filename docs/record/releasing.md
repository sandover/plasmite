# Releasing Plasmite

A release turns one reviewed commit into packages on every channel: GitHub SDK archives, crates.io, npm, PyPI, Homebrew and the Go module, all at one version. Two workflows do the heavy work. Pushing a `vX.Y.Z` tag runs `release.yml`, which builds and smoke-tests every target in `release/targets.json` with a pinned Rust toolchain and publishes nothing. Dispatching `release-publish.yml` takes that build, checks it, and publishes it. A maintainer handles the steps around them: the candidate, the tag, the Homebrew tap, the Go tag and the delivery checks.

Keeping build and publish apart means a failed publish, such as an expired registry token, can resume from the verified build instead of rebuilding.

## Rules

- **Ship what was reviewed.** Every artifact comes from one commit that passed CI. A change after that point makes a new candidate.
- **Stop when unsure.** A failed or missing check, or a registry state you can't explain, stops the release until you understand it. Track each blocker in Ergo under an epic named `Release blockers: <target>`.
- **Never change what users may have.** Don't move a tag, overwrite a published version or replace a release asset; published URLs and checksums depend on them. Fix forward with a new version.
- **A release is done when every channel passes.** One registry succeeding or failing says nothing about the others.
- **Record as you go.** Put the target, source commit and each run's ID on the release's Ergo task with `ergo result`, so anyone can resume from those facts instead of the newest workflow run.
- **Act only when authorized.** Honor any review or publication hold, and push, tag or publish only when the person running the release has approved that step.

## Distribution for 2.0.4

Publish 2.0.4 on all channels except npm. The publish workflow checks the resolved version and skips npm for 2.0.4. Leave the delivery workflow's channels blank to check the released packages. The GitHub release includes `build-provenance.txt` with the source revision, build run and SHA-256 hashes of the SDK and Python artifacts. Later releases include the npm archive hash as well.

## Release steps

Before you start, note the target (`vX.Y.Z`), the previous release tag, and whether this is a dry run or a live release.

### 1. Prepare the candidate

1. Check `gh auth status`, and keep a clean checkout of `../homebrew-tap` beside this one.
2. Read the diff since the previous release and finish the changelog (see [Release notes](#release-notes)). Give the release its date and add an empty `[Unreleased]` heading above it. The publish workflow uses that section as the release notes and adds a link to the README's install section.
3. Run `bash scripts/bump_version.sh <version>`, then `bash scripts/check-version-alignment.sh`.
4. Run `just release-gate` and `just audit`. A local dry run stops here.
5. Commit and push the candidate on a branch. Set `candidate_branch` to the remote branch name and dispatch full CI before advancing that branch.

   ```bash
   release_sha="$(git rev-parse HEAD)"
   gh workflow run ci.yml --ref "$candidate_branch"
   gh run list --workflow ci.yml --event workflow_dispatch --commit "$release_sha"
   ```

   Record the full CI run ID on the release task and require success for `release_sha` before tagging. A manual dispatch runs the full suite, including jobs that pushes and pull requests select by path.

6. Run the [release scorecard](../performance/scorecard.md) for every major and minor release and for patches that touch hot paths or storage. For these releases, dispatch the build-only workflow against the same commit. It can run alongside full CI.

   ```bash
   gh workflow run release.yml --ref "$candidate_branch" -f source_sha="$release_sha"
   ```

   Wait for the build-only run to pass all jobs, including the Windows x64 and ARM64 package checks, before starting the full scorecard. Record the build run ID. Set `candidate_run_id` to that run ID, then download its packages to a fresh directory and confirm the recorded source commit.

   ```bash
   candidate_dir=".scratch/release-candidate-$candidate_run_id"
   gh run download "$candidate_run_id" --dir "$candidate_dir" &&
   test "$(cat "$candidate_dir/benchmark-candidate/revision.txt")" = "$release_sha" &&
   find "$candidate_dir" -type f \( -name '*.tar.gz' -o -name '*.whl' -o -name '*.tgz' \) \
     -exec shasum -a 256 {} +
   ```

   Stage the SDK, wheel, and assembled npm package from this run using the [scorecard build inputs](../performance/scorecard.md#build-inputs). Copy the downloaded `revision.txt` into each staged build directory and record the package checksums with the run ID on the release task. Build any additional scorecard workers from `release_sha`.

   Compare the candidate with the immediately preceding published release. Use the [release host setup](../performance/scorecard.md#release-hosts). Keep the report in scratch for review and save the raw archives in `../plasmite-evidence`. Add the reviewed report as `docs/performance/scorecard-X.Y.Z.md` and its archive checksums to the catalog after tagging, so those edits can land without changing the tested release commit.

   Before sending the reports to Brandon, have one agent read each changed performance page end to end, including the scorecard, release comparison, index, and any follow-up. Check that figures agree across pages, headings identify what each table measures, and the samples support each slowdown or unsettled result. A change to the candidate commit requires full CI on the new commit. If it changes code or package inputs for a scored release, build and smoke-test the new packages before measuring them.

### 2. Build

Tag the candidate and push the tag. This starts `release.yml`, and every job must pass. Record the build run ID.

```bash
git tag <target> "$release_sha"
git push origin <target>
```

### 3. Rehearse when the release machinery changed

Rehearse when workflows, packaging, targets or registry credentials changed since the last release, or for a hosted dry run. An unchanged routine release skips this step.

```bash
gh workflow run release-publish.yml -f release_tag=<target> -f rehearsal=true
```

A rehearsal runs every check, including a temporary Homebrew formula, and changes no registry, tap or GitHub Release. It must pass. A dry run stops here.

### 4. Publish

```bash
gh workflow run release-publish.yml -f release_tag=<target> -f rehearsal=false
```

Record the run ID and require every job to pass. The workflow finds the build for the tag and rejects it if its tag, version, source commit or workflow don't match. It reads the target manifest and changelog from the release's own source. It then publishes crates.io (from the tagged source), npm and PyPI (from the build's artifacts) in parallel, creates the GitHub Release only after all three succeed, and checks the public SDK downloads against the build's checksums.

### 5. Update Homebrew

Homebrew stays on the previous release until the publish run passes. Then run:

```bash
bash scripts/update_homebrew_formula.sh <target> ../homebrew-tap --build-run-id <build run ID>
```

The script checks the public downloads against the build's checksums before it replaces the formula. If it fails, leave the tap alone. Commit only `Formula/plasmite.rb` as `plasmite: update to <version>` and push it. CI never pushes the tap.

### 6. Tag the Go module

The Go module path is `github.com/sandover/plasmite/bindings/go/v2`. Its tag sits on the same commit as the product tag, and goes out once users can download the matching SDK:

```bash
git tag "bindings/go/<target>" "$release_sha"
git push origin "refs/tags/bindings/go/<target>"
```

On a retry, check that the existing Go tag points to `release_sha` and leave it in place.

### 7. Verify public installs

Build-time checks don't replace checks of what users download. Once the tap is updated, dispatch the delivery checks:

```bash
gh workflow run post-release-smoke.yml -f release_version=<version>
```

It installs the published packages and runs them, retrying while registries catch up: npm, PyPI and crates.io on Linux x64; npm and PyPI on macOS (Apple silicon and Intel), Windows x64, Linux ARM64 and Windows ARM64; and the Homebrew formula on macOS. Every job must pass.

Then check the Go module on macOS or Linux with Go, a C compiler and `pkg-config`: extract the release SDK for your host and run `bash scripts/go_module_smoke.sh <target> /path/to/sdk`. It downloads the tagged module into a fresh project and runs a round trip.

Record both results on the release task. A missing or failed channel means the release isn't done.

If the release required a scorecard, measure cold and warm startup from the published npm and PyPI packages and add those results to the scorecard and catalog.

## Recover

1. Read the failure with `gh run view <run ID> --log-failed`. An HTTP 403 means an authorization problem, not that something published.
2. Check the exact version on each registry separately. Before accepting a version that already exists, compare its npm or PyPI hashes with the build, or confirm the crate's source commit.
3. Fix the specific cause, then rerun the publish workflow with the same `release_tag`. After a credential fix, rehearse first. The workflow treats a channel that already holds the exact version as done, keeps an existing GitHub Release's notes and assets, and fails if a public asset is missing or differs. Repair a missing asset only from the verified build; investigate a mismatch instead of replacing anything.
4. Pass `build_run_id` instead of `release_tag` only to publish a specific verified build during recovery.

When you resume, start from the target, source commit and run IDs recorded on the release task, recheck the remote tag, and recheck CI for that commit.

## Build packages without publishing

Dispatch `ci.yml` on a candidate branch to run the full CI suite, including the jobs that pull requests normally select by changed paths. Dispatch `release.yml` with the full `source_sha` and leave `tag` blank to build and smoke-test every release package for that commit. Each build runner creates its version tag in its own checkout. The workflow uploads the packages and the candidate's `revision.txt`. Only a tagged build produces the metadata the publish workflow requires.

## Release notes

Add release-worthy outcomes to `CHANGELOG.md` under Unreleased as work lands, then move them into a versioned section when preparing the release. Say what users can rely on, which failure or cost changed, and any action an upgrade requires. Group implementation work around those outcomes. Keep investigation detail in Ergo. Use the current release's scorecard for performance claims and name the ARM64 hosts that support them. Label measurements from VMware Fusion as VM results.

## Support tiers

`release/targets.json` assigns each platform and channel pair a tier, and `just check-release-targets` checks that the [install matrix](distribution.md#install-matrix) agrees with it.

A pair is `official` when users have a documented install command with stated prerequisites, and CI or the release workflows check that install path automatically. Native binary channels need no source build; Rust and Go channels use their standard toolchains.

A pair is `preview` when its artifacts and install metadata ship and at least one release check covers it, but checks don't yet cover all of its targets. Publishing a preview artifact doesn't promote it. Promotion changes `release/targets.json` and the install matrix and needs delivery evidence.

cargo-binstall stays in preview until release automation smoke-tests every intended target, not only Linux, and fails closed, and post-release delivery checks cover the same targets.

## Versioning policy

Plasmite follows semantic versioning as one product. The CLI, Rust crate, Python and Node packages, Go module and C library release together. A change that breaks documented behavior of any of them needs a new major version. Keeping one version means users never have to work out which binding matches which CLI.

### Version mapping

These must hold the same version in every release:

- `Cargo.toml [package].version`
- `bindings/python/pyproject.toml [project].version`
- `bindings/node/package.json .version`
- `bindings/node/package-lock.json .version` and `.packages[""].version`
- `bindings/node/native/Cargo.toml [package].version`

Run `scripts/bump_version.sh <version>` to change them together, then `just check`, which fails when any of them drift (`scripts/check-version-alignment.sh`). Commit the manifests together. Tags use `vX.Y.Z`. A move away from lockstep versions must update this document and the alignment script in the same change.

### Native library major version

The C library's major version equals the product's major version. `PLS_ABI_MAJOR` in `include/plasmite.h` and `pls_abi_major()` in `src/abi.rs` report it, and the shared library carries it in its file name: `libplasmite.so.2`, `libplasmite.2.dylib` and `plasmite2.dll`. Different majors can therefore sit side by side, and Python, Go and the Node add-on refuse to load a library with the wrong major. A new major release changes the constant, the file names in `scripts/stage_versioned_library.sh` and the packaging scripts, the pkg-config link line, and each binding's check together. The alignment script does not check these.

### Build identity

The CLI flags, the `version` command and MCP server metadata all report one build identity. A clean checkout at `v<package-version>` reports the bare package version. Other source builds report `<package-version>-dev+g<commit>`, with `.dirty` when tracked files have local changes; the package version supplies the base and does not choose the next release number. Source archives without Git metadata report `-dev+unknown`. Cargo registry packages report their package version.

The release profile controls optimization only; it does not mark a build as an official release. Cargo watches tracked files and Git state, so build identity refreshes when source, commits or tags change. Like Git, `.dirty` ignores untracked files: stage a new file to include it.
