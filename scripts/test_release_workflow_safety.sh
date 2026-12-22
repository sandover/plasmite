#!/usr/bin/env bash
# Purpose: Check release tag validation, immutable tag resolution, and workflow pins.
# Role: Catch regressions in release input safety and source SHA propagation.

set -euo pipefail

root_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
validate_tag="$root_dir/scripts/validate_release_tag.sh"
resolve_tag="$root_dir/scripts/resolve_release_tag_sha.sh"
tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT

for tag in \
  v0.0.0 \
  v1.2.3; do
  "$validate_tag" "$tag"
done

for tag in \
  "" \
  1.2.3 \
  v1.2 \
  v01.2.3 \
  v1.02.3 \
  v1.2.03 \
  v1.2.3-01 \
  v1.2.3-rc.1 \
  v1.2.3+build.7 \
  v1.2.3-alpha..1 \
  v1.2.3+build..7 \
  v1.2.3/unsafe; do
  if "$validate_tag" "$tag" >/dev/null 2>&1; then
    echo "error: release tag validator accepted '$tag'." >&2
    exit 1
  fi
done

mkdir -p "$tmp_dir/bin"
cat > "$tmp_dir/bin/git" <<'GIT'
#!/usr/bin/env bash
set -euo pipefail
[[ "$1" == "ls-remote" ]] || exit 90
case "${*: -1}" in
  *v2.3.4\^\{\})
    printf '%s\t%s\n' \
      aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa refs/tags/v2.3.4 \
      bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb 'refs/tags/v2.3.4^{}' \
      cccccccccccccccccccccccccccccccccccccccc refs/tags/v2.3.40
    ;;
  *v2.3.5\^\{\})
    printf '%s\t%s\n' dddddddddddddddddddddddddddddddddddddddd refs/tags/v2.3.5
    ;;
  *) exit 2 ;;
esac
GIT
chmod +x "$tmp_dir/bin/git"

annotated_sha="$(PATH="$tmp_dir/bin:$PATH" "$resolve_tag" sandover/plasmite v2.3.4)"
[[ "$annotated_sha" == bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb ]]
lightweight_sha="$(PATH="$tmp_dir/bin:$PATH" "$resolve_tag" sandover/plasmite v2.3.5)"
[[ "$lightweight_sha" == dddddddddddddddddddddddddddddddddddddddd ]]
if PATH="$tmp_dir/bin:$PATH" "$resolve_tag" sandover/plasmite v2.3.6 >/dev/null 2>&1; then
  echo "error: tag resolver accepted a missing tag." >&2
  exit 1
fi

# A SHA-only checkout has no tag, so Plasmite would report a development
# version. Fetching the exact release tag restores its release identity.
git init -q "$tmp_dir/source"
git -C "$tmp_dir/source" config user.email release-test@example.com
git -C "$tmp_dir/source" config user.name 'Release test'
echo source > "$tmp_dir/source/source"
git -C "$tmp_dir/source" add source
git -C "$tmp_dir/source" -c commit.gpgsign=false commit -qm 'Add source'
git -C "$tmp_dir/source" -c tag.gpgsign=false tag v1.2.3
source_sha="$(git -C "$tmp_dir/source" rev-parse HEAD)"
git clone -q --bare "$tmp_dir/source" "$tmp_dir/remote.git"
git init -q "$tmp_dir/build"
git -C "$tmp_dir/build" remote add origin "file://$tmp_dir/remote.git"
git -C "$tmp_dir/build" fetch -q --no-tags --depth=1 origin "$source_sha"
git -C "$tmp_dir/build" checkout -q --detach FETCH_HEAD
cp "$root_dir/build_version.rs" "$tmp_dir/build_version.rs"
cat > "$tmp_dir/check_build_identity.rs" <<'RUST'
mod build_version;

fn main() {
    let checkout = std::env::args().nth(1).expect("checkout path");
    println!("{}", build_version::build_identity(std::path::Path::new(&checkout), "1.2.3"));
}
RUST
rustc --edition=2021 "$tmp_dir/check_build_identity.rs" -o "$tmp_dir/check_build_identity"
identity_before="$("$tmp_dir/check_build_identity" "$tmp_dir/build" | tail -n 1)"
[[ "$identity_before" == 1.2.3-dev+g* ]]
git -C "$tmp_dir/build" fetch -q --no-tags origin refs/tags/v1.2.3:refs/tags/v1.2.3
[[ "$(git -C "$tmp_dir/build" rev-parse HEAD)" == "$source_sha" ]]
[[ "$(git -C "$tmp_dir/build" rev-parse 'refs/tags/v1.2.3^{commit}')" == "$source_sha" ]]
identity_after="$("$tmp_dir/check_build_identity" "$tmp_dir/build" | tail -n 1)"
[[ "$identity_after" == 1.2.3 ]]

python3 - "$root_dir" <<'PY'
from pathlib import Path
import json
import os
import subprocess
import sys
import tempfile
import textwrap

root = Path(sys.argv[1])
release = (root / ".github/workflows/release.yml").read_text()
publish = (root / ".github/workflows/release-publish.yml").read_text()
node_scripts = json.loads((root / "bindings/node/package.json").read_text())["scripts"]
assert "--release" in node_scripts["build:release"].split()
for build in ("build", "build:release"):
    assert "--cargo-flags=--locked" in node_scripts[build].split()
assert "npm run build:release" in node_scripts["prepack"]
assert "--sdk-dir ../../target/release" in node_scripts["prepack"]
assert "npm run build:release" in release
for path in (".github/workflows/linux-arm64-package-candidates.yml",
             "scripts/stage_windows_arm64_packages.sh", "scripts/node_pack_smoke.sh"):
    assert "npm run build:release" in (root / path).read_text(), path

assert "RELEASE_TAG_INPUT: ${{ inputs.tag }}" in release
assert 'tag="${{ inputs.tag }}"' not in release
assert "source_sha: ${{ steps.ctx.outputs.source_sha }}" in release
assert 'ref: ${{ needs.release-context.outputs.tag }}' not in release
assert "--arg source_sha \"$RELEASE_SOURCE_SHA\"" in release
assert '"$GITHUB_EVENT_NAME" == "push" && "$GITHUB_SHA" != "$source_sha"' in release
assert 'git fetch --no-tags origin "refs/tags/${RELEASE_TAG}:refs/tags/${RELEASE_TAG}"' in release
assert 'test "$(git rev-parse "refs/tags/${RELEASE_TAG}^{commit}")" = "$RELEASE_SOURCE_SHA"' in release
assert release.index("Restore and verify release tag for build identity") < release.index("Build native artifacts once")

assert "DRY_RUN_SHA: ${{ inputs.source_sha }}" in release
assert '[[ "$GITHUB_EVENT_NAME" != workflow_dispatch || -n "$RELEASE_TAG_INPUT" || ! "$DRY_RUN_SHA" =~ ^[a-f0-9]{40}$ ]]' in release
assert 'git -c tag.gpgSign=false tag "$RELEASE_TAG" "$RELEASE_SOURCE_SHA"' in release
assert "if: inputs.source_sha == ''\n        with:\n          name: release-metadata" in release
full_ci_step = release.split("name: Require full CI for release SHA\n", 1)[1].split("\n      - ", 1)[0]
assert "if: inputs.source_sha == ''" in full_ci_step
assert "name: benchmark-candidate\n          path: .scratch/benchmark-candidate/revision.txt" in release
assert "contents: read" in release

full_ci_check = textwrap.dedent(full_ci_step.split("run: |\n", 1)[1])
sha = "a" * 40
passed_dispatch = dict(event="workflow_dispatch", headSha=sha, status="completed",
                       conclusion="success", url="https://example.test/full-ci")
with tempfile.TemporaryDirectory() as bin_dir:
    gh = Path(bin_dir) / "gh"
    gh.write_text("""#!/usr/bin/env bash
set -eu
[[ "$*" == *"--workflow ci.yml --commit $RELEASE_SOURCE_SHA --event workflow_dispatch --status success"* ]]
printf '%s\n' "$CI_RUNS"
""")
    gh.chmod(0o755)
    for runs, expected in (
        ([], 1),
        ([dict(passed_dispatch, event="push"), dict(passed_dispatch, event="pull_request")], 1),
        ([dict(passed_dispatch, headSha="b" * 40)], 1),
        ([dict(passed_dispatch, status="in_progress", conclusion=None)], 1),
        ([dict(passed_dispatch, conclusion="failure")], 1),
        ([passed_dispatch], 0),
    ):
        env = dict(os.environ, PATH=bin_dir + os.pathsep + os.environ["PATH"],
                   GITHUB_REPOSITORY="sandover/plasmite", RELEASE_SOURCE_SHA=sha,
                   CI_RUNS=json.dumps(runs))
        result = subprocess.run(["bash", "-c", full_ci_check], env=env, capture_output=True, text=True)
        expected_message = passed_dispatch["url"] if expected == 0 else "no successful full CI run"
        assert result.returncode == expected and expected_message in result.stdout + result.stderr, result

assert "RELEASE_BUILD_RUN_ID_INPUT: ${{ inputs.build_run_id }}" in publish
assert "RELEASE_TAG_INPUT: ${{ inputs.release_tag }}" in publish
assert 'requested_build_run_id="${{ inputs.build_run_id }}"' not in publish
assert 'requested_release_tag="${{ inputs.release_tag }}"' not in publish
assert "source_sha: ${{ steps.resolve.outputs.source_sha }}" in publish
assert 'ref: ${{ needs.resolve-build-run.outputs.tag }}' not in publish

assert './scripts/resolve_release_build.sh "$GITHUB_REPOSITORY"' in publish
assert '"$RELEASE_BUILD_RUN_ID_INPUT" "$RELEASE_TAG_INPUT"' in publish
assert '"$RELEASE_REHEARSAL_INPUT" >> "$GITHUB_OUTPUT"' in publish

def checkout_blocks(text):
    lines = text.splitlines()
    blocks = []
    for index, line in enumerate(lines):
        if line.split("#", 1)[0].strip() != "- uses: actions/checkout@v4":
            continue
        indent = len(line) - len(line.lstrip())
        block = [line]
        for following in lines[index + 1 :]:
            if following.strip() and len(following) - len(following.lstrip()) == indent and following.lstrip().startswith("-"):
                break
            block.append(following)
        blocks.append("\n".join(block))
    return blocks

release_checkout_refs = [
    next(line.split("#", 1)[0].strip().removeprefix("ref:").strip() for line in block.splitlines() if "ref:" in line)
    for block in checkout_blocks(release)
]
assert release_checkout_refs == [
    "${{ github.sha }}",
    "${{ steps.ctx.outputs.source_sha }}",
    "${{ needs.release-context.outputs.source_sha }}",
    "${{ needs.release-context.outputs.source_sha }}",
]

publish_checkout_refs = []
for block in checkout_blocks(publish):
    if "repository: ${{ env.HOMEBREW_TAP_REPO }}" in block:
        continue
    publish_checkout_refs.append(
        next(line.split("#", 1)[0].strip().removeprefix("ref:").strip() for line in block.splitlines() if "ref:" in line)
    )
assert publish_checkout_refs == [
    "${{ github.sha }}",
    "${{ needs.resolve-build-run.outputs.source_sha }}",
    "${{ github.sha }}",
    "${{ needs.resolve-build-run.outputs.source_sha }}",
    "${{ github.sha }}",
]

assert 'cp release/targets.json release-inputs/targets.json' in publish
for platform in ("linux", "windows"):
    native_ci = (root / f".github/workflows/{platform}-arm64-package-candidates.yml").read_text()
    assert "continue-on-error:" not in native_ci

assert "windows_arm64" in release
assert "run: ./scripts/stage_windows_arm64_packages.ps1" in release
assert 'cp "$staged/windows-arm64-sdk.tar.gz" "dist/plasmite_${RELEASE_VERSION}_windows_arm64.tar.gz"' in release
assert "./scripts/stage_linux_arm64_packages.sh .scratch/linux-arm64-sdk dist/arm64-packages" in release
assert "needs: [release-context, build-platform]" in release
assert 'diff -u .scratch/expected-node-platforms .scratch/actual-node-platforms' in release
assert publish.count('-path "$raw_dir/node-dist/plasmite-${VERSION}.tgz"') == 2

# Run the collector against a complete release and reject incomplete or mixed uploads.
collector = textwrap.dedent(publish.split("""python3 - "$raw_dir" "$VERSION" <<'PY'
""", 1)[1].split("\n          PY", 1)[0])
with tempfile.TemporaryDirectory() as directory:
    work = Path(directory)
    (work / "release").symlink_to(root / "release", target_is_directory=True)
    staged = work / "release-inputs/py-dist"
    staged.mkdir(parents=True)
    raw = work / "raw"
    files = set()
    for platform, tag in {
        "linux_amd64": "manylinux_2_35_x86_64", "linux_arm64": "manylinux_2_35_aarch64",
        "darwin_amd64": "macosx_10_12_x86_64", "darwin_arm64": "macosx_11_0_arm64",
        "windows_amd64": "win_amd64", "windows_arm64": "win_arm64",
    }.items():
        folder = raw / f"py-dist-{platform}"
        folder.mkdir(parents=True)
        for variant in ("cp310-cp310", "cp311-abi3", "py3-none"):
            if platform == "windows_arm64" and variant == "cp310-cp310":
                continue
            name = f"plasmite-2.0.2-{variant}-{tag}.whl"
            (folder / name).write_text(name)
            files.add(name)

    def collect(success):
        result = subprocess.run([sys.executable, "-c", collector, str(raw), "2.0.2"],
                                cwd=work, text=True, capture_output=True)
        assert (result.returncode == 0) == success, result
        assert {f.name for f in staged.iterdir()} == (files if success else set())

    wheel = raw / "py-dist-windows_arm64/plasmite-2.0.2-py3-none-win_arm64.whl"
    wheel.unlink()
    collect(False)
    wrong = wheel.with_name(wheel.name.replace("win_arm64", "win_amd64"))
    wrong.touch()
    collect(False)
    wrong.rename(wheel)
    extra = wheel.with_name(wheel.name.replace("2.0.2", "2.0.20"))
    extra.touch()
    collect(False)
    extra.unlink()
    collect(True)
assert 'cp CHANGELOG.md release-inputs/CHANGELOG.md' in publish
assert 'sync-homebrew-tap' not in publish
assert '--prepare-only' in publish
assert 'git -C homebrew-tap push' not in publish
assert 'PLASMITE_RELEASE_TARGETS: release-inputs/targets.json' in publish
assert 'Verify public SDK assets against the selected build' in publish
assert 'release-inputs/CHANGELOG.md)' in publish
assert release.index("Run ARM runtime suites") < release.index("Build native artifacts once")
assert "cmp .scratch/expected-cli bindings/node/native/linux-arm64/plasmite" in release
npm_step = publish.split("- name: Publish to npm\n", 1)[1]
assert npm_step.splitlines()[0].strip() == "if: needs.resolve-build-run.outputs.rehearsal != 'true'"
assert "build-provenance.txt" in publish

print("release workflow safety checks passed")
PY

PYTHONDONTWRITEBYTECODE=1 python3 "$root_dir/scripts/test_release_build.py"
