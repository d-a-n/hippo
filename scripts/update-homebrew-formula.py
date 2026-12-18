#!/usr/bin/env python3
"""Rewrite Formula/hippo.rb for a published GitHub release.

Reads asset SHA-256 digests from the release (preferring *.sha256 sidecars),
falls back to hashing downloaded tarballs. Supported platforms are Apple
Silicon macOS and Linux arm64/x86_64 — all prebuilt; never compile from source.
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


def ruby_platform_block(arch: str, url: str, sha: str) -> str:
    return "\n".join(
        [
            f"    on_{arch} do",
            f'      url "{url}"',
            f'      sha256 "{sha}"',
            "    end",
        ]
    )


# Kept in sync with Formula/hippo.rb. post_install_steps is sandboxed, so the
# marker is consumed later by caveats/at_exit in the unsandboxed brew process.
SERVICE_BLOCK = """
  # post_install_steps runs inside Homebrew's sandbox, which cannot write to
  # $HOME or talk to launchd/systemd. Leave a marker; caveats (and at_exit, for
  # quiet installs) start the service from the unsandboxed brew process.
  # Homebrew freezes the formula class, so this file is the only once-token.
  SERVICE_START_MARKER = HOMEBREW_PREFIX/"var/hippo/pending-service-start"

  post_install_steps do
    touch "hippo/pending-service-start", base: :var
  end

  service do
    run [opt_bin/"hippo", "serve"]
    keep_alive true
    process_type :background
    working_dir File.join(Dir.home, ".hippo")
    log_path var/"log/hippo.log"
    error_log_path var/"log/hippo.log"
    environment_variables HIPPO_VAULT: File.join(Dir.home, ".hippo", "vault"),
                          PATH: std_service_path_env
  end

  def caveats
    vault = File.join(Dir.home, ".hippo", "vault")
    config = File.join(Dir.home, ".hippo", "hippo.toml")
    if self.class.start_background_service
      <<~EOS
        Hippo is running on 127.0.0.1:8765 and will restart at login.
        Vault: #{vault}
        Config (optional): #{config}
      EOS
    else
      <<~EOS
        Vault: #{vault}
        Config (optional): #{config}
      EOS
    end
  end

  def self.start_background_service
    marker = SERVICE_START_MARKER
    return false unless marker.file?
    return false if service_start_sandboxed?

    # Claim it before doing work so caveats and at_exit don't both start the
    # service. A class instance variable cannot record this: the class is frozen.
    marker.unlink

    vault = File.join(Dir.home, ".hippo", "vault")
    relate = File.join(vault, "relate.yaml")
    ontology = File.join(vault, "ontology.yaml")
    unless File.file?(relate) && File.file?(ontology)
      bin = HOMEBREW_PREFIX/"opt/hippo/bin/hippo"
      unless Kernel.system(bin.to_s, "init", vault)
        warn "hippo: could not create vault at #{vault}"
        return false
      end
    end

    brew = ENV.fetch("HOMEBREW_BREW_FILE", "brew")
    unless Kernel.system(brew, "services", "restart", "hippo")
      warn "hippo: vault is at #{vault}, but the service did not start. Run: brew services start hippo"
      return false
    end
    true
  end

  def self.service_start_sandboxed?
    Pathname(File.join(Dir.home, ".hippo")).mkpath
    false
  rescue SystemCallError
    true
  end

  at_exit { Hippo.start_background_service }
"""


def render_formula(
    version: str,
    platform: dict[tuple[str, str], tuple[str, str]],
) -> str:
    macos_arm = platform[("macos", "arm")]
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

  # Prebuilt binaries only (Apple Silicon macOS + Linux arm64/x86_64).
  # Intel Mac is not supported.
  on_macos do
{ruby_platform_block("arm", *macos_arm)}
  end

  on_linux do
{ruby_platform_block("arm", *linux_arm)}
{ruby_platform_block("intel", *linux_intel)}
  end

  def install
    bin.install "hippo"
  end
{SERVICE_BLOCK}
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

    platform: dict[tuple[str, str], tuple[str, str]] = {}
    missing: list[str] = []
    for triple, (os_name, arch) in TARGETS.items():
        asset = f"hippo-{tag}-{triple}.tar.gz"
        if asset in assets or f"{asset}.sha256" in assets:
            url = f"https://github.com/{args.repo}/releases/download/{tag}/{asset}"
            sha = fetch_asset_sha(tag, asset, assets, token)
            platform[(os_name, arch)] = (url, sha)
            print(f"binary {triple}: {sha}", file=sys.stderr)
        else:
            missing.append(triple)
            print(f"missing {triple}", file=sys.stderr)

    if missing:
        raise SystemExit(
            "Homebrew formula requires prebuilt binaries for every supported "
            f"platform; missing: {', '.join(missing)}"
        )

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
