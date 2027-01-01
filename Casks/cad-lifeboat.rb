cask "cad-lifeboat" do
  version "0.3.1"
  sha256 "92d51a099e1e2e5ca07177221f13a37d0787168bf35d5cc20f43572b0d755282"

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
