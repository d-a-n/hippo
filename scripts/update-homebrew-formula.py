#!/usr/bin/env python3
"""Rewrite Formula/hippo.rb for a published GitHub release.

Reads asset SHA-256 digests from the release (preferring *.sha256 sidecars),
falls back to hashing downloaded tarballs, and uses the source archive when a
platform binary is missing.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys
import urllib.request
from pathlib import Path

TARGETS = {
    "aarch64-apple-darwin": ("macos", "arm"),
    "x86_64-apple-darwin": ("macos", "intel"),
    "aarch64-unknown-linux-gnu": ("linux", "arm"),
    "x86_64-unknown-linux-gnu": ("linux", "intel"),
}


def http_get(url: str, token: str | None = None) -> bytes:
    req = urllib.request.Request(url, headers={"User-Agent": "hippo-homebrew-update"})
    if token:
        req.add_header("Authorization", f"Bearer {token}")
        req.add_header("Accept", "application/vnd.github+json")
    with urllib.request.urlopen(req) as resp:
        return resp.read()


def sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def parse_sha256_file(text: str) -> str:
    # "deadbeef  filename" or "deadbeef *filename"
    m = re.match(r"^([0-9a-fA-F]{64})\s+", text.strip())
    if not m:
        raise ValueError(f"could not parse sha256 sidecar: {text!r}")
    return m.group(1).lower()


def fetch_asset_sha(tag: str, asset_name: str, assets: dict[str, str], token: str | None) -> str:
    sidecar = f"{asset_name}.sha256"
    if sidecar in assets:
        return parse_sha256_file(http_get(assets[sidecar], token).decode())
    if asset_name not in assets:
        raise KeyError(asset_name)
    return sha256_hex(http_get(assets[asset_name], token))


def ruby_platform_block(os_name: str, arch: str, url: str, sha: str, source: bool) -> str:
    lines = [
        f"    on_{arch} do",
        f'      url "{url}"',
        f'      sha256 "{sha}"',
    ]
    if source:
        if os_name == "macos" and arch == "intel":
            lines.insert(
                1,
                "      # No prebuilt Intel macOS binary yet — build from the release tag.",
            )
        lines.append('      depends_on "rust" => :build')
    lines.append("    end")
    return "\n".join(lines)


def render_formula(
    version: str,
    platform: dict[tuple[str, str], tuple[str, str, bool]],
) -> str:
    macos_arm = platform[("macos", "arm")]
    macos_intel = platform[("macos", "intel")]
    linux_arm = platform[("linux", "arm")]
    linux_intel = platform[("linux", "intel")]

    return f"""# typed: false
# frozen_string_literal: true

class Hippo < Formula
  desc "Long-term memory for coding agents"
  homepage "https://github.com/d-a-n/hippo"
  version "{version}"
  license "Apache-2.0"

  livecheck do
    url :homepage
    regex(%r{{href=.*?/tag/v?(\\d+(?:\\.\\d+)+)["' >]}}i)
  end

  on_macos do
{ruby_platform_block("macos", "arm", *macos_arm)}
{ruby_platform_block("macos", "intel", *macos_intel)}
  end

  on_linux do
{ruby_platform_block("linux", "arm", *linux_arm)}
{ruby_platform_block("linux", "intel", *linux_intel)}
  end

  def install
    if (buildpath/"Cargo.toml").exist?
      system "cargo", "install", "--locked", *std_cargo_args(path: "crates/memory-cli")
    else
      bin.install "hippo"
    end
  end

  test do
    assert_match version.to_s, shell_output("#{{bin}}/hippo --version")
  end
end
"""


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--tag", required=True, help="Release tag, e.g. v0.1.0")
    parser.add_argument(
        "--repo",
        default=os.environ.get("GITHUB_REPOSITORY", "d-a-n/hippo"),
        help="owner/name",
    )
    parser.add_argument(
        "--formula",
        type=Path,
        default=Path("Formula/hippo.rb"),
    )
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    tag = args.tag if args.tag.startswith("v") else f"v{args.tag}"
    version = tag[1:]
    token = os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN")

    api = f"https://api.github.com/repos/{args.repo}/releases/tags/{tag}"
    release = json.loads(http_get(api, token).decode())
    assets = {a["name"]: a["browser_download_url"] for a in release.get("assets", [])}

    source_url = f"https://github.com/{args.repo}/archive/refs/tags/{tag}.tar.gz"
    source_sha = sha256_hex(http_get(source_url, token))

    platform: dict[tuple[str, str], tuple[str, str, bool]] = {}
    for triple, (os_name, arch) in TARGETS.items():
        asset = f"hippo-{tag}-{triple}.tar.gz"
        if asset in assets or f"{asset}.sha256" in assets:
            url = f"https://github.com/{args.repo}/releases/download/{tag}/{asset}"
            sha = fetch_asset_sha(tag, asset, assets, token)
            platform[(os_name, arch)] = (url, sha, False)
            print(f"binary {triple}: {sha}", file=sys.stderr)
        else:
            platform[(os_name, arch)] = (source_url, source_sha, True)
            print(f"source  {triple}: {source_sha}", file=sys.stderr)

    text = render_formula(version, platform)
    if args.dry_run:
        sys.stdout.write(text)
        return 0

    args.formula.parent.mkdir(parents=True, exist_ok=True)
    previous = args.formula.read_text() if args.formula.exists() else ""
    if previous == text:
        print("Formula already up to date", file=sys.stderr)
        return 0

    args.formula.write_text(text)
    print(f"Wrote {args.formula}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
