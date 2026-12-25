# Template manifest — release CI replaces SHA-256 checksums from SHA256SUMS.txt.
cask "pawsh" do
  arch arm: "arm64", intel: "x86_64"

  version "1.7.11"
  sha256 arm:   "0000000000000000000000000000000000000000000000000000000000000000",
         intel: "0000000000000000000000000000000000000000000000000000000000000000"

  url "https://github.com/laolarou726/Pawsh/releases/download/v#{version}/Pawsh-#{version}-macos-#{arch}.dmg",
      verified: "github.com/laolarou726/Pawsh/"
  name "Pawsh"
  desc "High-performance GPU terminal emulator and pure-Rust SSH workstation"
  homepage "https://pawsh.larou.io"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on macos: ">= :sonoma"

  app "Pawsh.app"
  binary "#{appdir}/Pawsh.app/Contents/MacOS/pawsh"

  zap trash: [
    "~/Library/Application Support/pawsh",
    "~/Library/Caches/dev.pawsh.Pawsh",
    "~/Library/Preferences/dev.pawsh.Pawsh.plist",
    "~/Library/Saved Application State/dev.pawsh.Pawsh.savedState",
    "~/Library/Services/New Pawsh Tab at Folder.workflow",
  ]

  caveats <<~EOS
    Pawsh is currently ad-hoc signed rather than Apple-notarized.
    If macOS Gatekeeper blocks the first launch, allow it in System Settings
    → Privacy & Security, or clear the quarantine attribute:
      xattr -dr com.apple.quarantine "#{appdir}/Pawsh.app"
  EOS
end
