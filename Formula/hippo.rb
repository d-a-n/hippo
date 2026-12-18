# typed: false
# frozen_string_literal: true

class Hippo < Formula
  desc "Long-term memory for coding agents"
  homepage "https://github.com/d-a-n/hippo"
  version "0.1.0"
  license "Apache-2.0"

  livecheck do
    url :homepage
    regex(%r{href=.*?/tag/v?(\d+(?:\.\d+)+)["' >]}i)
  end

  on_macos do
    on_arm do
      url "https://github.com/d-a-n/hippo/releases/download/v0.1.0/hippo-v0.1.0-aarch64-apple-darwin.tar.gz"
      sha256 "e10ca8066ea79974d830eb6906a3b80c34ce8ebf2c0a5122714e167459b8b17b"
    end
    on_intel do
      # No prebuilt Intel macOS binary yet — build from the release tag.
      url "https://github.com/d-a-n/hippo/archive/refs/tags/v0.1.0.tar.gz"
      sha256 "e9dc4357e27a3e1b4ee2e4f9f8d6dc4e7934571659d64561a9140dec9496a12e"
      depends_on "rust" => :build
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/d-a-n/hippo/releases/download/v0.1.0/hippo-v0.1.0-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "495ff7f9fccf1edd683ea01b66fe2959824904db70094c3b316678c869fa4cc9"
    end
    on_intel do
      url "https://github.com/d-a-n/hippo/releases/download/v0.1.0/hippo-v0.1.0-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "7ae1f3c96ab0742882fe491ae7b886b1b20910a3a5a9a57b48a509cbb1f3a1df"
    end
  end

  def install
    if (buildpath/"Cargo.toml").exist?
      system "cargo", "install", "--locked", *std_cargo_args(path: "crates/memory-cli")
    else
      bin.install "hippo"
    end
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/hippo --version")
  end
end
