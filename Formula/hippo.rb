# typed: false
# frozen_string_literal: true

class Hippo < Formula
  desc "Long-term memory for coding agents"
  homepage "https://github.com/d-a-n/hippo"
  version "0.2.1"
  license "Apache-2.0"

  livecheck do
    url :homepage
    regex(%r{href=.*?/tag/v?(\d+(?:\.\d+)+)["' >]}i)
  end

  on_macos do
    on_arm do
      url "https://github.com/d-a-n/hippo/releases/download/v0.2.1/hippo-v0.2.1-aarch64-apple-darwin.tar.gz"
      sha256 "5941bcee55b4331aed91335cc1e98995ad31bf0ab6415cfb546d44627ae0ea86"
    end
    on_intel do
      # No prebuilt Intel macOS binary yet — build from the release tag.
      url "https://github.com/d-a-n/hippo/archive/refs/tags/v0.2.1.tar.gz"
      sha256 "642981cd7b218a3efc18fe8932db0a37cae63dccc92c1a1dd98fab3a368698dc"
      depends_on "rust" => :build
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/d-a-n/hippo/releases/download/v0.2.1/hippo-v0.2.1-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "bde80837a4f8f5e426a16c8483ed0a8b3ef8b1ab613d6c1dba4abf4f1ea725dd"
    end
    on_intel do
      url "https://github.com/d-a-n/hippo/releases/download/v0.2.1/hippo-v0.2.1-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "25d5b054eb5dabae77a3860419871d4843b055688e5fc9a93d3bdb4f0e5249c3"
    end
  end

  def install
    if (buildpath/"Cargo.toml").exist?
      system "cargo", "install", *std_cargo_args(path: "crates/memory-cli")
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
