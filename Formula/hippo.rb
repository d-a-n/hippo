# typed: false
# frozen_string_literal: true

class Hippo < Formula
  desc "Long-term memory for coding agents"
  homepage "https://github.com/d-a-n/hippo"
  version "0.2.0"
  license "Apache-2.0"

  livecheck do
    url :homepage
    regex(%r{href=.*?/tag/v?(\d+(?:\.\d+)+)["' >]}i)
  end

  on_macos do
    on_arm do
      url "https://github.com/d-a-n/hippo/archive/refs/tags/v0.2.0.tar.gz"
      sha256 "b8878d8bf4f67c12f197c35525b1bfa6a74e5ab76631d4c05120f182a2533e55"
      depends_on "rust" => :build
    end
    on_intel do
      # No prebuilt Intel macOS binary yet — build from the release tag.
      url "https://github.com/d-a-n/hippo/archive/refs/tags/v0.2.0.tar.gz"
      sha256 "b8878d8bf4f67c12f197c35525b1bfa6a74e5ab76631d4c05120f182a2533e55"
      depends_on "rust" => :build
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/d-a-n/hippo/releases/download/v0.2.0/hippo-v0.2.0-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "9453547ea40ed88b53a31c9dbaf8ad013e59d90444e123120dea549584891e50"
    end
    on_intel do
      url "https://github.com/d-a-n/hippo/releases/download/v0.2.0/hippo-v0.2.0-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "c73bfcb9e10d6ec91afa9ac62bbd75568ee223abb93503b3d2bc5b164367eb01"
    end
  end

  def install
    if (buildpath/"Cargo.toml").exist?
      system "cargo", "install", "--locked", *std_cargo_args(path: "crates/memory-cli")
    else
      bin.install "hippo"
    end
  end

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

  test do
    assert_match version.to_s, shell_output("#{bin}/hippo --version")
  end
end
