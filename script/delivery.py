"""Select verified CD builds and assemble both GitHub Pages channels."""

import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile

import version

WEB = "pr3-web.tar.gz"
PACKAGES = {
    "android": "aarch64.apk",
    "macos": "aarch64.dmg",
    "windows": "x86_64.exe",
    "appimage": "x86_64.AppImage",
    "deb": "x86_64.deb",
    "ios-simulator": "aarch64-ios-simulator.zip",
}
REPO = os.environ.get("GITHUB_REPOSITORY", "")
API = f"repos/{REPO}"


def require(condition, message):
    if not condition:
        sys.exit(message)


def api(path, *args):
    return json.loads(subprocess.check_output(["gh", "api", f"{API}/{path}", *args]))


def outputs(**values):
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as out:
        for key, value in values.items():
            print(f"{key}={value}", file=out)


def main_push(run):
    return (
        run["path"] == ".github/workflows/cd.yml"
        and run["event"] == "push"
        and run["head_branch"] == "main"
        and (run.get("head_repository") or {}).get("id") == run["repository"]["id"]
        and re.fullmatch("[0-9a-f]{40}", run["head_sha"])
    )


def releases():
    pages = api("releases?per_page=100", "--paginate", "--slurp")
    return [r for page in pages for r in page if not r["draft"] and not r["prerelease"]
            and version.TAG.fullmatch(r["tag_name"])]


def candidate():
    nightly = os.environ["NIGHTLY"]
    require(re.fullmatch("[1-9][0-9]{0,18}", nightly), "Enter the CD run ID from the nightly URL.")
    run = api(f"actions/runs/{nightly}")
    require(main_push(run) and run["conclusion"] == "success",
            "Choose a successful CD push to main from this repository.")
    sha = run["head_sha"]
    subprocess.run(["git", "merge-base", "--is-ancestor", sha, "HEAD"], check=True)
    ci = api(f"actions/workflows/ci.yml/runs?event=push&branch=main&head_sha={sha}&per_page=1")
    require(ci["workflow_runs"] and ci["workflow_runs"][0]["conclusion"] == "success",
            f"CI (including Verus) must pass on {sha} before promotion.")
    tag = version.versions(version.seconds_of(sha), sha, True)["tag"]
    outputs(sha=sha, tag=tag)
    print(f"Promoting CD run {nightly} at {sha} as {tag}.")


def verify(path, files):
    # The release job first checks the attestation of the whole manifest.
    # Only read expected filenames, never paths supplied by a manifest.
    lines = (path / "SHA256SUMS").read_text().splitlines()
    for file in files:
        with (path / file).open("rb") as data:
            digest = hashlib.file_digest(data, "sha256").hexdigest()
        # Git Bash can emit the binary-mode '*' marker on Windows.
        require(any(f"{digest} {marker}{file}" in lines for marker in (" ", "*")),
                f"Missing or incorrect checksum for {file}.")


def publish():
    sha, tag, nightly = (os.environ[key] for key in ("SOURCE", "TAG", "NIGHTLY"))
    name = tag[1:]
    files = [WEB, *(f"pr3-{name}-{suffix}" for suffix in PACKAGES.values())]
    verify(Path("dist"), files)
    latest = max((r["tag_name"] for r in releases()), default=None)
    if latest:
        require(version.seconds_of(sha) >= version.seconds_of(latest) + version.MINIMUM_GAP,
                f"Choose a commit at least two seconds newer than {latest}.")
    # A failed upload can leave the tag behind. Never move an existing tag.
    ref = f"refs/tags/{tag}"
    if subprocess.run(["git", "show-ref", "--verify", "--quiet", ref]).returncode == 0:
        require(version.git("rev-parse", ref + "^{commit}") == sha, f"{tag} names another commit.")
    else:
        api("git/refs", "-f", f"ref={ref}", "-f", f"sha={sha}")
    repo_url = f"https://github.com/{REPO}"
    notes = (
        f"PR3 {name} from [nightly {nightly}]({repo_url}/actions/runs/{nightly}) at {sha}.\n\n"
        f"[Open PR3](https://pooyaeimandar.github.io/PR3/) · "
        f"[Install]({repo_url}/blob/{tag}/doc/development.md#dev-builds) · "
        f"[Changes]({repo_url}/blob/{tag}/doc/changelog.md)\n\n"
        f"Development channel. Check SHA256SUMS or run `gh attestation verify <file> --repo {REPO}`."
    )
    subprocess.run(["gh", "release", "create", tag, "--repo", REPO, "--verify-tag",
                    "--title", f"PR3 {name}", "--notes", notes,
                    "dist/SHA256SUMS", *(f"dist/{file}" for file in files)], check=True)


def artifacts(run_id):
    return api(f"actions/runs/{run_id}/artifacts?per_page=100")["artifacts"]


def channels():
    # A newer run may still be building its apps when we take the Pages lock.
    runs = api("actions/workflows/cd.yml/runs?event=push&branch=main&per_page=100")
    for run in sorted(runs["workflow_runs"], key=lambda r: r["run_number"], reverse=True):
        if not main_push(run):
            continue
        nightly = str(run["id"])
        if nightly != os.environ["GITHUB_RUN_ID"]:
            available = {a["name"] for a in artifacts(nightly) if not a["expired"]}
            if WEB not in available or (not run["conclusion"] and "SHA256SUMS" not in available):
                continue
        stable = max((r["tag_name"] for r in releases()
                      if any(a["name"] == WEB for a in r["assets"])), default="")
        require(stable >= os.environ.get("PROMOTED", ""),
                "The new release is not visible yet. Retry this deployment.")
        outputs(nightly=nightly, sha=run["head_sha"], tag=stable)
        print(f"Nightly {nightly}, release {stable or 'pending first release'}.")
        return
    sys.exit("No main browser artifact available. Keeping the published site intact.")


def unpack(archive, destination):
    with tarfile.open(archive, "r:gz") as package:
        for entry in package:
            require(entry.isfile() or entry.isdir(), "Only files and directories are allowed.")
            require("nightly" not in Path(entry.name).parts, "The nightly path is reserved.")
            package.extract(entry, destination, filter="data")
    for file in ("index.html", "main.js", "core/pr3_web_bg.wasm", "inference/wllama.wasm"):
        require((destination / file).is_file(), f"Missing browser asset {file}.")
    return json.loads((destination / "build.json").read_text())


def downloads(destination, name, files, run_id=None):
    """Keep deployment links outside the immutable, promotable web archive."""
    by_name = {file["name"]: file for file in files}
    repo = f"https://github.com/{REPO}"
    packages = []
    for platform, suffix in PACKAGES.items():
        filename = f"pr3-{name}-{suffix}"
        file = by_name.get(filename)
        if not file:
            continue
        if run_id:
            if file["expired"]:
                continue
            url = f"{repo}/actions/runs/{run_id}/artifacts/{file['id']}"
            packages.append(dict(platform=platform, url=url, size=file["size_in_bytes"],
                                 expires=file["expires_at"]))
        elif file["state"] == "uploaded":
            url = f"{repo}/releases/download/v{name}/{filename}"
            packages.append(dict(platform=platform, url=url, size=file["size"]))
    manifest = dict(channel="nightly" if run_id else "release", version=name, packages=packages)
    if run_id:
        manifest["run_id"] = str(run_id)
    (destination / "downloads.json").write_text(json.dumps(manifest, indent=2) + "\n")


def site():
    root = Path("site")
    root.mkdir()
    tag = os.environ["TAG"]
    if tag:
        subprocess.run(["gh", "release", "download", tag, "--repo", REPO, "--dir", "stable",
                        "--pattern", WEB, "--pattern", "SHA256SUMS"], check=True)
        verify(Path("stable"), [WEB])
        build = unpack(Path("stable") / WEB, root)
        require(build["sha"] == api(f"commits/{tag}")["sha"],
                "Released web app does not match its tag.")
        downloads(root, tag[1:], api(f"releases/tags/{tag}")["assets"])
    else:
        # Before the first promotion, never present a nightly as a release.
        (root / "index.html").write_text(
            '<!doctype html><title>PR3</title><p>The first browser release is pending. '
            '<a href="./nightly/">Try the nightly build</a></p>\n')
    build = unpack(Path("nightly") / WEB, root / "nightly")
    require(build["run_id"] == os.environ["NIGHTLY"] and build["sha"] == os.environ["SOURCE"],
            "Unexpected nightly build identity.")
    # Web archives from before the Downloads menu have no version field.
    if "version" in build:
        downloads(root / "nightly", build["version"], artifacts(build["run_id"]), build["run_id"])


if __name__ == "__main__":
    {"candidate": candidate, "publish": publish, "channels": channels, "site": site}[sys.argv[1]]()
