# brew tap Dolfost/elamon-tui https://github.com/Dolfost/elamon-tui
# brew install elamon-tui          (before the first release: brew install --HEAD elamon-tui)
#
# The release workflow writes `url` and `sha256` of each tag above `license`.
class ElamonTui < Formula
  desc "Terminal client for Elamon: watch and control a computer running elamond"
  homepage "https://github.com/Dolfost/elamon-tui"
  url "https://github.com/Dolfost/elamon-tui/archive/refs/tags/v0.2.0.tar.gz"
  sha256 "3a39ce1a31709a090d39c85b8ca803872e71eb22dc390a8a0143f8c07e30263b"
  license "GPL-3.0-or-later"
  head "https://github.com/Dolfost/elamon-tui.git", branch: "main"

  depends_on "rust" => :build

  def install
    system "cargo", "install", *std_cargo_args
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/elamon-tui --version") unless build.head?
    assert_match "pair", shell_output("#{bin}/elamon-tui --help")
  end
end
