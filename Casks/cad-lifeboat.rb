cask "cad-lifeboat" do
  version "0.3.0"
  sha256 "853072a2ca79b38a39aa1e2e509a52ac2e6f8f080bae25911f86cd7282c09e3e"

  url "https://github.com/cad-lifeboat/lifeboat/releases/download/v#{version}/CAD.Lifeboat_#{version}_universal.dmg"
  name "CAD Lifeboat"
  desc "Back up your designs from Onshape and Fusion to your own computer"
  homepage "https://github.com/cad-lifeboat/lifeboat"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on :macos

  app "CAD Lifeboat.app"

  zap trash: "~/Library/Application Support/io.github.cad-lifeboat.lifeboat"

  caveats <<~EOS
    The first time, macOS asks you to allow the app: open CAD Lifeboat and click Done.
    Then open System Settings > Privacy & Security, and click Open Anyway.
  EOS
end
