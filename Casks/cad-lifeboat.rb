cask "cad-lifeboat" do
  version "0.2.2"
  sha256 "7560b90a79ffbfc75e5a3d2dc60d64f4db5090f4a626e8baa7f288a0c86d3922"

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
