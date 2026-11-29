import CoreGraphics
import Foundation
// usage: winid PID -> prints CGWindowID of the largest on-screen-or-not layer-0 window owned by PID
let pid = Int32(CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "") ?? -1
let list = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[String: Any]] ?? []
var best: (Int, Double) = (0, 0)
for w in list {
  guard let p = w[kCGWindowOwnerPID as String] as? Int32, p == pid,
        (w[kCGWindowLayer as String] as? Int ?? 1) == 0,
        let b = w[kCGWindowBounds as String] as? [String: Double],
        let id = w[kCGWindowNumber as String] as? Int else { continue }
  let area = (b["Width"] ?? 0) * (b["Height"] ?? 0)
  if area > best.1 { best = (id, area) }
}
if best.0 == 0 { exit(1) }
print(best.0)
