cask "cad-lifeboat" do
  version "0.2.0"
  sha256 "fb051a8e7afacd48fe12aa78f1b48fabf60add7f7c033f2181a51bacf7859f55"

  url "https://github.com/cad-lifeboat/lifeboat/releases/download/v#{version}/CAD.Lifeboat_#{version}_universal.dmg"
  name "CAD Lifeboat"
  desc "Back up your designs from Onshape and Fusion to your own computer"
  homepage "https://github.com/cad-lifeboat/lifeboat"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on macos: ">= :big_sur"

  app "CAD Lifeboat.app"

  zap trash: "~/Library/Application Support/io.github.cad-lifeboat.lifeboat"

  caveats <<~EOS
    The first time, macOS asks you to allow the app: open CAD Lifeboat and click Done.
    Then open System Settings > Privacy & Security, and click Open Anyway.
  EOS
end
