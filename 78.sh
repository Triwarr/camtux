export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cat > ~/scr.swift <<'E'
import CoreGraphics
import Foundation
// scr wheel x y dy dx n [cmd|shift|none] [trackpad]  |  scr pinch x y total steps
let a = CommandLine.arguments
let p = CGPoint(x: Double(a[2])!, y: Double(a[3])!)
let src = CGEventSource(stateID: .hidSystemState)
CGEvent(mouseEventSource: src, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)!.post(tap: .cghidEventTap)
usleep(200000)
if a[1] == "wheel" {
  let dy = Int32(a[4])!, dx = Int32(a[5])!, n = Int(a[6])!
  let mod = a.count > 7 ? a[7] : "none"
  let pad = a.count > 8
  for i in 0..<n {
    let e = CGEvent(scrollWheelEvent2Source: src, units: pad ? .pixel : .line, wheelCount: 2, wheel1: dy, wheel2: dx, wheel3: 0)!
    e.location = p
    if mod == "cmd" { e.flags = .maskCommand }
    if mod == "shift" { e.flags = .maskShift }
    if mod == "alt" { e.flags = .maskAlternate }
    if mod == "ctrl" { e.flags = .maskControl }
    if pad { e.setIntegerValueField(.scrollWheelEventIsContinuous, value: 1)
      e.setIntegerValueField(CGEventField(rawValue: 99)!, value: i == 0 ? 1 : (i == n-1 ? 4 : 2)) }
    e.post(tap: .cghidEventTap); usleep(16000)
  }
} else {
  let total = Double(a[4])!, n = Int(a[5])!
  for i in 0..<n {
    let e = CGEvent(source: src)!
    e.type = CGEventType(rawValue: 29)!
    e.location = p
    e.setIntegerValueField(CGEventField(rawValue: 110)!, value: 8)
    e.setDoubleValueField(CGEventField(rawValue: 113)!, value: total / Double(n))
    e.setIntegerValueField(CGEventField(rawValue: 132)!, value: i == 0 ? 1 : (i == n-1 ? 4 : 2))
    e.post(tap: .cghidEventTap); usleep(16000)
  }
}
E
swiftc -O ~/scr.swift -o ~/scr 2>&1 | grep error; ls -la ~/scr
. ~/h.sh
cliclick c:549,653 w:500; shot u0 0.5
~/scr wheel 700 800 3 0 5 cmd; shot u1 0.7
~/scr wheel 700 800 -3 0 5 cmd; shot u2 0.7
~/scr wheel 700 800 -40 0 12 none pad; shot u3 0.7
~/scr wheel 700 800 0 -40 12 none pad; shot u4 0.7
~/scr wheel 700 800 40 0 40 none pad; shot u5 0.7
~/scr pinch 700 800 1.0 20; shot u6 0.7
~/scr pinch 700 800 -0.5 20; shot u7 0.7
~/scr wheel 700 800 30 0 10 cmd pad; shot u8 0.7
